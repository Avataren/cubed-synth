//! The effects on the tracks of a native song and on the song, while it plays: where they stand,
//! what others hear of a track that has some, and what an edit of them does to the sound.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod common;

use std::sync::Arc;

use clip_song::*;
use common::Patch;
use cubed_dsp::chain_effects::ChainKind;
use cubed_mixer::songs::{
    chain_bytes, read_chain, ChainWay, LiveControl, NativeBuild, SongData, SongFollow, SongPlayer,
    SongReach, SongRow, SongUpdate, StepDone,
};
use cubed_mixer::{SongControl, SongMeters};
use cubed_tracker::native::{Chain, ChainEffect, Key, NativeSong, Output, Place, Strip};

fn effect(id: u32, kind: ChainKind, set: &[(&str, f32)]) -> ChainEffect {
    let mut effect = ChainEffect::new(kind).numbered(id);
    for (name, value) in set {
        effect.set(kind.param(name).expect(name), *value);
    }
    effect
}

fn chain(effects: &[ChainEffect]) -> Chain {
    Chain {
        effects: effects.to_vec(),
        ..Chain::default()
    }
}

/// An echo alone, 200 ms late.
fn echo(id: u32) -> ChainEffect {
    let set = [("time_ms", 200.0), ("mix", 1.0), ("feedback", 0.0)];
    effect(id, ChainKind::Delay, &set)
}

/// A gain: a compressor that turns nothing down.
fn gain(id: u32, db: f32) -> ChainEffect {
    let set = [
        ("threshold_db", 0.0),
        ("ratio", 1.0),
        ("makeup_db", db),
        ("mode", 1.0),
    ];
    effect(id, ChainKind::Compressor, &set)
}

/// The song has these effects.
fn put_chain(song: &mut NativeSong, place: Place, chain: Chain) {
    let studio = Arc::make_mut(song.studio.get_or_insert_with(Default::default));
    let chain = Some(Arc::new(chain));
    let Place::Track(track) = place else {
        studio.chains.song = chain;
        return;
    };
    let tracks = &mut studio.chains.tracks;
    tracks.resize(tracks.len().max(track as usize + 1), None);
    tracks[track as usize] = chain;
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
    follow: SongFollow,
}

impl Desk {
    fn new(song: &NativeSong) -> Desk {
        Desk {
            rig: Rig::new(song),
            follow: SongFollow::new(song.clone(), NativeBuild::default(), RATE),
        }
    }

    /// The effects of a place while it plays. What came back last.
    fn give(&mut self, place: Place, chain: &Chain) -> SongData {
        let blocks = self.follow.chain(place, Some(chain)).unwrap();
        let backs = blocks.into_iter().map(|block| self.rig.deliver(block));
        backs.last().expect("there is always one")
    }

    /// What was replaced and has faded out, as often as there is something.
    fn fetch(&mut self) -> usize {
        let more = |_: &i32| !matches!(self.rig.deliver(SongData::Nothing), SongData::Nothing);
        (0..99).take_while(more).count()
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
    let off = Chain {
        off: true,
        input_db: 6.0,
        ..chain(&[echo(1)])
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
    let sound = |of: Option<ChainEffect>| {
        let mut desk = Desk::new(&song);
        if let Some(effect) = of {
            desk.give(Place::Track(1), &chain(&[effect]));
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
        ChainKind::Limiter,
        &[("threshold_db", -24.0), ("mode", 1.0)],
    );
    let clipped = sound(Some(clip));
    assert!(clipped < 0.5 * 0.064, "{clipped}");
    assert!(clipped > 0.5 * 0.03, "{clipped}");
}

#[test]
fn what_rings_in_a_chain_rings_on_after_a_mute_and_is_seen() {
    let mut desk = Desk::new(&tones(960));
    desk.give(Place::Track(0), &chain(&[echo(1)]));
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
    desk.give(Place::Track(0), &chain(&[echo(1)]));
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
    let sound = |edits: bool| {
        let mut desk = Desk::new(&song);
        desk.play().run(4_800);
        if edits {
            desk.give(Place::Track(2), &chain(&[echo(1), gain(2, 3.0)]));
            desk.give(Place::Song, &chain(&[gain(3, 3.0)]));
        }
        desk.run(4_800);
        for place in [Place::Track(2), Place::Song] {
            if edits {
                let back = desk.give(place, &chain(&[]));
                assert!(matches!(back, SongData::Nothing), "it fades out first");
            }
        }
        desk.run(4_800);
        assert_eq!(desk.fetch(), if edits { 2 } else { 0 });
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
    desk.give(Place::Track(0), &chain(&[listens(1, Some(1))]));
    desk.give(Place::Track(1), &chain(&[listens(2, Some(2))]));
    desk.give(Place::Track(2), &chain(&[listens(3, Some(0))]));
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
    let peak = |limiter: bool, effects: &[ChainEffect]| {
        let mut desk = Desk::new(&song(limiter));
        if !effects.is_empty() {
            desk.give(Place::Song, &chain(effects));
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
    let loudness = effect(2, ChainKind::Loudness, &[]);
    assert!(peak(true, &[gain(1, 12.0), loudness]) < 1.0);
}

/// Two tracks whose cells play the same instrument, on one engine.
fn shared() -> NativeSong {
    let tone = Patch::new("tone").json().to_string();
    let mut song = song(&[tone], &[64], 2);
    cells(
        &mut song,
        0,
        0,
        &[(0, "C-4", 1, "", ""), (8, "C-4", 1, "", "")],
    );
    cells(
        &mut song,
        0,
        1,
        &[(0, "G-4", 1, "", ""), (8, "G-4", 1, "", "")],
    );
    song
}

/// Brings the player to the song by an update.
fn update(desk: &mut Desk, song: &NativeSong) {
    let update = SongUpdate {
        song: song.clone(),
        armed: Vec::new(),
        extra_slots: Vec::new(),
        heard: Vec::new(),
        turned: Vec::new(),
    };
    for step in desk.follow.update(update).unwrap() {
        match desk.follow.take(step).unwrap() {
            StepDone::Data(data) => drop(desk.rig.deliver(data)),
            StepDone::Control(control) => desk.rig.player.live(control),
        }
    }
}

#[test]
fn a_song_that_is_opened_with_effects_has_them_from_the_first_sound_on() {
    let mut song = shared();
    let bare = Desk::new(&song).play().run(24_000).to_vec();
    put_chain(&mut song, Place::Song, chain(&[gain(1, 6.0)]));
    let whole = Desk::new(&song).play().run(24_000).to_vec();
    for (a, b) in bare.iter().zip(&whole) {
        assert!((a * 10f32.powf(0.3) - b).abs() < 1e-4, "{a} {b}");
    }
    // Only one of the two that share an engine.
    put_chain(&mut song, Place::Song, chain(&[]));
    let late = [("time_ms", 1_000.0), ("mix", 1.0), ("feedback", 0.0)];
    let late = effect(1, ChainKind::Delay, &late);
    put_chain(&mut song, Place::Track(1), chain(&[late]));
    let mut desk = Desk::new(&song);
    let first = desk.play().run(24_000).to_vec();
    let mut alone = Desk::new(&song);
    alone.rig.player.control(SongControl::MuteMask(0b10));
    let alone = alone.play().run(24_000).to_vec();
    assert!(rms(&alone) > 0.05);
    for (a, b) in first.iter().zip(&alone) {
        assert!((a - b).abs() < 1e-3, "{a} {b}");
    }
}

#[test]
fn a_track_that_shares_its_engine_gets_one_of_its_own_by_an_update() {
    let mut song = shared();
    let mut desk = Desk::new(&song);
    let mut reach = SongReach::of(&song, &NativeBuild::default()).unwrap();
    desk.play().run(24_000);
    let louder = chain(&[gain(1, 6.0)]);
    assert_eq!(reach.takes_chain(Place::Track(1), Some(&louder)), None);
    put_chain(&mut song, Place::Track(1), louder.clone());
    update(&mut desk, &song);
    // (What sounds is still on the engine they had together; the next note is not.)
    desk.run(9 * ROW - 24_000);
    let got = desk.run(4_800).to_vec();
    let mut fresh = Desk::new(&song);
    fresh.play().run(9 * ROW);
    let wanted = fresh.run(4_800);
    let off = db(rms(&got), rms(wanted));
    assert!(off.abs() < 0.1, "{off} dB");
    // From then on a block is enough, and it goes the way it came.
    let mut reach = SongReach::of(&song, &NativeBuild::default()).unwrap();
    assert_eq!(reach.effects(Place::Track(1)), [1]);
    let more = chain(&[gain(1, 6.0), gain(2, 3.0)]);
    let way = reach.takes_chain(Place::Track(1), Some(&more));
    assert_eq!(way, Some(ChainWay::Chain));
    assert_eq!(reach.effects(Place::Track(1)), [1, 2]);
    let way = reach.takes_chain(Place::Track(1), Some(&more));
    assert_eq!(way, Some(ChainWay::Controls(Vec::new())));
    assert_eq!(
        reach.takes_chain(Place::Track(1), None),
        Some(ChainWay::Chain)
    );
    assert!(reach.effects(Place::Track(1)).is_empty());
}

#[test]
fn an_update_takes_effects_out_and_leaves_those_that_stay() {
    let mut song = tones(4_800);
    put_chain(&mut song, Place::Track(0), chain(&[echo(1), gain(2, 3.0)]));
    put_chain(&mut song, Place::Song, chain(&[gain(3, 3.0)]));
    let mut desk = Desk::new(&song);
    desk.play().run(24_000);
    let studio = Arc::make_mut(song.studio.as_mut().unwrap());
    studio.chains.song = None;
    studio.chains.tracks.clear();
    update(&mut desk, &song);
    desk.run(9_600);
    assert_eq!(desk.fetch(), 2, "the chains are gone");
    let mut bare = Desk::new(&song);
    bare.play().run(33_600);
    let (a, b) = (desk.run(4_800).to_vec(), bare.run(4_800).to_vec());
    assert!(rms(&a) > 0.05);
    assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-4));
}

#[test]
fn a_chain_goes_through_its_bytes() {
    let mut list = chain(&[echo(5), gain(6, 2.0)]);
    list.input_db = 3.0;
    list.effects[1].off = true;
    list.effects[1].key = Some(Key {
        track: Some(2),
        ..Key::default()
    });
    let place = Place::Track(7);
    let read = read_chain(&chain_bytes(place, Some(&list))).unwrap();
    assert_eq!(read, (place, Some(list)));
    let gone = read_chain(&chain_bytes(Place::Song, None)).unwrap();
    assert_eq!(gone, (Place::Song, None));
    assert!(read_chain(b"nothing").is_err());
}

/// A compressor that listens to another track.
fn listens(id: u32, track: Option<u8>) -> ChainEffect {
    let set = [
        ("threshold_db", -40.0),
        ("ratio", 20.0),
        ("attack_ms", 1.0),
        ("mode", 1.0),
    ];
    ChainEffect {
        key: Some(Key {
            track,
            ..Key::default()
        }),
        ..effect(id, ChainKind::Compressor, &set)
    }
}

#[test]
fn an_effect_hears_another_track_whatever_that_ones_fader_says() {
    let mut song = tones(4_800);
    let silent = Strip {
        volume: 0.0,
        ..Strip::default()
    };
    strip(&mut song, 0, silent);
    let level_of = |track: Option<u8>, muted: u32| {
        let mut song = song.clone();
        put_chain(&mut song, Place::Track(1), chain(&[listens(1, track)]));
        let mut desk = Desk::new(&song);
        desk.rig
            .player
            .control(SongControl::MuteMask(0b100 | muted));
        let sound = desk.play().run(24_000);
        rms(&sound[4_800..])
    };
    let free = level_of(None, 0);
    assert!(
        free > 0.05,
        "a track that is gone turns nothing down: {free}"
    );
    let ducked = level_of(Some(0), 0);
    assert!(db(ducked, free) < -12.0, "{} dB", db(ducked, free));
    let muted = level_of(Some(0), 1);
    assert!(db(muted, free).abs() < 0.1, "a muted track is not heard");
}

#[test]
fn an_effect_whose_track_is_gone_does_nothing() {
    let level_of = |effect: ChainEffect, key: Option<Option<u8>>| {
        let key = key.map(|track| Key {
            track,
            ..Key::default()
        });
        let mut song = tones(4_800);
        let effects = [ChainEffect { key, ..effect }];
        put_chain(&mut song, Place::Track(1), chain(&effects));
        let mut desk = Desk::new(&song);
        desk.rig.player.control(SongControl::MuteMask(0b101));
        rms(&desk.play().run(24_000)[4_800..])
    };
    let bare = level_of(gain(1, 0.0), None);
    let gate = || effect(1, ChainKind::Gate, &[("threshold_db", -40.0)]);
    let shut = db(level_of(gate(), Some(Some(0))), bare);
    assert!(shut < -20.0, "track 1 is muted: {shut} dB");
    let gone = db(level_of(gate(), Some(None)), bare);
    assert!(gone.abs() < 0.01, "{gone} dB");
    // Whatever it would do else.
    let lifted = db(level_of(gain(1, 6.0), Some(Some(0))), bare);
    assert!((lifted - 6.0).abs() < 0.1, "{lifted} dB");
    let gone = db(level_of(gain(1, 6.0), Some(None)), bare);
    assert!(gone.abs() < 0.01, "{gone} dB");
}

#[test]
fn a_key_is_heard_in_the_block_it_sounds_in() {
    // The gain falls in the block in which the other track begins, wherever that track stands.
    let onset_of = |key: usize, listener: usize| {
        let tone = Patch::new("tone").json().to_string();
        let mut song = song(&[tone], &[64], 3);
        put(&mut song, 0, listener, clip(1, &[(0, 4_800, 67, 127)]));
        put(&mut song, 0, key, clip(1, &[(960, 960, 60, 127)]));
        let silent = Strip {
            volume: 0.0,
            ..Strip::default()
        };
        strip(&mut song, key, silent);
        let bare = Desk::new(&song).play().run(5 * ROW).to_vec();
        let effect = listens(1, Some(key as u8));
        put_chain(&mut song, Place::Track(listener as u8), chain(&[effect]));
        let with = Desk::new(&song).play().run(5 * ROW).to_vec();
        let differ = |(a, b): (&f32, &f32)| (a - b).abs() > 1e-3;
        bare.iter().zip(&with).position(differ).unwrap()
    };
    let (before, behind) = (onset_of(0, 1), onset_of(1, 0));
    assert_eq!(before, behind);
    let start = 4 * ROW;
    assert!(
        (start..start + 2 * BLOCK).contains(&before),
        "{before}, and {start}"
    );
}

#[test]
fn a_keyed_effect_that_goes_or_whose_track_loses_its_effects_plays_on() {
    let mut desk = Desk::new(&tones(4_800));
    desk.play().run(4_800);
    desk.give(Place::Track(0), &chain(&[echo(1)]));
    desk.give(Place::Track(1), &chain(&[listens(2, Some(0))]));
    desk.run(9_600);
    desk.give(Place::Track(0), &chain(&[]));
    desk.run(9_600);
    desk.give(Place::Track(1), &chain(&[listens(2, None)]));
    let sound = desk.run(9_600);
    assert!(sound.iter().all(|x| x.is_finite()) && rms(sound) > 0.05);
}

// ------------------------------------------------------------------- meters

fn meters_of(desk: &Desk) -> SongMeters {
    let cells = SongPlayer::meters(&desk.rig.player).unwrap();
    let mut meters = SongMeters::default();
    assert!(cells.read(&mut meters));
    meters
}

#[test]
fn the_meters_show_the_song_and_the_effects_that_are_watched() {
    let mut song = tones(15_000);
    put_chain(
        &mut song,
        Place::Track(1),
        chain(&[gain(5, 0.0), listens(6, Some(0))]),
    );
    put_chain(&mut song, Place::Song, chain(&[gain(7, 0.0)]));
    let mut desk = Desk::new(&song);
    let cells = SongPlayer::meters(&desk.rig.player).unwrap();
    assert!(!cells.read(&mut SongMeters::default()), "off at first");
    desk.rig.player.control(SongControl::Meters(true));
    desk.rig
        .player
        .live(LiveControl::Watch(Some((Place::Track(1), 5))));
    desk.play().run(24_000);
    meters_of(&desk);
    desk.run(24_000 + 5 * 48_000);
    let meters = meters_of(&desk);
    let ids: Vec<_> = meters.effects().iter().map(|e| e.id).collect();
    assert_eq!(ids, [5, 6]);
    let [first, second] = meters.effects() else {
        panic!("two");
    };
    assert!((first.input - first.level).abs() < 0.02 * first.input);
    assert_eq!(first.reduction, 0.0);
    assert!(second.reduction > 12.0, "{}", second.reduction);
    assert!(second.level < 0.3 * first.level);
    let peak = desk.rig.left.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let shown = 10f32.powf(meters.master.true_peak / 20.0);
    assert!((shown / peak - 1.0).abs() < 0.05, "{shown} {peak}");
    assert!(meters.master.integrated.is_finite());
    // Before its fader, a track's own peak. Those that never sounded have none.
    let own = 20.0 * first.input.log10();
    assert!(
        (meters.loud[1] - own).abs() < 1.0,
        "{} {own}",
        meters.loud[1]
    );
    assert!(meters.loud[5].is_nan());
    // The sound behind the effect is that of the track, before its fader.
    let mut sound = [0.0; 2_048];
    let (frames, written) = cells.watched(&mut sound);
    assert_eq!((frames, written), (2_048, desk.rig.left.len() as u64));
    let most = sound.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!((most / first.level - 1.0).abs() < 0.05);
    desk.rig.player.live(LiveControl::Watch(None));
    desk.run(256);
    assert_eq!(cells.watched(&mut sound), (0, 0));
    assert!(meters_of(&desk).effects().is_empty());
    // It begins anew with the song.
    desk.rig.player.control(SongControl::Stop);
    desk.run(4_800);
    assert!(meters_of(&desk).master.integrated.is_finite());
    desk.play();
    assert!(meters_of(&desk).master.integrated.is_nan());
}

#[test]
fn the_song_is_compared_with_itself_without_its_effects() {
    let mut song = tones(4_800);
    let studio = Arc::make_mut(song.studio.get_or_insert_with(Default::default));
    studio.output = Some(Output {
        level: 0.5,
        limiter: true,
    });
    let bare = Desk::new(&song).play().run(48_000).to_vec();
    put_chain(&mut song, Place::Song, chain(&[gain(1, 9.0)]));
    let whole = Desk::new(&song).play().run(48_000).to_vec();
    let mut desk = Desk::new(&song);
    desk.rig.player.control(SongControl::Meters(true));
    desk.play().run(9_600);
    let peak = meters_of(&desk).master.peak[0];
    desk.rig
        .player
        .live(LiveControl::Compare(Some((true, -3.0))));
    let sound = desk.run(9_600).to_vec();
    let gain = 10f32.powf(-3.0 / 20.0);
    for (a, b) in sound[1_000..].iter().zip(&bare[10_600..]) {
        assert!((a - b * gain).abs() < 1e-4, "{a} {b}");
    }
    let shown = meters_of(&desk).master.peak[0];
    assert!(
        (shown / peak - 1.0).abs() < 0.1,
        "the meters stay: {shown} {peak}"
    );
    // Nothing is lifted.
    let louder = LiveControl::Compare(Some((false, 6.0)));
    desk.rig.player.live(louder);
    let sound = desk.run(9_600).to_vec();
    assert!(sound[1_000..] == whole[20_200..28_800]);
    desk.rig.player.live(LiveControl::Compare(None));
    let sound = desk.run(9_600).to_vec();
    assert!(sound == whole[28_800..38_400]);
}

#[test]
fn listening_to_what_an_effect_hears_ends_with_the_song() {
    let mut song = tones(4_800);
    put_chain(&mut song, Place::Track(1), chain(&[listens(4, Some(0))]));
    let mut desk = Desk::new(&song);
    desk.rig.player.control(SongControl::MuteMask(0b100));
    let silent = Strip {
        volume: 0.0,
        ..Strip::default()
    };
    desk.rig.player.live(LiveControl::Strip {
        track: 0,
        strip: silent,
    });
    let ducked = rms(&desk.play().run(24_000)[12_000..]);
    desk.rig.player.live(LiveControl::Listen(Some(4)));
    let key = rms(&desk.run(24_000)[12_000..]);
    assert!(db(key, ducked) > 12.0, "{} dB", db(key, ducked));
    desk.rig.player.control(SongControl::Stop);
    desk.run(24_000);
    let again = rms(&desk.play().run(24_000)[12_000..]);
    assert!(db(again, ducked).abs() < 0.5);
}

#[test]
fn the_row_alone_is_what_the_song_plays_behind_its_fader() {
    let mut song = tones(4_800);
    let studio = Arc::make_mut(song.studio.get_or_insert_with(Default::default));
    studio.output = Some(Output {
        level: 0.8,
        limiter: false,
    });
    let mut bare = Desk::new(&song);
    bare.play().run(48_000);
    let studio = Arc::make_mut(song.studio.as_mut().unwrap());
    studio.output.as_mut().unwrap().limiter = true;
    let mut list = chain(&[gain(1, 6.0), echo(2), effect(3, ChainKind::Loudness, &[])]);
    list.input_db = 4.0;
    put_chain(&mut song, Place::Song, list.clone());
    let mut row = SongRow::new(&song, RATE);
    assert!(!row.has_keys());
    let (mut left, mut right) = (bare.rig.left.clone(), bare.rig.right.clone());
    row.run(&mut left, &mut right);
    // (The song without its loudness is what the row is.)
    list.effects.pop();
    put_chain(&mut song, Place::Song, list);
    let mut whole = Desk::new(&song);
    whole.play().run(48_000);
    assert!(rms(&left) > 0.05);
    let far = left.iter().zip(&whole.rig.left).map(|(a, b)| (a - b).abs());
    let far = far.fold(0.0, f32::max);
    assert!(far < 1e-6, "{far}");
    put_chain(&mut song, Place::Song, chain(&[listens(1, Some(0))]));
    assert!(SongRow::new(&song, RATE).has_keys());
}
