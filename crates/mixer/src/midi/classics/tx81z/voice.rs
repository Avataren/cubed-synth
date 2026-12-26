//! A voice of the TX81Z in the instrument's own numbers, and as settings of the node that plays
//! it.

use cubed_tracker::native::Glides;
use serde_json::{json, Map, Value};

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
    /// How long a glide is, and whether of one note at a time only those glide that are struck
    /// while another is held.
    pub portamento: u8,
    pub fingered: bool,
    /// Semitones the pitch wheel bends it by, 0 to 12.
    pub bend: u8,
    pub wheel_pitch: u8,
    pub wheel_level: u8,
    pub reverb: u8,
}

impl Tx81zVoice {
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

    /// Which notes glide: of several at a time all of them, each from the key before it.
    pub fn glides(&self) -> Glides {
        match (self.mono, self.fingered) {
            (false, _) => Glides::All,
            (true, false) => Glides::Mono,
            (true, true) => Glides::Held,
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
            fingered: false,
            bend: 2,
            wheel_pitch: 50,
            wheel_level: 0,
            reverb: 0,
        }
    }
}

/// A number of a voice: its name, its highest value in a file, how to get and how to set it.
pub(super) type Number<T> = (&'static str, u8, fn(&T) -> u8, fn(&mut T, u8));

/// The numbers of a voice, and what is added to each where a person reads it: waves and
/// algorithms count from 1, a transposition and a detuning have their middle at 0.
#[rustfmt::skip]
pub(super) const NUMBERS: [Number<Tx81zVoice>; 18] = [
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
    ("fingered", 1, |v| v.fingered as u8, |v, x| v.fingered = x == 1),
    ("bend", 12, |v| v.bend, |v, x| v.bend = x),
    ("wheel_pitch", 99, |v| v.wheel_pitch, |v, x| v.wheel_pitch = x),
    ("wheel_level", 99, |v| v.wheel_level, |v, x| v.wheel_level = x),
    ("reverb", 7, |v| v.reverb, |v, x| v.reverb = x),
];
const OFFSETS: [i32; 18] = [1, 0, -24, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

#[rustfmt::skip]
pub(super) const OPERATOR: [Number<Operator>; 12] = [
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
pub(super) fn number(key: &str, value: &Value, most: u8, zero: i32) -> Result<u8, String> {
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
}
