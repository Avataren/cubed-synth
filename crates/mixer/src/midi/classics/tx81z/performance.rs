//! Several voices that play together: a performance of the TX81Z.
//!
//! The instrument has eight notes at a time to give to up to eight "instruments", each a voice
//! with its keys, detuning, transposition, volume and outputs. Here each is a node of the patch
//! `tx81z-eight`, and the notes are the player's. What is left out: how many notes an instrument
//! may have, the tuning tables, and the effects.

use serde_json::{json, Map, Value};

use super::voice::{number, Number, Tx81zVoice};

/// The most that play together.
pub const MOST: usize = 8;

/// Which of the two outputs an instrument is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Both,
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Instrument {
    pub voice: Tx81zVoice,
    /// The keys it plays: all but those between them if the lowest is above the highest.
    pub low: u8,
    pub high: u8,
    /// 0 to 14, 7 is none; 0 to 48, 24 is none; 0 to 99.
    pub detune: u8,
    pub shift: u8,
    pub volume: u8,
    pub side: Side,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Performance {
    pub play: Vec<Instrument>,
    /// They take turns, a note each.
    pub alternate: bool,
}

/// The numbers of an instrument, with what is added where a person reads them.
#[rustfmt::skip]
const NUMBERS: [(Number<Instrument>, i32); 6] = [
    (("low", 127, |i| i.low, |i, x| i.low = x), 0),
    (("high", 127, |i| i.high, |i, x| i.high = x), 0),
    (("detune", 14, |i| i.detune, |i, x| i.detune = x), -7),
    (("shift", 48, |i| i.shift, |i, x| i.shift = x), -24),
    (("volume", 99, |i| i.volume, |i, x| i.volume = x), 0),
    (("side", 2, |i| i.side as u8, |i, x| i.side = [Side::Both, Side::Left, Side::Right][x as usize]), 0),
];

impl Instrument {
    pub fn of(voice: Tx81zVoice) -> Instrument {
        Instrument {
            voice,
            low: 0,
            high: 127,
            detune: 7,
            shift: 24,
            volume: 99,
            side: Side::Both,
        }
    }

    fn json(&self) -> Value {
        let rest = Instrument::of(self.voice.clone());
        let mut all = Map::new();
        for ((key, _, get, _), zero) in NUMBERS {
            if get(self) != get(&rest) {
                all.insert(key.into(), json!(get(self) as i32 + zero));
            }
        }
        all.insert("voice".into(), self.voice.json());
        Value::Object(all)
    }

    fn from_json(value: &Value) -> Result<Instrument, String> {
        let voice = value.get("voice").ok_or("it has no 'voice'")?;
        let mut instrument = Instrument::of(Tx81zVoice::from_json(voice)?);
        for (key, value) in value.as_object().into_iter().flatten() {
            if key == "voice" {
                continue;
            }
            let row = NUMBERS.iter().find(|n| n.0 .0 == key);
            let ((_, most, _, set), zero) = row.ok_or_else(|| format!("there is no '{key}'"))?;
            set(&mut instrument, number(key, value, *most, *zero)?);
        }
        Ok(instrument)
    }

    /// The settings of its node; `turn` is which it is, of how many that take turns.
    fn settings(&self, turn: Option<(usize, usize)>) -> Vec<(String, Value)> {
        let mut set = self.voice.settings();
        set.retain(|(key, _)| key != "transpose");
        let mut put = |key: &str, value: Value| set.push((key.to_owned(), value));
        put("key_low", json!(self.low));
        put("key_high", json!(self.high));
        // The program turns a step into (159 - note) / 16 of a 256th of a semitone, more in the
        // bass than in the treble: some 2.5 cents at middle C.
        put("detune_cents", json!(2.5 * (self.detune as f64 - 7.0)));
        let semitones = self.voice.transpose.min(48) as i32 + self.shift as i32 - 48;
        let octaves = match semitones {
            ..-24 => (semitones + 13) / 12,
            25.. => (semitones - 13) / 12,
            _ => 0,
        };
        put("transpose", json!(semitones - 12 * octaves));
        put("detune_oct", json!(octaves));
        put("gain", json!((self.volume as f64 / 99.0).powi(2)));
        let pan = match self.side {
            Side::Both => 0,
            Side::Left => -1,
            Side::Right => 1,
        };
        put("pan", json!(pan));
        if let Some((turn, turns)) = turn {
            put("turn", json!(turn + 1));
            put("turns", json!(turns));
        }
        set
    }
}

impl Performance {
    pub fn json(&self) -> Value {
        let play: Vec<Value> = self.play.iter().map(Instrument::json).collect();
        let mut all = json!({ "play": play });
        if self.alternate {
            all["alternate"] = json!(1);
        }
        all
    }

    /// What [`json`](Performance::json) wrote, or a person.
    pub fn from_json(value: &Value) -> Result<Performance, String> {
        let list = value["play"].as_array();
        let list = list.filter(|l| (1..=MOST).contains(&l.len()));
        let list = list.ok_or("'play' is a list of one to eight instruments")?;
        let mut play = Vec::new();
        for (i, said) in list.iter().enumerate() {
            let instrument = Instrument::from_json(said);
            play.push(instrument.map_err(|e| format!("instrument {}: {e}", i + 1))?);
        }
        let alternate = match value.get("alternate") {
            None => false,
            Some(said) => number("alternate", said, 1, 0)? == 1,
        };
        for key in value.as_object().into_iter().flatten().map(|(key, _)| key) {
            if key != "play" && key != "alternate" {
                return Err(format!("a performance has no '{key}'"));
            }
        }
        Ok(Performance { play, alternate })
    }

    /// The settings of the patch: `[node, key, value]`. The nodes without an instrument are off.
    pub fn settings(&self) -> Vec<Value> {
        let mut all = Vec::new();
        for nth in 0..MOST {
            let node = format!("TX81Z {}", nth + 1);
            let turn = self.alternate.then_some((nth, self.play.len()));
            let settings = match self.play.get(nth) {
                Some(instrument) => instrument.settings(turn),
                None => vec![("active".to_owned(), json!(false))],
            };
            all.extend(settings.into_iter().map(|(key, v)| json!([node, key, v])));
        }
        all
    }
}
