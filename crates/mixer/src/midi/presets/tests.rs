//! The lists of sounds held to the banks they are of.

use super::super::bank::{drum_note, kit_name, Drum, Kit, MidiBank};
use super::*;
use cubed_dsp::patch_edit::PatchDoc;
use std::fmt::Write as _;

/// The macros a patch names, a bit each.
pub fn named(patch: &str) -> u8 {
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
    out.push_str("];\n");
    write_kits(&mut out, bank);
    out
}

/// The kits of a table: of the first kit every drum, of the others those that the first does
/// not have just so.
pub fn write_kits(out: &mut String, bank: &MidiBank) {
    out.push_str("\n#[rustfmt::skip]\npub(super) const KITS: &[KitRow] = &[\n");
    for kit in bank.kits() {
        let _ = writeln!(
            out,
            "    KitRow {{ program: {}, name: {:?}, keys: {}, drums: &[",
            kit.program,
            kit_name(kit),
            kit.keys().count(),
        );
        for (key, drum) in own_drums(kit, &bank.kits()[0]) {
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
}

fn own_drums<'a>(kit: &'a Kit, first: &'a Kit) -> impl Iterator<Item = (u8, &'a Drum)> {
    kit.keys()
        .filter_map(|key| Some((key, kit.drum(key)?)))
        .filter(|(key, drum)| std::ptr::eq(kit, first) || first.drum(*key) != Some(drum))
}

#[test]
fn the_presets_table_is_the_banks() {
    let want = table(MidiBank::general_midi());
    hold("presets_table.rs", &want);
}

/// A file of this folder is this text; with `PRESETS_WRITE` in the environment it is made so.
pub fn hold(file: &str, want: &str) {
    let path = format!("{}/src/midi/{file}", env!("CARGO_MANIFEST_DIR"));
    if std::env::var_os("PRESETS_WRITE").is_some() {
        std::fs::write(path, want).unwrap();
        return;
    }
    let have = std::fs::read_to_string(path).unwrap();
    assert!(
        have == want,
        "the sounds changed, {file} did not: run this test with PRESETS_WRITE=1"
    );
}

#[test]
fn every_preset_is_a_patch_that_says_the_same_as_the_list() {
    let mut all = presets(None);
    let hidden = classics::ALL.into_iter().filter(|c| !c.ready);
    all.extend(hidden.flat_map(of_classic));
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
            PresetKind::Drum { .. }
            | PresetKind::Game { .. }
            | PresetKind::Dx7 { .. }
            | PresetKind::Classic => {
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
    for id in [
        "dx7/1a/0",
        "dx7/1a/33",
        "dx7/5a/1",
        "dx7/1a",
        "tr808",
        "tr808/",
        "tr808/kit",
        "tr808/kit/127",
        "tr808/kit/0/3",
        "tr808/kit/0/36/1",
        "juno106/kit/0",
        "juno106/silence",
        "juno106/silence/1",
    ] {
        let e = preset_json(id).unwrap_err();
        assert!(e.contains(&format!("'{id}'")), "{e}");
    }
}

/// Every sound there is, from the table: no patch is read for it.
#[test]
fn a_list_is_cheap() {
    let ready = classics::ALL.into_iter().filter(|c| c.ready);
    let classic: usize = ready.map(|c| of_classic(c).count()).sum();
    let start = std::time::Instant::now();
    for _ in 0..100 {
        assert_eq!(
            std::hint::black_box(presets(None)).len(),
            280 + 9 + 166 + 110 + 256 + classic
        );
    }
    let took = start.elapsed() / 100;
    println!("{took:?} a list");
    assert!(took < std::time::Duration::from_millis(5), "{took:?}");
}
