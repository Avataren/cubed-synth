//! A voice of the TX81Z in the instrument's own numbers, as its files have it and as a program
//! of a bank.
//!
//! The formats are those of the owner's manual (pages 70 to 77): one voice as two messages,
//! `VCED` with the 93 numbers of the older four-operator synths and `ACED` with the 23 that the
//! TX81Z added, or 32 voices as one, `VMEM`, packed into 128 bytes each. The operators lie in
//! the order 4, 2, 3, 1 in all of them, which is the order of the chip.

use serde_json::{json, Map, Value};

use super::super::Voice;

/// The packed voices of a `VMEM`, and their size.
const VOICES: usize = 32;
const PACKED: usize = 128;
const VCED: usize = 93;
const ACED: usize = 23;
/// What an `ACED` begins with.
const ACED_IS: &[u8] = b"LM  8976AE";

/// Which operator the first, second, third and fourth of a file is, from 0.
const ORDER: [usize; 4] = [3, 1, 2, 0];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Operator {
    /// 0 to 7.
    pub wave: u8,
    /// The number of the ratio, 0 to 63, and the fine steps beyond it, 0 to 15. Of a fixed
    /// pitch: the same two and a range of 0 to 7.
    pub coarse: u8,
    pub fine: u8,
    pub fixed: bool,
    pub range: u8,
    /// 0 to 6, 3 is none.
    pub detune: u8,
    pub level: u8,
    pub velocity: u8,
    pub level_scaling: u8,
    pub rate_scaling: u8,
    /// Attack rate, first decay rate and level, second decay rate, release rate.
    pub envelope: [u8; 5],
    pub shift: u8,
    pub tremolo: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tx81zVoice {
    pub name: String,
    /// Operator 1 first.
    pub operators: [Operator; 4],
    /// 0 to 7.
    pub algorithm: u8,
    pub feedback: u8,
    pub lfo_wave: u8,
    pub lfo_speed: u8,
    pub lfo_delay: u8,
    pub lfo_sync: bool,
    pub lfo_pitch: u8,
    pub lfo_level: u8,
    pub pitch_sense: u8,
    pub level_sense: u8,
    /// 0 to 48, 24 is none.
    pub transpose: u8,
    pub mono: bool,
    pub portamento: u8,
    pub wheel_pitch: u8,
    pub wheel_level: u8,
    pub reverb: u8,
}

impl Tx81zVoice {
    /// From the 128 bytes a bank of 32 has for it.
    fn packed(b: &[u8; PACKED]) -> Tx81zVoice {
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
            wheel_pitch: b[51],
            wheel_level: b[52],
            reverb: b[81] & 7,
        }
    }

    /// From a `VCED` and the `ACED` before it. Without one it is a voice of the older synths,
    /// all sines.
    fn plain(b: &[u8], more: Option<&[u8]>) -> Tx81zVoice {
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
            wheel_pitch: b[71],
            wheel_level: b[72],
            reverb: more[20] & 7,
        }
    }

    /// The voice as `sounds.json` writes one: the instrument's numbers by name, and nothing
    /// that is as in [`Tx81zVoice::default`].
    pub fn json(&self) -> Value {
        let rest = Tx81zVoice::default();
        let mut all = Map::new();
        let mut put = |key: &str, value: i32, rest: i32| {
            if value != rest {
                all.insert(key.into(), json!(value));
            }
        };
        for ((key, _, get, _), zero) in NUMBERS.iter().zip(OFFSETS) {
            put(key, get(self) as i32 + zero, get(&rest) as i32 + zero);
        }
        let operator = |op: &Operator| {
            let rest = Operator::REST;
            let mut all = Map::new();
            for ((key, _, get, _), zero) in OPERATOR.iter().zip(OPERATOR_OFFSETS) {
                if get(op) != get(&rest) {
                    all.insert((*key).into(), json!(get(op) as i32 + zero));
                }
            }
            if op.envelope != rest.envelope {
                all.insert("envelope".into(), json!(op.envelope));
            }
            Value::Object(all)
        };
        let operators: Vec<Value> = self.operators.iter().map(operator).collect();
        all.insert("operators".into(), json!(operators));
        Value::Object(all)
    }

    /// A voice that [`json`](Tx81zVoice::json) wrote, or a person.
    pub fn from_json(value: &Value) -> Result<Tx81zVoice, String> {
        let mut voice = Tx81zVoice::default();
        let said = value.as_object().ok_or("a voice is an object")?;
        for (key, value) in said {
            if key == "operators" {
                let list = value.as_array().filter(|l| l.len() == 4);
                let list = list.ok_or("'operators' is a list of four")?;
                for (i, (op, said)) in voice.operators.iter_mut().zip(list).enumerate() {
                    read_operator(op, said).map_err(|e| format!("operator {}: {e}", i + 1))?;
                }
                continue;
            }
            let at = NUMBERS.iter().position(|n| n.0 == key);
            let at = at.ok_or_else(|| format!("a voice has no '{key}'"))?;
            let (_, most, _, set) = NUMBERS[at];
            set(&mut voice, number(key, value, most, OFFSETS[at])?);
        }
        Ok(voice)
    }

    /// The settings of the patch's `fm4` node: its parameters' names and values.
    pub fn settings(&self) -> Vec<(String, Value)> {
        let mut set: Vec<(String, Value)> = Vec::new();
        let mut put = |key: &str, value: Value| set.push((key.to_owned(), value));
        let percent = |x: u8| x.min(99);
        put("algorithm", json!(self.algorithm + 1));
        put("feedback", json!(self.feedback));
        put("transpose", json!(self.transpose.min(48) as i32 - 24));
        put("reverb", json!(self.reverb));
        put("lfo_wave", json!(self.lfo_wave));
        put("lfo_speed", json!(percent(self.lfo_speed)));
        put("lfo_delay", json!(percent(self.lfo_delay)));
        put("lfo_sync", json!(self.lfo_sync));
        put("lfo_pitch", json!(percent(self.lfo_pitch)));
        put("lfo_level", json!(percent(self.lfo_level)));
        put("lfo_pitch_sense", json!(self.pitch_sense));
        put("lfo_level_sense", json!(self.level_sense));
        put("wheel_pitch", json!(percent(self.wheel_pitch)));
        put("wheel_level", json!(percent(self.wheel_level)));
        for (i, op) in self.operators.iter().enumerate() {
            let mut put = |key: &str, value: Value| put(&format!("op{}_{key}", i + 1), value);
            put("wave", json!(op.wave));
            put("fixed", json!(op.fixed));
            if op.fixed {
                put("hz", json!(fixed_hz(op.coarse, op.fine, op.range)));
            } else {
                put("ratio", json!(ratio(op.coarse, op.fine)));
            }
            put("detune", json!(op.detune.min(6) as i32 - 3));
            put("level", json!(percent(op.level)));
            put("vel", json!(op.velocity));
            put("key_level", json!(percent(op.level_scaling)));
            put("key_rate", json!(op.rate_scaling));
            let [attack, decay, decay_level, sustain, release] = op.envelope;
            put("attack", json!(attack));
            put("decay", json!(decay));
            put("decay_level", json!(decay_level));
            put("sustain", json!(sustain));
            // The panel begins at 1.
            put("release", json!(release.max(1)));
            put("shift", json!(op.shift));
            put("tremolo", json!(op.tremolo));
        }
        set
    }

    /// Seconds a glide takes, for an octave. The instrument's is faster for a longer way; its
    /// program's steps were read, and this is a fit to them that is within a fifth.
    pub fn glide(&self) -> f32 {
        match self.portamento.min(99) {
            0 => 0.0,
            time => 0.078 * (time as f32 / 18.3).exp2(),
        }
    }
}

impl Operator {
    /// A sine that is silent and holds while the key does.
    const REST: Operator = Operator {
        wave: 0,
        coarse: 4,
        fine: 0,
        fixed: false,
        range: 0,
        detune: 3,
        level: 0,
        velocity: 0,
        level_scaling: 0,
        rate_scaling: 0,
        envelope: [31, 0, 15, 0, 8],
        shift: 0,
        tremolo: false,
    };
}

impl Default for Tx81zVoice {
    fn default() -> Tx81zVoice {
        Tx81zVoice {
            name: String::new(),
            operators: [Operator::REST; 4],
            algorithm: 0,
            feedback: 0,
            lfo_wave: 2,
            lfo_speed: 35,
            lfo_delay: 0,
            lfo_sync: false,
            lfo_pitch: 0,
            lfo_level: 0,
            pitch_sense: 5,
            level_sense: 0,
            transpose: 24,
            mono: false,
            portamento: 0,
            wheel_pitch: 50,
            wheel_level: 0,
            reverb: 0,
        }
    }
}

/// A number of a voice: its name, its highest value in a file, how to get and how to set it.
type Number<T> = (&'static str, u8, fn(&T) -> u8, fn(&mut T, u8));

/// The numbers of a voice, and what is added to each where a person reads it: waves and
/// algorithms count from 1, a transposition and a detuning have their middle at 0.
#[rustfmt::skip]
const NUMBERS: [Number<Tx81zVoice>; 16] = [
    ("algorithm", 7, |v| v.algorithm, |v, x| v.algorithm = x),
    ("feedback", 7, |v| v.feedback, |v, x| v.feedback = x),
    ("transpose", 48, |v| v.transpose, |v, x| v.transpose = x),
    ("lfo_wave", 3, |v| v.lfo_wave, |v, x| v.lfo_wave = x),
    ("lfo_speed", 99, |v| v.lfo_speed, |v, x| v.lfo_speed = x),
    ("lfo_delay", 99, |v| v.lfo_delay, |v, x| v.lfo_delay = x),
    ("lfo_sync", 1, |v| v.lfo_sync as u8, |v, x| v.lfo_sync = x == 1),
    ("lfo_pitch", 99, |v| v.lfo_pitch, |v, x| v.lfo_pitch = x),
    ("lfo_level", 99, |v| v.lfo_level, |v, x| v.lfo_level = x),
    ("pitch_sense", 7, |v| v.pitch_sense, |v, x| v.pitch_sense = x),
    ("level_sense", 3, |v| v.level_sense, |v, x| v.level_sense = x),
    ("mono", 1, |v| v.mono as u8, |v, x| v.mono = x == 1),
    ("portamento", 99, |v| v.portamento, |v, x| v.portamento = x),
    ("wheel_pitch", 99, |v| v.wheel_pitch, |v, x| v.wheel_pitch = x),
    ("wheel_level", 99, |v| v.wheel_level, |v, x| v.wheel_level = x),
    ("reverb", 7, |v| v.reverb, |v, x| v.reverb = x),
];
const OFFSETS: [i32; 16] = [1, 0, -24, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

#[rustfmt::skip]
const OPERATOR: [Number<Operator>; 12] = [
    ("wave", 7, |o| o.wave, |o, x| o.wave = x),
    ("coarse", 63, |o| o.coarse, |o, x| o.coarse = x),
    ("fine", 15, |o| o.fine, |o, x| o.fine = x),
    ("fixed", 1, |o| o.fixed as u8, |o, x| o.fixed = x == 1),
    ("range", 7, |o| o.range, |o, x| o.range = x),
    ("detune", 6, |o| o.detune, |o, x| o.detune = x),
    ("level", 99, |o| o.level, |o, x| o.level = x),
    ("velocity", 7, |o| o.velocity, |o, x| o.velocity = x),
    ("level_scaling", 99, |o| o.level_scaling, |o, x| o.level_scaling = x),
    ("rate_scaling", 3, |o| o.rate_scaling, |o, x| o.rate_scaling = x),
    ("shift", 3, |o| o.shift, |o, x| o.shift = x),
    ("tremolo", 1, |o| o.tremolo as u8, |o, x| o.tremolo = x == 1),
];
const OPERATOR_OFFSETS: [i32; 12] = [1, 0, 0, 0, 0, -3, 0, 0, 0, 0, 0, 0];

/// A number as a person writes it, as a file has it.
fn number(key: &str, value: &Value, most: u8, zero: i32) -> Result<u8, String> {
    let (low, high) = (zero, most as i32 + zero);
    let x = value
        .as_i64()
        .filter(|x| (low as i64..=high as i64).contains(x));
    let x = x.ok_or_else(|| format!("'{key}' goes from {low} to {high}, not to {value}"))?;
    Ok((x - zero as i64) as u8)
}

fn read_operator(op: &mut Operator, said: &Value) -> Result<(), String> {
    for (key, value) in said.as_object().ok_or("it is no object")? {
        if key == "envelope" {
            let list = value.as_array().filter(|l| l.len() == 5);
            let list = list.ok_or("'envelope' is a list of five")?;
            for ((x, value), most) in (op.envelope.iter_mut().zip(list)).zip([31, 31, 15, 31, 15]) {
                *x = number(key, value, most, 0)?;
            }
            continue;
        }
        let at = OPERATOR.iter().position(|n| n.0 == key);
        let at = at.ok_or_else(|| format!("there is no '{key}'"))?;
        let (_, most, _, set) = OPERATOR[at];
        set(op, number(key, value, most, OPERATOR_OFFSETS[at])?);
    }
    Ok(())
}

/// The ratio that is meant by its number and the fine steps after it.
///
/// The chip multiplies by 0.5 or 1 to 15 and by 1, 1.41, 1.57 or 1.73; the instrument numbers
/// all 64 products by size. A fine step is a sixteenth of the first factor's 1; from 0.5 there
/// are eight up to 1.
fn ratio(coarse: u8, fine: u8) -> f64 {
    let times = |r: usize| if r < 4 { 0.5 } else { (r / 4) as f64 };
    // As the display rounds them, and as the chip has them: 0, 600, 781.25 and 950 cents.
    const SHOWN: [f64; 4] = [1.0, 1.41, 1.57, 1.73];
    let mut all: [usize; 64] = std::array::from_fn(|r| r);
    let shown = |r: &usize| times(*r) * SHOWN[r % 4];
    all.sort_by(|a, b| shown(a).total_cmp(&shown(b)));
    let r = all[coarse as usize & 63];
    let cents = [0.0, 600.0, 781.25, 950.0][r % 4];
    let fine = if r < 4 { fine.min(7) } else { fine.min(15) };
    (times(r) + fine as f64 / 16.0) * (cents / 1200.0f64).exp2()
}

/// The Hz of a fixed pitch: 8 to 255 and up to 128 times that.
fn fixed_hz(coarse: u8, fine: u8, range: u8) -> f64 {
    /// What the instrument shows as 16 Hz, by the clock of its chip.
    const SIXTEEN: f64 = 3_579_545.0 / 64.0 * 300.0 / 1_048_576.0;
    let whole = (coarse & 63) >> 2;
    let (whole, fine) = if whole == 0 {
        (0.5, fine.min(7))
    } else {
        (whole as f64, fine.min(15))
    };
    SIXTEEN * (whole + fine as f64 / 16.0) * (1u32 << (range & 7)) as f64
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

/// The voices of a file: any number of dumps after another. None if it has no message of a
/// TX81Z (or of a DX21, DX27, DX100 or DX11, whose voices are the same).
pub fn read(file: &[u8]) -> Result<Vec<Voice>, String> {
    let mut voices = Vec::new();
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
                voices.extend(packed.iter().map(Tx81zVoice::packed));
            }
            (3, VCED) => voices.push(Tx81zVoice::plain(sized()?, more.take())),
            (0x7e, _) if data.starts_with(ACED_IS) && long == ACED_IS.len() + ACED => {
                more = Some(&sized()?[ACED_IS.len()..]);
            }
            _ => {}
        }
    }
    let voice = |v: Tx81zVoice| Voice {
        name: v.name.clone(),
        voice: v.json(),
    };
    Ok(voices.into_iter().map(voice).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ratios_are_the_manuals() {
        // Its table, by the number: as the display has it.
        for (coarse, shown) in [
            (0, 0.5),
            (1, 0.71),
            (3, 0.87),
            (4, 1.0),
            (7, 1.73),
            (8, 2.0),
            (22, 7.0),
            (23, 7.07),
            (43, 14.1),
            (44, 14.13),
            (45, 15.0),
            (63, 25.95),
        ] {
            let is = ratio(coarse, 0);
            assert!((is / shown - 1.0).abs() < 0.006, "{coarse}: {is}");
        }
        for (coarse, fine, shown) in [(0, 7, 0.93), (4, 8, 1.5), (4, 15, 1.93), (63, 15, 27.57)] {
            let is = ratio(coarse, fine);
            assert!((is / shown - 1.0).abs() < 0.01, "{coarse} {fine}: {is}");
        }
        assert_eq!(ratio(0, 15), ratio(0, 7));
        // 8 Hz to 32 640.
        assert!((fixed_hz(0, 0, 0) - 8.0).abs() < 0.01);
        assert!((fixed_hz(63, 15, 7) - 32_640.0).abs() < 10.0);
        assert!((fixed_hz(20, 0, 2) - 320.0).abs() < 0.1);
    }

    /// A voice whose every number is another.
    fn odd() -> Tx81zVoice {
        let mut voice = Tx81zVoice::default();
        let mut x = 11u32;
        let mut next = |most: u8| {
            x = x * 75 % 65_537;
            (x % (most as u32 + 1)) as u8
        };
        for (_, most, _, set) in NUMBERS {
            set(&mut voice, next(most));
        }
        for op in &mut voice.operators {
            for (_, most, _, set) in OPERATOR {
                set(op, next(most));
            }
            for (x, most) in op.envelope.iter_mut().zip([31, 31, 15, 31, 15]) {
                *x = next(most);
            }
        }
        voice.name = "Odd one".into();
        voice
    }

    /// What the instrument would send for a voice, packed.
    fn pack(v: &Tx81zVoice) -> Vec<u8> {
        let mut b = vec![0u8; PACKED];
        for (nth, op) in ORDER.into_iter().enumerate() {
            let (op, at, more) = (&v.operators[op], 10 * nth, 73 + 2 * nth);
            let [attack, decay, decay_level, sustain, release] = op.envelope;
            b[at..at + 10].copy_from_slice(&[
                attack,
                decay,
                sustain,
                release,
                decay_level,
                op.level_scaling,
                (op.tremolo as u8) << 6 | op.velocity,
                op.level,
                op.coarse,
                op.rate_scaling << 3 | op.detune,
            ]);
            b[more] = op.shift << 4 | (op.fixed as u8) << 3 | op.range;
            b[more + 1] = op.wave << 4 | op.fine;
        }
        b[40] = (v.lfo_sync as u8) << 6 | v.feedback << 3 | v.algorithm;
        b[41..45].copy_from_slice(&[v.lfo_speed, v.lfo_delay, v.lfo_pitch, v.lfo_level]);
        b[45] = v.pitch_sense << 4 | v.level_sense << 2 | v.lfo_wave;
        b[46] = v.transpose;
        b[48] = (v.mono as u8) << 3;
        b[49] = v.portamento;
        (b[51], b[52]) = (v.wheel_pitch, v.wheel_level);
        b[57..67].copy_from_slice(format!("{:10}", v.name).as_bytes());
        b[81] = v.reverb;
        b
    }

    fn message(kind: u8, data: &[u8]) -> Vec<u8> {
        let mut m = vec![
            0xf0,
            0x43,
            0,
            kind,
            (data.len() >> 7) as u8,
            data.len() as u8 & 127,
        ];
        m.extend(data);
        m.extend([data.iter().fold(0u8, |s, b| s.wrapping_sub(*b)) & 127, 0xf7]);
        m
    }

    #[test]
    fn a_dump_is_read_as_it_was_written() {
        let mut voices = vec![Tx81zVoice::default(); VOICES];
        voices[5] = odd();
        let packed: Vec<u8> = voices.iter().flat_map(pack).collect();
        let mut file = message(4, &packed);
        // One voice alone, in its two messages.
        let v = odd();
        let mut vced = vec![0u8; VCED];
        let mut aced = [ACED_IS, &[0; ACED]].concat();
        for (nth, op) in ORDER.into_iter().enumerate() {
            let op = &v.operators[op];
            let [attack, decay, decay_level, sustain, release] = op.envelope;
            vced[13 * nth..13 * nth + 13].copy_from_slice(&[
                attack,
                decay,
                sustain,
                release,
                decay_level,
                op.level_scaling,
                op.rate_scaling,
                0,
                op.tremolo as u8,
                op.velocity,
                op.level,
                op.coarse,
                op.detune,
            ]);
            aced[10 + 5 * nth..15 + 5 * nth].copy_from_slice(&[
                op.fixed as u8,
                op.range,
                op.fine,
                op.wave,
                op.shift,
            ]);
        }
        vced[52..64].copy_from_slice(&[
            v.algorithm,
            v.feedback,
            v.lfo_speed,
            v.lfo_delay,
            v.lfo_pitch,
            v.lfo_level,
            v.lfo_sync as u8,
            v.lfo_wave,
            v.pitch_sense,
            v.level_sense,
            v.transpose,
            v.mono as u8,
        ]);
        (vced[66], vced[71], vced[72]) = (v.portamento, v.wheel_pitch, v.wheel_level);
        vced[77..87].copy_from_slice(b"Odd one   ");
        aced[30] = v.reverb;
        file.extend(message(0x7e, &aced));
        file.extend(message(3, &vced));
        let read = read(&file).unwrap();
        assert_eq!(read.len(), VOICES + 1);
        for i in [5, VOICES] {
            assert_eq!(read[i].name, "Odd one");
            let mut back = Tx81zVoice::from_json(&read[i].voice).unwrap();
            back.name = "Odd one".into();
            assert_eq!(back, v, "voice {i}");
        }
        assert_eq!(
            Tx81zVoice::from_json(&read[0].voice).unwrap(),
            Tx81zVoice::default()
        );
    }

    #[test]
    fn what_is_no_voice_is_refused() {
        // Another maker's, another instrument's, nothing.
        for file in [&b"MThd"[..], &[0xf0, 0x43, 0, 9, 32, 0, 1, 2, 0xf7], &[]] {
            assert_eq!(read(file), Ok(Vec::new()));
        }
        let file = message(4, &pack(&odd()).repeat(VOICES));
        for cut in (6..4_100).step_by(37) {
            assert!(read(&file[..cut]).is_err(), "cut at {cut}");
        }
        for cut in 0..6 {
            assert_eq!(read(&file[..cut]), Ok(Vec::new()), "cut at {cut}");
        }
        // Whatever the bytes are, it ends with an answer, and a voice that comes of it is one.
        let mut x = 7u32;
        for _ in 0..200 {
            let mut file = file.clone();
            for _ in 0..40 {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = (x >> 8) as usize % file.len();
                file[at] = (x >> 24) as u8;
            }
            for voice in read(&file).unwrap_or_default() {
                super::super::program(&voice.voice).unwrap();
            }
        }
        for (voice, fault) in [
            (json!({"algorithm": 9}), "goes from 1 to 8"),
            (json!({"algorithms": 1}), "no 'algorithms'"),
            (json!({"operators": [{}, {}]}), "a list of four"),
            (
                json!({"operators": [{}, {}, {"level": 100}, {}]}),
                "operator 3: 'level'",
            ),
        ] {
            let e = Tx81zVoice::from_json(&voice).unwrap_err();
            assert!(e.contains(fault), "{e}");
        }
    }
}
