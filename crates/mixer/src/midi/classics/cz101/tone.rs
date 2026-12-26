//! A tone as a CZ sends and takes it.
//!
//! The message is `f0 44 00 00 7n`, what it is, the number of the tone (left out where the
//! instrument answers a request) and 256 bytes with four bits each, the low half of a byte first.
//! The CZ-1 has 32 more for a name of sixteen letters. (Casio's "MIDI System Exclusive" as A. J.
//! Wills keeps it, github.com/ajwills72/cz101, the comments of Edisyn's editor by Sean Luke, and
//! the firmware's listing by ajxs; compared with 260 tones of the factory.)
//!
//! | byte | |
//! |---|---|
//! | 0 | the lines (two bits: 1, 2, 1 and 1, 1 and 2) and the octave (two: none, up, down) |
//! | 1 to 3 | how far the second line is out of tune: down or up, 256ths of a semitone, semitones |
//! | 4 to 13 | the vibrato: wave, then delay, rate and depth, each as on the panel and as a number of two bytes that the instrument works with |
//! | 14 to 70 | line 1 |
//! | 71 to 127 | line 2 |
//!
//! A line is its waves (two bytes: three bits for one wave, three for the other, one if there is
//! another, three for the window; then, in line 1, ring, pitch modulation, by noise, and line 1
//! silent), the two key follows (the panel's number and the depth it stands for), and three
//! envelopes of a last step and eight times a rate and a level. The top bit of a rate says that
//! the level falls, which the levels say too; that of a level that it is held.
//!
//! A CZ-1 feels how hard a key is struck, and keeps in the upper half of an envelope's last step
//! how much that does to it, 0 to 15. The numbers for the level and the wave become the settings
//! `vel_level` and `vel_wave` of the node, a fifteenth each: what the instrument makes of them is
//! not known. Those for the pitch, and how loud each line is as a whole (the upper half of the
//! level's key follow), are left out.

use serde_json::{json, Map, Value};

use super::super::{hexadecimal, messages, Voice};

const TONE: usize = 128;
const NAME: usize = 16;

/// The tones in a file. One that is not a CZ's has none.
pub fn read(file: &[u8]) -> Result<Vec<Voice>, String> {
    let mut voices = Vec::new();
    for message in messages(file) {
        // Casio, twice nothing, and the channel.
        let [0x44, 0, 0, 0x70..=0x7f, rest @ ..] = message else {
            continue;
        };
        let halves = match rest {
            // A tone for a place in the memory, from another instrument or a librarian.
            [0x20 | 0x21, _, halves @ ..] => halves,
            // An answer to a request.
            [0x30, halves @ ..] => halves,
            _ => continue,
        };
        // A request is all of a message.
        if halves.is_empty() || halves == [0x31] {
            continue;
        }
        if halves.len() < 2 * TONE {
            return Err("a tone ends before its last envelope".into());
        }
        if halves.iter().any(|b| *b > 15) {
            return Err("a tone is damaged".into());
        }
        let bytes: Vec<u8> = halves
            .as_chunks()
            .0
            .iter()
            .map(|[low, high]| low | (high << 4))
            .collect();
        let name = bytes.get(TONE..TONE + NAME).map(name).unwrap_or_default();
        let name = if name.is_empty() {
            format!("Tone {}", voices.len() + 1)
        } else {
            name
        };
        settings(&bytes[..TONE])?;
        let tone = hexadecimal(&bytes[..TONE]);
        let voice = match touch(&bytes) {
            Some([level, wave]) => json!({"tone": tone, "vel_level": level, "vel_wave": wave}),
            None => tone,
        };
        voices.push(Voice { name, voice });
    }
    Ok(voices)
}

/// How much the velocity does to the level and to the wave of a CZ-1's tone, 0 to 1, the mean of
/// the lines that play. None for another instrument's, and for one in which it does nothing: a
/// CZ-101's tone that somebody turned into a CZ-1's looks so.
fn touch(tone: &[u8]) -> Option<[f64; 2]> {
    let lines = tone.get(14..TONE + NAME)?.as_chunks::<57>().0;
    let played = match tone[0] & 3 {
        1 => &lines[1..2],
        3 => &lines[..2],
        _ => &lines[..1],
    };
    let mean = |at: usize| {
        let sum: u32 = played.iter().map(|line| (line[at] >> 4) as u32).sum();
        (sum as f64 / (15 * played.len()) as f64 * 100.0).round() / 100.0
    };
    let touch = [mean(6), mean(23)];
    touch.iter().any(|t| *t > 0.0).then_some(touch)
}

fn name(letters: &[u8]) -> String {
    let letter = |b: &u8| match *b {
        b @ 0x20..=0x7e => b as char,
        _ => ' ',
    };
    let name: String = letters.iter().map(letter).collect();
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The panel's number that the instrument keeps as `byte`, where it keeps 0 to 99 as 0 to `top`,
/// rounded down.
fn panel(byte: u8, top: u32) -> u8 {
    (0..100u32)
        .find(|n| top * n / 99 >= byte as u32)
        .unwrap_or(99) as u8
}

/// The settings of the node that a tone of 128 bytes has.
pub fn settings(tone: &[u8]) -> Result<Map<String, Value>, String> {
    if tone.len() != TONE {
        return Err(format!("a tone has {TONE} bytes, not {}", tone.len()));
    }
    let mut set = Map::new();
    let mut put = |key: &str, value: Value| _ = set.insert(key.to_owned(), value);
    put("lines", json!(tone[0] & 3));
    let octave = [0, 1, -1, 0][((tone[0] >> 2) & 3) as usize];
    put("transpose", json!(12 * octave));
    let way = if tone[1] & 1 == 1 { -1.0 } else { 1.0 };
    put("l2_semi", json!(way as i32 * tone[3].min(48) as i32));
    put("l2_cents", json!(way * tone[2] as f64 * (100.0 / 256.0)));
    let vibrato = match tone[4] {
        4 => "Saw up",
        32 => "Saw down",
        2 => "Square",
        _ => "Triangle",
    };
    put("vibrato_wave", json!(vibrato));
    put("vibrato_delay", json!(tone[5].min(99)));
    put("vibrato_rate", json!(tone[8].min(99)));
    put("vibrato_depth", json!(tone[11].min(99)));
    let how = tone[15];
    put("ring", json!(how & 0x20 != 0));
    let moves = match how & 0x18 {
        0x18 => "Noise",
        0x10 => "Line 1",
        _ => "Off",
    };
    put("pitch_mod", json!(moves));
    put("l1_silent", json!(how & 4 != 0));

    for (line, bytes) in ["l1", "l2"].iter().zip(tone[14..].as_chunks::<57>().0) {
        let mut put = |key: &str, value: Value| put(&format!("{line}_{key}"), value);
        let waves = ((bytes[0] as usize) << 8) | bytes[1] as usize;
        put("first", json!(WAVES[(waves >> 13) & 7]));
        let second = match (waves >> 9) & 1 {
            1 => WAVES[(waves >> 10) & 7],
            _ => "Off",
        };
        put("second", json!(second));
        put("window", json!(((waves >> 6) & 7).min(5)));
        put("level_key", json!((bytes[2] & 15).min(9)));
        put("wave_key", json!((bytes[4] & 15).min(9)));
        for (which, envelope) in ["level", "wave", "pitch"]
            .iter()
            .zip(bytes[6..].as_chunks::<17>().0)
        {
            let mut put = |key: &str, value: Value| put(&format!("{which}_{key}"), value);
            let mut held = 0;
            for (i, step) in envelope[1..].as_chunks::<2>().0.iter().enumerate() {
                let (rate, level) = (step[0] & 0x7f, step[1] & 0x7f);
                if step[1] & 0x80 != 0 && held == 0 {
                    held = i + 1;
                }
                let (rate, level) = match *which {
                    "level" => (panel(rate, 119), level.saturating_sub(28)),
                    "wave" => (panel(rate.saturating_sub(8), 119), panel(level, 127)),
                    // From 64 on a step is two semitones, and the panel leaves four of them out.
                    _ => (panel(rate, 127), level - level.saturating_sub(63).min(4)),
                };
                put(&format!("r{}", i + 1), json!(rate));
                put(&format!("l{}", i + 1), json!(level.min(99)));
            }
            put("end", json!((envelope[0] & 7) + 1));
            put("sustain", json!(held));
        }
    }
    Ok(set)
}

/// The waves by their three bits. The resonances of the panel are one of them under three windows.
const WAVES: [&str; 8] = [
    "Saw",
    "Square",
    "Pulse",
    "Silent",
    "Double sine",
    "Saw pulse",
    "Resonance",
    "Double pulse",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone with something in every place: line 1 a square and a resonance in turn under the
    /// triangle, line 2 a saw pulse.
    fn made() -> Vec<u8> {
        let mut tone = vec![0; TONE];
        tone[0] = 0b1011;
        tone[1..4].copy_from_slice(&[1, 0x80, 7]);
        tone[4..14].copy_from_slice(&[32, 33, 35, 0, 50, 0xe0, 0x09, 27, 0x1c, 0]);
        tone[14..16].copy_from_slice(&[0b0011_1010, 0b1010_0000]);
        tone[16..20].copy_from_slice(&[2, 0x11, 9, 0xff]);
        // Level: 99 to 99 and held at the second, 60, then off.
        tone[20..27].copy_from_slice(&[2, 119, 127, 0x80 | 60, 0x80 | 88, 0x80 | 72, 0]);
        // Wave: up to 50 and off.
        tone[37..42].copy_from_slice(&[1, 119 + 8, 64, 0x80 | 68, 0]);
        // Pitch: two octaves up.
        tone[54..59].copy_from_slice(&[1, 127, 76, 0x80 | 64, 0]);
        tone[71] = 0b1010_0000;
        tone
    }

    fn message(tone: &[u8], head: &[u8]) -> Vec<u8> {
        let mut file = vec![0xf0, 0x44, 0, 0, 0x70];
        file.extend(head);
        file.extend(tone.iter().flat_map(|b| [b & 15, b >> 4]));
        file.push(0xf7);
        file
    }

    #[test]
    fn a_tone_is_read_as_the_panel_shows_it() {
        let set = settings(&made()).unwrap();
        for (key, value) in [
            ("lines", json!(3)),
            ("transpose", json!(-12)),
            ("l2_semi", json!(-7)),
            ("l2_cents", json!(-50.0)),
            ("vibrato_wave", json!("Saw down")),
            ("vibrato_delay", json!(33)),
            ("vibrato_rate", json!(50)),
            ("vibrato_depth", json!(27)),
            ("ring", json!(true)),
            ("pitch_mod", json!("Off")),
            ("l1_silent", json!(false)),
            ("l1_first", json!("Square")),
            ("l1_second", json!("Resonance")),
            ("l1_window", json!(2)),
            ("l1_level_key", json!(2)),
            ("l1_wave_key", json!(9)),
            ("l1_level_r1", json!(99)),
            ("l1_level_l1", json!(99)),
            ("l1_level_r2", json!(50)),
            ("l1_level_l2", json!(60)),
            ("l1_level_sustain", json!(2)),
            ("l1_level_end", json!(3)),
            ("l1_wave_r1", json!(99)),
            ("l1_wave_l1", json!(50)),
            ("l1_wave_r2", json!(50)),
            ("l1_wave_sustain", json!(0)),
            ("l1_pitch_r1", json!(99)),
            ("l1_pitch_l1", json!(72)),
            ("l2_first", json!("Saw pulse")),
            ("l2_second", json!("Off")),
        ] {
            assert_eq!(set[key], value, "{key}");
        }
    }

    #[test]
    fn a_file_has_tones_with_or_without_a_place_and_a_name() {
        let tone = made();
        let mut file = message(&tone, &[0x20, 0x60]);
        file.extend(message(&tone, &[0x30]));
        let mut long = tone.clone();
        long.extend(b"  GLASS  WIRE   ");
        file.extend(message(&long, &[0x21, 0]));
        let voices = read(&file).unwrap();
        let names: Vec<&str> = voices.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["Tone 1", "Tone 2", "GLASS WIRE"]);
        assert!(voices.iter().all(|v| v.voice == hexadecimal(&tone)));
    }

    #[test]
    fn a_cz_1_says_what_the_velocity_does() {
        let mut long = made();
        long.extend(b"TOUCH           ");
        // Line 1: the level 9 of 15, the wave 15, and the line itself softer; line 2 the wave 6.
        for (at, upper) in [(20, 9), (37, 15), (54, 3), (16, 5), (94, 6)] {
            long[at] |= upper << 4;
        }
        let voices = read(&message(&long, &[0x21, 0])).unwrap();
        let voice = &voices[0].voice;
        assert_eq!(voice["tone"], hexadecimal(&long[..TONE]));
        assert_eq!([&voice["vel_level"], &voice["vel_wave"]], [0.3, 0.7]);
        // The rest is as without.
        assert_eq!(settings(&long[..TONE]), settings(&made()));
        // A CZ-101 has nothing there to be read.
        let short = read(&message(&long[..TONE], &[0x20, 0x60])).unwrap();
        assert!(short[0].voice.is_string());
    }

    #[test]
    fn what_is_not_a_tone_is_none_or_an_error() {
        let file = message(&made(), &[0x20, 0x60]);
        // Cut short anywhere: nothing to be read, or an error.
        for end in 0..file.len() - 1 {
            match read(&file[..end]) {
                Ok(voices) => assert!(voices.is_empty(), "{end}"),
                Err(_) => assert!(end > 6, "{end}"),
            }
        }
        // Damaged: any byte may be anything.
        let mut seed = 1u32;
        for _ in 0..20_000 {
            let mut bad = file.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = (seed >> 8) as usize % bad.len();
                bad[at] = (seed >> 20) as u8;
            }
            let _ = read(&bad);
        }
        // Another maker's, and a request for a tone.
        assert_eq!(read(&[0xf0, 0x43, 0, 9, 0x20, 0, 1, 0xf7]), Ok(vec![]));
        assert_eq!(
            read(&[0xf0, 0x44, 0, 0, 0x70, 0x10, 0x60, 0x70, 0x31, 0xf7]),
            Ok(vec![])
        );
    }

    #[test]
    fn a_number_of_the_panel_comes_back() {
        for n in 0..100u32 {
            for top in [119, 127] {
                assert_eq!(panel((top * n / 99) as u8, top) as u32, n);
            }
        }
    }
}
