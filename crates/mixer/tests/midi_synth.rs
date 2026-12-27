//! The MIDI synth, heard: every test plays messages to a synth of patches made
//! for it (`common/midi_bank.rs`) and reads the samples.

#![cfg(feature = "songs")]

#[path = "common/midi_bank.rs"]
mod midi_bank;

use cubed_dsp::PortId;
use cubed_midi::Message;
use cubed_mixer::midi::{LiveSounds, MidiBank, MidiSynth, SynthOptions, BLOCK};
use midi_bank::{
    bank, cc, cents, frequency, largest_step, play, synth, Patch, FULL, LEVEL, RATE, TONE,
};
use serde_json::json;

fn on(key: u8, velocity: u8) -> Message {
    on_channel(0, key, velocity)
}

fn on_channel(channel: u8, key: u8, velocity: u8) -> Message {
    Message::NoteOn {
        channel,
        key,
        velocity,
    }
}

fn off(key: u8) -> Message {
    off_channel(0, key)
}

fn off_channel(channel: u8, key: u8) -> Message {
    Message::NoteOff {
        channel,
        key,
        velocity: 64,
    }
}

fn program(channel: u8, program: u8) -> Message {
    Message::ProgramChange { channel, program }
}

fn bend(value: i16) -> Message {
    Message::PitchBend { channel: 0, value }
}

/// A registered parameter of channel 0.
fn rpn(number: u8, msb: u8, lsb: u8) -> [(usize, Message); 4] {
    [
        (0, cc(0, 101, 0)),
        (0, cc(0, 100, number)),
        (0, cc(0, 6, msb)),
        (0, cc(0, 38, lsb)),
    ]
}

/// A synth of one program on channel 0.
fn one(entry: serde_json::Value) -> MidiSynth {
    synth(
        &bank(json!([entry]), json!([])),
        1,
        &SynthOptions::default(),
    )
}

fn steady() -> MidiSynth {
    one(json!({"program": 0, "patch": "steady"}))
}

fn tone() -> MidiSynth {
    one(json!({"program": 0, "patch": "tone"}))
}

/// Where a `steady` note is heard: from the first to past the last sample over
/// half its level.
fn span(sound: &[f32]) -> (usize, usize) {
    let half = |x: &f32| *x > FULL / 2.0;
    (
        sound.iter().position(half).unwrap(),
        sound.iter().rposition(half).unwrap() + 1,
    )
}

#[test]
fn notes_start_and_end_on_their_sample() {
    // Where the patch itself puts a note that starts and ends with a block.
    let (from, to) = span(&play(
        &mut steady(),
        2048,
        &[(0, on(60, 127)), (1024, off(60))],
    ));
    let tail = to - 1024;
    for start in [1, 5, 64, 127, 128, 129, 200, 383] {
        for length in [97, 128, 500, 1001] {
            let messages = [(start, on(60, 127)), (start + length, off(60))];
            let heard = span(&play(&mut steady(), 2048, &messages));
            assert_eq!(
                heard,
                (start + from, start + length + tail),
                "{start} + {length}"
            );
        }
    }
}

#[test]
fn a_note_sounds_the_same_wherever_in_a_block_it_starts() {
    // The oscillator starts its wave with the gate, as a patch does that wants
    // each attack the same.
    let entry = json!({"program": 0, "patch": "tone", "set": [["Osc", "hard_sync", true]]});
    let at = |start: usize| {
        let sound = play(&mut one(entry.clone()), 2048, &[(start, on(57, 100))]);
        sound[start..][..1024].to_vec()
    };
    let reference = at(0);
    for start in [1, 63, 127, 300] {
        let far = at(start)
            .iter()
            .zip(&reference)
            .fold(0.0f32, |a, (x, y)| a.max((x - y).abs()));
        assert!(far < 1e-3, "a note at {start} differs by {far}");
    }
}

#[test]
fn a_note_that_ends_where_it_starts_is_heard() {
    for start in [0, 77, 127] {
        for length in [0, 1, 20] {
            let messages = [(start, on(60, 127)), (start + length, off(60))];
            let sound = play(&mut steady(), 1024, &messages);
            let top = sound.iter().fold(0.0f32, |a, x| a.max(*x));
            assert!(top > 0.5 * FULL, "{length} frames at {start}: {top}");
            assert_eq!(sound[600..], [0.0; 424], "and it ends");
        }
    }
}

#[test]
fn a_velocity_sets_the_level_by_the_general_midi_curve() {
    for velocity in [1, 32, 64, 100, 127] {
        let sound = play(&mut steady(), 1024, &[(0, on(60, velocity))]);
        let expected = FULL * (velocity as f32 / 127.0).powi(2);
        assert!(
            (sound[900] - expected).abs() < 1e-3,
            "{velocity}: {}",
            sound[900]
        );
    }
    let mut flat = one(json!({"program": 0, "patch": "steady", "dynamics": 0, "gain": 0.5}));
    let sound = play(&mut flat, 1024, &[(0, on(60, 20))]);
    assert!((sound[900] - FULL / 2.0).abs() < 1e-3, "{}", sound[900]);
}

/// The pitch a note is heard at after `messages`, as a MIDI note.
fn heard(messages: &[(usize, Message)], key: u8) -> f64 {
    let mut synth = tone();
    play(&mut synth, 256, messages);
    let sound = play(&mut synth, 36_000, &[(0, on(key, 127))]);
    69.0 + cents(frequency(&sound[6_000..], RATE), 69.0) / 100.0
}

#[test]
fn bend_and_tuning_are_exact_to_a_fraction_of_a_cent() {
    let near = |what: &str, heard: f64, expected: f64| {
        let off = 100.0 * (heard - expected);
        assert!(off.abs() < 0.3, "{what}: {off:.3} cents off");
    };
    for key in [24, 60, 69, 100] {
        near("no change", heard(&[], key), key as f64);
    }
    near("bend up", heard(&[(0, bend(8191))], 60), 62.0);
    near("bend down", heard(&[(0, bend(-8192))], 60), 58.0);
    near("half a bend", heard(&[(0, bend(4096))], 60), 61.0);

    let mut octave = rpn(0, 12, 0).to_vec();
    octave.push((0, bend(8191)));
    near("a range of an octave", heard(&octave, 60), 72.0);
    let mut odd = rpn(0, 3, 50).to_vec();
    odd.push((0, bend(-8192)));
    near("a range with cents", heard(&odd, 60), 60.0 - 3.5);

    near("fine tuning", heard(&rpn(1, 96, 0), 60), 60.5);
    near("coarse tuning", heard(&rpn(2, 64 - 5, 0), 60), 55.0);

    let mut transposed = one(json!({"program": 0, "patch": "tone", "transpose": -11.75}));
    let sound = play(&mut transposed, 36_000, &[(0, on(72, 127))]);
    let off = cents(frequency(&sound[6_000..], RATE), 60.25);
    assert!(off.abs() < 0.3, "transposed: {off}");
}

#[test]
fn a_pitch_bend_moves_a_sounding_note_without_a_step() {
    // The largest step of the wave, and of its slope: a corner in it would be
    // heard as a tick.
    let steps = |messages: &[(usize, Message)]| {
        let sound = play(&mut tone(), 28_000, messages);
        let slopes: Vec<f32> = sound[4000..].windows(2).map(|w| w[1] - w[0]).collect();
        (largest_step(&sound[4000..]), largest_step(&slopes))
    };
    // A steady note as high as the wheel goes.
    let steady = steps(&[(0, on(62, 127))]);
    let mut messages = vec![(0, on(60, 127))];
    // The whole way at once, over and over.
    for i in 0..60 {
        let value = if i % 2 == 0 { 8191 } else { -8192 };
        messages.push((4800 + i * 333, bend(value)));
    }
    let bent = steps(&messages);
    assert!(bent.0 < 1.05 * steady.0, "{bent:?} against {steady:?}");
    assert!(bent.1 < 1.1 * steady.1, "{bent:?} against {steady:?}");
}

#[test]
fn the_wheel_shakes_the_pitch_and_not_at_rest() {
    let deviation = |messages: &[(usize, Message)]| {
        let mut synth = tone();
        let mut all = messages.to_vec();
        all.push((0, on(81, 127)));
        let sound = play(&mut synth, 48_000, &all);
        let pitches: Vec<f64> = sound[12_000..]
            .chunks(600)
            .map(|c| cents(frequency(c, RATE), 81.0))
            .collect();
        let top = |sign: f64| pitches.iter().fold(0.0f64, |a, x| a.max(sign * x));
        (top(1.0), top(-1.0))
    };
    let (up, down) = deviation(&[]);
    assert!(up < 0.5 && down < 0.5, "{up} {down}");
    // General MIDI's reach is 50 cents.
    let (up, down) = deviation(&[(0, cc(0, 1, 127))]);
    assert!(
        (35.0..=51.0).contains(&up) && (35.0..=51.0).contains(&down),
        "{up} {down}"
    );
    let pressure = Message::ChannelPressure {
        channel: 0,
        pressure: 127,
    };
    assert!(deviation(&[(0, pressure)]).0 > 35.0);
    let mut wide = rpn(5, 2, 0).to_vec();
    wide.push((0, cc(0, 1, 127)));
    assert!(deviation(&wide).0 > 130.0);
}

/// What a patch is promised: which controller moves which macro, and where each
/// is at rest.
#[test]
fn the_controllers_reach_the_macros() {
    let pressure = |pressure| Message::ChannelPressure {
        channel: 0,
        pressure,
    };
    let key_pressure = |key, pressure| Message::PolyPressure {
        channel: 0,
        key,
        pressure,
    };
    let cases: [(usize, Message, f32); 9] = [
        (0, cc(0, 1, 127), 1.0),
        (0, pressure(127), 1.0),
        (0, key_pressure(60, 127), 1.0),
        (0, key_pressure(61, 127), 0.0),
        (1, cc(0, 74, 127), 1.0),
        (1, cc(0, 74, 0), 0.0),
        (2, cc(0, 71, 127), 1.0),
        (3, cc(0, 2, 127), 1.0),
        (3, cc(0, 1, 127), 0.0),
    ];
    let mut patches = serde_json::Map::new();
    let mut programs = Vec::new();
    for index in 0..4 {
        let name = format!("macro {index}");
        patches.insert(name.clone(), Patch::steady_by(&name, Some(index)));
        programs.push(json!({"program": index, "patch": name, "reverb": 0, "chorus": 0}));
    }
    let bank = json!({"level": LEVEL, "patches": patches, "programs": programs});
    let bank = MidiBank::parse(&bank.to_string()).unwrap();
    for (index, message, moved) in cases {
        let mut synth = synth(&bank, 1, &SynthOptions::default());
        let messages = [
            (0, program(0, index as u8)),
            (0, on(60, 127)),
            (2000, message),
        ];
        let sound = play(&mut synth, 6000, &messages);
        let rest = if index == 1 || index == 2 { 0.5 } else { 0.0 };
        let near = |at: usize, value: f32| (sound[at] / FULL - value).abs() < 5e-3;
        assert!(near(1900, rest), "macro {index} at rest: {}", sound[1900]);
        assert!(near(5900, moved), "{message:?}: {}", sound[5900] / FULL);
        assert!(largest_step(&sound[1900..]) < 0.02, "{message:?} steps");
    }
}

/// The wheel on a setting of the patch's effect: here how much of a rotary speaker is
/// heard, so the level of a steady tone starts to swing, and stops again.
#[test]
fn the_wheel_moves_a_setting_of_an_effect() {
    let mut patch = Patch::new("turning");
    let speaker = patch.doc.add_node("rotary").unwrap();
    patch.set(&speaker, json!({"speed": 2, "mix": 0}));
    let mut patch = patch.json();
    patch["synthState"]["effectChain"] = json!([speaker]);
    let entry = json!({
        "program": 0, "patch": "turning", "reverb": 0, "chorus": 0, "vibrato": {"wheel": 0},
        "wheel": [["rotary", "mix", 0, 1]],
    });
    let bank = json!({"level": LEVEL, "patches": {"turning": patch}, "programs": [entry]});
    let bank = MidiBank::parse(&bank.to_string()).unwrap();
    let mut synth = synth(&bank, 1, &SynthOptions::default());
    let second = RATE as usize;
    let messages = [
        (0, on(69, 127)),
        (second, cc(0, 1, 127)),
        (3 * second, cc(0, 1, 0)),
    ];
    let sound = play(&mut synth, 4 * second, &messages);
    // The peaks of a sine's periods: how far apart the highest and the lowest are.
    let swing = |from: usize| {
        let periods = sound[from..from + second / 2].chunks_exact(110);
        let peaks: Vec<f32> = periods
            .map(|p| p.iter().fold(0.0f32, |a, x| a.max(x.abs())))
            .collect();
        let top = peaks.iter().fold(0.0f32, |a, x| a.max(*x));
        1.0 - peaks.iter().fold(top, |a, x| a.min(*x)) / top
    };
    assert!(swing(second / 4) < 0.01, "at rest: {}", swing(second / 4));
    let turning = swing(2 * second);
    assert!(turning > 0.2, "the wheel up: {turning}");
    let after = swing(3 * second + second / 2);
    assert!(after < 0.01, "down again: {after}");
    // A sine of this pitch and level moves 0.03 from sample to sample.
    assert!(
        largest_step(&sound[100..]) < 0.06,
        "{}",
        largest_step(&sound[100..])
    );
}

#[test]
fn the_velocity_reaches_the_patch_as_well() {
    let mut patch = Patch::new("velocity");
    let nodes = patch.doc.nodes();
    let velocity = nodes.iter().find(|n| n.type_name == "global_velocity");
    let velocity = velocity.unwrap().id.clone();
    let osc = patch.osc.clone();
    patch.connect(&velocity, &osc, PortId::GainMod, 1.0, 0);
    let bank = json!({
        "level": LEVEL,
        "patches": {"velocity": patch.json()},
        "programs": [{"program": 0, "patch": "velocity", "dynamics": 0, "reverb": 0}],
    });
    let bank = MidiBank::parse(&bank.to_string()).unwrap();
    let top = |velocity: u8| {
        let mut synth = synth(&bank, 1, &SynthOptions::default());
        let sound = play(&mut synth, 4800, &[(100, on(60, velocity))]);
        sound.iter().fold(0.0f32, |a, x| a.max(x.abs()))
    };
    let (soft, half, full) = (top(1), top(64), top(127));
    assert!((full - TONE).abs() < 0.01, "{full}");
    assert!((half / full - 64.0 / 127.0).abs() < 0.02, "{half}");
    assert!(soft > 0.0 && soft < 0.02, "{soft}");
}

#[test]
fn the_sustain_pedal_holds_what_is_let_go() {
    let messages = [
        (0, on(60, 127)),
        (500, cc(0, 64, 127)),
        (1000, off(60)),
        (3000, cc(0, 64, 0)),
    ];
    let sound = play(&mut steady(), 4096, &messages);
    assert!(sound[200..3000].iter().all(|x| (x - FULL).abs() < 1e-3));
    assert_eq!(sound[3010..], vec![0.0; sound.len() - 3010]);
}

#[test]
fn the_sostenuto_pedal_holds_only_what_is_down_when_it_goes_down() {
    let messages = [
        (0, on(60, 127)),
        (500, cc(0, 66, 127)),
        (600, on(64, 127)),
        (1000, off(60)),
        (1500, off(64)),
        (3000, cc(0, 66, 0)),
    ];
    let sound = play(&mut steady(), 4096, &messages);
    assert!((sound[900] - 2.0 * FULL).abs() < 1e-3);
    assert!(
        (sound[2900] - FULL).abs() < 1e-3,
        "one held, one not: {}",
        sound[2900]
    );
    assert_eq!(sound[3500], 0.0);
}

#[test]
fn the_soft_pedal_plays_softer_and_only_new_notes() {
    let messages = [(0, on(60, 100)), (500, cc(0, 67, 127)), (1000, on(64, 100))];
    let sound = play(&mut steady(), 2048, &messages);
    let loud = sound[400];
    assert!((sound[900] - loud).abs() < 1e-4);
    let soft = sound[2000] - loud;
    assert!(
        soft > 0.2 * loud && soft < 0.7 * loud,
        "{soft} against {loud}"
    );
}

#[test]
fn a_struck_pedalled_key_does_not_pile_up() {
    // The same key over and over under the pedal, on a sound that rings for long:
    // two at most sound.
    let mut messages = vec![(0, cc(0, 64, 127))];
    for i in 0..20 {
        messages.push((i * 3000, on(60, 127)));
        messages.push((i * 3000 + 500, off(60)));
    }
    let mut synth = one(json!({"program": 0, "patch": "steady",
        "set": [["Env", "attack", 0.01], ["Env", "release", 3.0]]}));
    let sound = play(&mut synth, 60_000, &messages);
    assert_eq!(synth.voices(), 2);
    assert!(sound[59_990] > 1.5 * FULL, "{}", sound[59_990]);
    assert!(sound.iter().all(|x| *x < 3.0 * FULL));
    // The oldest fades out rather than being cut.
    assert!(largest_step(&sound) < 0.01, "{}", largest_step(&sound));
}

/// `steady` with a soft start and end, so that steps in the sound are the
/// synth's doing.
fn soft(polyphony: usize) -> serde_json::Value {
    json!({
        "program": 0, "patch": "steady", "polyphony": polyphony,
        "set": [["Env", "attack", 0.01], ["Env", "release", 0.2]],
    })
}

#[test]
fn stealing_does_not_click() {
    // What one note's own start and end step by.
    let own = largest_step(&play(
        &mut one(soft(4)),
        24_000,
        &[(0, on(60, 127)), (9_000, off(60))],
    ));
    let mut synth = one(soft(4));
    let messages: Vec<_> = (0..60)
        .map(|i| (100 + i * 397, on(36 + i as u8, 127)))
        .collect();
    let sound = play(&mut synth, 24_000, &messages);
    assert_eq!(synth.voices(), 4);
    // A taken voice goes over two milliseconds, while others rise.
    let step = largest_step(&sound);
    let fade = FULL / 96.0;
    assert!(
        step < 1.2 * fade + 4.0 * own,
        "{step}: fade {fade}, own {own}"
    );
    // And every new note is there: four sound at all times once they have begun.
    for i in 10..50 {
        let level = sound[100 + i * 397 + 390];
        assert!(
            (level - 4.0 * FULL).abs() < 0.45 * FULL,
            "note {i}: {level}"
        );
    }
}

#[test]
fn a_chord_that_takes_every_voice_at_once_is_all_heard() {
    let mut synth = one(soft(6));
    let mut messages: Vec<_> = (0..6).map(|i| (0, on(40 + i, 127))).collect();
    messages.extend((0..6).map(|i| (9_000, on(70 + i, 127))));
    // Let go before the last of them can have started.
    messages.push((9_100, off(75)));
    let sound = play(&mut synth, 14_000, &messages);
    assert_eq!(synth.voices(), 6);
    assert!(
        (sound[13_900] - 5.0 * FULL).abs() < 0.2,
        "{}",
        sound[13_900]
    );
    let step = largest_step(&sound[8_000..]);
    assert!(step < 6.0 * 1.3 * FULL / 96.0, "{step}");
}

/// Which keys still sound: `tone`s far apart are told by their frequencies.
fn sounding(sound: &[f32], keys: &[u8]) -> Vec<u8> {
    let loud = |key: u8| {
        let f = 440.0 * ((key as f64 - 69.0) / 12.0).exp2();
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, x) in sound.iter().enumerate() {
            let window = (std::f64::consts::PI * i as f64 / sound.len() as f64)
                .sin()
                .powi(2);
            let (s, c) = (std::f64::consts::TAU * f * i as f64 / RATE as f64).sin_cos();
            re += *x as f64 * c * window;
            im += *x as f64 * s * window;
        }
        4.0 * re.hypot(im) / sound.len() as f64
    };
    keys.iter().copied().filter(|k| loud(*k) > 0.02).collect()
}

#[test]
fn what_is_missed_least_is_taken_first() {
    let four = json!({"program": 0, "patch": "tone", "polyphony": 4,
        "set": [["Env", "release", 2.0]]});
    let play_keys = |messages: &[(usize, Message)]| {
        let mut synth = one(four.clone());
        let sound = play(&mut synth, 24_000, messages);
        sounding(&sound[14_000..], &[45, 57, 64, 71, 78])
    };
    let chord = |velocities: [u8; 4]| -> Vec<(usize, Message)> {
        let keys = [45, 57, 64, 71];
        keys.iter()
            .zip(velocities)
            .enumerate()
            .map(|(i, (key, velocity))| (i * 2000, on(*key, velocity)))
            .collect()
    };
    let with = |mut messages: Vec<(usize, Message)>, more: &[(usize, Message)]| {
        messages.extend(more);
        play_keys(&messages)
    };
    // The quietest of the held ones goes, but not the lowest.
    let last = (12_000, on(78, 100));
    assert_eq!(with(chord([40, 100, 60, 100]), &[last]), [45, 57, 71, 78]);
    // One that was let go goes before a quieter one that is held.
    let let_go = (11_900, off(71));
    assert_eq!(
        with(chord([90, 100, 50, 120]), &[let_go, last]),
        [45, 57, 64, 78]
    );
    // One the pedal alone holds goes before one a finger does.
    let pedalled = [(11_000, cc(0, 64, 127)), let_go, last];
    assert_eq!(with(chord([90, 100, 50, 120]), &pedalled), [45, 57, 64, 78]);
}

#[test]
fn a_whole_synth_has_a_limit_too() {
    let options = SynthOptions {
        max_voices: 10,
        ..SynthOptions::default()
    };
    let bank = bank(json!([soft(16)]), json!([]));
    let mut synth = synth(&bank, 4, &options);
    let mut messages = Vec::new();
    for i in 0..40u8 {
        messages.push((i as usize * 300, on_channel(i % 4, 40 + i, 100)));
    }
    for (at, message) in messages {
        play(&mut synth, BLOCK, &[(at % BLOCK, message)]);
        assert!(synth.voices() <= 10);
    }
    assert_eq!(synth.voices(), 10);
}

#[test]
fn drums_of_a_group_cut_each_other_with_a_short_fade() {
    let long = json!([["Env", "release", 3.0]]);
    let keys = json!([
        // General MIDI's group: the hi-hats.
        {"key": 42, "patch": "steady", "gain": 0.1},
        {"key": 46, "patch": "steady", "set": long},
        {"key": 49, "patch": "steady"},
        // Taken out of the group.
        {"key": 44, "patch": "steady", "group": 0, "gain": 0.1},
    ]);
    let bank = bank(json!([]), keys);
    let struck = |key: u8| {
        let mut synth = synth(&bank, 0, &SynthOptions::default());
        let messages = [
            (0, on_channel(9, 46, 127)),
            (10, off_channel(9, 46)),
            (3000, on_channel(9, key, 127)),
        ];
        play(&mut synth, 4096, &messages)
    };
    let cut = struck(42);
    assert!(
        (cut[2900] - FULL).abs() < 1e-3,
        "a drum ignores its note-off: {}",
        cut[2900]
    );
    assert!((cut[3400] - 0.1 * FULL).abs() < 1e-3, "{}", cut[3400]);
    assert!(
        largest_step(&cut[2900..]) < 0.02,
        "{}",
        largest_step(&cut[2900..])
    );
    // Fast enough to be a cut: gone within ten milliseconds.
    assert!((cut[3480] - 0.1 * FULL).abs() < 1e-3);
    assert!(
        (struck(44)[3400] - 1.1 * FULL).abs() < 1e-2,
        "no group, no cut"
    );
    assert!((struck(49)[3400] - 2.0 * FULL).abs() < 1e-2);
    // The same drum again does not cut itself.
    assert!((struck(46)[3400] - 2.0 * FULL).abs() < 1e-2);
}

#[test]
fn a_held_drum_in_no_group_does_not_hang_when_the_standard_would_cut_it() {
    // By the standard key 42 cuts key 46. This kit says that it does not, and that
    // key 46 sounds for as long as it is held.
    let bank = bank(
        json!([]),
        json!([
            {"key": 42, "patch": "tone", "set": [["Env", "decay", 0.05], ["Env", "sustain", 0.0]]},
            {"key": 46, "patch": "steady", "group": 0, "one_shot": false},
        ]),
    );
    let mut synth = synth(&bank, 1, &SynthOptions::default());
    let messages = [
        (0, on_channel(9, 46, 127)),
        (1_000, on_channel(9, 42, 127)),
        (2_000, off_channel(9, 42)),
        (2_000, off_channel(9, 46)),
    ];
    let sound = play(&mut synth, 48_000, &messages);
    assert!((sound[900] - FULL).abs() < 1e-3);
    assert_eq!(synth.voices(), 0);
}

#[test]
fn a_slide_does_not_carry_on_a_note_that_was_let_go() {
    // Two mono keys struck in a moment on a program that plays chords: the first is
    // let go, and only the shortest gate keeps it open.
    let bank = bank(
        json!([{"program": 0, "patch": "steady", "polyphony": 5}]),
        json!([]),
    );
    let mut synth = synth(&bank, 1, &SynthOptions::default());
    let messages = [
        (0, cc(0, 126, 1)),
        (10, on(43, 100)),
        (20, on(43, 100)),
        (30, on(41, 100)),
        (40, off(43)),
        (50, off(41)),
    ];
    play(&mut synth, 9_600, &messages);
    assert_eq!(synth.voices(), 0);
}

#[test]
fn a_mono_program_struck_fast_leaves_one_note_and_no_other() {
    // Struck faster than the voices before them fade: some notes wait for a voice.
    let bank = bank(
        json!([{"program": 0, "patch": "steady", "mono": true, "legato": false}]),
        json!([]),
    );
    let mut synth = synth(&bank, 1, &SynthOptions::default());
    let keys = [44, 40, 46, 41, 40, 43];
    let mut messages: Vec<_> = (0..6).map(|i| (i * 60, on(keys[i], 127))).collect();
    messages.push((600, off(43)));
    let sound = play(&mut synth, 9_600, &messages);
    assert_eq!(synth.voices(), 1);
    assert!((sound[9_000] - FULL).abs() < 1e-3, "{}", sound[9_000]);
    let messages: Vec<_> = keys.iter().map(|key| (0, off(*key))).collect();
    play(&mut synth, 9_600, &messages);
    assert_eq!(synth.voices(), 0);
}

#[test]
fn keys_that_come_up_together_do_not_bend_a_mono_note_as_it_ends() {
    let bank = bank(
        json!([{"program": 0, "patch": "tone", "mono": true, "set": [["Env", "release", 0.5]]}]),
        json!([]),
    );
    // All notes off, with an older key still down under the one that sounds.
    for (first, second) in [(72, 60), (60, 72)] {
        let mut synth = synth(&bank, 1, &SynthOptions::default());
        let messages = [
            (0, on(first, 127)),
            (4_800, on(second, 127)),
            (9_600, cc(0, 123, 0)),
        ];
        let sound = play(&mut synth, 24_000, &messages);
        let end = cents(frequency(&sound[10_000..19_600], RATE), second as f64);
        assert!(end.abs() < 1.0, "{first} {second}: {end} cents off");
        assert!(largest_step(&sound[9_000..]) < 0.1);
    }
}

#[test]
fn a_mono_program_slides_between_held_keys_and_goes_back() {
    let mut synth = one(
        json!({"program": 0, "patch": "tone", "mono": true, "polyphony": 4,
        "set": [["Env", "attack", 0.05]]}),
    );
    let messages = [
        (0, on(60, 127)),
        (12_000, on(67, 127)),
        (24_000, off(67)),
        (36_000, off(60)),
    ];
    let sound = play(&mut synth, 40_000, &messages);
    let pitch = |from: usize| cents(frequency(&sound[from..from + 9_000], RATE), 0.0) / 100.0;
    for (from, key) in [(2_900, 60.0), (13_000, 67.0), (25_000, 60.0)] {
        assert!(
            (pitch(from) - key).abs() < 0.02,
            "at {from}: {}",
            pitch(from)
        );
    }
    // Legato: no new attack at the change.
    let dip = sound[12_000..12_400]
        .iter()
        .fold(0.0f32, |a, x| a.max(x.abs()));
    assert!(dip > 0.95 * TONE, "{dip}");
    assert!(sound[36_100..].iter().all(|x| *x == 0.0));

    // Without legato each key strikes anew.
    let mut synth = one(
        json!({"program": 0, "patch": "tone", "mono": true, "legato": false,
        "set": [["Env", "attack", 0.05]]}),
    );
    let sound = play(&mut synth, 24_000, &messages[..2]);
    let after = sound[12_300..12_500]
        .iter()
        .fold(0.0f32, |a, x| a.max(x.abs()));
    assert!(after < 0.6 * TONE, "{after}");
    assert_eq!(synth.voices(), 1);
}

#[test]
fn mono_mode_and_portamento_glide() {
    let mut synth = tone();
    let messages = [
        (0, cc(0, 126, 1)),
        (0, cc(0, 65, 127)),
        (0, cc(0, 5, 64)),
        (0, on(57, 127)),
        (12_000, on(69, 127)),
    ];
    let sound = play(&mut synth, 48_000, &messages);
    let pitch = |from: usize| cents(frequency(&sound[from..from + 1_200], RATE), 0.0) / 100.0;
    assert!((pitch(8_000) - 57.0).abs() < 0.1);
    let on_the_way = pitch(17_000);
    assert!(on_the_way > 58.0 && on_the_way < 68.0, "{on_the_way}");
    assert!((pitch(46_000) - 69.0).abs() < 0.1);
    assert!(largest_step(&sound[4_000..]) < TONE * std::f32::consts::TAU * 460.0 / RATE);
}

#[test]
fn a_program_that_was_not_built_is_played_by_the_nearest_and_reported() {
    let bank = bank(
        json!([
            {"program": 0, "patch": "steady"},
            {"program": 18, "patch": "steady", "gain": 0.5},
            {"program": 40, "patch": "steady", "gain": 0.25},
        ]),
        json!([{"key": 36, "patch": "steady"}]),
    );
    let level = |synth: &mut MidiSynth, number: u8| {
        let messages = [(0, program(0, number)), (0, on(60, 127)), (900, off(60))];
        play(synth, 1024, &messages)[800] / FULL
    };
    let sounds = LiveSounds::new()
        .program(0, (0, 0), 0)
        .program(0, (0, 0), 18)
        .kit(9, 0, 1 << 36);
    let mut synth = MidiSynth::new(&bank, sounds.uses(), RATE, &SynthOptions::default()).unwrap();
    for (controller, value) in [(7, 127), (10, 0)] {
        synth.message(0, cc(0, controller, value));
    }
    assert!((level(&mut synth, 18) - 0.5).abs() < 0.01);
    assert!(synth.missing().list().is_empty());
    // An organ for an organ; what was playing for a violin.
    assert!((level(&mut synth, 20) - 0.5).abs() < 0.01);
    assert!((level(&mut synth, 0) - 1.0).abs() < 0.01);
    assert!((level(&mut synth, 40) - 1.0).abs() < 0.01);
    let missing = synth.missing().list();
    assert_eq!(missing.len(), 1);
    assert_eq!(
        (missing[0].program, missing[0].channels, missing[0].keys),
        (40, 1, 1 << 60)
    );
    // Built with what was missing, it is there.
    let mut all = sounds.uses().to_vec();
    all.extend(missing);
    let mut synth = MidiSynth::new(&bank, &all, RATE, &SynthOptions::default()).unwrap();
    for (controller, value) in [(7, 127), (10, 0)] {
        synth.message(0, cc(0, controller, value));
    }
    assert!((level(&mut synth, 40) - 0.25).abs() < 0.01);
    // A drum there is no sound for says nothing.
    let drum = [(0, on_channel(9, 50, 127))];
    assert!(play(&mut synth, 1024, &drum).iter().all(|x| *x == 0.0));
    assert_eq!(synth.missing().list()[0].keys, 1 << 50);
}

#[test]
fn a_note_goes_on_when_its_channel_changes_program() {
    let bank = bank(
        json!([
            {"program": 0, "patch": "steady"},
            {"program": 1, "patch": "steady", "gain": 0.5},
        ]),
        json!([]),
    );
    let mut synth = synth(&bank, 1, &SynthOptions::default());
    let messages = [
        (0, program(0, 0)),
        (0, on(60, 127)),
        (500, program(0, 1)),
        (1000, on(64, 127)),
        (2000, off(60)),
    ];
    let sound = play(&mut synth, 3000, &messages);
    assert!((sound[900] - FULL).abs() < 1e-3);
    assert!((sound[1900] - 1.5 * FULL).abs() < 1e-3);
    assert!(
        (sound[2900] - 0.5 * FULL).abs() < 1e-3,
        "its own key ends it"
    );
}

#[test]
fn volume_expression_and_pan_move_smoothly_and_keep_the_power() {
    let mut messages = vec![(0, on(60, 127))];
    for (i, value) in [0, 127, 20, 127, 64, 127].into_iter().enumerate() {
        messages.push((2000 + i * 1500, cc(0, 7, value)));
        messages.push((2700 + i * 1500, cc(0, 11, 127 - value)));
        messages.push((2900 + i * 1500, cc(0, 11, 127)));
    }
    let sound = play(&mut steady(), 12_000, &messages);
    // A jump over the whole range, over some milliseconds.
    let step = largest_step(&sound[1000..]);
    assert!(step < 0.01, "{step}");
    // Volume by the General MIDI law, 40 log.
    let settled = play(&mut steady(), 4096, &[(0, cc(0, 7, 64)), (0, on(60, 127))])[4000];
    let expected = FULL * (64.0f32 / 127.0).powi(2);
    assert!(
        (settled - expected).abs() < 1e-3,
        "{settled} against {expected}"
    );

    for pan in [0, 1, 30, 64, 100, 127] {
        let mut synth = steady();
        synth.message(0, cc(0, 10, pan));
        synth.message(0, on(60, 127));
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        for _ in 0..40 {
            synth.render(&mut left, &mut right);
        }
        let power = (left[0].powi(2) + right[0].powi(2)).sqrt() / LEVEL;
        assert!((power - FULL).abs() < 2e-3, "pan {pan}: {power}");
        if pan == 127 {
            assert!(left[0].abs() < 1e-6);
        }
    }
}

#[test]
fn the_sends_ring_on_and_then_sleep() {
    let entry = json!({"program": 0, "patch": "tone", "reverb": 1.0, "chorus": 1.0});
    let bank = bank(json!([entry]), json!([]));
    for (reverb, chorus) in [(0, 0), (127, 0), (0, 127)] {
        let mut synth = synth(&bank, 1, &SynthOptions::default());
        let messages = [
            (0, cc(0, 91, reverb)),
            (0, cc(0, 93, chorus)),
            (0, on(69, 127)),
            (4800, off(69)),
        ];
        let sound = play(&mut synth, 9600, &messages);
        let tail = sound[5000..].iter().fold(0.0f32, |a, x| a.max(x.abs()));
        assert_eq!(
            tail > 1e-3,
            reverb + chorus > 0,
            "{reverb} {chorus}: {tail}"
        );
        play(&mut synth, 48_000 * 12, &[]);
        assert!(synth.is_silent(), "{reverb} {chorus}");
        assert!(play(&mut synth, 1024, &[]).iter().all(|x| *x == 0.0));
    }
}

#[test]
fn a_muted_channel_fades_and_comes_back_in_the_middle_of_its_note() {
    let bank = bank(json!([{"program": 0, "patch": "steady"}]), json!([]));
    let mut synth = synth(&bank, 2, &SynthOptions::default());
    play(
        &mut synth,
        1024,
        &[(0, on(60, 127)), (0, on_channel(1, 60, 127))],
    );
    synth.set_audible(!1);
    let muted = play(&mut synth, 48_000 * 5, &[]);
    assert!(largest_step(&muted) < 0.02);
    assert!((muted[1000] - FULL).abs() < 1e-3);
    synth.set_audible(!0);
    let back = play(&mut synth, 1024, &[]);
    assert!(
        (back[1000] - 2.0 * FULL).abs() < 1e-3,
        "held through the mute"
    );
}

#[test]
fn a_sound_that_has_died_away_gives_its_voice_back() {
    // A plucked note held down, and drums, which hear no note-off.
    let plucked = json!([["Env", "decay", 0.1], ["Env", "sustain", 0.0]]);
    let bank = bank(
        json!([{"program": 0, "patch": "tone", "set": plucked}]),
        json!([{"key": 40, "patch": "tone", "note": 60, "set": plucked}]),
    );
    let mut synth = synth(&bank, 1, &SynthOptions::default());
    play(
        &mut synth,
        1024,
        &[(0, on(60, 127)), (0, on_channel(9, 40, 127))],
    );
    assert_eq!(synth.voices(), 2);
    play(&mut synth, 24_000, &[]);
    assert_eq!(synth.voices(), 1, "the drum is over");
    play(&mut synth, 48_000 * 4, &[]);
    assert_eq!(synth.voices(), 0);
    assert!(synth.is_silent());
}

#[test]
fn a_muted_drum_gives_its_voice_back_too() {
    let plucked = json!([["Env", "decay", 0.1], ["Env", "sustain", 0.0]]);
    let bank = bank(
        json!([]),
        json!([{"key": 40, "patch": "tone", "note": 60, "set": plucked}]),
    );
    let mut synth = synth(&bank, 1, &SynthOptions::default());
    synth.set_audible(0);
    play(&mut synth, 1024, &[(0, on_channel(9, 40, 127))]);
    assert_eq!(synth.voices(), 1);
    play(&mut synth, 48_000 * 4, &[]);
    assert_eq!(synth.voices(), 0);
    assert!(synth.is_silent());
}

/// A synth whose only sound is drum 40, by a patch of its own.
fn drum(patch: serde_json::Value) -> MidiSynth {
    let bank = json!({
        "level": LEVEL,
        "patches": {"drum": patch},
        "kits": [{"keys": [{"key": 40, "patch": "drum", "reverb": 0.0}]}],
    });
    let bank = MidiBank::parse(&bank.to_string()).unwrap();
    let sounds = LiveSounds::new().kit(9, 0, 1 << 40);
    MidiSynth::new(&bank, sounds.uses(), RATE, &SynthOptions::default()).unwrap()
}

#[test]
fn a_drum_with_a_pause_in_it_plays_to_its_end() {
    // Debris that falls a second after the note.
    let mut patch = Patch::new("debris");
    let grains = patch.doc.add_node("particles").unwrap();
    patch.set(
        &grains,
        json!({"mode": 1, "delay": 1.0, "time": 0.3, "density": 500.0}),
    );
    let mixer = patch.mixer.clone();
    patch.connect(&grains, &mixer, PortId::AudioInput0, 1.0, 2);
    let osc = patch.osc.clone();
    patch.set(&osc, json!({"gain": 0.0}));
    let mut synth = drum(patch.json());
    let sound = play(&mut synth, 72_000, &[(0, on_channel(9, 40, 127))]);
    let top = |from: usize| {
        sound[from..][..12_000]
            .iter()
            .fold(0.0f32, |a, x| a.max(x.abs()))
    };
    assert_eq!(top(30_000), 0.0);
    assert!(top(48_000) > 0.01, "the debris: {}", top(48_000));
    play(&mut synth, 48_000 * 2, &[]);
    assert_eq!(synth.voices(), 0);
}

#[test]
fn a_flood_of_notes_piles_up_no_voices() {
    let bank = bank(
        json!([{"program": 0, "patch": "steady", "polyphony": 6}]),
        json!([]),
    );
    let options = SynthOptions {
        max_voices: 5,
        ..SynthOptions::default()
    };
    let mut synth = synth(&bank, 1, &options);
    for block in 0..4 {
        // A host that was held up sends all it has at once: the key it holds in
        // the end is the one that has to sound.
        for key in 0..100 {
            synth.message(0, on(key, 100));
            synth.message(0, off(key));
        }
        synth.message(0, on(100 + block, 127));
        assert!(synth.voices() <= 5, "{} voices", synth.voices());
        play(&mut synth, BLOCK, &[]);
        assert!(synth.voices() <= 5, "{} voices", synth.voices());
    }
    let sound = play(&mut synth, 9_600, &[]);
    assert_eq!(synth.voices(), 4);
    assert!((sound[9_000] - 4.0 * FULL).abs() < 1e-3, "{}", sound[9_000]);
    // A song writes such a flood over the block.
    for _ in 0..4 {
        for frame in 0..BLOCK {
            synth.message(frame, on(frame as u8 & 0x7F, 100));
        }
        play(&mut synth, BLOCK, &[]);
        assert!(synth.voices() <= 5, "{} voices", synth.voices());
    }
}

#[test]
fn a_preview_that_waits_for_a_voice_ends_as_well() {
    let bank = bank(
        json!([{"program": 0, "patch": "steady", "polyphony": 8}]),
        json!([]),
    );
    let mut synth = synth(&bank, 1, &SynthOptions::default());
    let chord: Vec<_> = (0..8).map(|i| (0, on(40 + i, 127))).collect();
    play(&mut synth, 4096, &chord);
    // More than the spare voices, in one block.
    for note in 60..65 {
        synth.preview_on(0, note, 1.0, 0);
        synth.preview_off();
    }
    play(&mut synth, 4096, &[]);
    assert_eq!(synth.preview(), None);
}

#[test]
fn a_patch_that_blows_up_does_not_take_the_others_with_it() {
    // A level no editor writes, as a damaged file may have it.
    let mut blown = Patch::steady("blown");
    let envelopes = blown["synthState"]["envelopes"].as_object_mut().unwrap();
    for envelope in envelopes.values_mut() {
        envelope["sustain"] = json!(1e12);
    }
    let mut patches = midi_bank::patches();
    patches["blown"] = blown;
    let bank = json!({
        "patches": patches,
        "programs": [
            {"program": 0, "patch": "tone", "reverb": 0.0},
            {"program": 1, "patch": "blown", "reverb": 0.0},
        ],
    });
    let bank = MidiBank::parse(&bank.to_string()).unwrap();
    let mut synth = synth(&bank, 2, &SynthOptions::default());
    let loudest = |sound: &[f32]| sound.iter().fold(0.0f32, |a, x| a.max(x.abs()));
    let before = loudest(&play(&mut synth, 9_600, &[(0, on(60, 100))]));
    let blown = [
        (0, program(1, 1)),
        (0, on_channel(1, 60, 127)),
        (4_800, off_channel(1, 60)),
    ];
    play(&mut synth, 9_600, &blown);
    let after = loudest(&play(&mut synth, 9_600, &[]));
    assert!(
        before > 1.0 && (after / before - 1.0).abs() < 0.01,
        "{before} {after}"
    );
}

#[test]
fn all_sound_off_is_quick_and_does_not_click() {
    let messages = [(0, on(60, 127)), (3000, cc(0, 120, 0))];
    let sound = play(&mut steady(), 4096, &messages);
    assert!(largest_step(&sound[2000..]) < 1.05 * FULL / 96.0);
    assert!(sound[3200..].iter().all(|x| *x == 0.0));
}

#[test]
fn a_reset_by_sysex_is_understood() {
    let mut synth = steady();
    play(&mut synth, 1024, &[(0, cc(0, 7, 20)), (0, on(60, 127))]);
    // General MIDI on.
    synth.sysex(0, &[0x7E, 0x7F, 0x09, 0x01]);
    let sound = play(
        &mut synth,
        4096,
        &[(1024, cc(0, 10, 0)), (1024, on(60, 127))],
    );
    assert!(sound[900].abs() < 1e-6, "the reset ends the note");
    let expected = FULL * (100.0f32 / 127.0).powi(2);
    assert!(
        (sound[4000] - expected).abs() < 1e-3,
        "{} at volume 100",
        sound[4000]
    );
}

/// A small generator, so that a failure can be had again.
struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> u8 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 24) as u8
    }
}

/// Everything a MIDI cable can carry and a good deal it cannot, for `blocks`
/// blocks; what came out.
fn storm(seed: u64, blocks: usize) -> Vec<f32> {
    let bank = bank(
        json!([
            {"program": 0, "patch": "tone", "polyphony": 4, "vibrato": {"depth": 30}},
            {"program": 9, "patch": "tone", "mono": true, "glide": 0.05, "reverb": 1, "chorus": 1},
            {"program": 80, "patch": "steady", "one_shot": true},
        ]),
        json!([
            {"key": 36, "patch": "tone", "note": 40},
            {"key": 42, "patch": "steady"},
            {"key": 46, "patch": "steady"},
        ]),
    );
    let options = SynthOptions {
        max_voices: 24,
        ..SynthOptions::default()
    };
    let mut synth = synth(&bank, 16, &options);
    let mut dice = Dice(seed);
    let mut out = Vec::new();
    for _ in 0..blocks {
        for _ in 0..dice.roll() % 12 {
            // Frames out of order and past the end of the block, too.
            let frame = dice.roll() as usize;
            let (status, a, b) = (dice.roll() | 0x80, dice.roll(), dice.roll());
            match dice.roll() % 16 {
                0 => {
                    let head: &[u8] = match dice.roll() % 4 {
                        0 => &[0x41, 0x10, 0x42, 0x12, 0x40],
                        1 => &[0x43, 0x10, 0x4C],
                        2 => &[0x7F, 0x7F, 0x04],
                        _ => &[0x7E, 0x7F, 0x08],
                    };
                    let mut data = head.to_vec();
                    data.extend((0..dice.roll() % 40).map(|_| dice.roll()));
                    synth.sysex(frame, &data);
                }
                1 => synth.message(
                    frame,
                    Message::PitchBend {
                        channel: status,
                        value: i16::from_le_bytes([a, b]),
                    },
                ),
                // Fields out of their range, as code that builds messages may.
                2 => synth.message(
                    frame,
                    Message::ControlChange {
                        channel: status,
                        controller: a,
                        value: b,
                    },
                ),
                3..=6 => synth.message(frame, on_channel(status, a, b)),
                _ => {
                    if let Some(message) = Message::from_parts(status, a, b) {
                        synth.message(frame, message);
                    }
                }
            }
        }
        match dice.roll() {
            0 => synth.set_audible(u16::from_le_bytes([dice.roll(), dice.roll()])),
            1 => synth.silence(),
            2 => synth.preview_on(dice.roll() as usize % 60, dice.roll(), 2.0, 700),
            _ => {}
        }
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        synth.render(&mut left, &mut right);
        assert!(synth.voices() <= 24);
        out.extend(left);
        out.extend(right);
    }
    out
}

#[test]
fn garbage_is_played_without_harm_and_the_same_every_time() {
    for seed in 1..=6 {
        let sound = storm(seed * 0x9E37_79B9, 1500);
        assert!(
            sound.iter().all(|x| x.abs() < 1.0),
            "seed {seed}: over full scale"
        );
        assert!(sound.iter().any(|x| *x != 0.0));
    }
    assert!(
        storm(99, 800) == storm(99, 800),
        "the same messages, the same sound"
    );
}

#[test]
fn the_grand_pedal_opens_the_other_strings_while_a_key_is_still_down() {
    let note = |pedal| {
        let sounds = LiveSounds::new().program(0, (0, 0), 0);
        let mut synth = MidiSynth::new(
            MidiBank::general_midi(),
            sounds.uses(),
            RATE,
            &SynthOptions::default(),
        )
        .unwrap();
        play(
            &mut synth,
            48_000,
            &[
                (0, cc(0, 91, 0)),
                (0, cc(0, 93, 0)),
                (0, on(60, 105)),
                (8192, cc(0, 64, pedal)),
                (32_768, cc(0, 64, 0)),
            ],
        )
    };
    let up = note(0);
    let difference = |pedal| {
        let sound = note(pedal);
        assert_eq!(up[..8192], sound[..8192]);
        let error = |from, to| {
            (from..to)
                .map(|i: usize| (sound[i] - up[i]).powi(2))
                .sum::<f32>()
        };
        let during = error(16_384, 32_768);
        assert!(error(42_000, 48_000) < 0.05 * during);
        during
    };
    let half = difference(64);
    let down = difference(127);
    assert!(half > 0.0 && down > half);
}
