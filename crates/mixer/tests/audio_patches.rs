//! The sounds of the group "Audio" (`examples/audio_patches`), which go into the Studio as a bank: each
//! hears its input, comes out as loud as "Clean" does, is quiet when nobody plays, and stays in bounds
//! wherever its macros stand.

#![cfg(feature = "songs")]
// (The parts belong to the program that writes the bank, which uses all of them.)
#![allow(dead_code)]

#[path = "../examples/audio_patches/measure.rs"]
mod measure;
#[path = "../examples/gm_bank/patch.rs"]
mod patch;
#[path = "../examples/audio_patches/patches.rs"]
mod patches;
#[path = "../examples/audio_patches/signals.rs"]
mod signals;

use measure::{db, Rig, Stereo};
use patches::{AudioPatch, For, PATCHES};

/// What is sung or played into a patch of this group.
fn sound_for(group: For) -> Vec<f32> {
    match group {
        For::Anything | For::Voice => signals::voice(0.0),
        For::Guitar => signals::guitar(),
        For::Bass => signals::bass(),
    }
}

/// Runs a check on every patch, each on a thread of its own, and gathers what they complain of.
fn all_patches(check: impl Fn(&AudioPatch) -> Vec<String> + Sync) {
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let check = &check;
        let runs: Vec<_> = PATCHES
            .iter()
            .map(|patch| scope.spawn(move || check(patch)))
            .collect();
        runs.into_iter()
            .zip(PATCHES)
            .flat_map(|(run, patch)| {
                let said = run.join().expect("a check that ends");
                said.into_iter()
                    .map(move |line| format!("{}: {line}", patch.name))
            })
            .collect()
    });
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn each_begins_with_an_input_and_has_one_voice_and_four_macros() {
    let mut ids = std::collections::HashSet::new();
    all_patches(|patch| {
        let json = patch.json();
        let mut wrong = Vec::new();
        let mut must = |fine: bool, what: &str| {
            if !fine {
                wrong.push(what.to_string());
            }
        };
        let state = &json["synthState"];
        must(state["voiceCount"] == 1, "more than one voice");
        let inputs = json.to_string().matches("\"audio_input\"").count();
        must(inputs > 0, "no input");
        must(
            patch.macros.iter().all(|name| !name.is_empty()) && patch.macros[3] == "Level",
            "a macro without a name, or the last is not the level",
        );
        // Every macro does something.
        let routes = state["macros"]["effects"].as_array();
        let routes = routes.cloned().unwrap_or_default();
        for index in 0..4 {
            must(
                routes.iter().any(|route| route["macroIndex"] == index),
                "a macro that moves nothing",
            );
        }
        wrong
    });
    for patch in PATCHES {
        assert!(ids.insert(patch.id), "{} twice", patch.id);
    }
}

#[test]
fn each_is_as_loud_as_clean_and_quiet_when_nobody_plays() {
    let clean = PATCHES[0].json();
    all_patches(|patch| {
        let json = patch.json();
        let sound = sound_for(patch.group);
        let as_it_is = Rig::new(&clean).play(&sound, None);
        let out = Rig::new(&json).play(&sound, None);
        let mut wrong = Vec::new();
        if !out.is_finite() {
            return vec!["not a number".into()];
        }
        let louder = out.loudness() - as_it_is.loudness();
        if louder.abs() > 1.5 {
            wrong.push(format!("it is {louder:+.1} dB louder than Clean"));
        }
        // A loud amplifier flattens the peaks: as loud as Clean, its own are lower.
        let lowest = match patch.id {
            "audio_guitar_crunch" | "audio_guitar_lead" => -7.0,
            _ => -1.5,
        };
        let higher = db(out.peak()) - db(as_it_is.peak());
        if !(lowest..=1.5).contains(&higher) {
            wrong.push(format!("its peak is {higher:+.1} dB from Clean's"));
        }
        let side = |x: &[f32]| db(measure::rms(x));
        let tilt = side(&out.left) - side(&out.right);
        if tilt.abs() > 1.0 {
            wrong.push(format!("{tilt:+.1} dB to the left"));
        }
        let steady = out.offset();
        if patch.group != For::Anything && steady > -50.0 {
            wrong.push(format!("a steady offset of {steady:.0} dB"));
        }
        let hiss = Rig::new(&json).play(&signals::hiss(4, -70.0), None);
        let hiss = db(hiss.part(1.0, 4.0).rms());
        if hiss > -48.0 {
            wrong.push(format!("hiss at {hiss:.0} dB"));
        }
        wrong
    });
}

#[test]
fn a_macro_moves_the_loudness_without_jumps() {
    const STEPS: usize = 8;
    all_patches(|patch| {
        let json = patch.json();
        let values = &json["synthState"]["macros"]["values"];
        let set: [f32; 4] = std::array::from_fn(|i| values[i].as_f64().unwrap_or(0.0) as f32);
        // (Four seconds with loud and soft in them.)
        let sound = &sound_for(patch.group)[..4 * signals::RATE];
        let mut wrong = Vec::new();
        for (index, name) in patch.macros.iter().enumerate() {
            let at = |step: usize| {
                let mut macros = set;
                macros[index] = step as f32 / STEPS as f32;
                Rig::with_macros(&json, macros).play(sound, None)
            };
            let turned: Vec<Stereo> = (0..=STEPS).map(at).collect();
            if !turned.iter().all(Stereo::is_finite) {
                wrong.push(format!("{name}: not a number"));
                continue;
            }
            for pair in turned.windows(2) {
                let step = pair[1].loudness() - pair[0].loudness();
                if step.abs() > 3.0 {
                    wrong.push(format!("{name}: {step:+.1} dB in an eighth of a turn"));
                }
            }
        }
        wrong
    });
}

/// The chord of the guitar's signal rings from second 9 to 14 and dies away: a gate that shuts on it
/// would be heard as a step down.
#[test]
fn no_gate_cuts_a_chord_that_dies_away() {
    let sound = signals::guitar();
    let steepest = |out: &Stereo| {
        let level = |i: usize| {
            let at = 9.5 + i as f32 * 0.1;
            db(out.part(at, at + 0.2).rms())
        };
        let steps = (0..38).map(|i| level(i) - level(i + 1));
        steps.fold(f32::MIN, f32::max)
    };
    let plain = steepest(&Rig::new(&PATCHES[0].json()).play(&sound, None));
    all_patches(|patch| {
        if patch.group != For::Guitar {
            return Vec::new();
        }
        let step = steepest(&Rig::new(&patch.json()).play(&sound, None));
        // (A gate that lets a sound down three times as fast would be at twice this and more.)
        if step > plain + 2.0 {
            return vec![format!(
                "falls {step:.1} dB in a tenth of a second, the string {plain:.1}"
            )];
        }
        Vec::new()
    });
}
