//! A patch that says how it is played (`playing`): the same level, pitch and brightness
//! from a cell of a song as from a note played on the patch alone, and nothing at all of
//! it for a patch without. (A key and a clip note are held to the cell in
//! `src/midi/part.rs`, which plays them.)

#![cfg(feature = "songs")]

#[path = "common/midi_bank.rs"]
mod common;

use std::sync::Arc;

use common::Patch;
use cubed_dsp::patch_edit::PatchDoc;
use cubed_mixer::midi::{Manner, MidiBank};
use cubed_mixer::songs::{BankSlot, NativeBuild, VoiceBank};
use cubed_mixer::{Source, SourceEvent, SynthBuild, SynthSource};
use cubed_tracker::native::{NativeCommand, NativeCtx, PatchInfo, VolumeEnd};
use serde_json::{json, Value};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

fn with(mut patch: Value, playing: Value) -> String {
    patch["playing"] = playing;
    patch.to_string()
}

fn hz(note: f64) -> f64 {
    440.0 * ((note - 69.0) / 12.0).exp2()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
}

fn db(a: f32, b: f32) -> f32 {
    20.0 * (a / b).log10()
}

fn bits(x: &[f32]) -> Vec<u32> {
    x.iter().map(|s| s.to_bits()).collect()
}

/// A bank with one patch in slot 1, and what track 0 tells it at frame 0.
fn cells(patch: &str, volume: f32, commands: &[(f64, NativeCommand)], frames: usize) -> Vec<f32> {
    let slot = BankSlot {
        slot: 1,
        patch: Arc::from(patch),
        volume,
    };
    let mut bank = VoiceBank::build(&[slot], RATE, &NativeBuild::default()).unwrap();
    for (time, command) in commands {
        let ctx = NativeCtx {
            time: *time,
            order: 0,
            pattern: 0,
            row: 0,
            track: 0,
            instrument: 1,
            tick_seconds: 0.02,
        };
        bank.command(0, &ctx, command);
    }
    let mut out = Vec::new();
    let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
    for block in 0..frames / BLOCK {
        bank.render_block((block * BLOCK) as u64, &mut l, &mut r);
        out.extend(l.iter().zip(&r).map(|(l, r)| 0.5 * (l + r)));
    }
    out
}

fn note_on(note: f64, velocity: u8) -> NativeCommand {
    NativeCommand::NoteOn {
        midi: note,
        velocity,
        frequency: hz(note),
        pan: None,
        offset: None,
    }
}

fn cell(patch: &str, note: f64, velocity: u8, frames: usize) -> Vec<f32> {
    cells(patch, 1.0, &[(0.0, note_on(note, velocity))], frames)
}

/// The patch played alone, as the Synth tab does.
fn alone(patch: &str, note: u8, velocity: u8, frames: usize) -> Vec<f32> {
    let mut synth = SynthSource::from_patch(patch, RATE).unwrap();
    synth.event(on(note, velocity));
    pull(&mut synth, frames)
}

fn on(note: u8, velocity: u8) -> SourceEvent {
    SourceEvent::NoteOn {
        note,
        velocity: velocity as f32 / 127.0,
        duration: 0,
    }
}

fn pull(synth: &mut SynthSource, frames: usize) -> Vec<f32> {
    let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
    synth.render(&mut l, &mut r);
    l.iter().zip(&r).map(|(l, r)| 0.5 * (l + r)).collect()
}

#[test]
fn a_program_of_the_bank_says_in_a_patch_what_the_bank_says_of_it() {
    let bank = MidiBank::general_midi();
    let mut wheels = 0;
    for program in bank.programs() {
        let patch = bank.song_patch(program);
        let info = PatchInfo::parse(&patch).unwrap();
        assert!(
            info.problems.is_empty(),
            "{}: {:?}",
            program.name,
            info.problems
        );
        assert_eq!(Manner::of_patch(&info, &patch), program.manner());
        assert_eq!(info.name, program.name);
        assert_eq!(info.macro_values, [0.0, 0.5, 0.5, 0.0], "{}", program.name);
        let gm = info.playing.as_ref().unwrap().gm.unwrap();
        assert_eq!((gm.program, gm.bank), (program.program, program.banks[0]));
        wheels += info.playing.as_ref().unwrap().wheel.len();
        // An editor keeps it.
        let mut doc = PatchDoc::from_json(&patch).unwrap();
        assert!(doc.validate().is_empty());
        doc.set_name("another");
        let edited = PatchInfo::parse(&doc.to_json()).unwrap();
        assert_eq!(edited.playing, info.playing);
    }
    assert!(wheels > 0, "no program moves an effect with the wheel");
}

/// How the level falls with the velocity, and how loud the loudest are, wherever they are
/// played: of the programs that are as loud each time they are played (a noise is not, nor
/// is a reed that catches a little differently).
#[test]
fn a_cell_and_a_note_alone_are_equally_loud() {
    let bank = MidiBank::general_midi();
    let mut programs: Vec<_> = bank.programs().iter().collect();
    programs.sort_by(|a, b| b.playing.gain.total_cmp(&a.playing.gain));
    let frames = 24_000 / BLOCK * BLOCK;
    let (mut compared, mut loudest) = (0, 0.0f32);
    // The loudest, and every third of the bank in its own order: which ones that are does not
    // change with their levels.
    let first = programs.iter().copied().take(12);
    for program in first.chain(bank.programs().iter().step_by(3)) {
        let patch = bank.song_patch(program);
        for velocity in [127, 90, 40] {
            // (Each time it is built it draws other random numbers.)
            let play = || rms(&alone(&patch, 60, velocity, frames));
            let alone = play();
            if (0..9).any(|_| db(play(), alone).abs() > 0.1) {
                continue;
            }
            compared += 1;
            loudest = loudest.max(program.playing.gain);
            // (The middle of five: a bow may catch differently once in a hundred times.)
            let mut apart = [0; 5].map(|_| db(rms(&cell(&patch, 60.0, velocity, frames)), alone));
            apart.sort_by(f32::total_cmp);
            let apart = apart[2];
            assert!(
                apart.abs() < 0.5,
                "{} at {velocity}: a cell is {apart:.2} dB louder",
                program.name
            );
        }
    }
    assert!(compared > 40 && loudest > 3.0, "{compared}, {loudest}");
}

#[test]
fn the_level_law_is_the_gain_times_the_curve_of_the_velocity() {
    let steady = |playing: Value| with(Patch::steady("steady"), playing);
    let full = rms(&cell(&Patch::steady("steady").to_string(), 60.0, 127, 2_560)[1_280..]);
    for (gain, dynamics) in [(1.0, 1.0), (3.0, 1.0), (3.0, 0.5), (0.25, 0.0), (2.0, 2.0)] {
        let patch = steady(json!({"gain": gain, "dynamics": dynamics}));
        for velocity in [127u8, 64, 1] {
            let x = velocity as f32 / 127.0;
            let expected = gain * (x * x).powf(dynamics) * full;
            for sound in [
                cell(&patch, 60.0, velocity, 2_560),
                alone(&patch, 60, velocity, 2_560),
            ] {
                let level = rms(&sound[1_280..]);
                assert!(
                    (level - expected).abs() < 1e-3 * expected.max(1e-3),
                    "gain {gain}, dynamics {dynamics}, velocity {velocity}: {level}, not {expected}"
                );
            }
        }
        // A volume of the cells is a level, whatever the patch makes of a velocity, and the
        // slot's volume is a plain factor on both sides of full scale.
        let quieter = NativeCommand::Volume {
            volume: 0.5,
            end: VolumeEnd::Step,
        };
        let sound = cells(
            &patch,
            1.5,
            &[(0.0, note_on(60.0, 127)), (0.02, quieter)],
            2_560,
        );
        let expected = 1.5 * gain * 0.5 * full;
        let level = rms(&sound[1_280..]);
        assert!(
            (level - expected).abs() < 1e-3 * expected,
            "gain {gain}, dynamics {dynamics}: {level}, not {expected}"
        );
    }
}

/// The volume column of a row without a note is a velocity, as at the note, and leaves the
/// level that a `Cxx` set alone.
#[test]
fn a_volume_column_strikes_a_note_that_sounds_anew_in_level_only() {
    for (dynamics, share) in [(0.0, 1.0f32), (1.0, 0.25)] {
        let playing = json!({"gain": 2.0, "dynamics": dynamics});
        let patch = with(Patch::steady("steady"), playing);
        let slot = BankSlot {
            slot: 1,
            patch: Arc::from(&*patch),
            volume: 1.0,
        };
        let mut bank = VoiceBank::build(&[slot], RATE, &NativeBuild::default()).unwrap();
        assert!(bank.has_law(1) && !bank.has_law(2));
        let ctx = NativeCtx {
            time: 0.0,
            order: 0,
            pattern: 0,
            row: 0,
            track: 0,
            instrument: 1,
            tick_seconds: 0.02,
        };
        let half = NativeCommand::Volume {
            volume: 0.5,
            end: VolumeEnd::Step,
        };
        bank.command(0, &ctx, &note_on(60.0, 127));
        bank.command(0, &ctx, &half);
        let level = |bank: &mut VoiceBank, from: u64| {
            let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
            let mut out = Vec::new();
            for block in 0..20 {
                bank.render_block(from + block * BLOCK as u64, &mut l, &mut r);
                out.extend(l);
            }
            rms(&out[1_280..])
        };
        let before = level(&mut bank, 0);
        let later = NativeCtx {
            time: 20.0 * BLOCK as f64 / RATE as f64,
            ..ctx
        };
        bank.velocity(20 * BLOCK as u64, &later, 0.5);
        let after = level(&mut bank, 20 * BLOCK as u64);
        assert!(before > 0.01);
        assert!(
            (after / before - share).abs() < 1e-2,
            "dynamics {dynamics}: {after}, {before}"
        );
    }
}

/// `C00` and a slide to the bottom end a sound, an organ's too, whose level does not follow
/// the velocity; and a note struck with nothing is none.
#[test]
fn a_volume_of_nothing_is_silence_whatever_the_dynamics() {
    let down = |end| NativeCommand::Volume { volume: 0.0, end };
    for dynamics in [0.0, 0.5, 1.0] {
        let patch = with(Patch::steady("steady"), json!({"dynamics": dynamics}));
        for end in [
            VolumeEnd::Step,
            VolumeEnd::FromPrevious,
            VolumeEnd::Linear { until: 0.03 },
        ] {
            let sound = cells(
                &patch,
                1.0,
                &[(0.0, note_on(60.0, 100)), (0.02, down(end))],
                9_600,
            );
            assert!(rms(&sound[..960]) > 0.01);
            let level = rms(&sound[4_800..]);
            assert!(level < 1e-6, "dynamics {dynamics}, {end:?}: {level}");
        }
        for sound in [cell(&patch, 60.0, 0, 9_600), alone(&patch, 60, 0, 9_600)] {
            assert!(rms(&sound) < 1e-6, "dynamics {dynamics}, velocity 0");
        }
    }
}

#[test]
fn the_transposition_moves_every_pitch_a_cell_can_have() {
    let tone = Patch::new("tone").json();
    let plain = tone.to_string();
    let up = with(tone, json!({"dynamics": 0.5, "transpose": 12}));
    let slide = |to: f64| NativeCommand::Pitch {
        frequency: hz(to),
        source: None,
        end: cubed_tracker::native::PitchEnd::Exponential { until: 0.05 },
    };
    let frames = 4_800 / BLOCK * BLOCK;
    assert_eq!(
        bits(&cells(
            &up,
            1.0,
            &[(0.0, note_on(57.0, 127)), (0.02, slide(60.0))],
            frames
        )),
        bits(&cells(
            &plain,
            1.0,
            &[(0.0, note_on(69.0, 127)), (0.02, slide(72.0))],
            frames
        )),
    );
    assert_eq!(
        bits(&alone(&up, 57, 127, frames)),
        bits(&alone(&plain, 69, 127, frames))
    );
    // The preview of a slot is one of its notes.
    let preview = |patch: &str, note| {
        let slot = BankSlot {
            slot: 1,
            patch: Arc::from(patch),
            volume: 1.0,
        };
        let mut bank = VoiceBank::build(&[slot], RATE, &NativeBuild::default()).unwrap();
        bank.preview_on(0, 1, note, 1.0, 0);
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        bank.render_block(0, &mut l, &mut r);
        bank.render_block(128, &mut l, &mut r);
        bits(&l)
    };
    assert_eq!(preview(&up, 57), preview(&plain, 69));
}

/// A patch without `playing`, one whose `playing` cannot be read, and one whose `playing`
/// asks for nothing play the same samples alone; and in cells the first two.
#[test]
fn a_patch_without_playing_is_not_touched() {
    let tone = Patch::new("tone").json();
    let plain = tone.to_string();
    let unreadable = with(tone.clone(), json!({"gain": 99, "transpose": 12}));
    let neutral = with(tone.clone(), json!({"dynamics": 0}));
    let null = with(tone, Value::Null);
    let play = |patch: &str| {
        // Notes that steal, repeat and end, as well as start.
        let mut synth = SynthSource::from_patch(patch, RATE).unwrap();
        let mut out = Vec::new();
        for i in 0..24u8 {
            synth.event(on(50 + i, 30 + 4 * i));
            out.extend(pull(&mut synth, 700));
            if i % 3 == 0 {
                synth.event(SourceEvent::NoteOff { note: 50 + i });
            }
        }
        bits(&out)
    };
    let expected = play(&plain);
    for patch in [&unreadable, &neutral, &null] {
        assert!(play(patch) == expected);
    }
    let expected = bits(&cell(&plain, 60.0, 70, 9_600));
    for patch in [&unreadable, &null] {
        assert!(bits(&cell(patch, 60.0, 70, 9_600)) == expected);
    }
}

/// The velocity a patch is given shows in its sound: here it opens a filter.
#[test]
fn the_velocity_of_a_cell_reaches_the_patch() {
    let bank = MidiBank::general_midi();
    let brighter = |x: &[f32]| {
        let steps: Vec<f32> = x.windows(2).map(|w| w[1] - w[0]).collect();
        rms(&steps) / rms(x)
    };
    let mut moved = 0;
    for program in bank.programs().iter().take(8) {
        let patch = bank.song_patch(program);
        // (The mean of eight strokes: a hammer does not strike twice the same.)
        let mean =
            |play: &dyn Fn() -> Vec<f32>| (0..8).map(|_| brighter(&play())).sum::<f32>() / 8.0;
        let as_cell = |velocity| mean(&|| cell(&patch, 60.0, velocity, 9_600));
        let as_note = |velocity| mean(&|| alone(&patch, 60, velocity, 9_600));
        let (a, b) = (as_cell(127) / as_cell(30), as_note(127) / as_note(30));
        assert!((a / b - 1.0).abs() < 0.1, "{}: {a} and {b}", program.name);
        moved += (a > 1.05) as usize;
    }
    assert!(moved >= 4, "only {moved} programs are brighter when struck");
}

/// Notes that take voices which still sound: no step larger than the notes themselves have.
#[test]
fn a_level_that_changes_on_a_sounding_voice_does_not_click() {
    let mut patch = Patch::new("tone");
    let env = patch.env.clone();
    patch.set(&env, json!({"release": 0.4}));
    patch.doc.set_voice_count(1).unwrap();
    let patch = with(patch.json(), json!({"gain": 2.0, "dynamics": 1}));
    let mut synth = SynthSource::from_patch(&patch, RATE).unwrap();
    let mut out = Vec::new();
    for velocity in [127, 20, 110, 5, 127, 60] {
        // Legato over the note before.
        synth.event(on(45, velocity));
        synth.event(on(46, velocity));
        out.extend(pull(&mut synth, 1_920));
        // And struck again while it dies away.
        synth.event(SourceEvent::NoteOff { note: 46 });
        out.extend(pull(&mut synth, 960));
    }
    let step = common::largest_step(&out);
    // A sine of 110 Hz at twice the full level moves this far in a sample.
    let sine = 2.0 * common::TONE * std::f32::consts::TAU * 116.5 / RATE;
    assert!(
        step < 4.0 * sine,
        "a step of {step}, the note's own is {sine}"
    );
}

#[test]
fn a_synth_built_to_replace_another_keeps_the_law() {
    let patch = with(Patch::steady("steady"), json!({"gain": 0.5, "dynamics": 0}));
    let build = SynthBuild {
        held: vec![cubed_mixer::HeldNote {
            note: 60,
            velocity: 1.0,
        }],
        warm_blocks: 20,
        ..SynthBuild::default()
    };
    let mut synth = SynthSource::from_patch_with(&patch, RATE, &build).unwrap();
    let level = rms(&pull(&mut synth, 1_280));
    let full = rms(&alone(&Patch::steady("steady").to_string(), 60, 127, 2_560)[1_280..]);
    assert!((level / full - 0.5).abs() < 1e-3, "{level} of {full}");
}
