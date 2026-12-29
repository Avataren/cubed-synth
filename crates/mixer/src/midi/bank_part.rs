//! One sound of the General MIDI bank without the rest of it: its entry and the patches that
//! names, read as a bank of their own. Reading the whole bank takes some 50 ms in a browser,
//! which a page that puts one instrument into a song would show as a frame that is late.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::value::RawValue;
use serde_json::{json, Map, Value};

use cubed_midi::sequence::PatchUse;

use super::bank::{MidiBank, Settings};

pub(super) type Text = &'static RawValue;

/// Where everything is in the bank's text. Nothing of it is read yet.
struct Entries {
    patches: HashMap<String, Text>,
    /// With the number of each.
    programs: Vec<(u64, Text)>,
    kits: Vec<(u64, Text)>,
    /// The bank without any of these.
    around: String,
}

fn entries() -> Option<&'static Entries> {
    static ENTRIES: OnceLock<Option<Entries>> = OnceLock::new();
    ENTRIES.get_or_init(|| find().ok()).as_ref()
}

fn find() -> serde_json::Result<Entries> {
    type Fields = HashMap<String, Text>;
    let mut root: Fields = serde_json::from_str(MidiBank::GENERAL_MIDI)?;
    let mut text = |key| root.remove(key).map_or("null", RawValue::get);
    let numbered = |list: &'static str| -> serde_json::Result<Vec<(u64, Text)>> {
        let list: Vec<Text> = serde_json::from_str(list)?;
        let number = |entry: Text| {
            let fields: Fields = serde_json::from_str(entry.get())?;
            let program = fields.get("program").map_or("0", |n| n.get());
            Ok((serde_json::from_str(program)?, entry))
        };
        list.into_iter().map(number).collect()
    };
    let patches = serde_json::from_str(text("patches"))?;
    let programs = numbered(text("programs"))?;
    let kits = numbered(text("kits"))?;
    Ok(Entries {
        patches,
        programs,
        kits,
        around: serde_json::to_string(&root)?,
    })
}

impl Entries {
    /// A bank of these programs and kits, and the patches they name.
    fn bank(&self, programs: Vec<Value>, kits: Vec<Value>) -> Option<MidiBank> {
        with_patches(&self.patches, "", programs, kits).ok()
    }
}

/// A bank of programs and kits, with those of these patches that they name.
pub(super) fn with_patches(
    all: &HashMap<String, Text>,
    name: &str,
    programs: Vec<Value>,
    kits: Vec<Value>,
) -> Result<MidiBank, String> {
    let drums = kits.iter().filter_map(|k| k["keys"].as_array()).flatten();
    let mut patches = Map::new();
    for user in programs.iter().chain(drums) {
        // What names no patch, or one that is not there, the bank says.
        let Some((name, text)) = user["patch"].as_str().and_then(|n| all.get_key_value(n)) else {
            continue;
        };
        if !patches.contains_key(name) {
            let patch = read(text).ok_or_else(|| format!("patch '{name}' is not JSON"))?;
            patches.insert(name.clone(), patch);
        }
    }
    MidiBank::read(&json!({"name": name, "patches": patches, "programs": programs, "kits": kits}))
}

/// How the bank sets up the synth around its patches.
pub(super) fn settings() -> Option<Settings> {
    if let Some(whole) = MidiBank::general_midi_if_read() {
        return Some(whole.settings().clone());
    }
    let mut around: Value = serde_json::from_str(&entries()?.around).ok()?;
    around["patches"] = json!({});
    Some(MidiBank::read(&around).ok()?.settings().clone())
}

fn read(text: Text) -> Option<Value> {
    serde_json::from_str(text.get()).ok()
}

/// What a song needs of a bank, by the numbers of the programs and the kits.
pub(super) struct Needed {
    programs: u128,
    kits: u128,
    /// The drums, of any kit.
    keys: u128,
}

impl Needed {
    pub fn all() -> Needed {
        Needed {
            programs: u128::MAX,
            kits: u128::MAX,
            keys: u128::MAX,
        }
    }

    pub fn by(sounds: &[PatchUse]) -> Needed {
        let one = |sound: &PatchUse| 1u128 << (sound.program & 0x7F);
        let (drums, melodic): (Vec<_>, Vec<_>) = sounds.iter().partition(|sound| sound.drums);
        Needed {
            programs: melodic.into_iter().fold(0, |all, sound| all | one(sound)),
            kits: drums.iter().fold(0, |all, sound| all | one(sound)),
            keys: drums.iter().fold(0, |all, sound| all | sound.keys),
        }
    }

    pub fn program(&self, number: u64) -> bool {
        number < 128 && self.programs >> number & 1 == 1
    }

    pub fn key(&self, number: u64) -> bool {
        number < 128 && self.keys >> number & 1 == 1
    }

    /// Whether a kit is needed. The first one is what plays a kit that is not there, and most of
    /// the others are made from it.
    pub fn kit(&self, number: u64) -> bool {
        self.kits != 0 && (number == 0 || number < 128 && self.kits >> number & 1 == 1)
    }
}

/// Our bank with no more in it than a song needs.
pub(super) fn needed(by: &Needed) -> Option<MidiBank> {
    let all = entries()?;
    let programs = all.programs.iter().filter(|(n, _)| by.program(*n));
    let kits = all.kits.iter().filter(|(n, _)| by.kit(*n));
    let programs = programs.filter_map(|(_, text)| read(text)).collect();
    let mut bank = all.bank(programs, kits.filter_map(|(_, text)| read(text)).collect())?;
    bank.set_settings(settings()?);
    Some(bank)
}

/// The sounds with a program number, of every bank.
pub(super) fn programs(program: u8) -> Option<MidiBank> {
    let all = entries()?;
    let ours = all.programs.iter().filter(|(n, _)| *n == program as u64);
    all.bank(ours.filter_map(|(_, text)| read(text)).collect(), vec![])
}

/// A drum kit, and the one it is made from.
pub(super) fn kit(program: u8) -> Option<MidiBank> {
    let all = entries()?;
    let one = |program: u64| all.kits.iter().find(|(n, _)| *n == program);
    let kit = read(one(program as u64)?.1)?;
    let base = kit["base"].as_u64().and_then(one);
    let mut kits: Vec<Value> = base.and_then(|(_, text)| read(text)).into_iter().collect();
    kits.push(kit);
    all.bank(vec![], kits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sound_read_alone_is_the_one_of_the_whole_bank() {
        let whole = MidiBank::general_midi();
        for program in whole.programs() {
            let part = programs(program.program).unwrap();
            let same = part.programs().iter().find(|p| p.banks == program.banks);
            assert_eq!(part.song_patch(same.unwrap()), whole.song_patch(program));
        }
        for kit in whole.kits() {
            let part = super::kit(kit.program).unwrap();
            let same = part.kits().iter().find(|k| k.program == kit.program);
            let same = same.unwrap();
            assert_eq!(part.kit_patch(same), whole.kit_patch(kit));
            for key in 0..128 {
                assert_eq!(part.drum_patch(same, key), whole.drum_patch(kit, key));
            }
        }
        assert!(super::kit(1).is_none());
        assert!((0..128).all(|n| programs(n).is_some()));
    }
}
