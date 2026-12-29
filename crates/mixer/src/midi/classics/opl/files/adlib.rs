//! AdLib's own files, which have a number for each part of a register, and Scream Tracker's songs.

use cubed_tracker::{Adlib, Format};
use serde_json::json;

use super::super::super::Voice;
use super::super::voice::{transposed, Registers};
use super::{at, clean, named, sounds, text, voice, Read};

/// The numbers of an operator: key scaling, multiple, feedback, attack, sustain, whether it holds,
/// decay, release, attenuation, tremolo, vibrato, faster up the keys, and 0 where both operators
/// are heard. The feedback and the last are the modulator's.
const PARTS: usize = 13;
/// The most each of them can be.
const MOST: [u8; PARTS] = [3, 15, 7, 15, 15, 1, 15, 15, 63, 1, 1, 1, 1];

fn registers(modulator: [u8; PARTS], carrier: [u8; PARTS], waves: [u8; 2]) -> Registers {
    let mut r = [0; 11];
    for (i, op) in [modulator, carrier].iter().enumerate() {
        let [ksl, multiple, _, attack, sustain, hold, decay, release, level, am, vib, ksr, _] = *op;
        let flag = |part: u8, bit: u8| if part != 0 { bit } else { 0 };
        let flags = flag(am, 0x80) | flag(vib, 0x40) | flag(hold, 0x20) | flag(ksr, 0x10);
        r[i] = flags | multiple & 15;
        r[2 + i] = ksl << 6 | level & 63;
        r[4 + i] = attack << 4 | decay & 15;
        r[6 + i] = sustain << 4 | release & 15;
        r[8 + i] = waves[i] & 3;
    }
    r[10] = (modulator[2] & 7) << 1 | (modulator[12] == 0) as u8;
    r
}

/// A voice of these numbers; a drum of the chip if it says so and names one (6 to 10).
fn instrument(name: String, drum: [u8; 2], registers: &Registers) -> Voice {
    let mut own = voice(registers);
    let [is_one, which] = drum;
    if is_one != 0 && (6..=10).contains(&which) {
        own.insert("drum".into(), json!(which - 5));
    }
    named(name, own)
}

/// A bank: names in one place, instruments of thirty bytes in another.
pub(super) fn bnk(file: &[u8]) -> Read {
    if file.get(2..8)? != b"ADLIB-" {
        return None;
    }
    let early = || Some(Err("the AdLib bank in it ends early".into()));
    let Some(head) = at::<20>(file, 0) else {
        return early();
    };
    let count = u16::from_le_bytes([head[10], head[11]]) as usize;
    let offset =
        |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]) as usize;
    let (names, instruments) = (offset(12), offset(16));
    // The banks of one driver (their version is 0.0) have other numbers for what is in use.
    let any = head[..2] == [0, 0];
    let mut found = Vec::new();
    for i in 0..count {
        let Some(name) = at::<12>(file, names.saturating_add(12 * i)) else {
            return early();
        };
        let nth = u16::from_le_bytes([name[0], name[1]]) as usize;
        if name[2] == 0 && !any {
            continue;
        }
        let Some(r) = at::<30>(file, instruments.saturating_add(30 * nth)) else {
            return early();
        };
        let part = |from: usize| -> [u8; PARTS] { at(&r, from).unwrap_or_default() };
        let registers = registers(part(2), part(15), [r[28], r[29]]);
        if sounds(&registers) {
            found.push(instrument(text(&name[3..]), [r[0], r[1]], &registers));
        }
    }
    Some(Ok(found))
}

/// A single instrument, two bytes to a number. It has no mark, so every number has to be one that
/// the instrument has.
pub(super) fn ins(file: &[u8]) -> Read {
    if ![54, 80].contains(&file.len()) {
        return None;
    }
    let number = |i: usize| match at::<2>(file, i) {
        Some([low, 0]) => Some(low),
        _ => None,
    };
    let operator = |from: usize| -> Option<[u8; PARTS]> {
        let mut op = [0; PARTS];
        for (i, part) in op.iter_mut().enumerate() {
            *part = number(from + 2 * i).filter(|n| *n <= MOST[i])?;
        }
        Some(op)
    };
    let (modulator, carrier) = (operator(2)?, operator(28)?);
    let mut waves = [0; 2];
    if file.len() == 80 {
        waves = [number(54)?, number(56)?];
    }
    let registers = registers(modulator, carrier, waves);
    let drum = [file[0], file[1]];
    let ours = waves.iter().all(|w| *w < 4) && drum[0] < 2 && drum[1] < 11 && sounds(&registers);
    ours.then(|| Ok(vec![instrument(String::new(), drum, &registers)]))
}

/// The AdLib instruments of a song of Scream Tracker 3. (A song without any is not ours.)
pub(super) fn s3m(file: &[u8]) -> Read {
    if cubed_tracker::sniff(file) != Some(Format::S3m) {
        return None;
    }
    // A song that cannot be read has nothing for us, damaged or not.
    let song = cubed_tracker::load_format(Format::S3m, file).ok()?;
    let one = |s: &cubed_tracker::Sample| {
        let Adlib { registers, .. } = s.adlib?;
        let mut r: Registers = at(&registers, 0)?;
        if !sounds(&r) {
            return None;
        }
        // The volume an instrument starts at is part of the levels that are heard.
        let volume = s.volume.min(63);
        r[3] = softer(r[3], volume);
        if r[10] & 1 != 0 {
            r[2] = softer(r[2], volume);
        }
        let mut own = voice(&r);
        // Its middle C, where 8363 is C. (The player takes less than 1000 for a mistake.)
        const MIDDLE: f64 = 8363.0;
        let rate = s.c2spd & 0xffff;
        let rate = if rate < 1000 { MIDDLE } else { rate as f64 };
        let semitones = 12.0 * (rate / MIDDLE).log2();
        let cents = 100.0 * (semitones - semitones.round());
        transposed(&mut own, semitones.round() as i32);
        if cents.abs() >= 0.5 {
            own.insert("detune_cents".into(), json!(cents.round()));
        }
        Some(named(clean(&s.name), own))
    };
    let found: Vec<Voice> = song.samples.iter().filter_map(one).collect();
    (!found.is_empty()).then_some(Ok(found))
}

/// The attenuation in a register for a volume of 0 to 63, as Scream Tracker's driver counts.
fn softer(register: u8, volume: u8) -> u8 {
    let level = 63 - (register & 63) as u32;
    let volume = if volume > 0 { volume as u32 + 1 } else { 0 };
    register & 0xc0 | (63 - ((level * volume) >> 6)) as u8
}
