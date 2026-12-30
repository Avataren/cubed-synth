//! The effects on the tracks of a native song and on the song, while it plays: where they stand,
//! what others hear of a track that has some, and what an edit of them does to the sound.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod common;

use clip_song::*;
use common::Patch;
use cubed_mixer::songs::{
    ChainPlan, ChainsGiven, EffectPlan, KeyOf, LiveControl, Place, SongData, SongPlayer,
};
use cubed_mixer::{Effect, EffectKind, SongControl};
use cubed_tracker::native::{NativeSong, Output, Strip};

fn effect(id: u32, kind: EffectKind, set: &[(&str, f32)]) -> EffectPlan {
    let mut effect = Effect::new(kind);
    for (name, value) in set {
        assert!(effect.set(name, *value), "{name}");
    }
    EffectPlan {
        id,
        set: effect,
        off: false,
        key: KeyOf::Own,
    }
}

fn plan(effects: &[EffectPlan]) -> ChainPlan {
    ChainPlan {
        effects: effects.to_vec(),
        ..ChainPlan::default()
    }
}

/// An echo alone, 200 ms late.
fn echo(id: u32) -> EffectPlan {
    let set = [("time_ms", 200.0), ("mix", 1.0), ("feedback", 0.0)];
    effect(id, EffectKind::Delay, &set)
}

/// A gain: a compressor that turns nothing down.
fn gain(id: u32, db: f32) -> EffectPlan {
    let set = [
        ("threshold_db", 0.0),
        ("ratio", 1.0),
        ("makeup_db", db),
        ("mode", 1.0),
    ];
    effect(id, EffectKind::Compressor, &set)
}

/// Three tracks of a pure tone, each with a note of `len` ticks at the start of the pattern.
fn tones(len: u16) -> NativeSong {
    let tone = Patch::new("tone").json().to_string();
    let mut song = song(&[tone], &[64], 3);
    for (track, pitch) in [(0, 60), (1, 67), (2, 72)] {
        put(&mut song, 0, track, clip(1, &[(0, len, pitch, 127)]));
    }
    song
}

struct Desk {
    rig: Rig,
    given: ChainsGiven,
}

impl Desk {
    fn new(song: &NativeSong) -> Desk {
        Desk {
            rig: Rig::new(song),
            given: ChainsGiven::default(),
        }
    }

    fn give(&mut self, place: Place, plan: &ChainPlan) -> SongData {
        let chain = self.given.build(place, plan, RATE);
        self.rig.deliver(SongData::Chain(chain))
    }

    fn play(&mut self) -> &mut Desk {
        self.rig.player.control(SongControl::Play);
        self
    }

    fn run(&mut self, frames: usize) -> &[f32] {
        let from = self.rig.left.len();
        self.rig.run(frames);
        &self.rig.left[from..]
    }

    fn level(&self, track: usize) -> f32 {
        let mut levels = [0.0; 32];
        self.rig.player.levels(&mut levels);
        levels[track]
    }
}

fn mute(track: u8, on: bool) -> SongControl {
    SongControl::Mute { channel: track, on }
}

#[test]
fn a_chain_that_does_nothing_changes_no_bit() {
    let song = tones(960);
    let mut bare = Desk::new(&song);
    bare.play().run(48_000);
    let mut with = Desk::new(&song);
    let off = ChainPlan {
        off: true,
        input_db: 6.0,
        ..plan(&[echo(1)])
    };
    // (The last track: the sum is made in the same order.)
    with.give(Place::Track(2), &off);
    with.give(Place::Song, &off);
    with.play().run(48_000);
    assert!(bare.rig.left == with.rig.left && bare.rig.right == with.rig.right);
}

#[test]
fn a_chain_stands_before_the_fader_and_the_sends() {
    let mut song = tones(960);
    let half = Strip {
        volume: 0.5,
        ..Strip::default()
    };
    strip(&mut song, 1, half);
    for track in [0, 2] {
        let silent = Strip {
            volume: 0.0,
            ..Strip::default()
        };
        strip(&mut song, track, silent);
    }
    let sound = |chain: Option<EffectPlan>| {
        let mut desk = Desk::new(&song);
        if let Some(effect) = chain {
            desk.give(Place::Track(1), &plan(&[effect]));
        }
        let sound = desk.play().run(24_000);
        rms(&sound[4_800..])
    };
    let (bare, louder) = (sound(None), sound(Some(gain(1, 6.0))));
    assert!(
        (db(louder, bare) - 6.0).abs() < 0.05,
        "{}",
        db(louder, bare)
    );
    // Clipped at a level that the fader does not change: the same shape, half as loud.
    let clip = effect(
        1,
        EffectKind::Limiter,
        &[("threshold_db", -24.0), ("mode", 1.0)],
    );
    let clipped = sound(Some(clip));
    assert!(clipped < 0.5 * 0.064, "{clipped}");
    assert!(clipped > 0.5 * 0.03, "{clipped}");
}

#[test]
fn what_rings_in_a_chain_rings_on_after_a_mute_and_is_seen() {
    let mut desk = Desk::new(&tones(960));
    desk.give(Place::Track(0), &plan(&[echo(1)]));
    desk.play();
    desk.rig.player.control(SongControl::MuteMask(0b110));
    desk.run(24_000);
    desk.rig.player.control(mute(0, true));
    // The voices are gone after some milliseconds, the echo 200 ms later.
    let ring = desk.run(9_600)[2_400..7_200].to_vec();
    assert!(rms(&ring) > 0.05, "{}", rms(&ring));
    assert!(desk.level(0) > 0.05 || desk.level(1) == 0.0);
    let after = desk.run(9_600);
    assert!(rms(&after[4_800..]) < 1e-4);
    assert_eq!(desk.level(0), 0.0);
}

#[test]
fn a_track_that_only_rings_follows_its_fader() {
    let mut desk = Desk::new(&tones(960));
    desk.give(Place::Track(0), &plan(&[echo(1)]));
    desk.play();
    desk.rig.player.control(SongControl::MuteMask(0b110));
    desk.run(24_000);
    desk.rig.player.control(mute(0, true));
    desk.run(2_400);
    let silent = Strip {
        volume: 0.0,
        ..Strip::default()
    };
    desk.rig.player.live(LiveControl::Strip {
        track: 0,
        strip: silent,
    });
    let ring = desk.run(4_800);
    assert!(rms(&ring[2_400..]) < 1e-4, "{}", rms(&ring[2_400..]));
}

#[test]
fn a_chain_that_came_and_went_leaves_the_song_as_it_was() {
    let song = tones(240);
    let sound = |chains: bool| {
        let mut desk = Desk::new(&song);
        desk.play().run(4_800);
        if chains {
            desk.give(Place::Track(2), &plan(&[echo(1), gain(2, 3.0)]));
            desk.give(Place::Song, &plan(&[gain(3, 3.0)]));
        }
        desk.run(4_800);
        for place in [Place::Track(2), Place::Song] {
            if chains {
                let back = desk.give(place, &plan(&[]));
                assert!(matches!(back, SongData::Nothing), "it fades out first");
            }
        }
        desk.run(4_800);
        // What faded out and then the chain itself, of both places.
        let mut fetched = 0;
        while !matches!(desk.rig.deliver(SongData::Nothing), SongData::Nothing) {
            fetched += 1;
        }
        assert_eq!(fetched, if chains { 4 } else { 0 });
        desk.rig.player.control(SongControl::Stop);
        desk.run(9_600);
        desk.rig
            .player
            .control(SongControl::Seek { order: 0, row: 0 });
        desk.play().run(48_000);
        desk.rig.left
    };
    let (bare, with) = (sound(false), sound(true));
    assert!(bare[4_800..9_600] != with[4_800..9_600], "it is heard");
    let last = bare.len() - 48_000;
    assert!(rms(&bare[last..]) > 0.05);
    assert!(bare[last..] == with[last..]);
}

#[test]
fn two_that_listen_to_each_other_play_on() {
    let mut desk = Desk::new(&tones(960));
    let listens = |id: u32, track: u8| EffectPlan {
        key: KeyOf::Track(track),
        ..effect(id, EffectKind::Compressor, &[("threshold_db", -40.0)])
    };
    desk.give(Place::Track(0), &plan(&[listens(1, 1)]));
    desk.give(Place::Track(1), &plan(&[listens(2, 2)]));
    desk.give(Place::Track(2), &plan(&[listens(3, 0)]));
    let sound = desk.play().run(24_000);
    assert!(rms(&sound[4_800..]) > 0.01);
    assert!(sound.iter().all(|x| x.is_finite()));
}

#[test]
fn the_soft_limiter_stands_behind_the_songs_effects_and_before_a_loudness() {
    let song = |limiter: bool| {
        let mut song = tones(960);
        let studio = std::sync::Arc::make_mut(song.studio.get_or_insert_with(Default::default));
        studio.output = Some(Output {
            level: 1.0,
            limiter,
        });
        song
    };
    let peak = |limiter: bool, chain: &[EffectPlan]| {
        let mut desk = Desk::new(&song(limiter));
        if !chain.is_empty() {
            desk.give(Place::Song, &plan(chain));
        }
        let sound = desk.play().run(24_000);
        sound[4_800..].iter().fold(0.0f32, |m, x| m.max(x.abs()))
    };
    let bare = peak(false, &[]);
    let lifted = peak(false, &[gain(1, 12.0)]);
    assert!((db(lifted, bare) - 12.0).abs() < 0.1);
    assert!(
        peak(true, &[gain(1, 12.0)]) < 1.0,
        "it is behind the effects"
    );
    let loudness = effect(2, EffectKind::Loudness, &[]);
    assert!(peak(true, &[gain(1, 12.0), loudness]) < 1.0);
}
