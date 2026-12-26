//! The voices and performances in a file of the TX81Z's.
//!
//! The formats are those of the owner's manual (pages 70 to 77): one voice as two messages,
//! `VCED` with the 93 numbers of the older four-operator synths and `ACED` with the 23 that the
//! TX81Z added, or 32 voices as one, `VMEM`, packed into 128 bytes each. The operators lie in
//! the order 4, 2, 3, 1 in all of them, which is the order of the chip. `PMEM` has 32
//! performances of 76 bytes. A performance names its voices by their places in the memory: the
//! first `VMEM` of a file is taken for the 32 that a person can write (I), the ones after it for
//! the instrument's own (A to D).
//!
//! The settings of its effects (how long an echo, which chord) are in none of these messages.

use super::super::Voice;
use super::performance::{Instrument, Performance, Side};
use super::voice::{Operator, Tx81zVoice};

/// The packed voices of a `VMEM`, and their size.
const VOICES: usize = 32;
const PACKED: usize = 128;
const VCED: usize = 93;
const ACED: usize = 23;
/// What an `ACED` begins with.
const ACED_IS: &[u8] = b"LM  8976AE";
/// What a `PMEM` begins with, and the size of a performance.
const PMEM_IS: &[u8] = b"LM  8976PM";
const PERFORMANCE: usize = 76;

/// Which operator the first, second, third and fourth of a file is, from 0.
const ORDER: [usize; 4] = [3, 1, 2, 0];

impl Tx81zVoice {
    /// From the 128 bytes a bank of 32 has for it.
    pub(super) fn packed(b: &[u8; PACKED]) -> Tx81zVoice {
        let mut operators = [Operator::default(); 4];
        for (nth, op) in ORDER.into_iter().enumerate() {
            let (b, more) = (&b[10 * nth..], &b[73 + 2 * nth..]);
            operators[op] = Operator {
                wave: more[1] >> 4 & 7,
                coarse: b[8] & 63,
                fine: more[1] & 15,
                fixed: more[0] >> 3 & 1 == 1,
                range: more[0] & 7,
                detune: b[9] & 7,
                level: b[7],
                velocity: b[6] & 7,
                level_scaling: b[5],
                rate_scaling: b[9] >> 3 & 3,
                envelope: [b[0] & 31, b[1] & 31, b[4] & 15, b[2] & 31, b[3] & 15],
                shift: more[0] >> 4 & 3,
                tremolo: b[6] >> 6 & 1 == 1,
            };
        }
        Tx81zVoice {
            name: name(&b[57..67]),
            operators,
            algorithm: b[40] & 7,
            feedback: b[40] >> 3 & 7,
            lfo_sync: b[40] >> 6 & 1 == 1,
            lfo_speed: b[41],
            lfo_delay: b[42],
            lfo_pitch: b[43],
            lfo_level: b[44],
            pitch_sense: b[45] >> 4 & 7,
            level_sense: b[45] >> 2 & 3,
            lfo_wave: b[45] & 3,
            transpose: b[46],
            mono: b[48] >> 3 & 1 == 1,
            portamento: b[49],
            fingered: b[48] & 1 == 1,
            bend: b[47].min(12),
            wheel_pitch: b[51],
            wheel_level: b[52],
            reverb: b[81] & 7,
        }
    }

    /// From a `VCED` and the `ACED` before it. Without one it is a voice of the older synths,
    /// all sines.
    pub(super) fn plain(b: &[u8], more: Option<&[u8]>) -> Tx81zVoice {
        const NOTHING: [u8; ACED] = [0; ACED];
        let more = more.unwrap_or(&NOTHING);
        let mut operators = [Operator::default(); 4];
        for (nth, op) in ORDER.into_iter().enumerate() {
            let (b, more) = (&b[13 * nth..], &more[5 * nth..]);
            operators[op] = Operator {
                wave: more[3] & 7,
                coarse: b[11] & 63,
                fine: more[2] & 15,
                fixed: more[0] & 1 == 1,
                range: more[1] & 7,
                detune: b[12] & 7,
                level: b[10],
                velocity: b[9] & 7,
                level_scaling: b[5],
                rate_scaling: b[6] & 3,
                envelope: [b[0] & 31, b[1] & 31, b[4] & 15, b[2] & 31, b[3] & 15],
                shift: more[4] & 3,
                tremolo: b[8] & 1 == 1,
            };
        }
        Tx81zVoice {
            name: name(&b[77..87]),
            operators,
            algorithm: b[52] & 7,
            feedback: b[53] & 7,
            lfo_speed: b[54],
            lfo_delay: b[55],
            lfo_pitch: b[56],
            lfo_level: b[57],
            lfo_sync: b[58] & 1 == 1,
            lfo_wave: b[59] & 3,
            pitch_sense: b[60] & 7,
            level_sense: b[61] & 3,
            transpose: b[62],
            mono: b[63] & 1 == 1,
            portamento: b[66],
            fingered: b[65] & 1 == 1,
            bend: b[64].min(12),
            wheel_pitch: b[71],
            wheel_level: b[72],
            reverb: more[20] & 7,
        }
    }
}

/// Ten letters of the display.
fn name(b: &[u8]) -> String {
    let letter = |b: &u8| match *b {
        b'\\' => '¥',
        0x7e => '→',
        0x7f => '←',
        b @ 0x20..=0x7d => b as char,
        _ => ' ',
    };
    let name: String = b.iter().map(letter).collect();
    let words: Vec<&str> = name.split_whitespace().collect();
    words.join(" ")
}

/// A performance as a `PMEM` has it, of the voices that were read: none if it has nothing to
/// play or if one of its voices is not among them.
fn performance(b: &[u8; PERFORMANCE], voices: &[Tx81zVoice]) -> Option<(String, Performance)> {
    let (instruments, _) = b[..64].as_chunks::<8>();
    let mut play = Vec::new();
    let mut channel = None;
    for b in instruments {
        let side = match b[0] >> 5 & 3 {
            0 => continue,
            1 => Side::Left,
            2 => Side::Right,
            _ => Side::Both,
        };
        // 16 is every channel. One key plays what is on one of them.
        let own = b[2] & 31;
        let first = *channel.get_or_insert(own);
        if b[0] & 15 == 0 || (own < 16 && first < 16 && own != first) {
            continue;
        }
        let mut voice = voices
            .get(((b[0] >> 4 & 1) as usize) << 7 | b[1] as usize)?
            .clone();
        if b[2] >> 5 & 3 == 0 {
            // No LFO.
            (voice.lfo_pitch, voice.lfo_level) = (0, 0);
            (voice.wheel_pitch, voice.wheel_level) = (0, 0);
        }
        play.push(Instrument {
            voice,
            low: b[3],
            high: b[4],
            detune: b[5].min(14),
            shift: (b[6] & 63).min(48),
            volume: b[7].min(99),
            side,
        });
    }
    let performance = Performance {
        play,
        alternate: b[65] & 1 == 1,
    };
    (!performance.play.is_empty()).then(|| (name(&b[66..]), performance))
}

/// The voices of a file, any number of dumps after another, and after them the performances
/// whose voices are in it. None if it has no message of a TX81Z (or of a DX21, DX27, DX100 or
/// DX11, whose voices are the same).
pub fn read(file: &[u8]) -> Result<Vec<Voice>, String> {
    let mut voices = Vec::new();
    // Those that lie in the memory, by their places.
    let mut memory = Vec::new();
    let mut performances: Vec<&[u8; PERFORMANCE]> = Vec::new();
    let mut more: Option<&[u8]> = None;
    let mut rest = file;
    while let Some(at) = rest.windows(2).position(|w| w == [0xf0, 0x43]) {
        rest = &rest[at + 2..];
        let [channel, kind, high, low, data @ ..] = rest else {
            break;
        };
        let long = (*high as usize) << 7 | *low as usize;
        if channel & 0x70 != 0 {
            continue;
        }
        let sized = || {
            let data = data
                .get(..long)
                .ok_or("the dump ends before its last voice")?;
            if data.iter().any(|b| *b >= 0x80) {
                return Err("the dump is damaged".to_string());
            }
            Ok(data)
        };
        match (kind, long) {
            (4, _) if long == VOICES * PACKED => {
                let (packed, _) = sized()?.as_chunks::<PACKED>();
                let packed = packed.iter().map(Tx81zVoice::packed);
                memory.extend(packed.clone());
                voices.extend(packed);
            }
            (3, VCED) => voices.push(Tx81zVoice::plain(sized()?, more.take())),
            (0x7e, _) if data.starts_with(ACED_IS) && long == ACED_IS.len() + ACED => {
                more = Some(&sized()?[ACED_IS.len()..]);
            }
            (0x7e, _) if data.starts_with(PMEM_IS) => {
                performances.extend(sized()?[PMEM_IS.len()..].as_chunks::<PERFORMANCE>().0);
            }
            _ => {}
        }
    }
    let mut all: Vec<Voice> = voices
        .iter()
        .map(|v| Voice {
            name: v.name.clone(),
            voice: v.json(),
        })
        .collect();
    let some = !performances.is_empty();
    let made = performances.iter().filter_map(|p| performance(p, &memory));
    // The places nobody has written to are called that.
    let made = made.filter(|(name, _)| name != "INIT PERF");
    all.extend(made.map(|(name, performance)| Voice {
        name,
        voice: performance.json(),
    }));
    if all.is_empty() && some {
        return Err("its performances play voices that are not in the file".into());
    }
    Ok(all)
}

#[cfg(test)]
mod tests;
