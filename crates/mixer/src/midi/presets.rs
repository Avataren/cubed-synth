//! The sounds that come with the program, for a browser: the General MIDI programs, the
//! drum kits and their drums, the voices of a DX7, the classic synths, and the game sounds.
//!
//! A list is made from a small table (`presets_table.rs`), so opening a browser reads no
//! patch, and [`preset_json`] reads only what the one sound needs. A test holds the table to
//! the bank.
//!
//! | id | |
//! |---|---|
//! | `gm/0/48` | bank 0, program 48. A bank with a second byte is written `121.3` |
//! | `kit/25` | a drum kit whole: one patch with a sound on every key |
//! | `kit/25/38` | one drum of it |
//! | `game/rain` | a game sound |
//! | `dx7/1a/11` | a voice of a DX7: the cartridge, and its place on it |
//! | `juno106/<sound>` | a sound of a classic synth (`classics`), each a source of its own |
//! | `tr808/kit/0`, `tr808/kit/0/36` | a drum kit of one, and a drum of that |

use cubed_dsp::game_sounds::{self, GameSound, GAME_SOUNDS};
use cubed_midi::gm;
use serde_json::{json, Value};

use super::bank::macro_names;
use super::classics::{self, Classic, SoundRow};
use super::presets_table::{KITS, PROGRAMS};
use super::{bank_part, dx7};

/// Where a sound comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresetSource {
    /// `"gm"`: the melodic programs of General MIDI and their variations.
    GeneralMidi,
    /// `"kit"`: drum kits, and each drum.
    Kits,
    /// `"game"`: the game sounds.
    Game,
    /// `"dx7"`: the voices of the DX7's factory cartridges.
    Dx7,
    /// `"juno106"`, and so on: the classic synths' own sounds.
    Juno106,
    Tr808,
    Tb303,
    Cz101,
    Prophet5,
    Tx81z,
    /// `"sid"`, `"opl"`: the sound chips of the Commodore 64 and of the AdLib card.
    Sid,
    Opl,
}

impl PresetSource {
    pub const ALL: [PresetSource; 12] = [
        PresetSource::GeneralMidi,
        PresetSource::Kits,
        PresetSource::Game,
        PresetSource::Dx7,
        PresetSource::Juno106,
        PresetSource::Tr808,
        PresetSource::Tb303,
        PresetSource::Cz101,
        PresetSource::Prophet5,
        PresetSource::Tx81z,
        PresetSource::Sid,
        PresetSource::Opl,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PresetSource::GeneralMidi => "gm",
            PresetSource::Kits => "kit",
            PresetSource::Game => "game",
            PresetSource::Dx7 => "dx7",
            PresetSource::Juno106 => "juno106",
            PresetSource::Tr808 => "tr808",
            PresetSource::Tb303 => "tb303",
            PresetSource::Cz101 => "cz101",
            PresetSource::Prophet5 => "prophet5",
            PresetSource::Tx81z => "tx81z",
            PresetSource::Sid => "sid",
            PresetSource::Opl => "opl",
        }
    }

    /// As a person reads it.
    pub fn title(self) -> &'static str {
        match self {
            PresetSource::GeneralMidi => "General MIDI",
            PresetSource::Kits => "Drum kits",
            PresetSource::Game => "Game sounds",
            PresetSource::Dx7 => "DX7",
            PresetSource::Juno106 => "Juno-106",
            PresetSource::Tr808 => "TR-808",
            PresetSource::Tb303 => "TB-303",
            PresetSource::Cz101 => "CZ-101",
            PresetSource::Prophet5 => "Prophet-5",
            PresetSource::Tx81z => "TX81Z",
            PresetSource::Sid => "SID",
            PresetSource::Opl => "AdLib",
        }
    }

    /// Whether its sounds are in the list: those of a synth that is still being made are not,
    /// though [`preset_json`] knows them.
    pub fn is_ready(self) -> bool {
        classics::of(self).is_none_or(|c| c.ready)
    }

    pub fn from_name(name: &str) -> Option<PresetSource> {
        PresetSource::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// What a sound is beside its name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PresetKind {
    /// `variation`: not the main sound of its program (that of bank 0).
    Program {
        program: u8,
        bank: (u8, u8),
        variation: bool,
    },
    /// A whole kit of `keys` drums.
    Kit { program: u8, keys: usize },
    /// One drum: `key` is where the kit has it.
    Drum { kit: u8, key: u8 },
    /// `seconds`: how long it lasts at most, after its note's end if it is held.
    Game { seconds: f32 },
    /// A DX7's voice: its cartridge, and its place there from 1.
    Dx7 { cartridge: &'static str, number: u8 },
    /// A sound of a classic synth. (Its drum kits are kits, and their drums drums.)
    Classic,
}

/// A sound of a list.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    /// What [`preset_json`] takes.
    pub id: String,
    pub source: PresetSource,
    /// Its heading: the family, the kit, or the game sounds' group.
    pub group: String,
    pub name: String,
    /// The note that shows it best.
    pub note: u8,
    /// It sounds as long as its note does; else it plays to its own end.
    pub held: bool,
    /// What its four macros are called; empty for one that does nothing.
    pub macros: [&'static str; 4],
    /// Lower-case words to find it by, beside its name and its group.
    pub tags: Vec<&'static str>,
    pub kind: PresetKind,
}

impl Preset {
    /// `{id, source, group, name, note, held, macros, tags}`, and for a program `program`,
    /// `bank`, and `variation` with `of`, the id of the main sound; for a kit `kit = true`,
    /// `program` and `keys` (how many); for a drum `program` (the kit's) and `key`; for a
    /// game sound `seconds`; for a DX7's voice `cartridge` and `number`.
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "id": self.id,
            "source": self.source.name(),
            "group": self.group,
            "name": self.name,
            "note": self.note,
            "held": self.held,
            "macros": self.macros,
            "tags": self.tags,
        });
        match self.kind {
            PresetKind::Program {
                program,
                bank,
                variation,
            } => {
                v["program"] = json!(program);
                v["bank"] = json!([bank.0, bank.1]);
                if variation {
                    v["variation"] = json!(true);
                    v["of"] = json!(program_id((0, 0), program));
                }
            }
            PresetKind::Kit { program, keys } => {
                v["kit"] = json!(true);
                v["program"] = json!(program);
                v["keys"] = json!(keys);
            }
            PresetKind::Drum { kit, key } => {
                v["program"] = json!(kit);
                v["key"] = json!(key);
            }
            PresetKind::Game { seconds } => v["seconds"] = json!(seconds),
            PresetKind::Dx7 { cartridge, number } => {
                v["cartridge"] = json!(cartridge);
                v["number"] = json!(number);
            }
            PresetKind::Classic => {}
        }
        v
    }
}

/// The sounds of a source, or all: the programs by number with their variations after them,
/// each kit followed by the drums that are its own (the others are the Standard Kit's), the
/// game sounds by group, the classic synths. Reads no patch.
pub fn presets(source: Option<PresetSource>) -> Vec<Preset> {
    let wanted = |s| source.is_none_or(|w| w == s);
    let mut out = Vec::new();
    if wanted(PresetSource::GeneralMidi) {
        out.extend(PROGRAMS.iter().map(of_program));
    }
    if wanted(PresetSource::Kits) {
        out.extend(KITS.iter().flat_map(|kit| of_kit(PresetSource::Kits, kit)));
    }
    if wanted(PresetSource::Game) {
        out.extend(GAME_SOUNDS.iter().map(of_game_sound));
    }
    if wanted(PresetSource::Dx7) {
        out.extend(dx7::factory().iter().map(of_dx7_voice));
    }
    for classic in classics::ALL {
        if classic.ready && wanted(classic.source) {
            out.extend(of_classic(classic));
        }
    }
    out
}

/// The patch of a sound as JSON text, for an editor and for a slot of a song. It says in its
/// `playing` how it is played (a game sound: that its velocity is its own business), and in
/// `editor.macroNames` what its macros are called. A whole kit has its drums in `kit`.
pub fn preset_json(id: &str) -> Result<String, String> {
    let unknown = || format!("there is no sound '{id}'");
    let (source, sound) = id.split_once('/').unwrap_or((id, ""));
    if let Some(classic) = PresetSource::from_name(source).and_then(classics::of) {
        return classic.patch(sound)?.ok_or_else(unknown);
    }
    let mut parts = id.split('/');
    let (source, first, second) = (parts.next(), parts.next(), parts.next());
    if parts.next().is_some() {
        return Err(unknown());
    }
    let number = |text: &str| text.parse::<u8>().ok().filter(|n| *n < 128);
    match (source, first, second) {
        (Some("gm"), Some(bank), Some(program)) => {
            let (msb, lsb) = bank.split_once('.').unwrap_or((bank, "0"));
            let wanted = number(msb).zip(number(lsb)).zip(number(program));
            let ((msb, lsb), program) = wanted.ok_or_else(unknown)?;
            let bank = bank_part::programs(program).ok_or_else(unknown)?;
            bank.programs()
                .iter()
                .find(|p| p.program == program && p.banks.contains(&(msb, lsb)))
                .map(|p| bank.song_patch(p))
                .ok_or_else(unknown)
        }
        (Some("kit"), Some(kit), key) => {
            let program = number(kit).ok_or_else(unknown)?;
            let bank = bank_part::kit(program).ok_or_else(unknown)?;
            let kit = bank.kits().iter().find(|k| k.program == program);
            let kit = kit.ok_or_else(unknown)?;
            match key {
                None => Ok(bank.kit_patch(kit)),
                Some(key) => number(key)
                    .and_then(|key| bank.drum_patch(kit, key))
                    .ok_or_else(unknown),
            }
        }
        (Some("game"), Some(name), None) => {
            game_sounds::find(name).map(game_patch).ok_or_else(unknown)
        }
        (Some("dx7"), Some(cartridge), Some(place)) => number(place)
            .and_then(|place| dx7::factory_patch(cartridge, place))
            .ok_or_else(unknown),
        _ => Err(unknown()),
    }
}

/// `gm/<bank>/<program>`.
pub(crate) fn program_id((msb, lsb): (u8, u8), program: u8) -> String {
    if lsb == 0 {
        format!("gm/{msb}/{program}")
    } else {
        format!("gm/{msb}.{lsb}/{program}")
    }
}

// ----- the table's rows as sounds ---------------------------------------------------------

/// A program of the table.
pub(super) struct GmRow {
    pub program: u8,
    /// Its first bank.
    pub bank: (u8, u8),
    pub name: &'static str,
    pub held: bool,
    /// The macros that do something, a bit each.
    pub macros: u8,
}

/// A kit of the table.
pub(super) struct KitRow {
    pub program: u8,
    pub name: &'static str,
    /// How many keys have a drum.
    pub keys: usize,
    /// Those that the Standard Kit does not have just so.
    pub drums: &'static [DrumRow],
}

pub(super) struct DrumRow {
    pub key: u8,
    pub name: &'static str,
    /// The note its patch is played at.
    pub note: u8,
    pub held: bool,
    pub macros: u8,
}

fn of_program(row: &GmRow) -> Preset {
    let variation = row.bank != (0, 0);
    let mut tags = tags_of_program(row.program).to_vec();
    if variation {
        tags.push("variation");
    }
    tags.push(if row.held { "held" } else { "one-shot" });
    Preset {
        id: program_id(row.bank, row.program),
        source: PresetSource::GeneralMidi,
        group: gm::family_name(row.program).to_owned(),
        name: row.name.to_owned(),
        note: note_of_program(row.program),
        held: row.held,
        macros: macro_names(row.macros),
        tags,
        kind: PresetKind::Program {
            program: row.program,
            bank: row.bank,
            variation,
        },
    }
}

/// A kit, and after it the drums that are its own. A classic synth's has its source before its
/// id.
fn of_kit(source: PresetSource, kit: &KitRow) -> impl Iterator<Item = Preset> + '_ {
    let classic = classics::of(source);
    let mut id = format!("kit/{}", kit.program);
    let mut tags = vec!["drums", "percussion"];
    if let Some(classic) = classic {
        id = format!("{}/{id}", source.name());
        tags.extend(classic.tags);
    }
    let whole = Preset {
        id: id.clone(),
        source,
        group: kit.name.to_owned(),
        name: kit.name.to_owned(),
        note: 38,
        held: false,
        macros: [""; 4],
        tags: [&tags[..], &["kit"]].concat(),
        kind: PresetKind::Kit {
            program: kit.program,
            keys: kit.keys,
        },
    };
    let drum = move |drum: &DrumRow| Preset {
        id: format!("{id}/{}", drum.key),
        source,
        group: kit.name.to_owned(),
        name: drum.name.to_owned(),
        note: drum.note,
        held: drum.held,
        macros: macro_names(drum.macros),
        tags: [&tags[..], &[how_long(drum.held)]].concat(),
        kind: PresetKind::Drum {
            kit: kit.program,
            key: drum.key,
        },
    };
    std::iter::once(whole).chain(kit.drums.iter().map(drum))
}

/// The sounds of a classic synth, and then its drum kits.
fn of_classic(classic: &'static Classic) -> impl Iterator<Item = Preset> {
    let sound = |row: &SoundRow| Preset {
        id: format!("{}/{}", classic.source.name(), row.id),
        source: classic.source,
        group: row.category.to_owned(),
        name: row.name.to_owned(),
        note: row.note,
        held: row.held,
        macros: macro_names(row.macros),
        tags: [classic.tags, row.tags, &[how_long(row.held)]].concat(),
        kind: PresetKind::Classic,
    };
    let kits = classic.kits.iter();
    let kits = kits.flat_map(|kit| of_kit(classic.source, kit));
    classic.rows.iter().map(sound).chain(kits)
}

fn how_long(held: bool) -> &'static str {
    if held {
        "held"
    } else {
        "one-shot"
    }
}

fn of_game_sound(sound: &GameSound) -> Preset {
    Preset {
        id: format!("game/{}", sound.name),
        source: PresetSource::Game,
        group: sound.group.to_owned(),
        name: sound.title.to_owned(),
        note: sound.note,
        held: sound.held,
        macros: sound.macros,
        tags: vec![
            "game",
            "effects",
            if sound.held { "held" } else { "one-shot" },
        ],
        kind: PresetKind::Game {
            seconds: sound.seconds,
        },
    }
}

fn of_dx7_voice(v: &dx7::FactoryVoice) -> Preset {
    Preset {
        id: format!("dx7/{}/{}", v.cartridge, v.number),
        source: PresetSource::Dx7,
        group: v.group.to_owned(),
        name: v.voice.name().to_owned(),
        note: 60,
        held: true,
        // The wheel and the brightness.
        macros: macro_names(0b0011),
        tags: vec!["dx7", "fm", "synth", "held"],
        kind: PresetKind::Dx7 {
            cartridge: v.cartridge,
            number: v.number,
        },
    }
}

fn game_patch(sound: &'static GameSound) -> String {
    let Ok(mut patch) = serde_json::from_str::<Value>(sound.patch) else {
        return sound.patch.to_owned();
    };
    // The patch makes of the velocity what the sound makes of it, its level too.
    patch["playing"] = json!({
        "dynamics": 0,
        "one_shot": !sound.held,
        "polyphony": patch["synthState"]["layout"]["voiceCount"].as_u64().unwrap_or(1).clamp(1, 16),
        "vibrato": { "wheel": 0 },
    });
    patch["editor"] = json!({ "macroNames": sound.macros });
    patch.to_string()
}

/// A note in the middle of where an instrument is played.
fn note_of_program(program: u8) -> u8 {
    match program {
        // Basses, and what is as low.
        32..=39 | 43 | 58 => 36,
        // Glockenspiel, music box, piccolo, whistle, tinkle bell.
        9 | 10 | 72 | 78 | 112 => 72,
        // Cello, timpani, trombone, baritone sax, bassoon, taiko, toms.
        42 | 47 | 57 | 67 | 70 | 116 | 117 | 118 => 48,
        _ => 60,
    }
}

/// Other words for a program's family, or for the program where its family has several
/// kinds.
fn tags_of_program(program: u8) -> &'static [&'static str] {
    match program {
        0..=7 => &["keys"],
        8..=15 => &["bells", "mallets"],
        16..=23 => &["keys", "organ"],
        24..=31 => &["plucked"],
        32..=39 => &["low"],
        44 => &["bowed", "orchestra"],
        45 | 46 => &["plucked", "orchestra"],
        47 => &["drums", "orchestra"],
        40..=43 => &["bowed", "solo", "orchestra"],
        48..=51 => &["strings", "bowed", "orchestra"],
        52..=54 => &["choir", "voice"],
        55 => &["orchestra", "hit"],
        56..=61 => &["wind", "orchestra"],
        62 | 63 => &["wind", "synth"],
        64..=79 => &["wind", "solo"],
        80..=87 => &["lead", "synth", "solo"],
        88..=95 => &["pad", "synth"],
        96..=103 => &["pad", "synth", "effects"],
        104..=107 => &["plucked", "world"],
        108 => &["bells", "world"],
        109 | 111 => &["wind", "world"],
        110 => &["bowed", "world"],
        112..=119 => &["drums", "percussion"],
        _ => &["effects", "noise"],
    }
}

#[cfg(test)]
pub(super) mod tests;
