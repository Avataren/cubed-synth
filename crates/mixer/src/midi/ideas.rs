//! Ideas for the General MIDI sounds, each of which can be on or off: to compare a sound with
//! what it might become, in whole songs, before one of the two is chosen.
//!
//! An idea is a file of the folder `ideas`: what it lays over `general_midi.json`.
//!
//! ```json
//! {"programs": [{"where": {"program": [73], "patch": "flute"}, "set": [["Pipe", "follow", 1]]}],
//!  "kits": [{"where": {"kit": [0], "key": [41, 43], "patch": "drum_skins"}, "set": [["Skins", "bend", 3.5]]}]}
//! ```
//!
//! `where` says which programs, or which keys of which kits; what it leaves out may be anything
//! (`bank` is the most significant byte). A row of `set` goes over the one for the same parameter, and any other key
//! over the entry's own. An idea that finds nothing to change is an error.
//!
//! With none in use the bank is the file as it is.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use serde_json::{Map, Value};

use super::MidiBank;

/// Something the General MIDI sounds might have.
#[derive(Clone, Copy, Debug)]
pub struct Idea {
    /// Short, in small letters: it stays when the name changes.
    pub id: &'static str,
    /// As a person reads it.
    pub name: &'static str,
    json: &'static str,
}

/// All of them. An idea's bit in [`use_ideas`] is its place here.
pub const IDEAS: &[Idea] = &[
    Idea {
        id: "toms",
        name: "Toms that fall further",
        json: include_str!("ideas/toms.json"),
    },
    Idea {
        id: "slides",
        name: "Slide noise that follows the finger",
        json: include_str!("ideas/slides.json"),
    },
    Idea {
        id: "pedal",
        name: "A fuller piano pedal",
        json: include_str!("ideas/pedal.json"),
    },
    Idea {
        id: "rhodes",
        name: "An electric piano that growls",
        json: include_str!("ideas/rhodes.json"),
    },
    Idea {
        id: "pop",
        name: "A pop that hits every fret",
        json: include_str!("ideas/pop.json"),
    },
    Idea {
        id: "slap",
        name: "A slap that hits every fret",
        json: include_str!("ideas/slap.json"),
    },
    Idea {
        id: "lines",
        name: "Winds that join their notes",
        json: include_str!("ideas/lines.json"),
    },
    Idea {
        id: "bow",
        name: "A bow arm that moves",
        json: include_str!("ideas/bow.json"),
    },
];

static IN_USE: AtomicU32 = AtomicU32::new(0);

/// Which ideas [`MidiBank::general_midi`] has from now on, a bit each. A synth that is there
/// already keeps the sounds it was built with.
pub fn use_ideas(ideas: u32) {
    IN_USE.store(ideas & all(), Ordering::Relaxed);
}

/// The ideas in use, a bit each.
pub fn ideas_in_use() -> u32 {
    IN_USE.load(Ordering::Relaxed)
}

/// The bits of ideas by name, with commas between them; `all` is every one.
pub fn ideas_by_name(names: &str) -> Result<u32, String> {
    let mut found = 0;
    for name in names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        found |= match IDEAS.iter().position(|idea| idea.id == name) {
            Some(at) => 1 << at,
            None if name == "all" => all(),
            None => {
                let known: Vec<&str> = IDEAS.iter().map(|idea| idea.id).collect();
                return Err(format!("no idea '{name}'; there are {}", known.join(", ")));
            }
        };
    }
    Ok(found)
}

const fn all() -> u32 {
    (1 << IDEAS.len()) - 1
}

/// The General MIDI bank with some ideas, read once for each choice of them.
pub(super) fn bank_with(ideas: u32) -> &'static MidiBank {
    static BANKS: [OnceLock<MidiBank>; 1 << IDEAS.len()] =
        [const { OnceLock::new() }; 1 << IDEAS.len()];
    let ideas = ideas & all();
    BANKS[ideas as usize].get_or_init(|| {
        let mut bank = serde_json::from_str(MidiBank::GENERAL_MIDI).expect("a tested bank");
        for (at, idea) in IDEAS.iter().enumerate() {
            if ideas >> at & 1 == 1 {
                lay_over(&mut bank, idea.json).expect("ideas are tested");
            }
        }
        MidiBank::read(&bank).expect("ideas are tested")
    })
}

/// Changes a bank's JSON by what an idea says.
fn lay_over(bank: &mut Value, idea: &str) -> Result<(), String> {
    let idea: Value = serde_json::from_str(idea).map_err(|e| format!("not JSON: {e}"))?;
    let rows = |key: &str| idea[key].as_array().cloned().unwrap_or_default();
    for row in rows("programs") {
        let mut found = 0;
        for entry in bank["programs"].as_array_mut().ok_or("no programs")? {
            let at = &row["where"];
            // A bank is a number, or both of its bytes.
            let bank = entry
                .get("bank")
                .map_or(Value::from(0), |bank| bank.get(0).unwrap_or(bank).clone());
            if allows(&at["program"], &entry["program"])
                && allows(&at["bank"], &bank)
                && allows(&at["patch"], &entry["patch"])
            {
                change(entry, &row)?;
                found += 1;
            }
        }
        if found == 0 {
            return Err(format!("no program is {}", row["where"]));
        }
    }
    for row in rows("kits") {
        let mut found = 0;
        for kit in bank["kits"].as_array_mut().ok_or("no kits")? {
            let at = &row["where"];
            if !allows(&at["kit"], &kit["program"]) {
                continue;
            }
            for entry in kit["keys"].as_array_mut().ok_or("a kit without keys")? {
                if allows(&at["key"], &entry["key"]) && allows(&at["patch"], &entry["patch"]) {
                    change(entry, &row)?;
                    found += 1;
                }
            }
        }
        if found == 0 {
            return Err(format!("no drum is {}", row["where"]));
        }
    }
    Ok(())
}

/// Whether a value is the one asked for, or in the list of them; nothing asked for is any.
fn allows(asked: &Value, value: &Value) -> bool {
    match asked {
        Value::Null => true,
        Value::Array(any) => any.contains(value),
        one => one == value,
    }
}

fn change(entry: &mut Value, row: &Value) -> Result<(), String> {
    let entry: &mut Map<String, Value> = entry.as_object_mut().ok_or("an entry is an object")?;
    for (key, value) in row.as_object().ok_or("a row is an object")? {
        match key.as_str() {
            "where" => {}
            "set" => {
                let set = entry
                    .entry("set")
                    .or_insert_with(|| Value::Array(Vec::new()));
                let set = set.as_array_mut().ok_or("'set' is a list")?;
                for new in value.as_array().ok_or("'set' is a list")? {
                    set.retain(|old| old[0] != new[0] || old[1] != new[1]);
                    set.push(new.clone());
                }
            }
            _ => {
                entry.insert(key.clone(), value.clone());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each finds something to change, alone and all together, and the bank can still be read.
    #[test]
    fn every_idea_fits_the_bank() {
        for (at, idea) in IDEAS.iter().enumerate() {
            let mut bank = serde_json::from_str(MidiBank::GENERAL_MIDI).unwrap();
            let before: Value = bank;
            bank = before.clone();
            lay_over(&mut bank, idea.json).unwrap_or_else(|e| panic!("{}: {e}", idea.id));
            assert_ne!(before, bank, "{} changes nothing", idea.id);
            MidiBank::read(&bank).unwrap_or_else(|e| panic!("{}: {e}", idea.id));
            assert_eq!(ideas_by_name(idea.id), Ok(1 << at));
        }
        assert_eq!(ideas_by_name("all"), Ok(all()));
        assert!(ideas_by_name("no such thing").is_err());
        assert_eq!(
            bank_with(all()).programs().len(),
            bank_with(0).programs().len()
        );
    }

    #[test]
    fn a_row_goes_over_the_one_for_the_same_parameter() {
        let mut entry = serde_json::json!({"key": 41, "gain": 1.0, "set": [["Skins", "bend", 2], ["Skins", "air", 0.1]]});
        let row = serde_json::json!({"where": {}, "gain": 2.0, "set": [["Skins", "bend", 3.5]]});
        change(&mut entry, &row).unwrap();
        assert_eq!(
            entry,
            serde_json::json!({"key": 41, "gain": 2.0, "set": [["Skins", "air", 0.1], ["Skins", "bend", 3.5]]})
        );
    }
}
