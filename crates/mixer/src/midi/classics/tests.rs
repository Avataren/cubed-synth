//! What holds for every classic synth, those that are still being made too.

use std::fmt::Write as _;

use cubed_midi::Message;

use super::super::presets::tests::{hold, named, write_kits};
use super::super::presets::{presets, PresetKind};
use super::super::{LiveSounds, MidiSynth, SynthOptions, BLOCK};
use super::*;

const RATE: f32 = 48_000.0;

/// The `table.rs` of a synth, from its `sounds.json`.
fn table(classic: &Classic) -> String {
    let bank = classic.bank().unwrap();
    let mut rows = String::new();
    for (sound, program) in classic
        .listed("sounds")
        .unwrap()
        .iter()
        .zip(bank.programs())
    {
        let text = |key: &str| {
            sound[key]
                .as_str()
                .unwrap_or_else(|| panic!("{sound}: {key}"))
        };
        let tags = sound["tags"].as_array().cloned().unwrap_or_default();
        let note = sound.get("note").map_or(60, |n| n.as_u64().unwrap());
        assert!(note < 128, "{sound}");
        let _ = writeln!(
            rows,
            "    SoundRow {{ id: {:?}, name: {:?}, category: {:?}, note: {note}, held: {}, \
             macros: {:#06b}, tags: &[{}] }},",
            text("id"),
            text("name"),
            text("category"),
            !program.playing.one_shot,
            named(&bank.song_patch(program)),
            tags.iter()
                .map(|t| format!("{:?}", t.as_str().unwrap()))
                .collect::<Vec<_>>()
                .join(", "),
        );
    }
    let mut kits = String::new();
    write_kits(&mut kits, &bank);
    let of_a_kit = if bank.kits().is_empty() {
        "KitRow"
    } else {
        "{DrumRow, KitRow}"
    };
    format!(
        "//! The sounds of `sounds.json` by name, so that a list of them reads none of it.\n\
         //!\n\
         //! Written by a test: `PRESETS_WRITE=1 cargo test -p cubed-mixer --features songs \
         presets_table`.\n\n\
         use crate::midi::classics::SoundRow;\n\
         use crate::midi::presets::{of_a_kit};\n\n\
         #[rustfmt::skip]\n\
         pub(super) const SOUNDS: &[SoundRow] = &[\n{rows}];\n{kits}"
    )
}

#[test]
fn the_presets_tables_are_of_the_sounds() {
    for classic in ALL {
        let file = format!("classics/{}/table.rs", classic.source.name());
        hold(&file, &table(classic));
    }
}

#[test]
fn a_sound_has_an_id_that_can_stay() {
    for classic in ALL {
        let mut seen = Vec::new();
        for row in classic.rows {
            let id = format!("{}/{}", classic.source.name(), row.id);
            let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
            assert!(!row.id.is_empty() && row.id.chars().all(plain), "{id}");
            assert!(row.id != "kit" && !seen.contains(&row.id), "{id}");
            assert!(!row.name.is_empty() && !row.category.is_empty(), "{id}");
            let mut tags = classic.tags.iter().chain(row.tags);
            assert!(
                tags.all(|t| t.to_lowercase() == **t),
                "{id}: {:?}",
                row.tags
            );
            seen.push(row.id);
        }
    }
}

/// People see a synth when it has its sounds, and not before.
#[test]
fn a_synth_that_is_still_being_made_is_in_no_list() {
    let all = presets(None);
    for classic in ALL {
        let listed = presets(Some(classic.source));
        let count = all.iter().filter(|p| p.source == classic.source).count();
        assert_eq!(listed.len(), count);
        assert_eq!(count > 0, classic.ready, "{}", classic.source.name());
        assert_eq!(classic.source.is_ready(), classic.ready);
        if classic.ready {
            let drums = |kit: &KitRow| kit.keys;
            let sounds = classic.rows.len() + classic.kits.iter().map(drums).sum::<usize>();
            assert!(sounds >= 10, "{}: {sounds} sounds", classic.source.name());
            assert!(listed.iter().all(|p| !p.name.contains("Stand-in")));
        }
    }
}

/// Plays a key for half a second: the peak while it is held, and how many seconds after it is
/// let go the voice ends.
fn played(bank: &MidiBank, sounds: &LiveSounds, channel: u8, key: u8) -> (f32, f32) {
    let mut synth = MidiSynth::new(bank, sounds.uses(), RATE, &SynthOptions::default()).unwrap();
    let block = |synth: &mut MidiSynth| {
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        synth.render(&mut left, &mut right);
        let both = left.iter().chain(&right);
        both.fold(0.0f32, |peak, x| {
            if x.is_finite() {
                peak.max(x.abs())
            } else {
                f32::MAX
            }
        })
    };
    for controller in [91, 93] {
        let value = 0;
        synth.message(
            0,
            Message::ControlChange {
                channel,
                controller,
                value,
            },
        );
    }
    let velocity = 100;
    synth.message(
        0,
        Message::NoteOn {
            channel,
            key,
            velocity,
        },
    );
    let blocks = (0.5 * RATE) as usize / BLOCK;
    let peak = (0..blocks).map(|_| block(&mut synth)).fold(0.0, f32::max);
    synth.message(
        0,
        Message::NoteOff {
            channel,
            key,
            velocity,
        },
    );
    let mut after = 0;
    while synth.voices() > 0 && after < 200 * blocks {
        assert!(block(&mut synth) < 8.0);
        after += 1;
    }
    (peak, (after * BLOCK) as f32 / RATE)
}

/// Every sound and every drum is heard, is not far too loud, and comes to an end.
#[test]
fn every_sound_is_heard_and_ends() {
    for classic in ALL {
        let bank = classic.bank().unwrap();
        let check = |name: &str, (peak, ends): (f32, f32)| {
            let name = format!("{}: {name}", classic.source.name());
            assert!((0.01..2.0).contains(&peak), "{name}: a peak of {peak}");
            assert!(ends < 60.0, "{name}: it sounds on after {ends} s");
        };
        for (program, row) in bank.programs().iter().zip(classic.rows) {
            let sounds = LiveSounds::new().program(0, program.banks[0], program.program);
            check(row.name, played(&bank, &sounds, 0, row.note));
        }
        for kit in bank.kits() {
            for key in kit.keys() {
                let sounds = LiveSounds::new().kit(9, kit.program, 1 << key);
                let name = format!("{} {key}", kit.name);
                check(&name, played(&bank, &sounds, 9, key));
            }
        }
    }
}

#[test]
fn a_kit_of_a_synth_is_a_kit_of_the_list() {
    let kits = |c: &&'static Classic| c.kits.iter().map(|kit| (c.source, kit));
    for (source, row) in ALL.iter().flat_map(kits) {
        let of = of(source).unwrap();
        let id = format!("kit/{}", row.program);
        let patch: Value = serde_json::from_str(&of.patch(&id).unwrap().unwrap()).unwrap();
        assert_eq!(patch["kit"]["keys"].as_array().unwrap().len(), row.keys);
        assert_eq!(
            patch["metadata"]["id"],
            format!("{}_kit_{}", source.name(), row.program)
        );
        for drum in row.drums {
            let id = format!("{id}/{}", drum.key);
            let patch: Value = serde_json::from_str(&of.patch(&id).unwrap().unwrap()).unwrap();
            assert_eq!(patch["metadata"]["name"], drum.name);
        }
    }
    assert!(presets(None)
        .iter()
        .all(|p| p.kind != PresetKind::Classic || of(p.source).is_some()));
}

// ----- an instrument that nobody made, to try the parts a synth fills in ----------------------

/// Its voice is two bytes: the level it sustains at, and how many voices it has.
const TOY: Classic = Classic {
    source: PresetSource::Juno106,
    ready: false,
    tags: &["toy"],
    patches: include_str!("juno106/patches.json"),
    sounds: r#"{"sounds": [
        {"id": "soft", "name": "Soft", "category": "Toys", "voice": "20 04", "db": -20},
        {"id": "one", "name": "One", "category": "Toys", "voice": "4001", "mono": true, "polyphony": 3},
        {"id": "wrong", "name": "Wrong", "category": "Toys", "voice": "4"},
        {"id": "lost", "name": "Lost", "category": "Toys", "patch": "nowhere"}
    ], "kits": []}"#,
    rows: &[],
    kits: &[],
    program: |voice| {
        let [level, polyphony] = bytes(voice)?[..] else {
            return Err("a voice has two bytes".into());
        };
        let program =
            json!({"patch": "toy", "gain": 0.5, "polyphony": polyphony, "one_shot": level == 0});
        Ok(program.as_object().cloned().unwrap_or_default())
    },
    read: |file| {
        let ours = messages(file).filter_map(|m| m.strip_prefix(&[0x7d, 0x01]));
        let voice = |(i, m): (usize, &[u8])| match m.len() {
            2 => Ok(Voice {
                name: format!("Voice {}", i + 1),
                voice: hexadecimal(m),
            }),
            _ => Err("a voice of a toy is damaged".to_string()),
        };
        ours.enumerate().map(voice).collect()
    },
};

/// As [`TOY`], its patch under the name its voices say.
fn toy() -> Classic {
    let patches: Map<String, Value> = serde_json::from_str(TOY.patches).unwrap();
    let patch = patches.values().next().unwrap();
    Classic {
        patches: json!({ "toy": patch }).to_string().leak(),
        ..TOY
    }
}

#[test]
fn a_voice_in_the_instruments_numbers_is_a_sound() {
    let toy = toy();
    let patch = |id: &str| {
        toy.patch(id)
            .map(|p| p.map(|p| serde_json::from_str::<Value>(&p).unwrap()))
    };
    let soft = patch("soft").unwrap().unwrap();
    assert_eq!(
        soft["metadata"],
        json!({"id": "juno106_soft", "name": "Soft", "version": 1})
    );
    let playing = &soft["playing"];
    assert_eq!(
        (&playing["polyphony"], &playing["gain"]),
        (&json!(4), &json!(0.05))
    );
    assert!(playing.get("gm").is_none());
    // What a sound says itself goes over what its voice says.
    let one = &patch("one").unwrap().unwrap()["playing"];
    assert_eq!((&one["polyphony"], &one["mono"]), (&json!(3), &json!(true)));
    assert_eq!(patch("two"), Ok(None));
    let e = patch("wrong").unwrap_err();
    assert!(e.contains("Wrong") && e.contains("two to a byte"), "{e}");
    let e = patch("lost").unwrap_err();
    assert!(e.contains("Lost") && e.contains("nowhere"), "{e}");
}

#[test]
fn a_file_is_known_by_what_is_in_it() {
    let toy = toy();
    let read = |file: &[u8]| bank_of_file(&[&toy], "File", file);
    let two = [
        0xf0, 0x7d, 1, 0x20, 4, 0xf7, 0xf0, 0x7e, 1, 0xf7, 0xf0, 0x7d, 1, 0, 2, 0xf7,
    ];
    let bank = read(&two).unwrap();
    let programs = bank.programs().iter();
    let of: Vec<_> = programs
        .map(|p| (p.name.as_str(), p.playing.polyphony))
        .collect();
    assert_eq!(of, [("Voice 1", 4), ("Voice 2", 2)]);
    assert!(read(&two[..4]).unwrap_err().contains("damaged"));
    assert!(read(b"MThd").unwrap_err().contains("no DX7 voices"));

    // Every one of a big file has a number.
    let many: Vec<u8> = two[..6].repeat(130);
    let bank = read(&many).unwrap();
    let last = bank.program(1, 0, 1).unwrap();
    assert_eq!((last.name.as_str(), last.program), ("Voice 130", 1));

    // A DX7's voices are none of a classic synth's.
    let dx7 = include_bytes!("../dx7/factory.syx");
    let bank = voice_bank("1A", &dx7[..4_104]).unwrap();
    assert_eq!(
        (bank.programs().len(), bank.programs()[0].name.as_str()),
        (32, "BRASS 1")
    );
}

#[test]
fn a_bank_goes_by_the_synths_name() {
    for classic in ALL {
        let bank = classic_bank(classic.source.name()).unwrap().unwrap();
        assert_eq!(bank.programs().len(), classic.rows.len());
        assert_eq!(bank.name(), classic.source.title());
    }
    assert!(classic_bank("dx7").is_none() && classic_bank("song.json").is_none());
}
