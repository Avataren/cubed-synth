//! The sounds that come with the program, for a browser: the General MIDI programs, the
//! drum kits and their drums, the voices of a DX7, and the game sounds.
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

use cubed_dsp::game_sounds::{self, GameSound, GAME_SOUNDS};
use cubed_midi::gm;
use serde_json::{json, Value};

use super::bank::macro_names;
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
}

impl PresetSource {
    pub const ALL: [PresetSource; 4] = [
        PresetSource::GeneralMidi,
        PresetSource::Kits,
        PresetSource::Game,
        PresetSource::Dx7,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PresetSource::GeneralMidi => "gm",
            PresetSource::Kits => "kit",
            PresetSource::Game => "game",
            PresetSource::Dx7 => "dx7",
        }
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
        }
        v
    }
}

/// The sounds of a source, or all: the programs by number with their variations after them,
/// each kit followed by the drums that are its own (the others are the Standard Kit's), the
/// game sounds by group. Reads no patch.
pub fn presets(source: Option<PresetSource>) -> Vec<Preset> {
    let wanted = |s| source.is_none_or(|w| w == s);
    let mut out = Vec::new();
    if wanted(PresetSource::GeneralMidi) {
        out.extend(PROGRAMS.iter().map(of_program));
    }
    if wanted(PresetSource::Kits) {
        for kit in KITS {
            out.push(of_kit(kit));
            out.extend(kit.drums.iter().map(|drum| of_drum(kit, drum)));
        }
    }
    if wanted(PresetSource::Game) {
        out.extend(GAME_SOUNDS.iter().map(of_game_sound));
    }
    if wanted(PresetSource::Dx7) {
        out.extend(dx7::factory().iter().map(of_dx7_voice));
    }
    out
}

/// The patch of a sound as JSON text, for an editor and for a slot of a song. It says in its
/// `playing` how it is played (a game sound: that its velocity is its own business), and in
/// `editor.macroNames` what its macros are called. A whole kit has its drums in `kit`.
pub fn preset_json(id: &str) -> Result<String, String> {
    let unknown = || format!("there is no sound '{id}'");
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

fn of_kit(kit: &KitRow) -> Preset {
    Preset {
        id: format!("kit/{}", kit.program),
        source: PresetSource::Kits,
        group: kit.name.to_owned(),
        name: kit.name.to_owned(),
        note: 38,
        held: false,
        macros: [""; 4],
        tags: vec!["drums", "percussion", "kit"],
        kind: PresetKind::Kit {
            program: kit.program,
            keys: kit.keys,
        },
    }
}

fn of_drum(kit: &KitRow, drum: &DrumRow) -> Preset {
    Preset {
        id: format!("kit/{}/{}", kit.program, drum.key),
        source: PresetSource::Kits,
        group: kit.name.to_owned(),
        name: drum.name.to_owned(),
        note: drum.note,
        held: drum.held,
        macros: macro_names(drum.macros),
        tags: vec![
            "drums",
            "percussion",
            if drum.held { "held" } else { "one-shot" },
        ],
        kind: PresetKind::Drum {
            kit: kit.program,
            key: drum.key,
        },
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
mod tests {
    use super::super::bank::{drum_note, kit_name, Drum, Kit, MidiBank};
    use super::*;
    use cubed_dsp::patch_edit::PatchDoc;
    use std::fmt::Write as _;

    /// The macros a patch names, a bit each.
    fn named(patch: &str) -> u8 {
        let patch: Value = serde_json::from_str(patch).unwrap();
        (0..4).fold(0, |bits, m| {
            let name = patch["editor"]["macroNames"][m].as_str().unwrap();
            bits | ((!name.is_empty()) as u8) << m
        })
    }

    /// The table as the bank has it.
    fn table(bank: &MidiBank) -> String {
        let mut out = String::from(
            "//! The sounds of `general_midi.json` by name, so that a list of them reads no patch.\n\
             //!\n\
             //! Written by a test: `PRESETS_WRITE=1 cargo test -p cubed-mixer --features songs \
             presets_table`.\n\n\
             use super::presets::{DrumRow, GmRow, KitRow};\n\n\
             #[rustfmt::skip]\n\
             pub(super) const PROGRAMS: &[GmRow] = &[\n",
        );
        let mut programs: Vec<_> = bank.programs().iter().collect();
        programs.sort_by_key(|p| (p.program, p.banks[0]));
        for p in programs {
            let _ = writeln!(
                out,
                "    GmRow {{ program: {}, bank: {:?}, name: {:?}, held: {}, macros: {:#06b} }},",
                p.program,
                p.banks[0],
                p.name,
                !p.playing.one_shot,
                named(&bank.song_patch(p)),
            );
        }
        out.push_str("];\n\n#[rustfmt::skip]\npub(super) const KITS: &[KitRow] = &[\n");
        let standard = bank.kit(0).unwrap();
        for kit in bank.kits() {
            let _ = writeln!(
                out,
                "    KitRow {{ program: {}, name: {:?}, keys: {}, drums: &[",
                kit.program,
                kit_name(kit),
                kit.keys().count(),
            );
            for (key, drum) in own_drums(kit, standard) {
                let _ = writeln!(
                    out,
                    "        DrumRow {{ key: {key}, name: {:?}, note: {}, held: {}, macros: {:#06b} }},",
                    drum.name,
                    drum_note(drum),
                    !drum.playing.one_shot,
                    named(&bank.drum_patch(kit, key).unwrap()),
                );
            }
            out.push_str("    ] },\n");
        }
        out.push_str("];\n");
        out
    }

    fn own_drums<'a>(kit: &'a Kit, standard: &'a Kit) -> impl Iterator<Item = (u8, &'a Drum)> {
        kit.keys()
            .filter_map(|key| Some((key, kit.drum(key)?)))
            .filter(|(key, drum)| kit.program == 0 || standard.drum(*key) != Some(drum))
    }

    #[test]
    fn the_presets_table_is_the_banks() {
        let want = table(MidiBank::general_midi());
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/midi/presets_table.rs");
        if std::env::var_os("PRESETS_WRITE").is_some() {
            std::fs::write(path, &want).unwrap();
            return;
        }
        let have = std::fs::read_to_string(path).unwrap();
        assert!(
            have == want,
            "the bank changed: run this test with PRESETS_WRITE=1"
        );
    }

    #[test]
    fn every_preset_is_a_patch_that_says_the_same_as_the_list() {
        let all = presets(None);
        let of = |s| all.iter().filter(|p| p.source == s).count();
        assert_eq!(of(PresetSource::GeneralMidi), 280);
        assert_eq!(of(PresetSource::Kits), 9 + 166);
        assert_eq!(of(PresetSource::Game), 110);
        assert_eq!(of(PresetSource::Dx7), 256);
        let mut ids: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all.len(), "an id twice");
        for preset in &all {
            let text = preset_json(&preset.id).unwrap();
            let info = cubed_tracker::native::PatchInfo::parse(&text).unwrap();
            let id = &preset.id;
            assert!(info.problems.is_empty(), "{id}: {:?}", info.problems);
            assert_eq!(info.name, preset.name, "{id}");
            let playing = info.playing.as_ref().unwrap_or_else(|| panic!("{id}"));
            if !matches!(preset.kind, PresetKind::Kit { .. }) {
                assert_eq!(playing.one_shot, !preset.held, "{id}");
            }
            let doc = PatchDoc::from_json(&text).unwrap();
            assert!(doc.validate().is_empty(), "{id}: {:?}", doc.validate());
            for (m, name) in preset.macros.iter().enumerate() {
                let in_patch = doc.editor().map(|e| e["macroNames"][m].as_str().unwrap());
                assert_eq!(in_patch.unwrap_or(""), *name, "{id}");
            }
            match preset.kind {
                PresetKind::Program { program, bank, .. } => {
                    let gm = playing.gm.unwrap();
                    assert_eq!((gm.program, gm.bank), (program, bank), "{id}");
                }
                PresetKind::Kit { program, keys } => {
                    let kit = info.kit.as_ref().unwrap();
                    assert_eq!((kit.program, kit.keys.len()), (program, keys), "{id}");
                    assert_eq!(kit.name, preset.name);
                }
                PresetKind::Drum { .. } | PresetKind::Game { .. } | PresetKind::Dx7 { .. } => {
                    assert!(info.kit.is_none(), "{id}");
                    assert!(playing.gm.is_none(), "{id}");
                }
            }
            assert!(preset.note < 128 && !preset.group.is_empty() && !preset.tags.is_empty());
        }
    }

    #[test]
    fn a_kits_patch_has_every_drum_as_the_bank_plays_it() {
        let bank = MidiBank::general_midi();
        for kit in bank.kits() {
            let text = bank.kit_patch(kit);
            let info = cubed_tracker::native::PatchInfo::parse(&text).unwrap();
            let read = info.kit.unwrap();
            assert_eq!(read.keys.len(), kit.keys().count());
            for key in &read.keys {
                let drum = kit.drum(key.pitch).unwrap();
                let manner = super::super::Manner::of_playing(&key.playing, "{}");
                assert_eq!(manner.playing, drum.playing, "{} {}", read.name, key.pitch);
                assert_eq!(
                    (key.note, key.pan, key.group, &key.name),
                    (drum.note, drum.pan, drum.group, &drum.name)
                );
                // The patch with the key's settings is the drum's own, but for the macros.
                let mut doc = PatchDoc::from_json(read.patch(&key.patch).unwrap()).unwrap();
                for (node, param, value) in &key.set {
                    doc.set_param(node, param, value).unwrap();
                }
                let own = PatchDoc::from_json(&bank.patch_json(&drum.sound)).unwrap();
                let nodes = |doc: &PatchDoc| {
                    let mut v = doc.value()["synthState"].clone();
                    v["macros"]["values"] = Value::Null;
                    v
                };
                assert_eq!(nodes(&doc), nodes(&own), "{} {}", read.name, key.pitch);
            }
        }
    }

    #[test]
    fn a_sound_that_is_not_there_says_so() {
        for id in [
            "",
            "gm",
            "gm/0",
            "gm/0/128",
            "gm/9/0",
            "gm/x/0",
            "gm/0/0/0",
            "kit",
            "kit/1",
            "kit/0/3",
            "kit/0/38/1",
            "game",
            "game/silence",
            "game/rain/1",
            "sf2/0/0",
        ] {
            let e = preset_json(id).unwrap_err();
            assert!(e.contains(&format!("'{id}'")), "{e}");
        }
        // Another bank the program is in is as good a name.
        assert_eq!(preset_json("gm/121.1/24"), preset_json("gm/8/24"));
        assert_eq!(PresetSource::from_name("kit"), Some(PresetSource::Kits));
        assert_eq!(PresetSource::from_name("mine"), None);
        for id in ["dx7/1a/0", "dx7/1a/33", "dx7/5a/1", "dx7/1a"] {
            assert!(preset_json(id).is_err(), "{id}");
        }
    }

    /// Every sound there is, from the table: no patch is read for it.
    #[test]
    fn a_list_is_cheap() {
        let start = std::time::Instant::now();
        for _ in 0..100 {
            assert_eq!(
                std::hint::black_box(presets(None)).len(),
                280 + 9 + 166 + 110 + 256
            );
        }
        let took = start.elapsed() / 100;
        println!("{took:?} a list");
        assert!(took < std::time::Duration::from_millis(5), "{took:?}");
    }
}
