//! The sounds of the group "Audio" (`examples/audio_patches`), which go into the Studio as a bank: each
//! hears its input, comes out as loud as "Clean" does, is quiet when nobody plays, and stays in bounds
//! wherever its macros stand.

#![cfg(feature = "songs")]
// (The parts belong to the program that writes the bank, which uses all of them.)
#![allow(dead_code)]

#[path = "common/audio_rig.rs"]
mod audio_rig;
#[path = "common/audio_song.rs"]
mod audio_song;
#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "../examples/audio_patches/measure.rs"]
mod measure;
#[path = "../examples/gm_bank/patch.rs"]
mod patch;
#[path = "../examples/audio_patches/patches.rs"]
mod patches;
#[path = "../examples/audio_patches/signals.rs"]
mod signals;

use cubed_mixer::songs::SongPlayer;
use cubed_mixer::SongControl;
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
        must(state["layout"]["voiceCount"] == 1, "more than one voice");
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

/// A song stops in the middle of a long vowel: a hall and an echo ring on, die away and are gone, and
/// nothing clicks.
#[test]
fn what_rings_on_after_a_stop_dies_away() {
    const RATE: usize = signals::RATE;
    let sung = signals::voice(0.0);
    let sung: Vec<i16> = sung.iter().map(|x| (x * 32_767.0) as i16).collect();
    all_patches(|patch| {
        let mut song = clip_song::song(&[patch.json().to_string()], &[16; 8], 2);
        let take = audio_song::take(0, (0, 0), 11.0, "sung");
        let sound = audio_song::recording("sung", sung.clone(), RATE as f64);
        audio_song::record(&mut song, 1, &[sound], vec![take]);
        let mut rig = audio_rig::playing(&song);
        let stop = rig.run(RATE * 13 / 2).left.len();
        rig.player.control(SongControl::Stop);
        rig.run(RATE * 16);
        let out = Stereo {
            left: rig.left.clone(),
            right: rig.right.clone(),
        };
        let at = stop as f32 / RATE as f32;
        let before = out.loudest(at - 0.5, at);
        let mut wrong = Vec::new();
        if before < -30.0 {
            wrong.push(format!("not heard before the stop: {before:.0} dB"));
        }
        let step = |from: usize, to: usize| audio_rig::largest_step(&out.left[from..to]);
        let (sounding, stopped) = (step(stop - RATE, stop), step(stop, stop + RATE));
        if stopped > sounding {
            wrong.push(format!(
                "a step of {stopped:.3}, in the voice {sounding:.3}"
            ));
        }
        // By half seconds: an echo may come back in one of them, never louder than half a second before.
        let half = |i: usize| out.loudest(at + i as f32 * 0.5, at + (i + 1) as f32 * 0.5);
        for i in 1..31 {
            if half(i) > half(i - 1) + 1.0 && half(i) > before - 80.0 {
                wrong.push(format!("louder again {} s after the stop", i as f32 * 0.5));
            }
        }
        if half(30) > before - 60.0 {
            wrong.push(format!("still {:.0} dB after 15 s", half(30)));
        }
        println!(
            "{:<24} before {before:.0}, then {:.0} {:.0} {:.0} {:.0} dB after 0.25, 1, 2 and 4 s",
            patch.name,
            out.loudest(at + 0.25, at + 0.35),
            out.loudest(at + 1.0, at + 1.1),
            out.loudest(at + 2.0, at + 2.1),
            out.loudest(at + 4.0, at + 4.1),
        );
        wrong
    });
}
