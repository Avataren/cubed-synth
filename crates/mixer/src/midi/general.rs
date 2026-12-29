//! The sets of sounds a MIDI song can be played on: our own bank, and for each synth of the
//! library the 128 programs of General MIDI on that synth alone, as if it were the sound card.
//!
//! What plays what is in `general/<name>.json`, one file for each synth:
//!
//! ```json
//! {"kit_db": 0, "programs": [
//!     {"program": 0, "of": "3a/9", "db": -2.0},
//!     {"program": 33, "of": "3a/12", "transpose": 24, "db": 1.5}
//! ]}
//! ```
//!
//! | key of a program | |
//! |---|---|
//! | `program` | 0 to 127. One that is left out is played by the nearest of its family, as in any bank |
//! | `of` | the sound of the synth: its `id` in the list of a classic synth, the cartridge and the number of a voice of the DX7 |
//! | `db` | how much louder it is than in the synth's own list. Set so that every program is as loud as ours and a song's mix holds |
//! | `voice` | what is changed of the sound's voice: the settings that are named, or a whole one where a voice is a text |
//! | `set` | settings of nodes, `[node, key, value]`, over those of the voice |
//!
//! and any other key of a program of a [`MidiBank`] (`name`, `transpose`, `mono`, `reverb`, ..).
//! `kit_db` makes the drums louder: the synth's own kits, or the TR-808's for one that has none.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

use cubed_midi::sequence::PatchUse;
use serde_json::{json, Map, Value};

use super::bank_part::Needed;
use super::classics::{self, Classic};
use super::presets::PresetSource;
use super::{bank_part, dx7, MidiBank};

/// What a MIDI song is played on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MidiSet {
    /// Our own sounds: [`MidiBank::general_midi`].
    #[default]
    Studio,
    AdLib,
    Sid,
    Dx7,
    Tx81z,
    Cz101,
    Juno106,
    Prophet5,
}

impl MidiSet {
    /// In the order a list has them.
    pub const ALL: [MidiSet; 8] = [
        MidiSet::Studio,
        MidiSet::AdLib,
        MidiSet::Sid,
        MidiSet::Dx7,
        MidiSet::Tx81z,
        MidiSet::Cz101,
        MidiSet::Juno106,
        MidiSet::Prophet5,
    ];

    /// The library its sounds are from.
    fn source(self) -> PresetSource {
        match self {
            MidiSet::Studio => PresetSource::GeneralMidi,
            MidiSet::AdLib => PresetSource::Opl,
            MidiSet::Sid => PresetSource::Sid,
            MidiSet::Dx7 => PresetSource::Dx7,
            MidiSet::Tx81z => PresetSource::Tx81z,
            MidiSet::Cz101 => PresetSource::Cz101,
            MidiSet::Juno106 => PresetSource::Juno106,
            MidiSet::Prophet5 => PresetSource::Prophet5,
        }
    }

    /// Short, in small letters, for a file or a script: the name of the library.
    pub fn name(self) -> &'static str {
        self.source().name()
    }

    pub fn from_name(name: &str) -> Option<MidiSet> {
        MidiSet::ALL.into_iter().find(|set| set.name() == name)
    }

    /// As a person reads it.
    pub fn title(self) -> &'static str {
        match self {
            MidiSet::Studio => "Studio",
            MidiSet::Sid => "C64 SID",
            set => set.source().title(),
        }
    }

    /// A number that stands for it between programs, 0 for our own sounds.
    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn from_code(code: u8) -> Option<MidiSet> {
        MidiSet::ALL.into_iter().find(|set| set.code() == code)
    }

    /// Its bank. Read when it is first asked for, then shared.
    pub fn bank(self) -> &'static MidiBank {
        let Some(list) = self.list() else {
            return MidiBank::general_midi();
        };
        BANKS[self as usize].get_or_init(|| self.read(list).expect(TESTED))
    }

    /// Its bank, or if nobody has asked for that yet, one with no more in it than what `sounds`
    /// need, which is read in a tenth of the time.
    pub fn bank_for(self, sounds: &[PatchUse]) -> Cow<'static, MidiBank> {
        let needed = Needed::by(sounds);
        let Some(list) = self.list() else {
            let part = || bank_part::needed(&needed).expect(TESTED);
            let whole = MidiBank::general_midi_if_read();
            return whole.map_or_else(|| Cow::Owned(part()), Cow::Borrowed);
        };
        let part = || self.read_list(list, &needed).expect(TESTED);
        let whole = BANKS[self as usize].get();
        whole.map_or_else(|| Cow::Owned(part()), Cow::Borrowed)
    }

    fn list(self) -> Option<&'static str> {
        match self {
            MidiSet::Studio => None,
            MidiSet::AdLib => Some(include_str!("general/opl.json")),
            MidiSet::Sid => Some(include_str!("general/sid.json")),
            MidiSet::Dx7 => Some(include_str!("general/dx7.json")),
            MidiSet::Tx81z => Some(include_str!("general/tx81z.json")),
            MidiSet::Cz101 => Some(include_str!("general/cz101.json")),
            MidiSet::Juno106 => Some(include_str!("general/juno106.json")),
            MidiSet::Prophet5 => Some(include_str!("general/prophet5.json")),
        }
    }

    /// The bank of another list of this synth's sounds, for whoever makes one.
    pub fn read(self, list: &str) -> Result<MidiBank, String> {
        let at = |e: String| format!("general/{}.json: {e}", self.name());
        self.read_list(list, &Needed::all()).map_err(at)
    }

    fn read_list(self, list: &str, needed: &Needed) -> Result<MidiBank, String> {
        let list: Value = serde_json::from_str(list).map_err(|e| e.to_string())?;
        let classic = classics::of(self.source());
        let rows = list["programs"].as_array().ok_or("it has no 'programs'")?;
        let sounds = match classic {
            Some(classic) => classic.listed("sounds")?,
            None => Vec::new(),
        };
        let program = |row: &Value| {
            let named = |e: String| format!("program {}: {e}", row["program"]);
            let made = match classic {
                Some(classic) => of_classic(classic, &sounds, row),
                None => of_dx7(row),
            };
            made.map(Value::Object).map_err(named)
        };
        // (A row without a number is an error, and the bank says so.)
        let wanted = |row: &&Value| row["program"].as_u64().is_none_or(|n| needed.program(n));
        let rows = rows.iter().filter(wanted);
        let programs: Result<Vec<Value>, String> = rows.map(program).collect();

        let own = classic.filter(|classic| !classic.kits.is_empty());
        let drums = own.or(classics::of(PresetSource::Tr808));
        let drums = drums.ok_or("there are no drums")?;
        let mut kits = drums.listed("kits")?;
        kits.retain(|kit| kit["program"].as_u64().is_none_or(|n| needed.kit(n)));
        let louder = list["kit_db"].as_f64().unwrap_or(0.0);
        for keys in kits.iter_mut().filter_map(|kit| kit["keys"].as_array_mut()) {
            keys.retain(|drum| drum["key"].as_u64().is_none_or(|key| needed.key(key)));
            for drum in keys {
                drum["db"] = json!(drum["db"].as_f64().unwrap_or(0.0) + louder);
            }
        }

        let mut patches: HashMap<String, bank_part::Text> = HashMap::new();
        for classic in classic.into_iter().chain([drums]) {
            patches.extend(classic.patch_texts()?);
        }
        if classic.is_none() {
            patches.insert(dx7::PATCH_NAME.into(), dx7::patch_text()?);
        }
        let mut bank =
            bank_part::with_patches(&patches, self.title(), programs?, drums.kit_entries(kits)?)?;
        // The room, the chorus and the level are ours, so that only the instruments change.
        bank.set_settings(bank_part::settings().ok_or("our own bank has no settings")?);
        Ok(bank)
    }
}

/// The banks that somebody has asked for.
static BANKS: [OnceLock<MidiBank>; MidiSet::ALL.len()] =
    [const { OnceLock::new() }; MidiSet::ALL.len()];

const TESTED: &str = "the lists in this crate are tested";

/// The keys of a row that are not for the bank.
const OF_A_ROW: [&str; 4] = ["of", "db", "voice", "set"];

/// What a row says over the program its sound is.
fn changed(mut program: Map<String, Value>, row: &Value) -> Result<Map<String, Value>, String> {
    let said = row.as_object().ok_or("it is no object")?;
    let ours = |key: &&String| !OF_A_ROW.contains(&key.as_str());
    for key in said.keys().filter(ours) {
        program.insert(key.clone(), said[key].clone());
    }
    if let Some(more) = said.get("set") {
        let more = more.as_array().ok_or("'set' is a list")?;
        let set = program.entry("set").or_insert_with(|| json!([]));
        let set = set.as_array_mut().ok_or("'set' is a list")?;
        for new in more {
            // (`[node, key, value]`)
            set.retain(|old| (&old[0], &old[1]) != (&new[0], &new[1]));
            set.push(new.clone());
        }
    }
    if let Some(db) = said.get("db") {
        let db = db.as_f64().ok_or("'db' is a number")?;
        let gain = program.get("gain").and_then(Value::as_f64).unwrap_or(1.0);
        // (Four digits are enough to hear, and to read.)
        let gain = (gain * 10f64.powf(db / 20.0) * 1e4).round() / 1e4;
        program.insert("gain".into(), json!(gain));
    }
    Ok(program)
}

fn of_dx7(row: &Value) -> Result<Map<String, Value>, String> {
    let id = row["of"].as_str().ok_or("'of' names a voice")?;
    let place = id.split_once('/');
    let place = place.and_then(|(cartridge, n)| Some((cartridge, n.parse::<u8>().ok()?)));
    let voice = place.and_then(|(cartridge, n)| dx7::factory_voice(cartridge, n));
    let voice = voice.ok_or_else(|| format!("the DX7 has no voice '{id}'"))?;
    changed(voice.program(), row)
}

fn of_classic(
    classic: &Classic,
    sounds: &[Value],
    row: &Value,
) -> Result<Map<String, Value>, String> {
    let id = &row["of"];
    let sound = sounds.iter().find(|sound| sound["id"] == *id);
    let mut sound = sound
        .ok_or_else(|| format!("there is no sound {id}"))?
        .clone();
    match (row.get("voice"), sound.get_mut("voice")) {
        (Some(Value::Object(new)), Some(Value::Object(voice))) => {
            voice.extend(new.iter().map(|(key, value)| (key.clone(), value.clone())));
        }
        (Some(new), Some(voice)) => *voice = new.clone(),
        (Some(_), None) => return Err(format!("{id} has no voice to change")),
        (None, _) => {}
    }
    changed(classic.sound_entry(&sound)?, row)
}

#[cfg(test)]
mod tests;
