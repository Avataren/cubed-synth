//! Writes a score as each version of Guitar Pro would, so that the readers have files to read
//! that are ours. Only what the version knows may be in the score.

use std::fmt::Write;

use cubed_tracker::native::tab::*;

use crate::frac::Frac;
use crate::score::*;

/// How far a mark moves the dynamic of a note in a file.
fn dynamic(note: &Note) -> i32 {
    let by = match note.play.mark {
        Mark::None => 0,
        Mark::Ghost => -36,
        Mark::Accent => 16,
        Mark::Heavy => 27,
    };
    (note.vel as i32 - by - 15) / 16 + 1
}

/// The fret over which a partial is touched.
fn fret_of(partial: u8) -> u8 {
    match partial {
        2 => 12,
        3 => 7,
        4 => 5,
        5 => 4,
        6 => 3,
        _ => 2,
    }
}

/// The ticks of a stroke over all strings, from what the second one waits.
fn brush(b: &Beat) -> u32 {
    let late = b.notes.iter().map(|n| n.play.late as u32);
    late.filter(|late| *late > 0).min().unwrap_or(0) * 5
}

struct Out {
    version: u32,
    bytes: Vec<u8>,
}

impl Out {
    fn u8(&mut self, n: u8) {
        self.bytes.push(n);
    }

    fn i32(&mut self, n: i32) {
        self.bytes.extend(n.to_le_bytes());
    }

    fn zeros(&mut self, count: usize) {
        self.bytes.resize(self.bytes.len() + count, 0);
    }

    fn text_in(&mut self, text: &str, field: usize) {
        self.u8(text.len() as u8);
        self.bytes.extend(text.as_bytes());
        self.zeros(field - text.len());
    }

    fn text(&mut self, text: &str) {
        self.i32(text.len() as i32 + 1);
        self.text_in(text, text.len());
    }
}

/// A `.gp3`, `.gp4` or `.gp5`; `version` is 300, 400, 406, 500 or 510.
pub fn binary(score: &Score, version: u32) -> Vec<u8> {
    let mut o = Out {
        version,
        bytes: Vec::new(),
    };
    let (four, five) = (version >= 400, version >= 500);
    let name = format!("FICHIER GUITAR PRO v{}.{:02}", version / 100, version % 100);
    o.text_in(&name, 30);
    for text in [&score.title, &score.subtitle, &score.artist, &score.album] {
        o.text(text);
    }
    o.text("words");
    if five {
        o.text("music");
    }
    o.text(&score.copyright);
    o.text("tab");
    o.text("how");
    o.i32(2);
    o.text("a notice");
    o.text("");
    if !five {
        o.u8((score.bars[0].feel != Feel::Straight) as u8);
    }
    if four {
        o.i32(1);
        for _ in 0..5 {
            o.i32(1);
            o.i32(0);
        }
    }
    if version > 500 {
        o.zeros(19);
    }
    if five {
        o.zeros(30);
        for _ in 0..11 {
            o.text("%TITLE%");
        }
    }
    o.i32(score.tempo as i32);
    if version > 500 {
        o.u8(0);
    }
    o.zeros(if four { 5 } else { 4 });
    for i in 0..64 {
        let track = score.tracks.iter();
        let track = { track }.find(|t| t.port as usize * 16 + t.channel as usize == i);
        let part = |n: f32| (n * 16.0).round() as u8;
        match track {
            Some(t) => {
                o.i32(t.program as i32);
                let pan = (t.pan + 1.0) / 2.0;
                for n in [t.volume, pan, t.chorus, t.reverb] {
                    o.u8(part(n));
                }
                o.zeros(4);
            }
            None => o.zeros(12),
        }
    }
    if five {
        for sign in super::super::binary::SIGNS {
            let bar = score.bars.iter().position(|b| b.signs.contains(&sign));
            let bar = bar.map_or(-1, |i| i as i16 + 1);
            o.bytes.extend(bar.to_le_bytes());
        }
        o.zeros(4);
    }
    o.i32(score.bars.len() as i32);
    o.i32(score.tracks.len() as i32);
    for (i, bar) in score.bars.iter().enumerate() {
        master_bar(&mut o, bar, i);
    }
    for (i, t) in score.tracks.iter().enumerate() {
        if version == 500 || five && i == 0 {
            o.u8(0);
        }
        let bits = [
            (t.kind == Kind::Drums, 1),
            (five && t.solo, 16),
            (five && t.mute, 32),
        ];
        o.u8(bits.iter().map(|b| b.0 as u8 * b.1).sum());
        o.text_in(&t.name, 40);
        o.i32(t.tuning.len() as i32);
        for s in 0..7 {
            o.i32(t.tuning.get(s).map_or(-1, |k| *k as i32));
        }
        o.i32(t.port as i32 + 1);
        o.i32(t.channel as i32 + 1);
        o.i32(t.channel as i32 + 2);
        o.i32(t.frets as i32);
        o.i32(t.capo as i32);
        o.zeros(4);
        if five {
            o.zeros(3);
            o.u8(t.bank);
            o.zeros(25);
            o.zeros(if version == 500 { 15 } else { 20 });
            if version > 500 {
                o.text("Rock");
                o.text("");
            }
        }
    }
    if five {
        o.zeros(if version == 500 { 2 } else { 1 });
    }
    for (i, bar) in score.bars.iter().enumerate() {
        for track in &score.tracks {
            for v in 0..if five { 2 } else { 1 } {
                voice(&mut o, track, track.bars[i].get(v).map_or(&[], |v| v), bar);
            }
            if five {
                o.u8(0);
            }
        }
    }
    o.bytes
}

fn master_bar(o: &mut Out, bar: &MasterBar, i: usize) {
    let five = o.version >= 500;
    if five && i > 0 {
        o.u8(0);
    }
    let bits = [
        (true, 3),
        (bar.repeat_open, 4),
        (bar.repeat_times > 0, 8),
        (bar.endings != 0, 16),
        (!bar.section.is_empty(), 32),
    ];
    o.u8(bits.iter().map(|b| b.0 as u8 * b.1).sum());
    o.u8(bar.beats as u8);
    o.u8(bar.unit as u8);
    if bar.repeat_times > 0 {
        o.u8(bar.repeat_times - if five { 0 } else { 1 });
    }
    if bar.endings != 0 && !five {
        o.u8(32 - bar.endings.leading_zeros() as u8);
    }
    if !bar.section.is_empty() {
        o.text(&bar.section);
        o.zeros(4);
    }
    if five {
        o.zeros(4);
        o.u8(bar.endings as u8);
        o.u8(match bar.feel {
            Feel::Triplet(Pair::Eighths) => 1,
            Feel::Triplet(Pair::Sixteenths) => 2,
            _ => 0,
        });
    }
}

fn voice(o: &mut Out, track: &Track, beats: &[Beat], bar: &MasterBar) {
    let count = beats.iter().filter(|b| b.grace == Grace::None).count();
    o.i32(count as i32);
    let mut grace = None;
    let mut at = Frac::ZERO;
    for b in beats {
        if b.grace != Grace::None {
            grace = Some(b);
            continue;
        }
        let tempo = bar.tempos.iter().find(|t| t.at == at && track.channel == 0);
        beat(
            o,
            track,
            b,
            grace.take(),
            tempo.map_or(-1, |t| t.bpm as i32),
        );
        at = at + b.value.length();
    }
}

fn beat(o: &mut Out, track: &Track, b: &Beat, grace: Option<&Beat>, tempo: i32) {
    let (four, five) = (o.version >= 400, o.version >= 500);
    let of = b.notes.first().map_or(Play::default(), |n| n.play);
    let brushed = b.notes.iter().any(|n| n.play.late > 0);
    let picked = four && of.stroke != Stroke::None && !brushed;
    let natural = !four && of.harmonic == Harmonic::Natural;
    let artificial = !four && of.harmonic == Harmonic::Artificial;
    let slight = !four && of.vibrato == Shake::Slight;
    let effects = [
        (slight, 0x01),
        (of.vibrato == Shake::Wide, 0x02),
        (natural, 0x04),
        (artificial, 0x08),
        (of.strike != Strike::Pluck, 0x20),
        (brushed, 0x40),
        (picked, 0x200),
        (four && !b.whammy.is_empty(), 0x400),
    ];
    let effects: u32 = effects.iter().map(|b| b.0 as u32 * b.1).sum();
    let mixed = tempo >= 0 || !b.changes.is_empty();
    let bits = [
        (b.value.dots > 0, 0x01),
        (!b.chord.is_empty(), 0x02),
        (!b.text.is_empty(), 0x04),
        (effects != 0, 0x08),
        (mixed, 0x10),
        (b.value.tuplet != (1, 1), 0x20),
        (b.notes.is_empty(), 0x40),
    ];
    o.u8(bits.iter().map(|b| b.0 as u8 * b.1).sum());
    if b.notes.is_empty() {
        o.u8(2);
    }
    o.u8((b.value.part.trailing_zeros() as i8 - 2) as u8);
    if b.value.tuplet != (1, 1) {
        o.i32(b.value.tuplet.0 as i32);
    }
    if !b.chord.is_empty() {
        if five || four {
            o.u8(1);
            o.zeros(16);
            o.text_in(&b.chord, 21);
            o.zeros(68);
        } else {
            o.u8(0);
            o.text(&b.chord);
            o.i32(1);
            o.zeros(24);
        }
    }
    if !b.text.is_empty() {
        o.text(&b.text);
    }
    if effects != 0 {
        o.u8(effects as u8);
        if four {
            o.u8((effects >> 8) as u8);
        }
        if of.strike != Strike::Pluck {
            o.u8(of.strike as u8);
            if !four {
                o.i32(0);
            }
        }
        if four && !b.whammy.is_empty() {
            curve(o, b.whammy.iter().copied());
        }
        if brushed {
            let ticks = brush(b);
            let speed = (ticks / 30).trailing_zeros() as u8 + 1;
            let first = (of.stroke == Stroke::Up) == five;
            o.u8(if first { speed } else { 0 });
            o.u8(if first { 0 } else { speed });
        }
        if picked {
            o.u8(if of.stroke == Stroke::Up { 1 } else { 2 });
        }
    }
    if mixed {
        mix(o, b, tempo);
    }
    let strings = b.notes.iter().map(|n| 0x40u8 >> (n.play.string - 1));
    o.u8(strings.sum());
    let mut notes: Vec<&Note> = b.notes.iter().collect();
    notes.sort_by_key(|n| n.play.string);
    for n in notes {
        let before = grace.map(|g| (g, g.notes.iter().find(|g| g.play.string == n.play.string)));
        note(o, track, n, before.and_then(|(g, n)| Some((g, n?))));
    }
    if five {
        o.zeros(2);
    }
}

fn mix(o: &mut Out, b: &Beat, tempo: i32) {
    let five = o.version >= 500;
    let of = |get: fn(&Change) -> Option<i8>| b.changes.iter().find_map(get).unwrap_or(-1);
    let program = of(|c| match c {
        Change::Program(p) => Some(*p as i8),
        _ => None,
    });
    let volume = of(|c| match c {
        Change::Volume(v) => Some((v * 16.0) as i8),
        _ => None,
    });
    let pan = of(|c| match c {
        Change::Pan(p) => Some(((p + 1.0) * 8.0) as i8),
        _ => None,
    });
    o.u8(program as u8);
    if five {
        o.zeros(16);
    }
    o.u8(volume as u8);
    o.u8(pan as u8);
    o.bytes.extend([255; 4]);
    if five {
        o.text("");
    }
    o.i32(tempo);
    o.zeros((volume >= 0) as usize + (pan >= 0) as usize);
    if tempo >= 0 {
        o.zeros(if o.version > 500 { 2 } else { 1 });
    }
    if o.version >= 400 {
        o.u8(0);
    }
    if five {
        o.u8(255);
    }
    if o.version > 500 {
        o.text("");
        o.text("");
    }
}

fn curve(o: &mut Out, points: impl ExactSizeIterator<Item = (f32, f32)>) {
    o.u8(1);
    o.i32(100);
    o.i32(points.len() as i32);
    for (at, cents) in points {
        o.i32((at * 60.0).round() as i32);
        o.i32((cents / 2.0).round() as i32);
        o.u8(0);
    }
}

fn bend(b: &Bend) -> Vec<(f32, f32)> {
    let points = b.points().iter();
    points
        .map(|p| (p.at as f32 / 240.0, p.cents as f32))
        .collect()
}

fn note(o: &mut Out, track: &Track, n: &Note, grace: Option<(&Beat, &Note)>) {
    let (four, five) = (o.version >= 400, o.version >= 500);
    let p = &n.play;
    let bits = [
        (!p.bend.is_none(), 0x01),
        (n.leads == Reach::Hammer, 0x02),
        (!four && n.leads == Reach::Shift, 0x04),
        (p.ring, 0x08),
        (grace.is_some(), 0x10),
        (p.staccato, 0x100),
        (p.damp == Damp::Palm, 0x200),
        (p.tremolo > 0, 0x400),
        (four && slide(n) != 0, 0x800),
        (four && p.harmonic != Harmonic::None, 0x1000),
        (p.trill != 0, 0x2000),
        (four && p.vibrato == Shake::Slight, 0x4000),
    ];
    let effects: u32 = bits.iter().map(|b| b.0 as u32 * b.1).sum();
    let mark = match p.mark {
        Mark::None => 0,
        Mark::Ghost => 0x04,
        Mark::Accent => 0x40,
        Mark::Heavy => 0x02,
    };
    o.u8(0x30 | mark | if effects != 0 { 0x08 } else { 0 });
    o.u8(match (n.tie, p.damp) {
        (true, _) => 2,
        (_, Damp::Dead) => 3,
        _ => 1,
    });
    let moved = match p.mark {
        Mark::None => 0,
        Mark::Ghost => -1,
        Mark::Accent => 1,
        Mark::Heavy => 2,
    };
    o.u8((dynamic(n) + moved) as u8);
    let fret = match p.harmonic {
        Harmonic::Natural => p.touched().unwrap(),
        _ => n.fret,
    };
    o.u8(fret);
    if five {
        o.u8(0);
    }
    if effects == 0 {
        return;
    }
    o.u8(effects as u8);
    if four {
        o.u8((effects >> 8) as u8);
    }
    if !p.bend.is_none() {
        curve(o, bend(&p.bend).into_iter());
    }
    if let Some((beat, g)) = grace {
        o.u8(g.fret);
        o.u8(dynamic(g) as u8);
        let way = match g.leads {
            Reach::Slide => 1,
            Reach::Hammer if !g.play.bend.is_none() => 2,
            Reach::Hammer => 3,
            _ => 0,
        };
        let long = 7 - beat.value.part.trailing_zeros() as u8;
        o.u8(way);
        o.u8(long);
        if five {
            let dead = g.play.damp == Damp::Dead;
            o.u8(dead as u8 | (beat.grace == Grace::OnBeat) as u8 * 2);
        }
    }
    if p.tremolo > 0 {
        o.u8((480 / p.tremolo).trailing_zeros() as u8 + 1);
    }
    if four && slide(n) != 0 {
        o.u8(match slide(n) {
            bits if five => bits,
            1 => 1,
            2 => 2,
            4 => 3,
            8 => 4,
            16 => -1i8 as u8,
            _ => -2i8 as u8,
        });
    }
    if four && p.harmonic != Harmonic::None {
        harmonic(o, track, n);
    }
    if p.trill != 0 {
        o.u8((n.fret as i32 + p.trill as i32) as u8);
        o.u8((240 / p.trill_ticks).trailing_zeros() as u8 + 1);
    }
}

fn harmonic(o: &mut Out, track: &Track, n: &Note) {
    let touched = fret_of(n.play.partial);
    match n.play.harmonic {
        Harmonic::Natural => o.u8(1),
        Harmonic::Pinch => o.u8(4),
        Harmonic::Tapped if o.version >= 500 => {
            o.u8(3);
            o.u8(n.fret + touched);
        }
        Harmonic::Tapped => o.u8(3),
        _ if o.version >= 500 => {
            // A key an octave, a fifth more, two octaves, a third more over it.
            let open = track.tuning[n.play.string as usize - 1];
            let over = [12, 19, 24, 28][n.play.partial as usize - 2];
            let key = (open + track.capo + n.fret + over) % 12;
            o.u8(2);
            o.u8(key);
            o.u8(0);
            o.u8(if n.play.partial == 4 { 2 } else { 1 });
        }
        _ => o.u8([22, 17, 15][n.play.partial as usize - 2]),
    }
}

/// The bits that 5 and later have.
fn slide(n: &Note) -> u8 {
    let bits = [
        (n.leads == Reach::Shift, 1),
        (n.leads == Reach::Slide, 2),
        (n.play.slide_out == SlideOut::Down, 4),
        (n.play.slide_out == SlideOut::Up, 8),
        (n.play.slide_in == SlideIn::Below, 16),
        (n.play.slide_in == SlideIn::Above, 32),
    ];
    bits.iter().map(|b| b.0 as u8 * b.1).sum()
}

/// A `score.gpif`. What is the same twice is there once, as in real ones.
pub fn gpif(score: &Score) -> String {
    let mut o = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<GPIF>\n");
    let tag = |name: &str, text: &str| format!("<{name}><![CDATA[{text}]]></{name}>\n");
    o += "<Score>\n";
    o += &tag("Title", &score.title);
    o += &tag("SubTitle", &score.subtitle);
    o += &tag("Artist", &score.artist);
    o += &tag("Album", &score.album);
    o += &tag("Copyright", &score.copyright);
    o += "</Score>\n<MasterTrack>\n<Tracks>";
    let ids: Vec<String> = (0..score.tracks.len()).map(|i| i.to_string()).collect();
    o += &ids.join(" ");
    o += "</Tracks>\n<Automations>\n";
    let mut tempo = |bar: usize, position: f64, bpm: f64| {
        let _ = write!(
            o,
            "<Automation><Type>Tempo</Type><Linear>false</Linear><Bar>{bar}</Bar>\
             <Position>{position:.6}</Position><Value>{bpm} 2</Value></Automation>\n",
        );
    };
    tempo(0, 0.0, score.tempo);
    for (i, bar) in score.bars.iter().enumerate() {
        for t in &bar.tempos {
            tempo(i, t.at.to_f64() / bar.length().to_f64(), t.bpm);
        }
    }
    o += "</Automations>\n</MasterTrack>\n<Tracks>\n";
    for (i, t) in score.tracks.iter().enumerate() {
        track(&mut o, t, i);
    }
    o += "</Tracks>\n<MasterBars>\n";
    let mut lists = Lists::default();
    for (i, bar) in score.bars.iter().enumerate() {
        gpif_bar(&mut o, bar);
        let mut bars = Vec::new();
        for t in &score.tracks {
            let mut voices = Vec::new();
            for v in &t.bars[i] {
                let beats: Vec<String> = v.iter().map(|b| lists.beat(b, t)).collect();
                voices.push(
                    lists
                        .voices
                        .id(format!("<Beats>{}</Beats>", beats.join(" "))),
                );
            }
            voices.resize(4, "-1".to_owned());
            bars.push(
                lists
                    .bars
                    .id(format!("<Voices>{}</Voices>", voices.join(" "))),
            );
        }
        let _ = writeln!(o, "<Bars>{}</Bars>\n</MasterBar>", bars.join(" "));
    }
    o += "</MasterBars>\n";
    lists.bars.put(&mut o, "Bar");
    lists.voices.put(&mut o, "Voice");
    lists.beats.put(&mut o, "Beat");
    lists.notes.put(&mut o, "Note");
    lists.rhythms.put(&mut o, "Rhythm");
    o + "</GPIF>\n"
}

fn track(o: &mut String, t: &Track, i: usize) {
    let kind = match t.kind {
        Kind::Strings => "steelGuitar",
        Kind::Drums => "drumKit",
        Kind::Other => "acousticPiano",
    };
    let _ = write!(
        o,
        "<Track id=\"{i}\">\n<Name><![CDATA[{}]]></Name>\n<InstrumentSet>\n<Type>{kind}</Type>\n\
         <Elements>",
        t.name
    );
    if t.kind == Kind::Drums {
        // (Each key at its own number.)
        for key in 0..=87 {
            let _ = write!(
                o,
                "<Element><Articulations><Articulation><OutputMidiNumber>{key}\
                 </OutputMidiNumber></Articulation></Articulations></Element>\n",
            );
        }
    }
    let tuning: Vec<String> = t.tuning.iter().rev().map(|k| k.to_string()).collect();
    let _ = write!(
        o,
        "</Elements>\n</InstrumentSet>\n<RSE><ChannelStrip><Parameters>0.5 0.5 0.5 0.5 0.5 0.5 \
         0.5 0.5 0.5 0.5 0.5 {} {} 0.5 0.5 0.5</Parameters></ChannelStrip></RSE>\n<Sounds>",
        (t.pan + 1.0) / 2.0,
        t.volume,
    );
    // The sounds of all changes, the first one first.
    let changes = t.bars.iter().flatten().flatten().flat_map(|b| &b.changes);
    let mut sounds = vec![t.program];
    sounds.extend(changes.filter_map(|c| match c {
        Change::Program(p) => Some(*p),
        _ => None,
    }));
    for p in sounds {
        let _ = write!(
            o,
            "<Sound><Name>n{p}</Name><Path>p</Path><Role>User</Role><MIDI><LSB>0</LSB>\
             <MSB>{}</MSB><Program>{p}</Program></MIDI></Sound>\n",
            t.bank
        );
    }
    let _ = write!(
        o,
        "</Sounds>\n<MidiConnection><Port>{}</Port><PrimaryChannel>{}</PrimaryChannel>\
         </MidiConnection>\n<Staves><Staff><Properties>\n\
         <Property name=\"CapoFret\"><Fret>{}</Fret></Property>\n\
         <Property name=\"FretCount\"><Number>{}</Number></Property>\n\
         <Property name=\"Tuning\"><Pitches>{}</Pitches></Property>\n\
         <Property name=\"DiagramCollection\"><Items>",
        t.port,
        t.channel,
        t.capo,
        t.frets,
        tuning.join(" ")
    );
    for chord in t.bars.iter().flatten().flatten().map(|b| &b.chord) {
        if !chord.is_empty() {
            let _ = write!(o, "<Item id=\"c{chord}\" name=\"{chord}\" />");
        }
    }
    o.push_str("</Items></Property>\n</Properties></Staff></Staves>\n<Automations>\n");
    for (i, bar) in t.bars.iter().enumerate() {
        let mut at = Frac::ZERO;
        for b in bar.first().into_iter().flatten() {
            for c in &b.changes {
                if let Change::Program(p) = c {
                    let _ = write!(
                        o,
                        "<Automation><Type>Sound</Type><Linear>false</Linear><Bar>{i}</Bar>\
                         <Position>{:.6}</Position><Value><![CDATA[p;n{p};User]]></Value>\
                         </Automation>\n",
                        at.to_f64()
                    );
                }
            }
            if b.grace == Grace::None {
                at = at + b.value.length();
            }
        }
    }
    o.push_str("</Automations>\n</Track>\n");
}

fn gpif_bar(o: &mut String, bar: &MasterBar) {
    let _ = writeln!(o, "<MasterBar>\n<Time>{}/{}</Time>", bar.beats, bar.unit);
    if bar.repeat_open || bar.repeat_times > 0 {
        let _ = writeln!(
            o,
            "<Repeat start=\"{}\" end=\"{}\" count=\"{}\"/>",
            bar.repeat_open,
            bar.repeat_times > 0,
            bar.repeat_times
        );
    }
    if bar.endings != 0 {
        let of = (0..32).filter(|i| bar.endings >> i & 1 != 0);
        let of: Vec<String> = of.map(|i| (i + 1).to_string()).collect();
        let _ = writeln!(o, "<AlternateEndings>{}</AlternateEndings>", of.join(" "));
    }
    if !bar.section.is_empty() {
        let _ = writeln!(
            o,
            "<Section>\n<Letter><![CDATA[]]></Letter>\n<Text><![CDATA[{}]]></Text>\n</Section>",
            bar.section
        );
    }
    let pair = |p| match p {
        Pair::Eighths => "8th",
        Pair::Sixteenths => "16th",
    };
    let feel = match bar.feel {
        Feel::Straight => "NoTripletFeel".to_owned(),
        Feel::Triplet(p) => format!("Triplet{}", pair(p)),
        Feel::Dotted(p) => format!("Dotted{}", pair(p)),
        Feel::Scottish(p) => format!("Scottish{}", pair(p)),
    };
    let _ = writeln!(o, "<TripletFeel>{feel}</TripletFeel>\n<Directions>");
    for sign in &bar.signs {
        let text = match sign {
            Sign::DaCoda => "<Jump>DaCoda</Jump>".to_owned(),
            Sign::DaDoubleCoda => "<Jump>DaDoubleCoda</Jump>".to_owned(),
            Sign::Back { to, until } => {
                let to = match to {
                    Target::Start => "DaCapo",
                    Target::Segno => "DaSegno",
                    Target::SegnoSegno => "DaSegnoSegno",
                };
                match until {
                    Until::End => format!("<Jump>{to}</Jump>"),
                    until => format!("<Jump>{to}Al{until:?}</Jump>"),
                }
            }
            target => format!("<Target>{target:?}</Target>"),
        };
        o.push_str(&text);
    }
    o.push_str("</Directions>\n");
}

/// A list whose items are there once.
#[derive(Default)]
struct List(Vec<String>);

impl List {
    fn id(&mut self, item: String) -> String {
        let i = self.0.iter().position(|i| *i == item).unwrap_or_else(|| {
            self.0.push(item);
            self.0.len() - 1
        });
        i.to_string()
    }

    fn put(&self, o: &mut String, name: &str) {
        let _ = writeln!(o, "<{name}s>");
        for (i, item) in self.0.iter().enumerate() {
            let _ = writeln!(o, "<{name} id=\"{i}\">\n{item}\n</{name}>");
        }
        let _ = writeln!(o, "</{name}s>");
    }
}

#[derive(Default)]
struct Lists {
    bars: List,
    voices: List,
    beats: List,
    notes: List,
    rhythms: List,
}

fn property(name: &str, inner: &str) -> String {
    format!("<Property name=\"{name}\">{inner}</Property>\n")
}

fn four_points(prefix: &str, points: &[(f32, f32)]) -> String {
    let float = |name: &str, n: f32| {
        property(
            &format!("{prefix}{name}"),
            &format!("<Float>{n:.6}</Float>"),
        )
    };
    // From two to four: the ones in the middle are level.
    let (first, last) = (points[0], points[points.len() - 1]);
    let mut out = float("OriginValue", first.1 / 2.0) + &float("OriginOffset", first.0 * 100.0);
    let middle = &points[1..points.len() - 1];
    if let Some(m) = middle.first() {
        out += &float("MiddleValue", m.1 / 2.0);
        out += &float("MiddleOffset1", m.0 * 100.0);
        out += &float("MiddleOffset2", middle[middle.len() - 1].0 * 100.0);
    }
    out += &float("DestinationValue", last.1 / 2.0);
    out + &float("DestinationOffset", last.0 * 100.0)
}

impl Lists {
    fn beat(&mut self, b: &Beat, t: &Track) -> String {
        let names = ["Whole", "Half", "Quarter", "Eighth", "16th", "32nd", "64th"];
        let name = names[b.value.part.trailing_zeros() as usize];
        let mut rhythm = format!("<NoteValue>{name}</NoteValue>");
        if b.value.dots > 0 {
            rhythm += &format!("<AugmentationDot count=\"{}\"/>", b.value.dots);
        }
        if b.value.tuplet != (1, 1) {
            let (num, den) = b.value.tuplet;
            rhythm += &format!("<PrimaryTuplet num=\"{num}\" den=\"{den}\"/>");
        }
        let rhythm = self.rhythms.id(rhythm);
        let of = b.notes.first().map_or(Play::default(), |n| n.play);
        let names = ["PPP", "PP", "P", "MP", "MF", "F", "FF", "FFF"];
        let loud = b.notes.first().map_or(6, dynamic);
        let mut out = format!(
            "<Dynamic>{}</Dynamic><Rhythm ref=\"{rhythm}\"/>",
            names[loud as usize - 1]
        );
        match b.grace {
            Grace::None => {}
            Grace::Before => out += "<GraceNotes>BeforeBeat</GraceNotes>",
            Grace::OnBeat => out += "<GraceNotes>OnBeat</GraceNotes>",
        }
        if of.tremolo > 0 {
            out += &format!("<Tremolo>1/{}</Tremolo>", 960 / of.tremolo);
        }
        if !b.chord.is_empty() {
            out += &format!("<Chord><![CDATA[c{}]]></Chord>", b.chord);
        }
        if !b.text.is_empty() {
            out += &format!("<FreeText><![CDATA[{}]]></FreeText>", b.text);
        }
        let mut properties = String::new();
        let way = format!("<Direction>{:?}</Direction>", of.stroke);
        let ticks = brush(b);
        if ticks > 0 {
            properties += &property("Brush", &way);
            out += &format!(
                "<XProperties><XProperty id=\"687935489\"><Int>{}</Int></XProperty>\
                 </XProperties>",
                ticks / 2
            );
        } else if of.stroke != Stroke::None {
            properties += &property("PickStroke", &way);
        }
        match of.strike {
            Strike::Slap => properties += &property("Slapped", "<Enable />"),
            Strike::Pop => properties += &property("Popped", "<Enable />"),
            _ => {}
        }
        if of.vibrato == Shake::Wide {
            properties += &property("VibratoWTremBar", "<Strength>Wide</Strength>");
        }
        if !b.whammy.is_empty() {
            properties += &property("WhammyBar", "<Enable />");
            properties += &four_points("WhammyBar", &b.whammy);
        }
        let notes: Vec<String> = b.notes.iter().map(|n| self.note(n, t)).collect();
        if !notes.is_empty() {
            out += &format!("<Notes>{}</Notes>", notes.join(" "));
        }
        self.beats
            .id(out + &format!("<Properties>{properties}</Properties>"))
    }

    fn note(&mut self, n: &Note, t: &Track) -> String {
        let p = &n.play;
        let mut out = String::new();
        if t.kind == Kind::Drums {
            out += &format!(
                "<InstrumentArticulation>{}</InstrumentArticulation>",
                n.pitch
            );
        }
        if n.tie {
            out += "<Tie origin=\"false\" destination=\"true\"/>";
        }
        if p.ring {
            out += "<LetRing />";
        }
        let accent = p.staccato as u8
            + match p.mark {
                Mark::Heavy => 4,
                Mark::Accent => 8,
                _ => 0,
            };
        if accent > 0 {
            out += &format!("<Accent>{accent}</Accent>");
        }
        if p.mark == Mark::Ghost {
            out += "<AntiAccent>Normal</AntiAccent>";
        }
        if p.vibrato == Shake::Slight {
            out += "<Vibrato>Slight</Vibrato>";
        }
        let string = p.string as usize;
        let open = t.tuning[string - 1] + t.capo;
        if p.trill != 0 {
            let key = (open + n.fret) as i32 + p.trill as i32;
            out += &format!(
                "<Trill>{key}</Trill><XProperties><XProperty id=\"688062467\"><Int>{}</Int>\
                 </XProperty></XProperties>",
                p.trill_ticks / 2
            );
        }
        let fret = match p.harmonic {
            Harmonic::Natural => p.touched().unwrap(),
            _ => n.fret,
        };
        let mut properties = property("Fret", &format!("<Fret>{fret}</Fret>"));
        let from_low = t.tuning.len() - string;
        properties += &property("String", &format!("<String>{from_low}</String>"));
        if p.harmonic != Harmonic::None {
            let name = match p.harmonic {
                Harmonic::Tapped => "Tap".to_owned(),
                kind => format!("{kind:?}"),
            };
            let at = match p.touched().unwrap_or(fret_of(p.partial)) {
                2 => 2.4,
                3 => 3.2,
                fret => fret as f64,
            };
            properties += &property("HarmonicType", &format!("<HType>{name}</HType>"));
            properties += &property("HarmonicFret", &format!("<HFret>{at}</HFret>"));
        }
        match p.damp {
            Damp::Dead => properties += &property("Muted", "<Enable />"),
            Damp::Palm => properties += &property("PalmMuted", "<Enable />"),
            _ => {}
        }
        if p.strike == Strike::Tap {
            properties += &property("Tapped", "<Enable />");
        }
        if n.leads == Reach::Hammer {
            properties += &property("HopoOrigin", "<Enable />");
        }
        if slide(n) != 0 {
            properties += &property("Slide", &format!("<Flags>{}</Flags>", slide(n)));
        }
        if !p.bend.is_none() {
            properties += &property("Bended", "<Enable />");
            let mut points = bend(&p.bend);
            if points.len() == 1 {
                points.push((1.0, points[0].1));
            }
            properties += &four_points("Bend", &points);
        }
        self.notes
            .id(out + &format!("<Properties>{properties}</Properties>"))
    }
}

/// A `.gp`: a ZIP archive with the score, not packed.
pub fn zipped(gpif: &str) -> Vec<u8> {
    let name = b"Content/score.gpif";
    let crc = !gpif.bytes().fold(!0u32, |crc, b| {
        (0..8).fold(crc ^ b as u32, |c, _| {
            c >> 1 ^ (0xEDB8_8320 & (c & 1).wrapping_neg())
        })
    });
    let size = gpif.len() as u32;
    // What the two headers of the entry have in common.
    let mut common = vec![20, 0, 0, 8, 0, 0, 0, 0, 0x21, 0];
    for n in [crc, size, size] {
        common.extend(n.to_le_bytes());
    }
    common.extend([name.len() as u8, 0, 0, 0]);
    let mut out = [b"PK\x03\x04", &common[..], name, gpif.as_bytes()].concat();
    let start = out.len() as u32;
    out.extend([b"PK\x01\x02\x14\0", &common[..], &[0; 14], name].concat());
    let long = out.len() as u32 - start;
    out.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
    out.extend([long.to_le_bytes(), start.to_le_bytes()].concat());
    out.extend([0, 0]);
    out
}
