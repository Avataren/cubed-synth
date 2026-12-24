//! The bank of a MIDI synth: what it finds for a song, and what it says about a
//! mistake.

#![cfg(feature = "songs")]

#[path = "../examples/gm_bank/main.rs"]
mod gm_bank;
#[path = "common/midi_bank.rs"]
mod midi_bank;

use cubed_midi::gm;
use cubed_mixer::midi::{LiveSounds, MidiBank, MidiSynth, SynthOptions, BLOCK};
use midi_bank::{cc, patches, play, Patch, RATE};
use serde_json::{json, Value};

fn parse(bank: Value) -> Result<MidiBank, String> {
    MidiBank::parse(&bank.to_string())
}

fn with(programs: Value, kits: Value) -> Result<MidiBank, String> {
    parse(json!({"patches": patches(), "programs": programs, "kits": kits}))
}

#[test]
fn a_song_gets_the_nearest_sound_a_bank_has() {
    let bank = with(
        json!([
            {"program": 0, "patch": "tone", "name": "main"},
            {"program": 0, "bank": 8, "patch": "tone", "name": "variation"},
            {"program": 0, "bank": [121, 1], "patch": "tone", "name": "two bytes"},
            {"program": 5, "also": [16, [0, 3]], "patch": "tone", "name": "shared"},
            {"program": 40, "patch": "tone"},
        ]),
        json!([
            {"program": 0, "name": "standard", "keys": [
                {"key": 36, "patch": "tone", "note": 40},
                {"key": 38, "patch": "tone"},
            ]},
            {"program": 25, "name": "machine", "base": 0, "keys": [{"key": 36, "patch": "steady"}]},
        ]),
    )
    .unwrap();
    let name = |msb, lsb, program| bank.program(msb, lsb, program).map(|p| p.name.as_str());
    assert_eq!(name(0, 0, 0), Some("main"));
    assert_eq!(name(8, 0, 0), Some("variation"));
    assert_eq!(name(8, 4, 0), Some("variation"), "the other byte unknown");
    assert_eq!(name(121, 1, 0), Some("two bytes"));
    assert_eq!(name(77, 0, 0), Some("main"), "an unknown bank");
    assert_eq!(name(16, 0, 5), Some("shared"));
    assert_eq!(name(0, 3, 5), Some("shared"));
    assert_eq!(name(0, 0, 4), Some("shared"), "the nearest of the family");
    assert_eq!(
        name(0, 0, 44),
        Some(gm::program_name(40)),
        "named by General MIDI"
    );
    assert_eq!(name(0, 0, 60), None, "an empty family");

    assert_eq!(bank.kit(25).unwrap().name, "machine");
    assert_eq!(bank.kit(99).unwrap().name, "standard");
    let machine = bank.kit(25).unwrap();
    assert_eq!(machine.keys().collect::<Vec<_>>(), [36, 38]);
    assert_eq!(bank.patch_name(&machine.drum(36).unwrap().sound), "steady");
    assert_eq!(
        bank.patch_name(&machine.drum(38).unwrap().sound),
        "tone",
        "from its base"
    );
    let drum = bank.kit(0).unwrap().drum(36).unwrap();
    assert_eq!(
        (drum.note, drum.name.as_str()),
        (40.0, gm::drum_at(36).unwrap().name)
    );
    assert!(bank
        .warnings()
        .iter()
        .any(|w| w.contains("program 60") && w.contains("silent")));
}

#[test]
fn a_change_of_a_parameter_reaches_the_patch() {
    let bank = with(
        json!([
            {"program": 0, "patch": "tone", "set": [["Env", "release", 1.25], ["Osc", "gain", 0.5]]},
            {"program": 1, "patch": "tone"},
        ]),
        json!([]),
    )
    .unwrap();
    let release = |program: u8| {
        let sound = &bank.program(0, 0, program).unwrap().sound;
        let patch: Value = serde_json::from_str(&bank.patch_json(sound)).unwrap();
        let envelopes = patch["synthState"]["envelopes"]
            .as_object()
            .unwrap()
            .clone();
        envelopes.values().next().unwrap()["release"]
            .as_f64()
            .unwrap()
    };
    assert_eq!(release(0), 1.25);
    assert_eq!(release(1), 0.0, "and only that use of it");
}

#[test]
fn drums_with_the_same_sound_share_an_engine() {
    let bank = with(
        json!([]),
        json!([{"keys": [
            {"key": 41, "patch": "tone", "note": 40},
            {"key": 43, "patch": "tone", "note": 45, "gain": 0.5},
            {"key": 45, "patch": "tone", "set": [["Env", "decay", 1.0], ["Osc", "gain", 0.5]]},
            {"key": 47, "patch": "tone", "set": [["Osc", "gain", 0.5], ["Env", "decay", 1.0]]},
            {"key": 48, "patch": "tone", "pan": 0.5},
        ]}]),
    )
    .unwrap();
    let engines = |keys: &[u8]| {
        let keys = keys.iter().fold(0, |bits, k| bits | 1u128 << k);
        let sounds = LiveSounds::new().kit(9, 0, keys);
        MidiSynth::new(&bank, sounds.uses(), RATE, &SynthOptions::default())
            .unwrap()
            .engines()
    };
    assert_eq!(engines(&[41, 43]), 1);
    assert_eq!(engines(&[45, 47]), 1, "whatever the order of the changes");
    assert_eq!(engines(&[41, 45, 48]), 3);
    assert_eq!(engines(&[41, 60]), 1, "a key without a drum costs nothing");
}

#[test]
fn mistakes_are_named() {
    let program = |entry: Value| with(json!([{"program": 1, "patch": "tone"}, entry]), json!([]));
    let drum = |entry: Value| with(json!([]), json!([{"name": "Kit", "keys": [entry]}]));
    let says = |result: Result<MidiBank, String>, parts: &[&str]| {
        let why = result.expect_err(&format!("{parts:?} passed"));
        for part in parts {
            assert!(why.contains(part), "'{why}' does not say '{part}'");
        }
    };
    says(MidiBank::parse("{"), &["not JSON"]);
    says(parse(json!([])), &["bank", "not an object"]);
    says(parse(json!({"programs": []})), &["patches"]);
    says(
        program(json!({"patch": "tone"})),
        &["programs[1]", "program"],
    );
    says(
        program(json!({"program": 128, "patch": "tone"})),
        &["programs[1]", "127"],
    );
    says(program(json!({"program": 2})), &["programs[1]", "patch"]);
    says(
        program(json!({"program": 2, "patch": "tune", "name": "Lead"})),
        &["programs[1] (Lead)", "tune"],
    );
    says(
        program(json!({"program": 2, "patch": "tone", "volume": 1})),
        &["programs[1]", "unknown key 'volume'", "gain"],
    );
    says(
        program(json!({"program": 1, "patch": "tone"})),
        &["programs[1]", "taken"],
    );
    says(
        program(json!({"program": 2, "patch": "tone", "gain": -1})),
        &["gain", "-1"],
    );
    says(
        program(json!({"program": 2, "patch": "tone", "polyphony": 0})),
        &["polyphony"],
    );
    says(
        program(json!({"program": 2, "patch": "tone", "bank": 200})),
        &["bank", "200"],
    );
    says(
        program(json!({"program": 2, "patch": "tone", "set": [["Filter", "cutoff", 1]]})),
        &["programs[1]", "tone", "Filter"],
    );
    says(
        program(json!({"program": 2, "patch": "tone", "set": [["Env", "atack", 1]]})),
        &["programs[1]", "Env", "atack"],
    );
    says(
        program(json!({"program": 2, "patch": "tone", "vibrato": {"speed": 1}})),
        &["programs[1]", "vibrato", "speed"],
    );
    // The wheel moves settings of effects, those that change without a click.
    let mut turning = Patch::new("turning");
    turning.doc.add_node("rotary").unwrap();
    let id = turning.doc.effects().last().unwrap().id.clone();
    let mut turning = turning.json();
    turning["synthState"]["effectChain"] = json!([id]);
    let wheel = |change: Value| {
        let entry = json!({"program": 2, "patch": "turning", "wheel": [change]});
        parse(json!({"patches": {"turning": turning}, "programs": [entry]}))
    };
    wheel(json!(["rotary", "speed", "Slow", "Fast"])).unwrap();
    wheel(json!([id, "mix", 0.25, 1])).unwrap();
    says(
        wheel(json!(["rotary", "speed", "Slow"])),
        &["wheel", "rest"],
    );
    says(
        wheel(json!(["rotary", "speed", "Slow", "Brisk"])),
        &["speed", "Brisk"],
    );
    says(
        wheel(json!(["rotary", "mix", 0, 2])),
        &["programs[0]", "mix", "2"],
    );
    says(
        wheel(json!(["rotary", "wobble", 0, 1])),
        &["rotary", "wobble"],
    );
    says(wheel(json!(["Osc", "gain", 0, 1])), &["Osc", "macro 0"]);
    says(
        drum(json!({"patch": "tone"})),
        &["kits[0] (Kit)", "keys[0]", "key"],
    );
    says(
        drum(json!({"key": 36, "patch": "tone", "pan": 2})),
        &["(key 36)", "pan"],
    );
    says(
        with(json!([]), json!([{"program": 8, "base": 0, "keys": []}])),
        &["kits[0]", "base"],
    );
    // The default chain of eight effects would cost megabytes an instrument.
    let mut all = patches();
    all["tone"]["synthState"]
        .as_object_mut()
        .unwrap()
        .remove("effectChain");
    says(parse(json!({"patches": all})), &["tone", "effectChain"]);
    says(
        parse(json!({"patches": patches(), "reverb": {"effect": "echo"}})),
        &["reverb", "echo"],
    );
    says(
        parse(json!({"patches": patches(), "chorus": {"params": {"speed": 1}}})),
        &["chorus", "speed"],
    );
}

/// The bank in the crate is what its source writes: nobody edited the file, or
/// forgot to write it again.
#[test]
fn the_bank_of_the_crate_is_the_one_its_source_writes() {
    let file = include_str!("../src/midi/general_midi.json");
    let written = gm_bank::written(None);
    let differs = file.lines().zip(written.lines()).find(|(a, b)| a != b);
    if let Some((file, _)) = differs {
        let entry: String = file.trim().chars().take(80).collect();
        panic!("general_midi.json is not up to date, from {entry}: run the example gm_bank");
    }
    assert_eq!(file.len(), written.len());
}

/// The bank in the crate, whichever it is: it has everything a General MIDI song
/// asks for, and all of it plays.
#[test]
fn the_bank_of_the_crate_is_whole() {
    let bank = MidiBank::general_midi();
    assert!(bank.kit(0).is_some());
    for number in 0..128u8 {
        assert!(bank.program(0, 0, number).is_some(), "program {number}");
    }
    let heard = |sounds: &LiveSounds, channel: u8, key: u8, what: &str| {
        let mut synth =
            MidiSynth::new(bank, sounds.uses(), RATE, &SynthOptions::default()).unwrap();
        let note = cubed_midi::Message::NoteOn {
            channel,
            key,
            velocity: 100,
        };
        let messages = [(0, cc(channel, 7, 100)), (0, note)];
        let sound = play(&mut synth, 300 * BLOCK, &messages);
        let top = sound.iter().fold(0.0f32, |a, x| a.max(x.abs()));
        assert!(top.is_finite() && top > 1e-3, "{what}: {top}");
    };
    let mut all: Vec<(LiveSounds, u8, u8, String)> = Vec::new();
    for program in bank.programs() {
        let sounds = LiveSounds::new().program(0, program.banks[0], program.program);
        all.push((sounds, 0, 60, program.name.clone()));
    }
    for kit in bank.kits() {
        for key in kit.keys() {
            let sounds = LiveSounds::new().kit(9, kit.program, 1 << key);
            all.push((sounds, 9, key, format!("{} key {key}", kit.name)));
        }
    }
    // Hundreds of sounds take minutes one by one in a debug build.
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for some in all.chunks(all.len().div_ceil(threads)) {
            let heard = &heard;
            scope.spawn(move || {
                for (sounds, channel, key, what) in some {
                    heard(sounds, *channel, *key, what);
                }
            });
        }
    });
}
