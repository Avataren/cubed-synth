//! Patterns from files.
//!
//! The TB-303 has no way to send its patterns, but a close copy of it does (Behringer's TD-3), and
//! patterns for either are passed round in its two forms: a system exclusive message for each, and the
//! `.seq` file of its editor (the names of the device and of its version, and then the pattern, each
//! behind its length). In both the pattern is the same 112 bytes. What they mean was found out by
//! Brad Isbell (AudioPump, 303patterns.com, "TD-3 MIDI Implementation", unofficial) and is told in the
//! same way by the synthtribe2midi of james-see (`docs/TD3_SEQ_FORMAT.md`, MIT):
//!
//! | bytes | |
//! |---|---|
//! | 2 | nothing |
//! | 16 x 2 | pitches, the high four bits in the first byte: 24 is the lowest C of the keyboard |
//! | 16 x 2 | accents, 1 in the second byte |
//! | 16 x 2 | slides |
//! | 2, 2, 2 | triplets, the number of steps, nothing |
//! | 4 | which steps are notes of their own (1) and which tie (0), four steps to a byte in the order 5-8, 1-4, 13-16, 9-12 |
//! | 4 | which steps are rests (1) |
//!
//! As in the TB-303 the pitches, with their accents and slides, are one list and the times another: a
//! step that plays a note takes the next pitch, a rest and a tie take none. The knobs are in no file:
//! no such instrument stores them.

use serde_json::json;

use super::super::{messages, Voice};
use super::panel::{text, Step, STEPS};

/// What a message begins with, up to the command "a pattern".
const MESSAGE: [u8; 7] = [0x00, 0x20, 0x32, 0x00, 0x01, 0x0a, 0x78];
const FILE: [u8; 4] = [0x23, 0x98, 0x54, 0x76];
const SIZE: usize = 112;
/// The lowest C.
const LOWEST: i32 = 24;

/// The pattern that is these 112 bytes: its steps, and whether there are three to a beat.
fn pattern(bytes: &[u8]) -> Option<(Vec<Step>, bool)> {
    let bytes: &[u8; SIZE] = bytes.get(..SIZE)?.try_into().ok()?;
    let pair = |at: usize| (i32::from(bytes[at] & 15) << 4) | i32::from(bytes[at + 1] & 15);
    let bits = |at: usize| (pair(at) | pair(at + 2) << 8) as u16;
    let (triplets, count) = (pair(98) != 0, pair(100) as usize);
    let (own, rests) = (bits(104), bits(108));
    let mut pitches = 0;
    let mut sounds = false;
    let step = |i: usize| {
        if rests >> i & 1 != 0 {
            sounds = false;
            return Step::Rest;
        }
        // (With nothing to tie to, a tie is a note.)
        if own >> i & 1 == 0 && sounds {
            return Step::Tie;
        }
        sounds = true;
        let at = 2 + 2 * pitches;
        pitches += 1;
        // (The bit above the pitch marks the C at the upper end of the keyboard.)
        let semitones = (pair(at) & 0x7f) - LOWEST;
        Step::Note {
            semitones: semitones.clamp(-24, 24),
            accent: pair(at + 32) != 0,
            slide: pair(at + 64) != 0,
        }
    };
    let steps = (0..count.clamp(1, STEPS)).map(step).collect();
    Some((steps, triplets))
}

fn voice(name: String, bytes: &[u8]) -> Result<Voice, String> {
    let (steps, triplets) =
        pattern(bytes).ok_or_else(|| format!("{name}: a pattern is {SIZE} bytes"))?;
    let voice = json!({ "pattern": text(&steps), "triplets": triplets });
    Ok(Voice { name, voice })
}

/// The part of a file that says its own length in four bytes, and the rest behind it.
fn part(file: &[u8]) -> Option<(&[u8], &[u8])> {
    let (length, rest) = file.split_at_checked(4)?;
    let length = u32::from_be_bytes(length.try_into().ok()?) as usize;
    rest.split_at_checked(length)
}

pub(super) fn read(file: &[u8]) -> Result<Vec<Voice>, String> {
    if let Some(rest) = file.strip_prefix(&FILE) {
        let damaged = "the pattern file ends too early";
        let (device, rest) = part(rest).ok_or(damaged)?;
        // The other instruments of the maker have files that begin alike.
        let device: Vec<u8> = device.iter().copied().filter(|b| *b != 0).collect();
        if !device.starts_with(b"TD-3") {
            return Ok(Vec::new());
        }
        let (_, rest) = part(rest).ok_or(damaged)?;
        let (pattern, _) = part(rest).ok_or(damaged)?;
        return Ok(vec![voice("Pattern".into(), pattern)?]);
    }
    let ours = messages(file).filter_map(|m| m.strip_prefix(&MESSAGE));
    let one = |m: &[u8]| {
        let (group, slot) = match m {
            [group, slot, ..] => (group % 4 + 1, slot % 16),
            _ => (1, 0),
        };
        let side = if slot < 8 { 'A' } else { 'B' };
        let name = format!("Pattern {group}-{side}{}", slot % 8 + 1);
        voice(name, m.get(2..).unwrap_or(&[]))
    };
    ours.map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 112 bytes of a pattern of six steps: a note, a tie, a rest, an accent that slides, two notes.
    fn six() -> Vec<u8> {
        let mut b = vec![0u8; SIZE];
        for (i, pitch) in [24u8, 36, 27, 12].into_iter().chain([24; 12]).enumerate() {
            (b[2 + 2 * i], b[3 + 2 * i]) = (pitch >> 4, pitch & 15);
        }
        b[34 + 3] = 1;
        b[66 + 3] = 1;
        b[101] = 6;
        // Steps 1, 4, 5 and 6 are notes, step 2 ties, step 3 rests.
        b[104..108].copy_from_slice(&[0b0011, 0b1101, 0, 0]);
        b[108..112].copy_from_slice(&[0, 0b0100, 0, 0]);
        b
    }

    const SIX: &str = "0 = - 12!~ 3 -12";

    fn message() -> Vec<u8> {
        let mut m = vec![0xf0];
        m.extend(MESSAGE);
        m.extend([1, 9]);
        m.extend(six());
        m.push(0xf7);
        m
    }

    fn file(device: &str) -> Vec<u8> {
        let mut f = FILE.to_vec();
        for word in [device, "1.3.7"] {
            let wide: Vec<u8> = word.bytes().flat_map(|b| [0, b]).collect();
            f.extend((wide.len() as u32).to_be_bytes());
            f.extend(wide);
        }
        f.extend((SIZE as u32).to_be_bytes());
        f.extend(six());
        f
    }

    #[test]
    fn both_forms_are_read() {
        assert_eq!(message().len(), 123);
        assert_eq!(file("TD-3").len(), 146);
        let mut two = message();
        two.extend(message());
        let voices = read(&two).unwrap();
        assert_eq!((voices.len(), voices[0].name.as_str()), (2, "Pattern 2-B2"));
        assert_eq!(voices[0].voice, json!({"pattern": SIX, "triplets": false}));
        assert_eq!(read(&file("TD-3")).unwrap()[0].voice, voices[0].voice);
    }

    #[test]
    fn others_files_are_left_to_others_and_damaged_ones_are_errors() {
        assert_eq!(read(&file("CRAVE")), Ok(vec![]));
        assert_eq!(read(b"MThd"), Ok(vec![]));
        assert_eq!(read(&[0; 4096]), Ok(vec![]));
        assert!(read(&message()[..100]).is_err());
        for end in 4..146 {
            assert!(read(&file("TD-3")[..end]).is_err(), "{end}");
        }
        // Whatever the bytes are, it reads them or refuses them.
        let mut x = 1u32;
        for round in 0..2_000 {
            let mut m = if round % 2 == 0 {
                message()
            } else {
                file("TD-3")
            };
            for _ in 0..4 {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = (x >> 8) as usize % m.len();
                m[at] = (x >> 24) as u8;
            }
            if let Ok(voices) = read(&m) {
                for v in voices {
                    super::super::panel::program(&v.voice).unwrap();
                }
            }
        }
    }
}
