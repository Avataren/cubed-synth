//! Writes the General MIDI bank of the crate, `src/midi/general_midi.json`.
//!
//! cargo run --release -p cubed-mixer --features songs --example gm_bank --
//!     [out.json] [--only family]
//!
//! The sounds are the modules beside this file, one for each group of programs;
//! `patch.rs` is what they are written with. `--only` writes a bank of one module's
//! sounds, to try them without the rest.

mod bass_world;
mod brass;
mod brass_reed;
mod creature;
mod drums;
mod effects;
mod electric;
mod flutes;
mod fretted;
mod keys;
mod organ_guitar;
mod patch;
mod pianos;
mod pipe_perc;
mod plucked;
mod reeds;
mod reeds_own;
mod strings;
mod struck;
mod synth;
mod tuned;
mod voices;

use patch::Patch;
use serde_json::{json, Map, Value};

/// Every module of sounds, by the name `--only` knows it by.
const FAMILIES: &[(&str, fn(&mut Bank))] = &[
    ("pianos", pianos::add),
    ("keys", keys::add),
    ("organ_guitar", organ_guitar::add),
    ("bass_world", bass_world::add),
    ("fretted", fretted::add),
    ("plucked", plucked::add),
    ("strings", strings::add),
    ("brass", brass::add),
    ("brass_reed", brass_reed::add),
    ("flutes", flutes::add),
    ("pipe_perc", pipe_perc::add),
    ("struck", struck::add),
    ("reeds", reeds::add),
    ("synth", synth::add),
    ("voices", voices::add),
    ("effects", effects::add),
    ("creature", creature::add),
    ("drums", drums::add),
];

/// What each program's level is changed by in the mix, in dB, its variations with it.
///
/// Measured, not played by ear: every program is as loud as the same notes are on a Roland
/// SC-55, the module most General MIDI files were written on, and then corrected by what
/// 73 whole songs still said. Three things were changed after listening: the tubular bells
/// are 10 dB under it, and what plays the tune over a full song (flute, piccolo, English
/// horn) is 1.5 to 2.5 dB over it.
#[rustfmt::skip]
const BALANCE: [f64; 128] = [
    -5.1, -6.7, -2.0, -4.8, -0.7, -7.4, -7.4, -3.7, // 0
    -0.3, -4.4, -8.4, 1.6, -4.4, -8.6, -8.9, -3.0, // 8
    0.8, -1.8, -1.3, 1.4, 2.9, 1.0, 5.0, -0.4, // 16
    2.4, -3.3, 2.0, -9.0, 2.9, -10.1, -11.8, -3.7, // 24
    -3.6, 4.0, 2.0, -5.3, -9.2, -1.3, -5.5, -2.0, // 32
    4.8, 6.9, 8.1, 3.7, 7.6, -5.0, -3.4, 4.4, // 40
    5.2, 1.5, 8.3, 1.5, 6.1, 6.1, 9.0, -8.3, // 48
    -0.3, 1.3, -0.7, -1.2, 2.4, 4.4, 13.0, 7.5, // 56
    4.2, 5.1, 0.5, 1.0, 5.1, 6.1, 4.1, 7.0, // 64
    6.9, 6.7, 5.6, 6.2, 4.4, 5.1, 6.0, 9.3, // 72
    7.4, 6.0, 8.8, 0.3, 4.4, 7.2, 6.9, 7.6, // 80
    7.8, 7.3, 8.5, 5.7, -1.4, 3.8, 7.2, -0.4, // 88
    5.8, 6.5, 0.0, -1.9, 5.5, 7.9, -0.4, 3.3, // 96
    1.4, -1.8, -4.0, -2.1, 3.1, -4.4, 6.8, 4.3, // 104
    11.2, -2.0, 1.0, 3.1, 6.4, 10.8, 5.2, 1.1, // 112
    -4.8, -10.1, -1.3, -0.2, -4.8, -14.6, -19.6, 2.0, // 120
];

/// What is left of each program's `reverb` (its variations' too).
///
/// Files ask for a lot of it: half the notes of the songs measured send 120 or more of 127.
/// At that, ours was as loud as the instruments themselves, and the same notes on the Roland
/// 5 to 13 dB drier where one player plays; sections and choirs are as wet there as here.
/// These go half of the way, in dB, which is what sounded best; `BALANCE` has made up for
/// what they take of the level.
#[rustfmt::skip]
const ROOM: [f64; 128] = [
    0.7, 0.5, 0.6, 0.45, 0.6, 0.65, 0.8, 0.71, // 0
    0.46, 0.62, 0.67, 0.5, 0.5, 0.5, 0.83, 0.5, // 8
    0.7, 0.65, 0.65, 0.47, 0.7, 0.45, 0.7, 0.45, // 16
    0.5, 0.5, 0.45, 0.5, 0.65, 0.75, 0.55, 0.75, // 24
    1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, // 32
    0.6, 0.6, 0.55, 0.55, 1.0, 0.58, 0.58, 0.6, // 40
    1.0, 1.0, 0.71, 1.0, 0.46, 1.0, 1.0, 1.0, // 48
    0.5, 0.7, 0.71, 0.7, 0.62, 1.0, 0.7, 0.85, // 56
    0.5, 0.55, 0.5, 0.65, 0.7, 0.7, 0.45, 0.7, // 64
    0.62, 0.67, 0.42, 0.62, 0.62, 0.58, 0.62, 0.58, // 72
    0.67, 0.72, 0.65, 0.72, 0.56, 0.64, 0.78, 1.0, // 80
    0.58, 0.71, 0.62, 0.5, 1.0, 0.58, 0.71, 1.0, // 88
    0.62, 0.75, 0.62, 0.62, 0.62, 0.46, 0.7, 0.62, // 96
    0.55, 0.65, 0.7, 0.5, 0.65, 0.65, 0.5, 0.5, // 104
    0.6, 0.65, 0.75, 0.65, 1.0, 0.65, 0.8, 0.7, // 112
    0.75, 0.7, 0.81, 0.73, 0.6, 1.0, 0.62, 0.7, // 120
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
        let reverb = entry["reverb"].as_f64().unwrap_or(1.0) * ROOM[number as usize];
        entry["reverb"] = json!((reverb * 1e2).round() / 1e2);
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

/// What plays the voices of a DX7 (`src/midi/dx7.rs`): the node, whose settings a voice has all
/// of, and the brightness of a channel on how deep its operators bend each other.
fn dx7() -> Patch {
    let mut p = Patch::new("dx7");
    // Loud inside, and as much softer after it (`INSIDE` in `dx7.rs`): a voice is over when it
    // falls below a fixed level, and a DX7's releases are heard for longer than that.
    let fm = p.add("fm6", "DX7", json!({ "gain": 1.0 }));
    let depth = cubed_dsp::PortId::ParamMod1;
    p.knob(patch::knob::BRIGHTNESS, &fm, depth, patch::By::Times, 2.0);
    p.out(&fm, 4.0);
    p
}

fn text_of(patch: Value) -> String {
    format!("{patch}\n")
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
    if only.is_none() && out.is_none() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/midi/dx7/patch.json");
        let patch = text_of(dx7().json());
        std::fs::write(path, patch).unwrap_or_else(|e| panic!("{path}: {e}"));
    }
    cubed_mixer::midi::MidiBank::parse(&text).unwrap_or_else(|e| panic!("{e}"));
    let own = concat!(env!("CARGO_MANIFEST_DIR"), "/src/midi/general_midi.json");
    let out = out.unwrap_or_else(|| own.into());
    std::fs::write(&out, &text).unwrap_or_else(|e| panic!("{out}: {e}"));
    println!("wrote {out}, {} KB", text.len() / 1024);
}
