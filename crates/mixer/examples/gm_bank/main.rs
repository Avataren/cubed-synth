//! Writes the General MIDI bank of the crate, `src/midi/general_midi.json`.
//!
//! cargo run --release -p cubed-mixer --features songs --example gm_bank --
//!     [out.json] [--only family]
//!
//! The sounds are the modules beside this file, one for each group of programs;
//! `patch.rs` is what they are written with. `--only` writes a bank of one module's
//! sounds, to try them without the rest.

mod bass_world;
mod brass_reed;
mod drums;
mod effects;
mod keys;
mod organ_guitar;
mod patch;
mod pipe_perc;
mod strings;
mod synth;
mod tuned;

use patch::Patch;
use serde_json::{json, Map, Value};

/// Every module of sounds, by the name `--only` knows it by.
const FAMILIES: &[(&str, fn(&mut Bank))] = &[
    ("keys", keys::add),
    ("organ_guitar", organ_guitar::add),
    ("bass_world", bass_world::add),
    ("strings", strings::add),
    ("brass_reed", brass_reed::add),
    ("pipe_perc", pipe_perc::add),
    ("synth", synth::add),
    ("effects", effects::add),
    ("drums", drums::add),
];

/// What each program's level is changed by in the mix, in dB, its variations with it.
///
/// Measured, not played by ear: every program is as loud as the same notes are on a Roland
/// SC-55, the module most General MIDI files were written on, and then corrected by what
/// 73 whole songs still said. Three things were changed after listening: the tubular bells
/// are 3 dB under it, and what plays the tune over a full song (flute, piccolo, English
/// horn) is 1.5 to 2.5 dB over it.
#[rustfmt::skip]
const BALANCE: [f64; 128] = [
    -5.9, -7.9, -3.3, -6.7, -1.8, -8.4, -8.0, -4.1, // 0
    -2.1, -5.6, -10.0, 0.3, -5.8, -10.0, -1.9, -4.4, // 8
    0.1, -3.0, -2.4, -1.5, 2.0, -0.7, 4.0, -1.8, // 16
    1.0, -4.6, 0.6, -10.4, 1.9, -11.0, -13.0, -4.5, // 24
    -3.6, 4.0, 2.0, -5.3, -9.2, -1.3, -5.5, -2.0, // 32
    3.6, 5.8, 6.8, 3.2, 7.6, -6.7, -4.2, 3.2, // 40
    5.2, 1.5, 7.0, 1.5, 3.6, 6.1, 9.0, -8.3, // 48
    -1.9, 0.3, -0.8, -2.2, 1.0, 4.4, 12.0, 7.0, // 56
    2.8, 3.8, -1.0, -0.1, 4.1, 5.1, 2.2, 6.1, // 64
    5.6, 5.4, 3.1, 4.8, 3.0, 3.5, 5.5, 7.9, // 72
    6.6, 5.3, 7.8, 0.3, 3.3, 5.7, 6.3, 7.6, // 80
    6.0, 6.0, 7.0, 4.1, -1.4, 2.0, 5.9, -0.4, // 88
    4.5, 5.5, -1.3, -3.4, 4.1, 6.4, -1.2, 1.9, // 96
    0.1, -2.9, -5.0, -3.6, 2.1, -5.5, 5.5, 2.8, // 104
    10.4, -3.1, 0.2, 2.1, 6.4, 9.8, 4.5, 0.5, // 112
    -5.6, -11.0, -1.8, -1.1, -5.9, -14.6, -21.0, 1.2, // 120
];

/// The bank while it is written.
#[derive(Default)]
pub struct Bank {
    patches: Map<String, Value>,
    programs: Vec<Value>,
    kits: Vec<Value>,
}

#[allow(dead_code)]
impl Bank {
    /// Adds a patch; its name is what programs and drums call it.
    pub fn patch(&mut self, patch: Patch) -> String {
        let name = patch.name().to_string();
        let taken = self.patches.insert(name.clone(), patch.json());
        assert!(taken.is_none(), "two patches are called {name}");
        name
    }

    /// Adds a program: the entry of the bank's `programs` as it is (see the
    /// README's table).
    pub fn program(&mut self, mut entry: Value) {
        let number = entry["program"].as_u64().expect("a program's number");
        let gain = entry["gain"].as_f64().unwrap_or(1.0);
        let gain = gain * 10f64.powf(BALANCE[number as usize] / 20.0);
        entry["gain"] = json!((gain * 1e4).round() / 1e4);
        if entry.get("bank").is_none() {
            tuned::program(number, &mut entry);
        }
        self.programs.push(entry);
    }

    /// Adds a drum kit, its `keys` in it.
    pub fn kit(&mut self, mut entry: Value) {
        tuned::kit(&mut entry);
        self.kits.push(entry);
    }

    fn json(mut self, name: &str) -> Value {
        let number = |v: &Value| v["program"].as_u64();
        self.programs.sort_by_key(number);
        self.kits.sort_by_key(number);
        json!({
            "name": name,
            "level": 1.4,
            // A medium hall whose lows stay out of the way.
            "reverb": {"effect": "space", "level": 1.0, "params": {
                "style": 3, "size": 1.0, "decay": 1.9, "predelay": 14.0, "low_decay": 0.9,
                "high_decay": 0.42, "low_cut": 160.0, "high_cut": 9000.0, "early": 0.4,
            }},
            // Slow and wide, with the bass left alone.
            "chorus": {"effect": "motion", "level": 1.0, "params": {
                "mode": 0, "rate": 0.55, "depth": 0.5, "delay": 7.0,
            }},
            "patches": self.patches,
            "programs": self.programs,
            "kits": self.kits,
        })
    }
}

/// The bank as text, a line for each patch, program and drum.
fn text(bank: &Value) -> String {
    let lines = |list: &Value| {
        let lines: Vec<String> = match list {
            Value::Object(map) => map
                .iter()
                .map(|(k, v)| format!("{}: {v}", json!(k)))
                .collect(),
            Value::Array(list) => list.iter().map(Value::to_string).collect(),
            _ => Vec::new(),
        };
        lines.join(",\n    ")
    };
    let kit = |kit: &Value| {
        let mut head = kit.as_object().expect("a kit").clone();
        let keys = head.remove("keys").unwrap_or_else(|| json!([]));
        let head = Value::Object(head).to_string();
        let head = head.trim_start_matches('{').trim_end_matches('}');
        format!("{{{head}, \"keys\": [\n    {}\n  ]}}", lines(&keys))
    };
    let kits: Vec<String> = bank["kits"]
        .as_array()
        .expect("kits")
        .iter()
        .map(kit)
        .collect();
    let mut out = "{\n".to_string();
    for key in ["name", "level", "reverb", "chorus"] {
        out += &format!("\"{key}\": {},\n", bank[key]);
    }
    out += &format!("\"patches\": {{\n    {}\n}},\n", lines(&bank["patches"]));
    out += &format!("\"programs\": [\n    {}\n],\n", lines(&bank["programs"]));
    out += &format!("\"kits\": [\n  {}\n]\n}}\n", kits.join(",\n  "));
    out
}

/// The bank's file: of every family, or of one alone.
pub fn written(only: Option<&str>) -> String {
    let mut bank = Bank::default();
    for (name, add) in FAMILIES {
        if only.is_none_or(|only| only == *name) {
            add(&mut bank);
        }
    }
    text(&bank.json("General MIDI"))
}

#[allow(dead_code)]
fn main() {
    let mut out = None;
    let mut only = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--only" => only = args.next(),
            _ => out = Some(arg),
        }
    }
    if let Some(name) = &only {
        let known: Vec<&str> = FAMILIES.iter().map(|(name, _)| *name).collect();
        assert!(
            known.contains(&name.as_str()),
            "{name} is none of {known:?}"
        );
        assert!(out.is_some(), "--only needs a file to write to");
    }
    let text = written(only.as_deref());
    cubed_mixer::midi::MidiBank::parse(&text).unwrap_or_else(|e| panic!("{e}"));
    let own = concat!(env!("CARGO_MANIFEST_DIR"), "/src/midi/general_midi.json");
    let out = out.unwrap_or_else(|| own.into());
    std::fs::write(&out, &text).unwrap_or_else(|e| panic!("{out}: {e}"));
    println!("wrote {out}, {} KB", text.len() / 1024);
}
