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

    /// A whole number of these settings, an option by its place, as the node has it if nothing is
    /// said.
    fn get(&self, key: &str) -> i64 {
        let param = catalog::node_spec("sid").and_then(|spec| spec.param(key));
        let Some(param) = param else { return 0 };
        match self.set.iter().find(|s| s[1] == key).map(|s| &s[2]) {
            Some(Value::String(name)) => {
                let at = param.options.iter().position(|o| o == name);
                at.unwrap_or(0) as i64
            }
            Some(value) => value.as_f64().unwrap_or(0.0) as i64,
            None => param.default as i64,
        }
    }

    /// The patch whose knobs suit the voice: what breath can move of it, and whether it goes through
    /// the chip's filter.
    fn patch(&self) -> String {
        const PULSE: i64 = 0x40;
        const SYNC_OR_RING: i64 = 6;
        let rows = 1..=self.get("wave_rows");
        let row = |i: i64, what: &str| self.get(&format!("w{i}_{what}"));
        let waves = |bits: i64| {
            let used = |byte: i64| byte < 0xE0 && byte & 0xF0 != 0 && byte & bits != 0;
            let own = |osc: &str| self.get(osc) == 2 && used(self.get(&format!("{osc}_wave")));
            [
                rows.clone().any(|i| used(row(i, "wave"))),
                own("osc2"),
                own("osc3"),
            ]
        };
        let ring = rows.clone().any(|i| row(i, "wave") & 4 != 0);
        let back = self.get("wave_loop");
        let loops = back > 0 && rows.clone().skip(back as usize).any(|i| row(i, "as") < 2);
        let drum = rows
            .clone()
            .all(|i| row(i, "as") == 1 || row(i, "wave") >= 0x80);
        let breath = if waves(SYNC_OR_RING)[2] || self.get("osc3") == 3 && ring {
            "third"
        } else if waves(PULSE).contains(&true) && !drum {
            "width"
        } else if loops || drum {
            "echo"
        } else {
            "trill"
        };
        let filter = if self.get("filter") > 0 {
            "-filter"
        } else {
            ""
        };
        format!("{breath}{filter}")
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
    entry.insert("polyphony".into(), json!(VOICES));
    entry.insert("dynamics".into(), json!(DYNAMICS));
    for (key, value) in voice {
        let at = |e: String| format!("{key}: {e}");
        match (key.as_str(), value) {
            ("lost", Value::Array(_)) | ("fine", Value::Bool(_)) => Ok(()),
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
    let fine = match voice.get("fine").and_then(Value::as_bool) {
        Some(true) => "-fine",
        _ => "",
    };
    let patch = match entry.get("patch").and_then(Value::as_str) {
        Some(name) => format!("{name}{fine}"),
        None => format!("{}{fine}", node.patch()),
    };
    entry.insert("patch".into(), json!(patch));
    entry.insert("set".into(), Value::Array(node.set));
    Ok(entry)
}
