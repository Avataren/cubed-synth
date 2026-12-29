//! A voice made of an instrument, next to the song player playing that instrument: the registers
//! of every frame. [`Paper`] plays the voice's settings by what the node's description says of
//! them, so that a row which means something else here and there is found without the node.

use std::collections::HashMap;

use cubed_sid::goattracker::{self, GtSongHints};
use cubed_sid::song::SidSong;
use cubed_sid::SidSongPlayer;

use cubed_sid::gt_note_freq_reg;

use super::super::{files, voice as program};
use super::*;

/// What one frame has in the registers: frequency, pulse width, control, cutoff.
type Registers = [u16; 4];

/// The settings of a voice, played frame by frame.
struct Paper {
    set: HashMap<String, i32>,
    freq: u16,
    note_index: i32,
    wave: u8,
    row: usize,
    left: i32,
    swing: i32,
    frame: i32,
    sweeps: [Line; 2],
}

/// A table of the pulse width or the cutoff being played, beside its knob.
#[derive(Clone, Copy)]
struct Line {
    table: &'static str,
    row: usize,
    from: i32,
    at: i32,
    frame: i32,
}

impl Paper {
    fn new(voice: &Value, key: i32) -> Paper {
        let program = program::program(voice).unwrap();
        let set = program["set"].as_array().unwrap().iter();
        let number = |s: &Value| (s[1].as_str()?.to_string(), s[2].as_f64()? as i32).into();
        let line = |table| Line {
            table,
            row: 1,
            from: 0,
            at: 0,
            frame: 0,
        };
        Paper {
            set: set.filter_map(number).collect(),
            freq: gt_note_freq_reg(key as u8),
            note_index: key,
            wave: 0,
            row: 0,
            left: 0,
            swing: 0,
            frame: 0,
            sweeps: [line("p"), line("f")],
        }
    }

    fn get(&self, key: &str, rest: i32) -> i32 {
        self.set.get(key).copied().unwrap_or(rest)
    }

    fn line(&mut self, i: usize) -> i32 {
        let mut line = self.sweeps[i];
        let name = ["pulse", "filter"][i];
        let (rows, back) = (
            self.get(&format!("{name}_rows"), 0) as usize,
            self.get(&format!("{name}_loop"), 0) as usize,
        );
        for _ in 0..8 {
            if line.row > rows {
                if back == 0 {
                    break;
                }
                line.row = back;
            }
            let get = |what: &str| self.get(&format!("{}{}_{what}", line.table, line.row), 0);
            let (to, frames) = (get("to"), get("frames"));
            line.frame += 1;
            line.at = if frames == 0 {
                to
            } else {
                line.from + (to - line.from) * line.frame / frames
            };
            let done = line.frame >= frames;
            if done {
                (line.row, line.from, line.frame) = (line.row + 1, to, 0);
            }
            if frames > 0 {
                break;
            }
        }
        self.sweeps[i] = line;
        line.at
    }

    fn frame(&mut self) -> Registers {
        let frame = self.frame;
        self.frame += 1;
        let first = self.get("first", 0);
        let (pulse, cutoff) = (self.get("pulse", 2048), self.get("cutoff", 1024));
        if frame == 0 && first != 0 {
            self.wave = first as u8;
            return [self.freq, pulse as u16, first as u16, cutoff as u16];
        }
        let mut set = false;
        if self.left == 0 {
            let (rows, back) = (self.get("wave_rows", 1), self.get("wave_loop", 0));
            let next = match self.row as i32 == rows {
                true if back == 0 => None,
                true => Some(back as usize),
                false => Some(self.row + 1),
            };
            if let Some(row) = next {
                self.row = row;
                let get = |what: &str, rest| self.get(&format!("w{row}_{what}"), rest);
                let wave = get("wave", if row == 1 { 65 } else { 0 }) as u8;
                let (note, how) = (get("note", 0), get("as", 0));
                self.left = get("frames", 1);
                self.wave = match wave {
                    0 => self.wave,
                    0xE0..=0xEF => wave & 15,
                    wave => wave,
                };
                let note = match how {
                    0 => Some(self.note_index + note),
                    1 => Some(note),
                    _ => None,
                };
                if let Some(note) = note {
                    self.freq = gt_note_freq_reg(note as u8);
                    (self.swing, set) = (0, true);
                }
            } else {
                self.left = 1;
            }
        }
        self.left -= 1;
        let slide = self.get(&format!("w{}_slide", self.row), 0);
        self.freq = self.freq.wrapping_add(slide as u16);
        let (depth, each) = (self.get("vibrato", 0), self.get("vibrato_frames", 4));
        if depth > 0 && !set && frame > self.get("vibrato_delay", 16) {
            // Up for half a swing, then whole ones.
            let up = (self.swing + each - each / 2) / each % 2 == 0;
            self.swing += 1;
            let step = if up { depth } else { -depth };
            self.freq = self.freq.wrapping_add(step as u16);
        }
        let pulse = (pulse + self.line(0)) as u16 & 0xFFF;
        let cutoff = (cutoff + self.line(1)).clamp(0, 2047) as u16;
        [self.freq, pulse, self.wave.into(), cutoff]
    }
}

/// What the song player writes for the same note.
fn played(song: &SidSong, instrument: usize, key: i32, frames: usize) -> Vec<Registers> {
    let mut player = SidSongPlayer::new(song.clone(), 48_000.0).unwrap();
    player.set_preview(true);
    assert!(player.preview_note_on(instrument, key as u8));
    let mut cutoff = 0;
    let frame = |_| {
        player.frame();
        let r = |at: u8| u16::from(player.chip().written(at));
        // (A note of the preview is struck before the frame and one of a song within it, behind
        // the filter's turn: there the filter's table is a frame later, with the others.)
        let before = std::mem::replace(&mut cutoff, r(0x15) & 7 | r(0x16) << 3);
        [r(0) | r(1) << 8, r(2) | r(3) << 8, r(4), before]
    };
    (0..frames).map(frame).collect()
}

/// Where the two part, and how: the register and the frame. A register that nobody hears is not
/// looked at: the width without a pulse, the frequency under the test bit, a cutoff without a
/// filter.
fn apart(song: &SidSong, instrument: usize, voice: &Value, key: i32) -> Option<String> {
    let frames = 1_200;
    let mut paper = Paper::new(voice, key);
    let filtered = voice.get("filter").is_some();
    let wants = played(song, instrument, key, frames);
    // Without a wave for the first frame the voice has no such frame.
    let skip = usize::from(voice.get("first").is_none());
    for (frame, want) in wants.into_iter().enumerate().skip(skip) {
        let have = paper.frame();
        // (In its first frame a note still has the pitch and the width of the one before it.)
        // An oscillator that stands still is silent too, whatever its waveform.
        let still = want[0] == 0;
        let sounds = frame > 0 && want[2] & 8 == 0 && want[2] >= 0x10 && !still;
        for (i, name) in ["frequency", "width", "control", "cutoff"]
            .iter()
            .enumerate()
        {
            let heard = match i {
                0 => sounds,
                1 => sounds && want[2] & 0x40 != 0 && voice.get("pulse").is_some(),
                2 => true,
                _ => sounds && filtered,
            };
            // (GoatTracker writes the width with its lowest bit clear. Where an instrument has
            // no wave for its first frame it leaves the gate alone: open, in a song.)
            let same = match i {
                1 => have[i] & 0xFFE == want[i] & 0xFFE,
                2 if still => have[i] & 15 == want[i] & 15,
                2 if skip == 1 => have[i] & 0xFE == want[i] & 0xFE,
                _ => have[i] == want[i],
            };
            if heard && !same {
                return Some(format!(
                    "{name} of frame {frame} at {key}: {:#x}, not {:#x}",
                    have[i], want[i]
                ));
            }
        }
    }
    None
}

/// Every instrument of a song: how many are the same to the last register, and what is lost of
/// the others.
fn check(name: &str, song: &SidSong) -> (usize, usize) {
    let origin = Origin {
        tables: &song.tables,
        model: song.model,
        speed: song.speed_multiplier,
    };
    let (mut exact, mut all) = (0, 0);
    for (i, instrument) in song.instruments.iter().enumerate() {
        if instrument.wave_ptr == 0 {
            continue;
        }
        let voice = voice(instrument, &origin);
        let what = String::from_utf8_lossy(&instrument.name).to_string();
        let differs = [24, 48, 67]
            .iter()
            .find_map(|key| apart(song, i + 1, &voice, *key));
        all += 1;
        exact += usize::from(differs.is_none());
        let lost = voice.get("lost");
        if let Some(differs) = &differs {
            println!("{name} {} {what}: {differs}\n   {voice}", i + 1);
        }
        assert!(differs.is_none() || lost.is_some(), "{name} {what}");
    }
    (exact, all)
}

fn fixture(name: &str) -> SidSong {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../sid/tests/fixtures/");
    let file = std::fs::read(format!("{folder}{name}")).unwrap();
    read(&file).unwrap()
}

fn read(file: &[u8]) -> Result<SidSong, String> {
    if file.starts_with(b"ASID") {
        return SidSong::parse(file).map_err(|e| e.to_string());
    }
    if let [b'G', b'T', b'I', version @ b'2'..=b'5', rest @ ..] = file {
        // An instrument alone, in the place of the first of a song.
        let (instrument, tables) = files::instrument(files::Bytes(rest), *version)?;
        let mut song = fixture("sid/s3-chain.asid");
        song.instruments = vec![instrument; song.instruments.len()];
        song.tables = tables;
        return Ok(song);
    }
    let read = goattracker::import(file, GtSongHints::default());
    read.map(|i| i.song).map_err(|e| e.to_string())
}

#[test]
fn the_instruments_of_songs_write_the_same_registers() {
    // (Of the others a pulse table is longer than the node's, or never comes back.)
    for (name, whole) in [
        ("sid/s3-chain.asid", (2, 2)),
        ("sid/s59-drum-example.asid", (3, 3)),
        ("goattracker/gts5_basics.sng", (2, 2)),
        ("goattracker/gt1_commands.sng", (3, 3)),
        ("goattracker/gt1_pulse.sng", (6, 8)),
        ("goattracker/gt1_filter.sng", (3, 3)),
        ("goattracker/gt1_arpeggio.sng", (5, 5)),
    ] {
        assert_eq!(check(name, &fixture(name)), whole, "{name}");
    }
}

/// `SID_FILES=folder`: the same for whatever songs and instruments are in it, to see how many come
/// over whole. `SID_VOICES=file` writes the voices there.
#[test]
fn files_of_ones_own() {
    let Some(folder) = std::env::var_os("SID_FILES") else {
        return;
    };
    let mut files: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().collect();
    files.sort_by_key(|f| f.path());
    let (mut exact, mut all) = (0, 0);
    let mut lost: HashMap<String, usize> = HashMap::new();
    let mut written = String::new();
    for file in files {
        let bytes = std::fs::read(file.path()).unwrap();
        let name = file.file_name().to_string_lossy().to_string();
        let voices = files::read(&bytes);
        for voice in voices.iter().flatten() {
            written += &format!("{name}\t{}\t{}\n", voice.name, voice.voice);
            for what in voice.voice["lost"].as_array().into_iter().flatten() {
                *lost.entry(what.as_str().unwrap().into()).or_default() += 1;
            }
        }
        println!("{name}: {:?}", voices.as_ref().map(Vec::len));
        if let Ok(song) = read(&bytes) {
            let (e, a) = check(&name, &song);
            println!("{name}: {e} of {a}");
            (exact, all) = (exact + e, all + a);
        }
    }
    if let Some(file) = std::env::var_os("SID_VOICES") {
        std::fs::write(file, written).unwrap();
    }
    println!("{exact} of {all}; lost: {lost:#?}");
}
