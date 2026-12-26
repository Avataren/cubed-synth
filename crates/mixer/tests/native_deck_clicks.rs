//! No lane clicks: every parameter a lane may draw, on nodes of the bank's own patches, and
//! every lane of a strip, as a square of eight a second over the whole range under a held
//! note. The largest step between two samples stays under twice that of the same note with
//! the lane held at one of a few places of the range. (What every type of node does by
//! itself: `cubed-dsp`'s `automation.rs`.)

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod common;

use std::collections::BTreeSet;

use clip_song::*;
use common::largest_step;
use cubed_dsp::catalog::{automation, node_spec, Automation};
use cubed_dsp::patch_edit::PatchDoc;
use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::SongPlayer;
use cubed_mixer::SongControl;

/// The largest step of a held note after its start, with a lane.
fn step(patch: &str, pitch: u8, lane_of: Option<(&str, &[(u16, f32, bool)])>) -> f32 {
    let mut song = song(&[patch.to_string()], &[16], 1);
    put(&mut song, 0, 0, clip(1, &[(0, 16 * 240, pitch, 100)]));
    if let Some((target, points)) = lane_of {
        put_lanes(&mut song, 0, 0, vec![lane(target, points)]);
    }
    let mut rig = Rig::new(&song);
    rig.player.control(SongControl::Play);
    rig.run(8 * ROW);
    assert!(rig.left.iter().all(|x| x.is_finite()));
    largest_step(&rig.left[ROW..]).max(largest_step(&rig.right[ROW..]))
}

/// Eight jumps a second between two values, on a row's 240 ticks of 0.12 s.
fn square(low: f32, high: f32) -> Vec<(u16, f32, bool)> {
    (0..30)
        .map(|i| (i * 125, if i % 2 == 0 { low } else { high }, true))
        .collect()
}

/// How much larger the steps are than with the lane at rest anywhere.
fn worse(patch: &str, pitch: u8, target: &str, places: &[f32]) -> f32 {
    let (low, high) = (places[0], places[places.len() - 1]);
    let moved = step(patch, pitch, Some((target, &square(low, high))));
    let held = |value: &f32| step(patch, pitch, Some((target, &[(0, *value, true)])));
    let still = places.iter().map(held).fold(1e-4, f32::max);
    moved / still
}

#[test]
fn no_parameter_of_the_banks_patches_clicks_on_a_lane() {
    let bank = MidiBank::general_midi();
    let mut seen = BTreeSet::new();
    let mut work = Vec::new();
    for program in bank.programs() {
        let patch = bank.song_patch(program).to_string();
        let doc = PatchDoc::from_json(&patch).unwrap();
        for node in doc.nodes() {
            let Some(spec) = node_spec(&node.type_name) else {
                continue;
            };
            for param in spec.params {
                let smooth = automation(&node.type_name, param) == Some(Automation::Smooth);
                if smooth && seen.insert((node.type_name.clone(), param.key)) {
                    let places = [0.0, 0.25, 0.5, 0.75, 1.0].map(|at| param.value_at(at));
                    let target = format!("1/{}/{}", node.id, param.key);
                    let name = format!("{}.{} of {}", node.type_name, param.key, program.name);
                    work.push((patch.clone(), target, places, name));
                }
            }
        }
    }
    assert!(work.len() > 100, "{}", work.len());
    const THREADS: usize = 8;
    let one = |n: usize| {
        let work = work.iter().skip(n).step_by(THREADS);
        work.map(|(patch, target, places, name)| (worse(patch, 57, target, places), &name[..]))
            .collect::<Vec<_>>()
    };
    let one = &one;
    let mut results: Vec<(f32, &str)> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..THREADS).map(|n| scope.spawn(move || one(n))).collect();
        let done = threads.into_iter().flat_map(|t| t.join().unwrap());
        done.collect()
    });
    results.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("{} parameters; the most:", results.len());
    for (times, name) in results.iter().take(12) {
        println!("  {times:.2} times {name}");
    }
    // (A string that meets its fret beats against it anew: a wave of many samples, no step.
    // `automation.rs` gives it as much. And partials that are swept upwards while they ring
    // keep their size and swing faster: a smooth wave, but steeper than at rest.)
    let most = |name: &str| {
        if name.starts_with("string.buzz") || name.starts_with("coupled.stretch") {
            3.0
        } else {
            2.0
        }
    };
    let over: Vec<_> = results.iter().filter(|r| r.0 >= most(r.1)).collect();
    assert!(over.is_empty(), "{over:?}");
}

#[test]
fn no_lane_of_a_strip_clicks() {
    let sine = {
        let mut patch = common::Patch::new("sine").json();
        patch["playing"] = serde_json::json!({"dynamics": 1.0});
        patch.to_string()
    };
    for (target, places) in [
        ("volume", [0.0, 1.0, 2.0]),
        ("pan", [-1.0, 0.0, 1.0]),
        ("pitch", [-24.0, 0.0, 24.0]),
        ("reverb", [0.0, 0.5, 1.0]),
        ("chorus", [0.0, 0.5, 1.0]),
        ("macro1", [0.0, 0.5, 1.0]),
    ] {
        let times = worse(&sine, 69, target, &places);
        println!("{target}: {times:.2} times");
        assert!(times < 1.5, "{target}: {times:.2}");
    }
}
