//! The classic synthesizers: each is played from the settings of the instrument itself, as the
//! DX7 is (`dx7.rs`), and has a folder here with a [`Classic`] in it.
//!
//! | file of a folder | |
//! |---|---|
//! | `mod.rs` | the [`Classic`]: how a voice in the instrument's numbers becomes a program, and what reads its files |
//! | `sounds.json` | its own sounds, and its drum kits |
//! | `patches.json` | the patches that play them, by name. Written by the example `classics` |
//! | `table.rs` | the sounds by name, so that a list of them reads neither. Written by a test |
//!
//! `sounds.json` is `{"sounds": [..], "kits": [..]}`. A sound has
//!
//! | key | |
//! |---|---|
//! | `id` | short, in small letters, digits and dashes: with the source before it, what [`preset_json`](super::preset_json) takes. It stays when the name changes |
//! | `name`, `category` | as a person reads them; a list has the category as a heading |
//! | `note` | the key that shows it best, 60 if it is left out |
//! | `tags` | more words to find it by |
//! | `voice` | the sound in the instrument's numbers, in whatever form [`Classic::program`] reads |
//! | `db` | how much louder it is made, 0 if it is left out |
//! | `arpeggio` | an arpeggiator plays it: its settings, over those it has by itself. The patch is then the one of the voice's name and `-arpeggio` |
//!
//! and any key of a program of a [`MidiBank`] (`patch`, `set`, `mono`, `glide`, `polyphony`, ..),
//! which goes over what the voice says. So a sound without a `voice` names a patch and what it
//! changes of it. A kit is one of a bank's `kits`; its drums may have `voice` and `db` too.

mod cz101;
mod juno106;
mod opl;
mod prophet5;
mod sid;
mod tb303;
#[cfg(test)]
mod tests;
mod tr808;
mod tx81z;
mod voice_file;

use std::collections::HashMap;

use serde_json::{json, Map, Value};

use super::presets::{KitRow, PresetSource};
use super::{bank_part, dx7_bank, Dx7Voice, MidiBank};

pub use voice_file::{FileSound, VoiceFile};

/// What a classic synth has to say of itself.
pub(super) struct Classic {
    /// Its name in an id, and the one a person reads, are the source's.
    pub source: PresetSource,
    /// Its sounds are in the lists that people see.
    pub ready: bool,
    /// Lower-case words that find any of its sounds.
    pub tags: &'static [&'static str],
    /// The text of `patches.json`: patches by name, as a bank has them.
    pub patches: &'static str,
    /// The text of `sounds.json`.
    pub sounds: &'static str,
    /// `table.rs`.
    pub rows: &'static [SoundRow],
    pub kits: &'static [KitRow],
    /// What a voice is as a program of a bank: `patch`, `set`, and how it is played
    /// (`polyphony`, `mono`, `glide`, ..). Of a drum's voice, the same for a key of a kit.
    pub program: fn(&Value) -> Result<Map<String, Value>, String>,
    /// The voices in a file that the instrument, or a librarian for it, wrote. A file that is
    /// not this instrument's has none; the error is for one that is, but damaged.
    pub read: fn(&[u8]) -> Result<Vec<Voice>, String>,
}

/// A sound in a file of an instrument.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Voice {
    pub name: String,
    /// As in `sounds.json`.
    pub voice: Value,
}

/// A row of a `table.rs`.
pub(super) struct SoundRow {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub note: u8,
    pub held: bool,
    /// The macros that do something, a bit each.
    pub macros: u8,
    pub tags: &'static [&'static str],
}

/// All of them, in the order of [`PresetSource::ALL`].
pub(super) const ALL: [&Classic; 8] = [
    &juno106::JUNO106,
    &tr808::TR808,
    &tb303::TB303,
    &cz101::CZ101,
    &prophet5::PROPHET5,
    &tx81z::TX81Z,
    &sid::SID,
    &opl::OPL,
];

/// The one whose sounds these are.
pub(super) fn of(source: PresetSource) -> Option<&'static Classic> {
    ALL.into_iter().find(|c| c.source == source)
}

/// The own sounds of a classic synth as a bank, a program each in the order of its list (from
/// the 129th on in bank 1), and its drum kits. `None` for a name that is none of them.
pub fn classic_bank(name: &str) -> Option<Result<MidiBank, String>> {
    Some(of(PresetSource::from_name(name)?)?.bank())
}

/// The voices of a file as an instrument sends them (a DX7's `.syx`, and the format of each
/// classic synth here that has one): a bank whose program 0 is the first of them. What an
/// instrument reads is known by what is in the file, not by its name.
pub fn voice_bank(name: &str, file: &[u8]) -> Result<MidiBank, String> {
    bank_of_file(&ALL, name, file)
}

fn bank_of_file(classics: &[&Classic], name: &str, file: &[u8]) -> Result<MidiBank, String> {
    for classic in classics {
        let voices = (classic.read)(file)?;
        if !voices.is_empty() {
            return classic.bank_of_voices(name, &voices);
        }
    }
    dx7_bank(name, &Dx7Voice::read(file)?, &[])
}

/// The keys of a sound that are not for the bank.
const OF_A_SOUND: [&str; 7] = ["id", "category", "note", "tags", "voice", "db", "arpeggio"];
const OF_A_DRUM: [&str; 2] = ["voice", "db"];

impl Classic {
    /// The sounds or the kits of `sounds.json`.
    pub fn listed(&self, key: &str) -> Result<Vec<Value>, String> {
        let at = |e: String| format!("{}/sounds.json: {e}", self.source.name());
        let mut all: Value = serde_json::from_str(self.sounds).map_err(|e| at(e.to_string()))?;
        match all[key].take() {
            Value::Array(list) => Ok(list),
            _ => Err(at(format!("'{key}' is no list"))),
        }
    }

    /// A sound or a drum as a bank has it: what its voice says, and over that what it says
    /// itself, but for the keys that are `ours`.
    fn entry(&self, sound: &Value, ours: &[&str]) -> Result<Map<String, Value>, String> {
        let at = |e: &str| format!("{} {}: {e}", self.source.name(), sound["name"]);
        let said = sound.as_object().ok_or_else(|| at("it is no object"))?;
        let mut entry = match said.get("voice") {
            Some(voice) => (self.program)(voice).map_err(|e| at(&e))?,
            None => Map::new(),
        };
        let theirs = said.iter().filter(|(key, _)| !ours.contains(&key.as_str()));
        entry.extend(theirs.map(|(key, value)| (key.clone(), value.clone())));
        if let Some(db) = said.get("db") {
            let db = db.as_f64().ok_or_else(|| at("'db' is a number"))?;
            let gain = entry.get("gain").and_then(Value::as_f64).unwrap_or(1.0);
            entry.insert("gain".into(), json!(gain * 10f64.powf(db / 20.0)));
        }
        if let Some(arpeggio) = said.get("arpeggio") {
            let settings = arpeggio.as_object();
            let settings = settings.ok_or_else(|| at("'arpeggio' is an object"))?;
            let patch = entry.get("patch").and_then(Value::as_str);
            let patch = patch.ok_or_else(|| at("an arpeggio needs a voice"))?;
            entry.insert("patch".into(), json!(format!("{patch}-arpeggio")));
            let set = entry.entry("set").or_insert_with(|| json!([]));
            let set = set.as_array_mut().ok_or_else(|| at("'set' is a list"))?;
            set.extend((settings.iter()).map(|(key, to)| json!(["Arpeggiator", key, to])));
        }
        Ok(entry)
    }

    /// A sound of the list as a program of a bank.
    pub fn sound_entry(&self, sound: &Value) -> Result<Map<String, Value>, String> {
        self.entry(sound, &OF_A_SOUND)
    }

    /// Kits of the list as a bank has them.
    pub fn kit_entries(&self, kits: Vec<Value>) -> Result<Vec<Value>, String> {
        let kit = |mut kit: Value| {
            for drum in kit["keys"].as_array_mut().into_iter().flatten() {
                *drum = Value::Object(self.entry(drum, &OF_A_DRUM)?);
            }
            Ok(kit)
        };
        kits.into_iter().map(kit).collect()
    }

    /// The patches by name, none of them read.
    pub fn patch_texts(&self) -> Result<HashMap<String, bank_part::Text>, String> {
        serde_json::from_str(self.patches)
            .map_err(|e| format!("{}/patches.json: {e}", self.source.name()))
    }

    /// A bank of these sounds, a program each, and kits, with the patches they name.
    fn bank_of(&self, name: &str, sounds: &[Value], kits: Vec<Value>) -> Result<MidiBank, String> {
        let program = |(i, sound): (usize, &Value)| {
            let mut entry = self.sound_entry(sound)?;
            if !entry.contains_key("program") {
                entry.insert("program".into(), json!(i % 128));
                entry.insert("bank".into(), json!(i / 128));
            }
            Ok(Value::Object(entry))
        };
        let programs: Result<Vec<Value>, String> = sounds.iter().enumerate().map(program).collect();
        let (patches, kits) = (self.patch_texts()?, self.kit_entries(kits)?);
        bank_part::with_patches(&patches, name, programs?, kits)
    }

    fn bank(&self) -> Result<MidiBank, String> {
        let (sounds, kits) = (self.listed("sounds")?, self.listed("kits")?);
        self.bank_of(self.source.title(), &sounds, kits)
    }

    /// A voice whose file says where a bank of General MIDI has it (its `place`) is that program,
    /// or a drum of the first kit; the others are programs in their order.
    fn bank_of_voices(&self, name: &str, voices: &[Voice]) -> Result<MidiBank, String> {
        let (mut sounds, mut drums) = (Vec::new(), Vec::new());
        for Voice { name, voice } in voices {
            let place = voice.get("place").unwrap_or(&Value::Null);
            let mut sound = json!({ "name": name, "voice": voice });
            for key in ["key", "program", "bank"] {
                if let Some(at) = place.get(key) {
                    sound[key] = at.clone();
                }
            }
            if sound.get("key").is_some() {
                drums.push(sound);
            } else {
                sounds.push(sound);
            }
        }
        let kit = json!({ "program": 0, "name": name, "keys": drums });
        let kits = if drums.is_empty() { vec![] } else { vec![kit] };
        self.bank_of(name, &sounds, kits)
    }

    /// The patch of `<id>`, `kit/<program>` or `kit/<program>/<key>`, for an editor or a slot
    /// of a song; `None` if there is no such sound.
    pub fn patch(&self, id: &str) -> Result<Option<String>, String> {
        let parts: Vec<&str> = id.split('/').collect();
        match parts[..] {
            [id] => self.sound_patch(id),
            ["kit", program] => self.kit_patch(program, None),
            ["kit", program, key] => self.kit_patch(program, Some(key)),
            _ => Ok(None),
        }
    }

    fn sound_patch(&self, id: &str) -> Result<Option<String>, String> {
        let sounds = self.listed("sounds")?;
        let Some(sound) = sounds.iter().find(|s| s["id"] == id) else {
            return Ok(None);
        };
        let bank = self.bank_of("", std::slice::from_ref(sound), Vec::new())?;
        self.own(&bank.song_patch(&bank.programs()[0]), id)
            .map(Some)
    }

    fn kit_patch(&self, program: &str, key: Option<&str>) -> Result<Option<String>, String> {
        let bank = self.bank_of("", &[], self.listed("kits")?)?;
        let number = |text: &str| text.parse::<u8>().ok();
        let kit = bank
            .kits()
            .iter()
            .find(|k| number(program) == Some(k.program));
        let Some(kit) = kit else {
            return Ok(None);
        };
        let Some(key) = key else {
            let id = format!("kit_{program}");
            return self.own(&bank.kit_patch(kit), &id).map(Some);
        };
        match number(key).and_then(|key| bank.drum_patch(kit, key)) {
            Some(patch) => self.own(&patch, &format!("kit_{program}_{key}")).map(Some),
            None => Ok(None),
        }
    }

    /// A patch that a bank made, as one of this synth.
    fn own(&self, patch: &str, id: &str) -> Result<String, String> {
        own(self.source, patch, id)
    }
}

/// A patch that a bank made, as one of a synth's: under an id of its own, and as no program of
/// General MIDI.
fn own(source: PresetSource, patch: &str, id: &str) -> Result<String, String> {
    let mut patch: Value = serde_json::from_str(patch).map_err(|e| e.to_string())?;
    let own = |id: &str| json!(format!("{}_{id}", source.name()));
    patch["metadata"]["id"] = own(id);
    if let Some(Value::Object(playing)) = patch.get_mut("playing") {
        playing.remove("gm");
    }
    if let Some(Value::Object(of_a_kit)) = patch.pointer_mut("/kit/patches") {
        for (name, patch) in of_a_kit {
            patch["metadata"]["id"] = own(name);
        }
    }
    Ok(patch.to_string())
}

// ----- for the synths' readers --------------------------------------------------------------

/// The bytes of a voice that is written in hexadecimal, blanks between them or not.
fn bytes(voice: &Value) -> Result<Vec<u8>, String> {
    let text = voice
        .as_str()
        .ok_or("a voice is a text of hexadecimal digits")?;
    let digits: Option<Vec<u32>> = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_digit(16))
        .collect();
    let digits = digits.filter(|d| d.len() % 2 == 0);
    let digits = digits.ok_or("a voice is a text of hexadecimal digits, two to a byte")?;
    Ok(digits.chunks(2).map(|d| (d[0] << 4 | d[1]) as u8).collect())
}

/// Bytes as [`bytes`] reads them.
fn hexadecimal(bytes: &[u8]) -> Value {
    json!(bytes.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// The system exclusive messages of a file, without the `f0` and the `f7` around them. One
/// that ends early ends where it does.
fn messages(file: &[u8]) -> impl Iterator<Item = &[u8]> {
    let starts = file.split(|b| *b == 0xf0).skip(1);
    starts.map(|m| m.split(|b| *b >= 0x80).next().unwrap_or(m))
}

/// [`Classic::program`] of a synth whose sounds are all patches.
fn no_voices(_: &Value) -> Result<Map<String, Value>, String> {
    Err("this synth has no voices, only patches".into())
}

/// [`Classic::read`] of a synth whose files are not read.
fn reads_none(_: &[u8]) -> Result<Vec<Voice>, String> {
    Ok(Vec::new())
}
