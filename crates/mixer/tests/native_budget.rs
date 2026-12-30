//! What a native song costs, as a test with a stated limit: the worst songs the engine can be asked to play
//! (16 tracks on 6 engines, six 8-voice pads with reverb, 32 tracks on 32 one-voice engines) rendered block by
//! block the way an audio callback asks for them, and their build time, held against the limits below.
//!
//! The limits only mean something in a release build (`cargo test --release -p cubed-mixer --features songs
//! --test native_budget`): the dsp crate is optimised only a little in a debug build, which makes a song 10 to
//! 15 times slower. A debug build checks that the songs build, sound and stay finite, and prints what it measured.
//!
//! * mean time of a 128-frame block: under **50 %** of the block's own duration (2.667 ms at 48 kHz) for a
//!   16-track, 6-engine song (measured on a Ryzen 9 5950X: the worklet's demo 5 %, the DAW's six instruments
//!   7 %, six 8-voice reverb pads 9 %); under **70 %** for 32 engines (measured 14 %).
//! * building: under **1 s** for 32 engines (measured 0.02 s).
//!
//! The rule that keeps an engine awake while a gate is high is part of what this measures: see
//! `a_held_note_keeps_its_engine_awake...` in `native_bank_audio.rs` for why it stays.

#![cfg(feature = "songs")]

use std::sync::{Arc, Mutex};
use std::time::Instant;

use cubed_dsp::chain_effects::ChainKind;
use cubed_mixer::songs::{NativeBuild, NativeSongPlayer, SongOptions, SongPlayer};
use cubed_mixer::SongControl;
use cubed_tracker::native::NativeSong;

#[path = "common/native_songs.rs"]
mod native_songs;
#[path = "common/usual_effects.rs"]
mod usual_effects;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
/// A block's duration in milliseconds.
const BUDGET_MS: f64 = BLOCK as f64 / RATE as f64 * 1000.0;

/// The tests measure time, so they take turns (the test harness runs them on parallel threads).
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

struct Measured {
    build_s: f64,
    /// Mean block time as a share of the block's duration.
    share: f64,
    /// The slowest block as a share of its duration.
    worst: f64,
    peak: f32,
}

fn measure(name: &str, seconds: f64, scopes: bool) -> Measured {
    let song = native_songs::synthetic(name).unwrap();
    measure_song(name, song, seconds, scopes, false)
}

fn measure_song(
    name: &str,
    song: NativeSong,
    seconds: f64,
    scopes: bool,
    meters: bool,
) -> Measured {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let started = Instant::now();
    let mut player = NativeSongPlayer::new(
        song,
        RATE,
        SongOptions::default(),
        true,
        &NativeBuild::default(),
    )
    .unwrap();
    let build_s = started.elapsed().as_secs_f64();
    if scopes {
        player.set_scopes(true);
    }
    player.control(SongControl::Meters(meters));
    player.control(SongControl::Play);
    let blocks = (seconds * RATE as f64) as usize / BLOCK;
    let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    let (mut total, mut worst, mut peak) = (0.0f64, 0.0f64, 0.0f32);
    for _ in 0..blocks {
        let t = Instant::now();
        player.render(&mut l, &mut r);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        total += ms;
        worst = worst.max(ms);
        assert!(l.iter().chain(&r).all(|x| x.is_finite()), "{name}");
        peak = l.iter().chain(&r).fold(peak, |m, x| m.max(x.abs()));
    }
    let m = Measured {
        build_s,
        share: total / (blocks as f64 * BUDGET_MS),
        worst: worst / BUDGET_MS,
        peak,
    };
    println!(
        "{name}{}: build {:.0} ms, {:.1} % of real time, worst block {:.0} % of its budget, peak {:.2}",
        if scopes { " (scopes on)" } else { "" },
        m.build_s * 1e3,
        m.share * 100.0,
        m.worst * 100.0,
        m.peak
    );
    m
}

/// Seconds of each song rendered: a release build 10, a debug build 2 (it only checks the song plays).
fn seconds() -> f64 {
    if cfg!(debug_assertions) {
        2.0
    } else {
        10.0
    }
}

#[test]
fn sixteen_tracks_on_six_engines_stay_under_half_of_real_time() {
    for name in ["demo", "mixed16-6engines", "pads8-6engines"] {
        let m = measure(name, seconds(), false);
        assert!(m.peak > 0.05, "{name} sounded");
        if !cfg!(debug_assertions) {
            assert!(
                m.share < 0.50,
                "{name}: {:.1} % of real time",
                m.share * 100.0
            );
        }
    }
}

#[test]
fn thirty_two_engines_build_in_a_second_and_stay_under_seventy_percent() {
    let m = measure("tracks32-1voice", seconds(), false);
    assert!(m.peak > 0.05);
    if !cfg!(debug_assertions) {
        assert!(m.build_s < 1.0, "built in {:.2} s", m.build_s);
        assert!(m.share < 0.70, "{:.1} % of real time", m.share * 100.0);
    }
}

#[test]
fn the_scopes_cost_a_few_percent_of_a_song() {
    // The same song with its channel scopes on: the captures and the per-track sums are one pass
    // over each sounding voice's block, so the cost is a small share of the engines'.
    let off = measure("mixed16-6engines", seconds(), false);
    let on = measure("mixed16-6engines", seconds(), true);
    assert_eq!(off.peak, on.peak, "the scopes change no sample");
    if !cfg!(debug_assertions) {
        assert!(
            on.share < off.share + 0.05,
            "scopes {:.1} % against {:.1} %",
            on.share * 100.0,
            off.share * 100.0
        );
    }
}

/// The song of 16 tracks with these effects on its first tracks, and on the whole of it.
fn with_effects(tracks: &[Vec<ChainKind>], song: &[ChainKind]) -> NativeSong {
    let mut built = native_songs::synthetic("mixed16-6engines").unwrap();
    let studio = built.studio.get_or_insert_with(Default::default);
    Arc::make_mut(studio).chains = usual_effects::chains(tracks, song);
    built
}

#[test]
fn the_effects_of_a_usual_mix_cost_a_few_percent_and_forty_eight_fit() {
    let run = |name, song, meters| measure_song(name, song, seconds(), false, meters);
    let bare = run("no effects", with_effects(&[], &[]), false);
    let each = vec![usual_effects::EACH.to_vec(); 12];
    let mix = with_effects(&each, &usual_effects::SONG);
    let with = run("a mix of 30 effects", mix.clone(), false);
    let metered = run("the same with meters", mix, true);
    let dear = with_effects(&vec![vec![ChainKind::Space; 8]; 6], &[]);
    let most = run("48 of the dearest", dear, false);
    if !cfg!(debug_assertions) {
        let more = with.share - bare.share;
        assert!(more < 0.15, "{:.1} % for a mix", more * 100.0);
        let meters = metered.share - with.share;
        assert!(meters < 0.03, "{:.1} % for the meters", meters * 100.0);
        let more = most.share - bare.share;
        assert!(more < 0.70, "{:.1} % for 48 effects", more * 100.0);
    }
}
