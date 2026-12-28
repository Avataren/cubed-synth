//! Guitar Pro 3, 4 and 5: `.gp3 .gp4 .gp5`, one format that grew.
//!
//! All numbers are little endian and nothing in the file says where a part of it begins, so a
//! reader has to know every field, those of no use here too. The order: title and texts, (4:
//! lyrics), (5: page), tempo, 64 MIDI channels, (5: jumps), the counts of bars and tracks, the
//! bars' metres and repeats, the tracks, and then for each bar for each track its beats.

use cubed_tracker::native::tab::{
    Damp, Harmonic, Mark, Play, Reach, Shake, SlideIn, SlideOut, Strike, Stroke,
};

use super::bytes::{Bytes, Cut, Read};
use super::shape;
use crate::frac::Frac;
use crate::score::{
    Beat, Change, Feel, Format, Grace, Kind, MasterBar, Note, Pair, Score, Sign, Target,
    TempoChange, Track, Until, Value,
};

const MOST_BARS: i32 = 4096;
const MOST_TRACKS: i32 = 256;
/// Notes and beats of a file together.
const MOST_BEATS: usize = 1 << 20;

/// Whether the bytes begin as one of these files does.
pub(super) fn is_it(bytes: &[u8]) -> bool {
    let start = &bytes[..bytes.len().min(31)];
    let has = |text: &[u8]| start.windows(text.len()).any(|w| w == text);
    has(b"GUITAR PRO") || has(b"GUITARE PRO")
}

pub(super) fn read(bytes: &[u8]) -> Result<Score, String> {
    let cut = |_: Cut| "the file ends in the middle: it is not complete".to_owned();
    let mut b = Bytes::new(bytes);
    let name = b.text_in(30).map_err(cut)?;
    let version = version(&name);
    let format = match version {
        300..400 => Format::GuitarPro3,
        400..500 => Format::GuitarPro4,
        500..600 => Format::GuitarPro5,
        0 => return Err("this is not a Guitar Pro file that can be read".to_owned()),
        v => {
            return Err(format!(
                "Guitar Pro {} files are not read, only those of version 3 and later: open it in \
                 a newer Guitar Pro and save it",
                v / 100
            ))
        }
    };
    let mut r = Reader {
        b,
        version,
        score: Score {
            format,
            sure: 1.0,
            ..Score::default()
        },
        channels: Vec::new(),
        frets: Vec::new(),
        beats: 0,
        bar: 0,
    };
    let bars = r.head().map_err(cut)?;
    if r.bars(bars).is_err() {
        // What is whole is worth having.
        let read = r.bar;
        if read == 0 {
            return Err(cut(Cut));
        }
        r.score.bars.truncate(read);
        for track in &mut r.score.tracks {
            track.bars.truncate(read);
        }
        r.score.warnings.push(format!(
            "the file ends in the middle: {read} of its {bars} bars are there"
        ));
    }
    Ok(r.score)
}

/// `FICHIER GUITAR PRO v5.10` as 510.
fn version(name: &str) -> u32 {
    let digits = name.trim_start_matches(|c: char| !c.is_ascii_digit());
    let (major, minor) = digits.split_once('.').unwrap_or((digits, "0"));
    let minor: String = minor.chars().take_while(char::is_ascii_digit).collect();
    let (Ok(major), Ok(minor)) = (major.parse::<u32>(), minor.parse::<u32>()) else {
        return 0;
    };
    major.min(99) * 100 + minor.min(99)
}

#[derive(Clone, Copy, Default)]
struct Channel {
    program: i32,
    volume: u8,
    pan: u8,
    chorus: u8,
    reverb: u8,
}

struct Reader<'a> {
    b: Bytes<'a>,
    /// 300, 406, 500, 510 ...
    version: u32,
    score: Score,
    channels: Vec<Channel>,
    /// The last fret of each string, by track and voice: a tie says none of its own.
    frets: Vec<[[Option<(u8, bool)>; 7]; 2]>,
    beats: usize,
    bar: usize,
}

/// What a beat says of all its notes.
#[derive(Clone, Copy, Default)]
struct OfBeat {
    play: Play,
    /// (Of Guitar Pro 3.)
    natural: bool,
    artificial: bool,
    /// The ticks a stroke takes over all strings.
    brush: Option<(Stroke, u32)>,
}

impl Reader<'_> {
    fn lose(&mut self, what: &str) {
        self.score.lost.add(what, self.bar);
    }

    /// Everything before the beats. How many bars there are.
    fn head(&mut self) -> Read<usize> {
        let five = self.version >= 500;
        self.score.title = self.b.text()?;
        self.score.subtitle = self.b.text()?;
        self.score.artist = self.b.text()?;
        self.score.album = self.b.text()?;
        // The words', (5: the music's) author.
        for _ in 0..if five { 2 } else { 1 } {
            self.b.text()?;
        }
        self.score.copyright = self.b.text()?;
        // Who made the tab, how it is played, and notices.
        self.b.text()?;
        self.b.text()?;
        for _ in 0..self.b.i32()?.max(0) {
            self.b.text()?;
        }
        let mut feel = Feel::Straight;
        if !five && self.b.u8()? != 0 {
            feel = Feel::Triplet(Pair::Eighths);
        }
        if self.version >= 400 {
            // Lyrics: their track, and five lines with their first bar.
            self.b.skip(4)?;
            for _ in 0..5 {
                self.b.skip(4)?;
                if !self.b.long_text()?.is_empty() {
                    self.score.lost.add("lyrics", 0);
                }
            }
        }
        if self.version > 500 {
            // The volume and equalizer of the whole.
            self.b.skip(19)?;
        }
        if five {
            // The page, its margins, and what is written on it; the tempo's name.
            self.b.skip(30)?;
            for _ in 0..11 {
                self.b.text()?;
            }
        }
        self.score.tempo = self.b.i32()?.clamp(1, 1000) as f64;
        if self.version > 500 {
            self.b.skip(1)?;
        }
        // The key (4: and the octave).
        self.b.skip(if self.version >= 400 { 5 } else { 4 })?;
        for _ in 0..64 {
            let program = self.b.i32()?;
            let [volume, pan, chorus, reverb] =
                [self.b.u8()?, self.b.u8()?, self.b.u8()?, self.b.u8()?];
            self.b.skip(4)?;
            self.channels.push(Channel {
                program,
                volume,
                pan,
                chorus,
                reverb,
            });
        }
        let mut signs = Vec::new();
        if five {
            for sign in SIGNS {
                signs.push((sign, self.b.i16()?));
            }
            // The reverb of the whole.
            self.b.skip(4)?;
        }
        let bars = self.b.i32()?;
        let tracks = self.b.i32()?;
        if !(1..=MOST_BARS).contains(&bars) || !(1..=MOST_TRACKS).contains(&tracks) {
            return Err(Cut);
        }
        for i in 0..bars {
            let bar = self.master_bar(i as usize, feel)?;
            self.score.bars.push(bar);
        }
        for (sign, bar) in signs {
            let bar = usize::try_from(bar).ok().and_then(|n| n.checked_sub(1));
            if let Some(bar) = bar.and_then(|i| self.score.bars.get_mut(i)) {
                bar.signs.push(sign);
            }
        }
        for i in 0..tracks {
            let track = self.track(i as usize)?;
            self.score.tracks.push(track);
            self.frets.push(Default::default());
        }
        if five {
            self.b.skip(if self.version == 500 { 2 } else { 1 })?;
        }
        Ok(bars as usize)
    }

    fn master_bar(&mut self, i: usize, feel: Feel) -> Read<MasterBar> {
        let five = self.version >= 500;
        if five && i > 0 {
            self.b.skip(1)?;
        }
        let flags = self.b.u8()?;
        let before = self.score.bars.last();
        let (mut beats, mut unit) = before.map_or((4, 4), |b| (b.beats, b.unit));
        if flags & 0x01 != 0 {
            beats = self.b.u8()?.clamp(1, 64) as u16;
        }
        if flags & 0x02 != 0 {
            // (1, 2, 4 .. 64.)
            let part = self.b.u8()?;
            unit = if part.is_power_of_two() {
                part as u16
            } else {
                4
            };
        }
        let mut bar = MasterBar {
            beats,
            unit,
            repeat_open: flags & 0x04 != 0,
            feel,
            ..MasterBar::default()
        };
        if flags & 0x08 != 0 {
            // (Before 5: how often again.)
            bar.repeat_times = self.b.u8()?.saturating_add(if five { 0 } else { 1 }).max(2);
        }
        if flags & 0x10 != 0 && !five {
            // The first to the so manieth time, less those that other endings have.
            let count = self.b.u8()?.min(31) as u32;
            let bars = self.score.bars.iter().rev();
            let mut taken = 0;
            for b in bars {
                taken |= b.endings;
                if b.repeat_open {
                    break;
                }
            }
            bar.endings = ((1 << count) - 1) & !taken;
        }
        if flags & 0x20 != 0 {
            bar.section = self.b.text()?;
            self.b.skip(4)?;
        }
        if flags & 0x40 != 0 {
            // The key.
            self.b.skip(2)?;
        }
        if five {
            if flags & 0x03 != 0 {
                // How the beams are drawn.
                self.b.skip(4)?;
            }
            bar.endings = self.b.u8()? as u32;
            bar.feel = match self.b.u8()? {
                1 => Feel::Triplet(Pair::Eighths),
                2 => Feel::Triplet(Pair::Sixteenths),
                _ => Feel::Straight,
            };
        }
        Ok(bar)
    }

    fn track(&mut self, i: usize) -> Read<Track> {
        if self.version == 500 || self.version > 500 && i == 0 {
            self.b.skip(1)?;
        }
        let flags = self.b.u8()?;
        let name = self.b.text_in(40)?;
        let strings = self.b.i32()?.clamp(0, 7) as usize;
        let mut tuning = Vec::new();
        for i in 0..7 {
            let key = self.b.i32()?;
            if i < strings {
                tuning.push(key.clamp(0, 115) as u8);
            }
        }
        let port = self.b.i32()?.clamp(1, 4) as usize - 1;
        let channel = self.b.i32()?.clamp(1, 16) as usize - 1;
        // (The one for bends and such.)
        self.b.skip(4)?;
        let frets = self.b.i32()?.clamp(0, 36) as u8;
        let capo = self.b.i32()?.clamp(0, 24) as u8;
        self.b.skip(4)?;
        let drums = flags & 0x01 != 0 || channel == 9;
        let from = self.channels[port * 16 + channel];
        let part = |n: u8| (n.min(16) as f32 / 16.0).min(1.0);
        let mut track = Track {
            name,
            kind: if drums { Kind::Drums } else { Kind::Strings },
            tuning,
            capo,
            frets,
            program: from.program.clamp(0, 127) as u8,
            bank: 0,
            channel: channel as u8,
            port: port as u8,
            volume: part(from.volume),
            pan: 2.0 * part(from.pan) - 1.0,
            reverb: part(from.reverb),
            chorus: part(from.chorus),
            ..Track::default()
        };
        if self.version >= 500 {
            track.solo = flags & 0x10 != 0;
            track.mute = flags & 0x20 != 0;
            // How it is drawn, the accents it is given.
            self.b.skip(3)?;
            track.bank = self.b.u8()?.min(127);
            // Its unevenness, clefs, and what nobody knows; the sound of the sampler.
            self.b.skip(1 + 12 + 12)?;
            self.b.skip(if self.version == 500 { 15 } else { 16 })?;
            if self.version > 500 {
                self.b.skip(4)?;
                self.b.text()?;
                self.b.text()?;
            }
        }
        Ok(track)
    }

    fn bars(&mut self, bars: usize) -> Read<()> {
        let five = self.version >= 500;
        let tracks = self.score.tracks.len();
        while self.bar < bars {
            for track in 0..tracks {
                let mut voices = Vec::new();
                for voice in 0..if five { 2 } else { 1 } {
                    let count = self.b.i32()?;
                    let mut beats = Vec::new();
                    let mut at = Frac::ZERO;
                    for _ in 0..count.max(0) {
                        self.beat(track, voice, &mut at, &mut beats)?;
                    }
                    voices.push(beats);
                }
                while voices.len() > 1 && voices.last().is_some_and(Vec::is_empty) {
                    voices.pop();
                }
                self.score.tracks[track].bars.push(voices);
                // How the line is broken; the last one may be missing.
                if five && self.b.left() > 0 {
                    self.b.skip(1)?;
                }
            }
            self.bar += 1;
        }
        Ok(())
    }

    fn beat(&mut self, track: usize, voice: usize, at: &mut Frac, out: &mut Vec<Beat>) -> Read<()> {
        self.beats += 1;
        if self.beats > MOST_BEATS {
            return Err(Cut);
        }
        let flags = self.b.u8()?;
        let status = match flags & 0x40 {
            0 => 1,
            _ => self.b.u8()?,
        };
        let mut value = Value {
            part: 1 << (self.b.i8()?.clamp(-2, 6) + 2),
            dots: flags & 0x01,
            tuplet: (1, 1),
        };
        if flags & 0x20 != 0 {
            let count = self.b.i32()?;
            value.tuplet = match count {
                3 => (3, 2),
                5..=7 => (count as u8, 4),
                9..=13 => (count as u8, 8),
                _ => (1, 1),
            };
        }
        let mut beat = Beat {
            value,
            ..Beat::default()
        };
        if flags & 0x02 != 0 {
            beat.chord = self.chord()?;
        }
        if flags & 0x04 != 0 {
            beat.text = self.b.text()?;
        }
        let mut of = OfBeat::default();
        if flags & 0x08 != 0 {
            of = self.beat_effects(&mut beat)?;
        }
        if flags & 0x10 != 0 {
            self.mix(track, *at, &mut beat)?;
        }
        let strings = self.b.u8()?;
        let mut graces: Option<Beat> = None;
        for i in 0..7 {
            let known = i < self.score.tracks[track].tuning.len();
            if strings & (0x40 >> i) != 0 && known {
                self.note(track, voice, i, &of, &mut beat, &mut graces)?;
            }
        }
        if self.version >= 500 && self.b.i16()? & 0x0800 != 0 {
            self.b.skip(1)?;
        }
        if status == 0 && beat.notes.is_empty() {
            // Nothing is there, not even a rest.
            return Ok(());
        }
        if let Some((way, ticks)) = of.brush {
            strum(&mut beat.notes, way, ticks);
        }
        *at = *at + value.length();
        out.extend(graces);
        out.push(beat);
        Ok(())
    }

    /// A chord's diagram, for its name.
    fn chord(&mut self) -> Read<String> {
        let new = self.b.u8()? != 0;
        if !new {
            let name = self.b.text()?;
            if self.b.i32()? > 0 {
                let strings = if self.version >= 406 { 7 } else { 6 };
                self.b.skip(4 * strings)?;
            }
            return Ok(name);
        }
        if self.version >= 400 {
            self.b.skip(16)?;
            let name = self.b.text_in(21)?;
            // What is raised and lowered in it, the first fret, the frets, the barres, the
            // fingers.
            self.b.skip(4 + 4 + 28 + 6 + 26)?;
            return Ok(name);
        }
        self.b.skip(25)?;
        let name = self.b.text_in(34)?;
        self.b.skip(4 + 24 + 36)?;
        Ok(name)
    }

    fn beat_effects(&mut self, beat: &mut Beat) -> Read<OfBeat> {
        let mut of = OfBeat::default();
        let flags = self.b.u8()?;
        let more = if self.version >= 400 { self.b.u8()? } else { 0 };
        if flags & 0x01 != 0 && self.version < 400 {
            of.play.vibrato = Shake::Slight;
        }
        if flags & 0x02 != 0 {
            of.play.vibrato = Shake::Wide;
        }
        if self.version < 400 {
            of.natural = flags & 0x04 != 0;
            of.artificial = flags & 0x08 != 0;
        }
        if flags & 0x10 != 0 {
            self.lose("fade in");
        }
        if more & 0x01 != 0 {
            self.lose("rasgueado");
        }
        if flags & 0x20 != 0 {
            let strike = self.b.u8()?;
            of.play.strike = match strike {
                1 => Strike::Tap,
                2 => Strike::Slap,
                3 => Strike::Pop,
                _ => Strike::Pluck,
            };
            if self.version < 400 {
                // A dip of the whammy bar, so deep.
                let depth = self.b.i32()?.clamp(-600, 600);
                if strike == 0 {
                    beat.whammy = vec![(0.0, 0.0), (0.5, -2.0 * depth as f32), (1.0, 0.0)];
                }
            }
        }
        if more & 0x04 != 0 {
            (beat.whammy, _) = self.curve()?;
        }
        if flags & 0x40 != 0 {
            let (one, two) = (self.b.u8()?, self.b.u8()?);
            let (down, up) = if self.version < 500 {
                (one, two)
            } else {
                (two, one)
            };
            // From a 128th to a quarter, over all strings.
            let ticks = |speed: u8| 30u32 << (speed.clamp(1, 6) - 1);
            of.brush = match (up, down) {
                (0, 0) => None,
                (0, down) => Some((Stroke::Down, ticks(down))),
                (up, _) => Some((Stroke::Up, ticks(up))),
            };
        }
        if more & 0x02 != 0 {
            of.play.stroke = match self.b.u8()? {
                1 => Stroke::Up,
                2 => Stroke::Down,
                _ => Stroke::None,
            };
        }
        Ok(of)
    }

    /// A curve of a bend or of the whammy bar, and whether it is shaken.
    fn curve(&mut self) -> Read<(Vec<(f32, f32)>, bool)> {
        // What kind it is and how far it goes, which the points say too.
        self.b.skip(5)?;
        let count = self.b.i32()?.max(0);
        let (mut points, mut shaken) = (Vec::new(), false);
        for _ in 0..count {
            // 0 to 60; 100 is a whole tone.
            let at = self.b.i32()?.clamp(0, 60) as f32 / 60.0;
            let cents = 2.0 * self.b.i32()?.clamp(-600, 600) as f32;
            shaken |= self.b.u8()? != 0;
            if points.len() < 256 {
                points.push((at, cents));
            }
        }
        Ok((points, shaken))
    }

    /// The table of changes: sound, volume, tempo.
    fn mix(&mut self, track: usize, at: Frac, beat: &mut Beat) -> Read<()> {
        let program = self.b.i8()?;
        if self.version >= 500 {
            self.b.skip(16)?;
        }
        let mut values = [0i8; 6];
        for value in &mut values {
            *value = self.b.i8()?;
        }
        if self.version >= 500 {
            self.b.text()?;
        }
        let tempo = self.b.i32()?;
        for value in values {
            if value >= 0 {
                // How long it takes.
                self.b.skip(1)?;
            }
        }
        if tempo >= 0 {
            let glide = self.b.u8()?;
            if self.version > 500 {
                self.b.skip(1)?;
            }
            if glide > 0 {
                self.lose("a tempo that glides over a few beats: it jumps");
            }
        }
        let all = match self.version >= 400 {
            true => self.b.u8()?,
            false => 0,
        };
        if self.version >= 500 && self.b.i8()? >= 0 {
            self.lose("wah-wah");
        }
        if self.version > 500 {
            self.b.text()?;
            self.b.text()?;
        }
        let [volume, pan, chorus, reverb, phaser, tremolo] = values;
        if all & 0x03 != 0 && self.score.tracks.len() > 1 {
            self.lose("a change of volume or place for all tracks: only one has it");
        }
        if volume >= 0 {
            beat.changes
                .push(Change::Volume(volume.min(16) as f32 / 16.0));
        }
        if pan >= 0 {
            beat.changes
                .push(Change::Pan(pan.min(16) as f32 / 8.0 - 1.0));
        }
        if [chorus, reverb, phaser, tremolo].iter().any(|v| *v >= 0) {
            self.lose("a change of chorus, reverb, phaser or tremolo");
        }
        if program >= 0 && self.score.tracks[track].kind != Kind::Drums {
            beat.changes.push(Change::Program(program as u8));
        }
        if tempo > 0 {
            let bar = &mut self.score.bars[self.bar];
            let change = TempoChange {
                at,
                bpm: tempo.min(1000) as f64,
                glides: false,
            };
            // (Every track may say it.)
            if bar.tempos.len() < 256 && bar.tempos.iter().all(|t| t.at != at) {
                bar.tempos.push(change);
                bar.tempos.sort_by_key(|t| t.at);
            }
        }
        Ok(())
    }

    fn note(
        &mut self,
        track: usize,
        voice: usize,
        string: usize,
        of: &OfBeat,
        beat: &mut Beat,
        graces: &mut Option<Beat>,
    ) -> Read<()> {
        let flags = self.b.u8()?;
        let mut note = Note {
            vel: shape::dynamic(6),
            play: of.play,
            ..Note::default()
        };
        note.play.string = string as u8 + 1;
        note.play.mark = match flags {
            f if f & 0x02 != 0 => Mark::Heavy,
            f if f & 0x40 != 0 => Mark::Accent,
            f if f & 0x04 != 0 => Mark::Ghost,
            _ => Mark::None,
        };
        let kind = if flags & 0x20 != 0 { self.b.u8()? } else { 1 };
        if flags & 0x01 != 0 && self.version < 500 {
            // A length of its own, that nothing plays.
            self.b.skip(2)?;
        }
        if flags & 0x10 != 0 {
            // (The mark has moved it already: by a step, a heavy accent by two.)
            let moved = match note.play.mark {
                Mark::None => 0,
                Mark::Ghost => -1,
                Mark::Accent => 1,
                Mark::Heavy => 2,
            };
            note.vel = shape::dynamic(self.b.i8()? as i32 - moved);
        }
        note.vel = shape::marked(note.vel, note.play.mark);
        let fret = match flags & 0x20 {
            0 => None,
            _ => Some(self.b.i8()?),
        };
        if flags & 0x80 != 0 {
            // The fingers of both hands.
            self.b.skip(2)?;
        }
        if self.version >= 500 {
            if flags & 0x01 != 0 && (self.b.f64()? - 1.0).abs() > 0.01 {
                self.lose("a note's own length in percent");
            }
            self.b.skip(1)?;
        }
        let drums = self.score.tracks[track].kind == Kind::Drums;
        let last = self.frets[track][voice][string];
        note.tie = kind == 2;
        let mut dead = kind == 3;
        let mut number = fret.unwrap_or(0);
        if number < 0 && !drums {
            (number, dead) = (0, true);
        }
        note.fret = number.clamp(0, 99) as u8;
        if note.tie {
            match last {
                Some((fret, was_dead)) => (note.fret, dead) = (fret, was_dead),
                // There is nothing to go on with.
                None => note.tie = false,
            }
        }
        if dead {
            note.play.damp = Damp::Dead;
        }
        note.pitch = self.pitch(track, string, note.fret);
        let mut lead = None;
        if flags & 0x08 != 0 {
            lead = self.note_effects(track, string, &mut note)?;
        }
        let touched = shape::touched(note.fret);
        if of.natural {
            self.harmonic(track, string, &mut note, Harmonic::Natural, touched);
        } else if of.artificial {
            self.harmonic(track, string, &mut note, Harmonic::Artificial, 12.0);
        }
        if fret.is_none() {
            // (Guitar Pro shows none either.)
            return Ok(());
        }
        self.beats += 1;
        self.frets[track][voice][string] = Some((note.fret, dead));
        if let Some((mut grace, value, kind)) = lead {
            grace.play.string = note.play.string;
            let chord = graces.get_or_insert_with(|| Beat {
                value,
                grace: kind,
                ..Beat::default()
            });
            chord.notes.push(grace);
        }
        beat.notes.push(note);
        Ok(())
    }

    /// The key of a fret; of a drum its number.
    fn pitch(&self, track: usize, string: usize, fret: u8) -> u8 {
        let track = &self.score.tracks[track];
        match track.kind {
            Kind::Drums => fret.min(127),
            _ => {
                let open = track.tuning.get(string).copied().unwrap_or(0) as u16;
                (open + track.capo as u16 + fret as u16).min(127) as u8
            }
        }
    }

    fn harmonic(
        &mut self,
        track: usize,
        string: usize,
        note: &mut Note,
        kind: Harmonic,
        touched: f64,
    ) {
        let stopped = match kind {
            Harmonic::Natural => 0,
            _ => note.fret,
        };
        let key = self.pitch(track, string, stopped);
        match shape::harmonic(&mut note.play, kind, key, touched) {
            Some(pitch) => (note.pitch, note.fret) = (pitch, stopped),
            None => self.lose("a harmonic where the string has none"),
        }
    }

    /// The effects of a note, and the grace note before it.
    fn note_effects(
        &mut self,
        track: usize,
        string: usize,
        note: &mut Note,
    ) -> Read<Option<(Note, Value, Grace)>> {
        let four = self.version >= 400;
        let flags = self.b.u8()?;
        let more = if four { self.b.u8()? } else { 0 };
        if flags & 0x01 != 0 {
            let (points, shaken) = self.curve()?;
            note.play.bend = shape::bend(&points);
            if shaken {
                note.play.vibrato = Shake::Slight;
            }
        }
        if flags & 0x02 != 0 {
            note.leads = Reach::Hammer;
        }
        note.play.ring = flags & 0x08 != 0;
        let mut grace = None;
        if flags & 0x10 != 0 {
            grace = Some(self.grace(track, string, note)?);
        }
        if !four && flags & 0x04 != 0 {
            note.leads = Reach::Shift;
        }
        note.play.staccato = more & 0x01 != 0;
        if more & 0x02 != 0 && note.play.damp != Damp::Dead {
            note.play.damp = Damp::Palm;
        }
        if more & 0x40 != 0 && note.play.vibrato == Shake::None {
            note.play.vibrato = Shake::Slight;
        }
        if more & 0x04 != 0 {
            // Eighths, sixteenths, 32nds.
            note.play.tremolo = 480 >> (self.b.u8()?.clamp(1, 3) - 1);
        }
        if more & 0x08 != 0 {
            let kind = self.b.i8()?;
            if self.version >= 500 {
                match kind {
                    k if k & 0x01 != 0 => note.leads = Reach::Shift,
                    k if k & 0x02 != 0 => note.leads = Reach::Slide,
                    k if k & 0x04 != 0 => note.play.slide_out = SlideOut::Down,
                    k if k & 0x08 != 0 => note.play.slide_out = SlideOut::Up,
                    _ => {}
                }
                match kind {
                    k if k & 0x10 != 0 => note.play.slide_in = SlideIn::Below,
                    k if k & 0x20 != 0 => note.play.slide_in = SlideIn::Above,
                    _ => {}
                }
            } else {
                match kind {
                    1 => note.leads = Reach::Shift,
                    2 => note.leads = Reach::Slide,
                    3 => note.play.slide_out = SlideOut::Down,
                    4 => note.play.slide_out = SlideOut::Up,
                    -1 => note.play.slide_in = SlideIn::Below,
                    -2 => note.play.slide_in = SlideIn::Above,
                    _ => {}
                }
            }
        }
        if more & 0x10 != 0 {
            self.note_harmonic(track, string, note)?;
        }
        if more & 0x20 != 0 {
            let fret = self.b.u8()?;
            let ticks = match self.b.u8()? {
                1 => 240,
                2 => 120,
                _ => 60,
            };
            let to = fret as i32 - note.fret as i32;
            match i8::try_from(to).ok().filter(|to| (-12..=12).contains(to)) {
                Some(0) => {}
                Some(to) => (note.play.trill, note.play.trill_ticks) = (to, ticks),
                None => self.lose("a trill of more than an octave"),
            }
        }
        Ok(grace)
    }

    fn note_harmonic(&mut self, track: usize, string: usize, note: &mut Note) -> Read<()> {
        let fret = note.fret as f64;
        let kind = self.b.u8()?;
        let five = self.version >= 500;
        let (kind, touched) = match kind {
            1 => (Harmonic::Natural, shape::touched(note.fret)),
            2 if five => {
                // The key that sounds: a letter, its sign, and the octaves over it.
                let letter = self.b.u8()? as i32;
                let key = (letter + self.b.i8()? as i32).rem_euclid(12);
                let octaves = self.b.u8()? as i32;
                let over = (key - note.pitch as i32).rem_euclid(12);
                let touched = match (over, octaves) {
                    (7, _) => 7.0,
                    (4, _) => 4.0,
                    (10, _) => 2.7,
                    (_, 2..) => 5.0,
                    _ => 12.0,
                };
                (Harmonic::Artificial, touched)
            }
            3 if five => (Harmonic::Tapped, self.b.u8()? as f64 - fret),
            3 => (Harmonic::Tapped, 12.0),
            4 => (Harmonic::Pinch, 12.0),
            5 => {
                self.lose("a semi harmonic: it is a pinch harmonic");
                (Harmonic::Pinch, 12.0)
            }
            15 => (Harmonic::Artificial, 5.0),
            17 => (Harmonic::Artificial, 7.0),
            22 => (Harmonic::Artificial, 12.0),
            _ => return Ok(()),
        };
        self.harmonic(track, string, note, kind, touched);
        Ok(())
    }

    fn grace(
        &mut self,
        track: usize,
        string: usize,
        note: &mut Note,
    ) -> Read<(Note, Value, Grace)> {
        let fret = self.b.i8()?;
        let vel = shape::dynamic(self.b.i8()? as i32);
        let way = self.b.u8()?;
        let long = self.b.u8()?;
        let flags = match self.version >= 500 {
            true => self.b.u8()?,
            false => 0,
        };
        let mut grace = Note {
            fret: fret.max(0) as u8,
            vel,
            ..Note::default()
        };
        grace.pitch = self.pitch(track, string, grace.fret);
        if flags & 0x01 != 0 || fret < 0 && self.score.tracks[track].kind != Kind::Drums {
            grace.play.damp = Damp::Dead;
        }
        match way {
            1 => grace.leads = Reach::Slide,
            2 => {
                // Bent up to the note, that is not struck again.
                let up = note.pitch as i32 - grace.pitch as i32;
                grace.play.bend = shape::bend(&[(0.0, 0.0), (1.0, 100.0 * up as f32)]);
                grace.leads = Reach::Hammer;
            }
            3 => grace.leads = Reach::Hammer,
            _ => {}
        }
        // A 64th, 32nd or 16th.
        let value = Value {
            part: 128 >> long.clamp(1, 3),
            ..Value::default()
        };
        let kind = match flags & 0x02 {
            0 => Grace::Before,
            _ => Grace::OnBeat,
        };
        Ok((grace, value, kind))
    }
}

/// Lets the strings of a chord sound one after another, `ticks` from the first to the last of
/// a guitar's six.
pub(super) fn strum(notes: &mut [Note], way: Stroke, ticks: u32) {
    let mut strings: Vec<u8> = notes.iter().map(|n| n.play.string).collect();
    strings.sort_unstable();
    let last = strings.len().saturating_sub(1);
    for note in notes {
        note.play.stroke = way;
        let nth = strings.iter().position(|s| *s == note.play.string);
        let nth = match way {
            Stroke::Up => nth.unwrap_or(0),
            _ => last - nth.unwrap_or(0),
        };
        let most = cubed_tracker::native::tab::MAX_LATE as u32;
        note.play.late = (nth as u32 * ticks / 5).min(most) as u16;
    }
}

/// The signs a Guitar Pro 5 file has bars for, in its order.
pub(super) const SIGNS: [Sign; 19] = {
    const fn back(to: Target, until: Until) -> Sign {
        Sign::Back { to, until }
    }
    [
        Sign::Coda,
        Sign::DoubleCoda,
        Sign::Segno,
        Sign::SegnoSegno,
        Sign::Fine,
        back(Target::Start, Until::End),
        back(Target::Start, Until::Coda),
        back(Target::Start, Until::DoubleCoda),
        back(Target::Start, Until::Fine),
        back(Target::Segno, Until::End),
        back(Target::Segno, Until::Coda),
        back(Target::Segno, Until::DoubleCoda),
        back(Target::Segno, Until::Fine),
        back(Target::SegnoSegno, Until::End),
        back(Target::SegnoSegno, Until::Coda),
        back(Target::SegnoSegno, Until::DoubleCoda),
        back(Target::SegnoSegno, Until::Fine),
        Sign::DaCoda,
        Sign::DaDoubleCoda,
    ]
};
