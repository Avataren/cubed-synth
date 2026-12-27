//! Macros of an instrument that move a parameter of its effects, in a song: lanes and cells move
//! it, a lane on the parameter itself goes before them, and it sounds the same at every start.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod common;

use clip_song::*;
use common::{largest_step, Patch};
use cubed_dsp::catalog::param_index;
use cubed_dsp::live::{node_key, ParamEdit};
use cubed_dsp::patch_edit::PatchDoc;
use cubed_mixer::songs::SongPlayer;
use cubed_mixer::SongControl;
use cubed_tracker::native::NativeSong;
use serde_json::json;

/// A sine through an equaliser whose level macro 1 takes from -12 dB to 6; stored it is at 0. The
/// patch and the equaliser's id.
fn patch(voices: usize) -> (PatchDoc, String) {
    let mut patch = Patch::new("sine").json();
    patch["playing"] = json!({"dynamics": 1.0, "vibrato": {"wheel": 0.0}});
    let mut doc = PatchDoc::from_value(patch).unwrap();
    doc.set_voice_count(voices).unwrap();
    let id = doc.add_node("equalizer").unwrap();
    doc.set_macro_effect(0, &id, "level", -12.0, 6.0).unwrap();
    (doc, id)
}

fn song_with(doc: &PatchDoc) -> NativeSong {
    let mut song = song(&[doc.to_json()], &[8, 8], 1);
    put(&mut song, 0, 0, clip(1, &[(0, 16 * 240, 69, 127)]));
    song
}

fn played(song: &NativeSong) -> Rig {
    let mut rig = Rig::new(song);
    rig.player.control(SongControl::Play);
    rig.run(16 * ROW);
    rig
}

/// How loud a row is, in dB of the patch without its route.
fn level(rig: &Rig, row: usize) -> f32 {
    let (mut plain, id) = patch(4);
    plain.remove_macro_effect(None, &id, "level").unwrap();
    let plain = played(&song_with(&plain));
    let at = row * ROW + ROW / 2..(row + 1) * ROW;
    db(rms(&rig.left[at.clone()]), rms(&plain.left[at]))
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.1, "{a} dB, not {b}");
}

#[test]
fn a_lane_on_the_macro_moves_the_effect_and_one_on_the_effect_goes_before_it() {
    let (doc, id) = patch(4);
    near(level(&played(&song_with(&doc)), 3), -12.0);
    let mut song = song_with(&doc);
    let by_macro = lane("macro1", &[(0, 1.0, true)]);
    put_lanes(&mut song, 0, 0, vec![by_macro.clone()]);
    let rig = played(&song);
    near(level(&rig, 0), 6.0);
    near(level(&rig, 6), 6.0);
    // The next pattern has no lane: back to the patch's own macro, without a step.
    near(level(&rig, 12), -12.0);
    let sound = |rows: std::ops::Range<usize>| &rig.left[rows.start * ROW..rows.end * ROW];
    assert!(largest_step(sound(1..15)) <= 1.02 * largest_step(sound(2..6)));
    // A lane on the parameter itself, and then the macro again.
    let itself = lane(&format!("1/{id}/level"), &[(0, -3.0, true)]);
    put_lanes(&mut song, 0, 0, vec![by_macro.clone(), itself.clone()]);
    put_lanes(&mut song, 1, 0, vec![by_macro]);
    let rig = played(&song);
    near(level(&rig, 0), -3.0);
    near(level(&rig, 6), -3.0);
    near(level(&rig, 12), 6.0);
}

#[test]
fn a_song_sounds_the_same_at_every_start() {
    let (doc, _) = patch(4);
    let mut song = song_with(&doc);
    put_lanes(&mut song, 0, 0, vec![lane("macro1", &[(0, 0.7, true)])]);
    let once = played(&song);
    let again = played(&song);
    assert!(once.left == again.left);
    near(level(&once, 0), 0.6);
    // Stopped and started it is where the lane has it, as in a patch that has it there, but for
    // the time the equaliser itself takes to turn its level.
    const TURNS: usize = 120 * RATE as usize / 1_000;
    let starts = |song: &NativeSong| {
        let mut rig = Rig::new(song);
        for _ in 0..3 {
            rig.player.control(SongControl::Stop);
            rig.run(4 * ROW);
            rig.player.control(SongControl::Seek { order: 0, row: 0 });
            rig.player.control(SongControl::Play);
            rig.run(2 * ROW);
        }
        rig.left
    };
    let (mut fixed, id) = patch(4);
    fixed.remove_macro_effect(None, &id, "level").unwrap();
    fixed.set_param(&id, "level", &json!(0.6)).unwrap();
    let (moved, fixed) = (starts(&song), starts(&song_with(&fixed)));
    assert_eq!(moved.len(), fixed.len());
    for start in 0..3 {
        let from = (start * 6 + 4) * ROW;
        let at = from + TURNS..from + 2 * ROW;
        let pairs = moved[at.clone()].iter().zip(&fixed[at]);
        let apart = pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(apart < 1e-3, "start {start}: {apart}");
    }
}

#[test]
fn cells_move_it_for_a_patch_of_one_voice_only() {
    for (voices, moved) in [(1, 6.0), (4, -12.0)] {
        let (doc, _) = patch(voices);
        let mut song = song(&[doc.to_json()], &[8, 8], 1);
        let list = [(0, "A-4", 1, "", ""), (2, "", 0, "", "MFF")];
        cells(&mut song, 0, 0, &list);
        let rms_of = |song: &NativeSong| rms(&played(song).left[6 * ROW..7 * ROW]);
        let mut plain = song.clone();
        let track = &mut std::sync::Arc::make_mut(&mut plain.patterns[0]).tracks[0];
        track.entries.truncate(1);
        let still = rms_of(&plain);
        near(db(rms_of(&song), still), moved + 12.0);
        // A lane is the whole track's.
        put_lanes(&mut song, 0, 0, vec![lane("macro1", &[(0, 0.5, true)])]);
        near(db(rms_of(&song), still), 9.0);
    }
}

#[test]
fn a_route_made_while_the_song_plays_is_no_step() {
    let (mut doc, id) = patch(4);
    doc.remove_macro_effect(None, &id, "level").unwrap();
    doc.set_macro_value(0, 1.0).unwrap();
    let mut rig = Rig::new(&song_with(&doc));
    rig.player.control(SongControl::Play);
    rig.run(4 * ROW);
    let node = node_key(&id).unwrap();
    let param = param_index("equalizer", "level").unwrap() as u16;
    let tell = |rig: &mut Rig, edit: ParamEdit| {
        rig.player.control(SongControl::SetPatchParam {
            instrument: 1,
            edit,
        });
    };
    for edit in ParamEdit::macro_route(node, param, 0, [0.0, -12.0]) {
        tell(&mut rig, edit);
    }
    rig.run(4 * ROW);
    near(level(&rig, 6), -12.0);
    tell(&mut rig, ParamEdit::no_macro_route(node, param));
    rig.run(4 * ROW);
    near(level(&rig, 10), 0.0);
    let still = largest_step(&rig.left[2 * ROW..3 * ROW]);
    assert!(largest_step(&rig.left[ROW..12 * ROW]) <= 1.02 * still);
}
