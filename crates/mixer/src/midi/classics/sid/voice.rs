//! A voice as a program of a bank: the settings of the node, and how it is played.

use cubed_dsp::catalog::{self, ParamKind};
use serde_json::{json, Map, Value};

use super::text::{self, Note, Sweep};

/// The name of the node in the patches.
const NODE: &str = "SID";
/// How many voices a sound has that says nothing of it. Each is a whole chip.
const VOICES: usize = 8;
/// How much of the velocity goes to the level. The chip's instruments knew none.
const DYNAMICS: f64 = 0.5;

/// What a voice says of how it is played, as a program of a bank does.
const PLAYING: [&str; 9] = [
    "bend",
    "dynamics",
    "glide",
    "glides",
    "legato",
    "mono",
    "one_shot",
    "polyphony",
    "transpose",
];

struct Settings {
    set: Vec<Value>,
}

impl Settings {
    /// A setting of the node. One that is not its own, or out of its bounds, is a mistake.
    fn put(&mut self, key: &str, value: Value) -> Result<(), String> {
        let spec = catalog::node_spec("sid").ok_or("there is no node 'sid'")?;
        let param = spec
            .param(key)
            .ok_or_else(|| format!("a voice has no '{key}'"))?;
        if let (Some(x), true) = (value.as_f64(), param.kind != ParamKind::Bool) {
            let most = match param.kind {
                ParamKind::Enum => param.options.len() as f64 - 1.0,
                _ => param.max,
            };
            if !(param.min..=most).contains(&x) {
                return Err(format!("'{key}' is {} to {most}, not {x}", param.min));
            }
        }
        // (What is said twice counts as it is said last.)
        self.set.retain(|s| s[1] != key);
        self.set.push(json!([NODE, key, value]));
        Ok(())
    }

    fn put_unless(&mut self, key: String, value: i64, rest: i64) -> Result<(), String> {
        if value == rest {
            return Ok(());
        }
        self.put(&key, json!(value))
    }

    fn waves(&mut self, text: &str) -> Result<(), String> {
        let table = text::waves(text)?;
        self.put("wave_rows", json!(table.rows.len()))?;
        self.put("wave_loop", json!(table.back))?;
        for (i, row) in table.rows.iter().enumerate() {
            let key = |what: &str| format!("w{}_{what}", i + 1);
            let (how, note) = match row.note {
                Note::Key(n) => (0, n),
                Note::Fixed(n) => (1, n),
                Note::Before => (2, 0),
            };
            // (The first row of a node is a pulse if nobody says otherwise.)
            let rest = if i == 0 { 65 } else { 0 };
            self.put_unless(key("wave"), row.wave.into(), rest)?;
            self.put_unless(key("note"), note.into(), 0)?;
            self.put_unless(key("as"), how, 0)?;
            self.put_unless(key("frames"), row.frames.into(), 1)?;
            self.put_unless(key("slide"), row.slide.into(), 0)?;
        }
        Ok(())
    }

    /// `knob` is where the table begins, and the rows of the node count from there.
    fn sweep(&mut self, knob: &str, table: &str, sweep: Sweep) -> Result<(), String> {
        self.put(knob, json!(sweep.start))?;
        let (rows, back) = (sweep.table.rows, sweep.table.back);
        if rows.is_empty() {
            return Ok(());
        }
        self.put(&format!("{table}_rows"), json!(rows.len()))?;
        self.put(&format!("{table}_loop"), json!(back))?;
        let row = &table[..1];
        for (i, (to, frames)) in rows.into_iter().enumerate() {
            let key = |what: &str| format!("{row}{}_{what}", i + 1);
            self.put_unless(key("to"), (to - sweep.start).into(), 0)?;
            self.put_unless(key("frames"), frames.into(), 0)?;
        }
        Ok(())
    }

    /// The second or the third oscillator: what it does and how far it is from the first.
    fn oscillator(&mut self, osc: &str, text: &str) -> Result<(), String> {
        let mut words = text.split_whitespace();
        let role = match words.next() {
            Some("off") | None => 0,
            Some("with") => 1,
            Some("drives") => 3,
            Some(name) => {
                self.put(&format!("{osc}_wave"), json!(text::wave(name)?))?;
                2
            }
        };
        self.put(osc, json!(role))?;
        for word in words {
            let number = |text: &str| text.parse::<i64>().map_err(|_| format!("'{word}'?"));
            let (key, value) = match word.chars().next() {
                Some('~') => ("steps", number(&word[1..])?),
                Some('%') => ("pulse", number(&word[1..])?),
                _ => ("semi", number(word)?),
            };
            self.put(&format!("{osc}_{key}"), json!(value))?;
        }
        Ok(())
    }

    fn vibrato(&mut self, list: &[Value]) -> Result<(), String> {
        if list.len() > 3 {
            return Err("'vibrato' is a depth, frames each way, and frames before it".into());
        }
        let keys = ["vibrato", "vibrato_frames", "vibrato_delay"];
        let mut all = keys.into_iter().zip(list);
        all.try_for_each(|(key, value)| self.put(key, value.clone()))
    }
}

pub(super) fn program(voice: &Value) -> Result<Map<String, Value>, String> {
    let voice = voice
        .as_object()
        .ok_or("a voice is an object of settings")?;
    let mut node = Settings { set: Vec::new() };
    let mut entry = Map::new();
    entry.insert("patch".into(), json!("sid"));
    entry.insert("polyphony".into(), json!(VOICES));
    entry.insert("dynamics".into(), json!(DYNAMICS));
    for (key, value) in voice {
        let at = |e: String| format!("{key}: {e}");
        match (key.as_str(), value) {
            ("lost", Value::Array(_)) => Ok(()),
            ("patch", Value::String(_)) => Ok(_ = entry.insert(key.clone(), value.clone())),
            ("adsr", Value::Array(four)) if four.len() == 4 => {
                let keys = ["attack", "decay", "sustain", "release"];
                let mut all = keys.into_iter().zip(four);
                all.try_for_each(|(key, value)| node.put(key, value.clone()))
            }
            ("first", Value::String(name)) => {
                let byte = text::wave(name).map_err(at)?;
                // (A first frame of nothing but the low bits is what they are.)
                let byte = if byte >= 0xE0 { byte & 0x0F } else { byte };
                node.put("first", json!(byte))
            }
            ("wave", Value::String(rows)) => node.waves(rows),
            ("pulse", _) => text::sweep(value).and_then(|s| node.sweep("pulse", "pulse", s)),
            ("cutoff", _) => text::sweep(value).and_then(|s| node.sweep("cutoff", "filter", s)),
            ("osc2" | "osc3", Value::String(text)) => node.oscillator(key, text),
            ("vibrato", Value::Array(list)) => node.vibrato(list),
            (key, _) if PLAYING.contains(&key) => {
                Ok(_ = entry.insert(key.to_string(), value.clone()))
            }
            (key, _) => node.put(key, value.clone()),
        }
        .map_err(at)?;
    }
    entry.insert("set".into(), Value::Array(node.set));
    Ok(entry)
}
