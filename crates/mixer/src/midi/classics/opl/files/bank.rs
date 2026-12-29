//! Voices as registers with a name: SBI, IBK, OP2, WOPL and OPLI.

use serde_json::json;

use super::super::super::Voice;
use super::super::voice::{transposed, Registers, Settings};
use super::{at, named, place, second, sounds, split_as_the_tracker, text, voice, Read};

/// Instruments of a Sound Blaster, one after the other: a mark, a name of 32 bytes, and the
/// registers with some bytes to fill them up, of which the last one's may be missing.
pub(super) fn sbi(file: &[u8]) -> Read {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(four) = marked(&file[from..]) {
        let record = &file[from..];
        let pairs = if four { 2 } else { 1 };
        let Some(registers) = record.get(36..36 + 11 * pairs) else {
            return Some(Err("the Sound Blaster instrument in it ends early".into()));
        };
        let mut one = voice(registers);
        if !four {
            of_a_drum(&mut one, record.get(47..50).unwrap_or(&[]));
        }
        // (The name's last bytes are other settings in some of them.)
        found.push(named(text(&record[4..36]), one));
        from = file.len().min(from + if four { 60 } else { 52 });
    }
    (!found.is_empty()).then_some(Ok(found))
}

/// Whether an instrument with a Sound Blaster's mark begins here, and if so whether it has four
/// operators.
fn marked(record: &[u8]) -> Option<bool> {
    match record.get(..4)? {
        // (Some program wrote 1D.)
        b"SBI\x1a" | b"SBI\x1d" | b"2OP\x1a" => Some(false),
        b"4OP\x1a" => Some(true),
        _ => None,
    }
}

/// What SBTimbre writes behind the registers: which of the chip's drums it is (6 to 10), how many
/// semitones it is moved, and the note a drum has.
fn of_a_drum(voice: &mut Settings, more: &[u8]) {
    let &[drum @ 6..=10, semitones, note] = more else {
        return;
    };
    voice.insert("drum".into(), json!(drum - 5));
    transposed(voice, semitones as i8 as i32);
    if (1..=127).contains(&note) {
        voice.insert("fixed_note".into(), json!(note));
    }
}

/// 128 instruments of sixteen bytes each, then their names of nine.
pub(super) fn ibk(file: &[u8]) -> Read {
    let rest = file.strip_prefix(b"IBK\x1a")?;
    let Some((instruments, names)) = rest.split_at_checked(128 * 16) else {
        return Some(Err("the bank of instruments in it ends early".into()));
    };
    let instruments = instruments.as_chunks::<16>().0;
    let voices = instruments.iter().enumerate().map(|(i, one)| {
        let mut own = voice(&one[..11]);
        of_a_drum(&mut own, &one[11..14]);
        place(&mut own, json!({ "program": i }));
        let name = names.chunks(9).nth(i).unwrap_or(&[]);
        (sounds(one), named(text(name), own))
    });
    Some(Ok(voices.filter(|v| v.0).map(|v| v.1).collect()))
}

/// Doom's bank: 128 programs and the drums from key 35 on, of 36 bytes each, then their names.
pub(super) fn op2(file: &[u8]) -> Read {
    const COUNT: usize = 175;
    let rest = file.strip_prefix(b"#OPL_II#")?;
    let Some((instruments, names)) = rest.split_at_checked(36 * COUNT) else {
        return Some(Err("the bank of instruments in it ends early".into()));
    };
    let one = |(i, r): (usize, &[u8; 36])| {
        let (flags, tune, key) = (r[0], r[2], r[3]);
        let half = |from: usize| -> (Registers, i32) {
            let v = &r[from..from + 16];
            let level = |scale: u8, level: u8| scale & 0xc0 | level & 0x3f;
            let registers = [
                v[0],
                v[7],
                level(v[4], v[5]),
                level(v[11], v[12]),
                v[1],
                v[8],
                v[2],
                v[9],
                v[3],
                v[10],
                v[6],
            ];
            (registers, i16::from_le_bytes([v[14], v[15]]) as i32)
        };
        let ((first, near), (other, far)) = (half(4), half(20));
        let double = flags & 4 != 0;
        let mut all = first.to_vec();
        if double {
            all.extend(other);
        }
        let mut own = voice(&all);
        // The driver counts its notes from an octave below: without an offset it plays C an
        // octave above the key. A fixed note takes no offset.
        let fixed = flags & 1 != 0;
        if fixed {
            let key = (key as i32 + 12).min(127);
            own.insert("fixed_note".into(), json!(key));
            // Its blocks begin at G and the node's at C: from there to B the two agree on how fast
            // an envelope is, with the chip set as that driver set it. Below G they do not, with
            // the chip set either way.
            if key % 12 >= 7 {
                split_as_the_tracker(&mut own, &all);
            }
        } else {
            transposed(&mut own, near + 12);
        }
        if double {
            // A step of its tuning is a thirty-second of a semitone.
            let cents = (tune as i32 / 2 - 64) as f64 * 100.0 / 32.0;
            second(&mut own, if fixed { 0 } else { far - near }, cents);
        }
        let at = if i < 128 {
            json!({ "program": i })
        } else {
            json!({ "key": i - 128 + 35 })
        };
        place(&mut own, at);
        let name = names.chunks(32).nth(i).unwrap_or(&[]);
        let heard = sounds(&first) || double && sounds(&other);
        (heard, named(text(name), own))
    };
    let instruments = instruments.as_chunks::<36>().0;
    let voices = instruments.iter().enumerate().map(one);
    Some(Ok(voices.filter(|v| v.0).map(|v| v.1).collect()))
}

/// Banks of the OPL3 bank editor (`.wopl`), or one instrument of it (`.opli`).
pub(super) fn wopl(file: &[u8]) -> Read {
    const HEAD: usize = 19;
    if let Some(rest) = file.strip_prefix(b"WOPL3-INST\0") {
        let own = rest.get(3..3 + 62).and_then(|r| entry(r, rest[2] != 0));
        let early = || "the OPL3 instrument in it ends early".to_string();
        return Some(own.ok_or_else(early).map(|v| vec![v]));
    }
    file.strip_prefix(b"WOPL3-BANK\0")?;
    let early = || Some(Err("the OPL3 bank in it ends early".into()));
    let Some(head) = at::<HEAD>(file, 0) else {
        return early();
    };
    let version = u16::from_le_bytes([head[11], head[12]]);
    let count = |i: usize| u16::from_be_bytes([head[i], head[i + 1]]) as usize;
    let (melodic, drums) = (count(13), count(15));
    let size = if version >= 3 { 66 } else { 62 };
    let about = if version >= 2 { 34 } else { 0 };
    let banks = melodic + drums;
    let Some(rest) = file.get(HEAD + about * banks..) else {
        return early();
    };
    if rest.len() < size * 128 * banks {
        return early();
    }
    let mut found = Vec::new();
    for (i, r) in rest.chunks_exact(size).take(128 * banks).enumerate() {
        let (bank, nth) = (i / 128, i % 128);
        let drum = bank >= melodic;
        let Some(mut own) = entry(r, drum).filter(|_| r[39] & 4 == 0) else {
            continue;
        };
        let voice = own.voice.as_object_mut().expect("a voice is an object");
        for (key, bit) in [("deep_tremolo", 1), ("deep_vibrato", 2)] {
            if head[17] & bit != 0 {
                voice.insert(key.into(), json!(true));
            }
        }
        if !drum {
            // Its numbers in GS (the most significant byte) and XG.
            let numbers = at::<2>(file, HEAD + 34 * bank + 32).filter(|_| about > 0);
            let [low, high] = numbers.unwrap_or([0, bank.min(127) as u8]);
            place(
                voice,
                json!({ "program": nth, "bank": [high & 127, low & 127] }),
            );
        } else if bank == melodic {
            // (The first kit; the variations of it are sounds of the list.)
            place(voice, json!({ "key": nth }));
            if !voice.contains_key("fixed_note") {
                voice.insert("fixed_note".into(), json!(nth));
            }
        }
        found.push(own);
    }
    Some(Ok(found))
}

/// An instrument of 62 bytes; `None` if it is shorter or has no sound.
fn entry(r: &[u8], drum: bool) -> Option<Voice> {
    let [a, b, c, d, _velocity, tune, key, flags, first, other] = at::<10>(r, 32)?;
    let [near, far] = [[a, b], [c, d]].map(|n| i16::from_be_bytes(n) as i32);
    let operators = at::<20>(r, 42)?;
    // Each pair has its carrier first.
    let pair = |i: usize, feedback: u8| -> Registers {
        let (carrier, modulator) = (&operators[10 * i..], &operators[10 * i + 5..]);
        let mut registers = [0; 11];
        for (n, two) in registers[..10].chunks_mut(2).enumerate() {
            (two[0], two[1]) = (modulator[n], carrier[n]);
        }
        registers[10] = feedback;
        registers
    };
    let (one, two) = (pair(0, first), pair(1, other));
    let (four, double) = (flags & 1 != 0, flags & 2 != 0);
    if !sounds(&one) && !((four || double) && sounds(&two)) {
        return None;
    }
    let mut own = if four || double {
        voice(&[one, two].concat())
    } else {
        voice(&one)
    };
    if (drum && key > 0) || flags & 0x40 != 0 {
        own.insert(
            "fixed_note".into(),
            json!((key as i32 + near).clamp(0, 127)),
        );
    } else {
        transposed(&mut own, near);
    }
    if double {
        let steps = ((tune as i8 as i32 + 128) >> 1) - 64;
        second(&mut own, far - near, steps as f64 * 100.0 / 32.0);
    }
    if let which @ 1..=5 = flags >> 3 & 7 {
        own.insert("drum".into(), json!(which));
    }
    Some(named(text(&r[..32]), own))
}
