//! The strips of a native song's tracks of cells: which way a track's sound goes to its
//! strip, that a strip at rest changes no sample, that a fader moves its own track only and
//! without a click, what the sends give back, and that nothing of it allocates while it plays.

#![cfg(feature = "songs")]

#[path = "common/midi_bank.rs"]
mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use common::Patch;
use cubed_dsp::live::ParamEdit;
use cubed_mixer::midi::{MidiBank, StripValues};
use cubed_mixer::songs::{
    open_native, BankSlot, CellPath, CellPaths, LiveControl, NativeBuild, NativeSongPlayer,
    SongOptions, SongPlayer, StripUse, TrackStrips, VoiceBank,
};
use cubed_mixer::SongControl;
use cubed_tracker::native::{
    clip::{Lane, Lanes, Point, Studio},
    NativeCommand, NativeCtx, NativeEntry, NativePattern, NativeProgram, NativeSong, Number,
    Returns, Strip, Target, MAX_TRACKS,
};
use serde_json::{json, Value};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

// ---- a song and its paths ----------------------------------------------------

/// A song in which the tracks name these slots.
fn song(patches: &[String], cells: &[(usize, u8)]) -> NativeSong {
    let mut song = NativeSong::empty();
    for (i, patch) in patches.iter().enumerate() {
        let id = format!("p{i}");
        song.patches.push((id.clone(), Arc::from(patch.as_str())));
        song.slots[i].patch_id = Some(id);
    }
    let tracks = cells.iter().map(|(t, _)| t + 1).max().unwrap_or(1);
    let mut pattern = NativePattern::new("p", "P", 16, tracks);
    for &(track, slot) in cells {
        let mut entry = NativeEntry::new(pattern.tracks[track].entries.len() as u32 * 4);
        entry.note = Some("C-4".into());
        entry.instrument = Some(format!("{slot:02}"));
        pattern.tracks[track].entries.push(entry);
    }
    song.sequence = vec!["p".into()];
    song.current_pattern_id = Some("p".into());
    song.bpm = Number::from(120);
    song.initial_speed = 6;
    song.patterns = vec![Arc::new(pattern)];
    song
}

const REST: StripUse = StripUse {
    volume: false,
    rest: false,
};
const VOLUME: StripUse = StripUse {
    volume: true,
    rest: false,
};
const PAN: StripUse = StripUse {
    volume: false,
    rest: true,
};

fn plan(cells: &[(usize, u8)], asks: &[StripUse], follows_level: bool) -> CellPaths {
    let program = NativeProgram::build(&song(&[], cells)).unwrap();
    let mut uses = [REST; MAX_TRACKS];
    uses[..asks.len()].copy_from_slice(asks);
    CellPaths::plan(&program, &uses, |_| follows_level)
}

#[test]
fn a_track_gets_the_least_that_gives_it_a_strip() {
    use CellPath::{Own, Plain, Strip, Voices};
    let two = [(0, 1), (1, 1), (1, 2)];
    for (what, cells, asks, follows, expected) in [
        (
            "nothing asked",
            &two[..],
            [REST, REST],
            false,
            [Plain, Plain],
        ),
        (
            "a volume on a shared slot",
            &two,
            [VOLUME, REST],
            false,
            [Voices, Plain],
        ),
        (
            "two volumes",
            &two,
            [VOLUME, VOLUME],
            false,
            [Voices, Voices],
        ),
        (
            "a volume before a compressor",
            &two,
            [VOLUME, REST],
            true,
            [Own, Plain],
        ),
        // One of the two can have the slot's engine.
        ("two of them", &two, [VOLUME, VOLUME], true, [Strip, Own]),
        (
            "a pan on a shared slot",
            &two,
            [PAN, REST],
            false,
            [Own, Plain],
        ),
        ("two pans", &two, [PAN, PAN], false, [Strip, Own]),
        // Once the panned track is on its own, the other has the slot to itself.
        (
            "a pan and a volume",
            &two,
            [PAN, VOLUME],
            true,
            [Own, Strip],
        ),
        (
            "a slot of its own",
            &[(0, 1), (1, 2)],
            [PAN, REST],
            true,
            [Strip, Plain],
        ),
    ] {
        let paths = plan(cells, &asks, follows);
        assert_eq!([paths.path(0, 1), paths.path(1, 1)], expected, "{what}");
        assert_eq!(paths.is_plain(), asks == [REST; 2], "{what}");
        assert_eq!(
            paths.own().len(),
            expected.iter().filter(|p| **p == Own).count(),
            "{what}"
        );
    }
    // The other slot of a track that asks is its own.
    assert_eq!(plan(&two, &[REST, PAN], false).path(1, 2), Strip);
}

#[test]
fn only_effects_that_hear_the_level_keep_a_volume_out_of_the_voices() {
    let patch = |types: &[&str], on: bool| {
        let mut patch = Patch::new("tone");
        let chain = patch.doc.effect_chain().len();
        for name in types {
            let id = patch.doc.add_node(name).unwrap();
            patch.doc.set_param(&id, "active", &json!(on)).unwrap();
        }
        let ids = patch.doc.effect_chain().split_off(chain);
        let mut value = patch.doc.into_value();
        let synth = value["synthState"].as_object_mut().unwrap();
        synth.insert("effectChain".into(), json!(ids));
        value.to_string()
    };
    assert!(!CellPaths::follows_level(&patch(&[], true)));
    assert!(!CellPaths::follows_level(&patch(
        &["space", "chorus", "equalizer"],
        true
    )));
    for name in [
        "amp",
        "saturation",
        "compressor",
        "limiter",
        "rotary",
        "tape_delay",
    ] {
        assert!(
            CellPaths::follows_level(&patch(&["space", name], true)),
            "{name}"
        );
        assert!(
            !CellPaths::follows_level(&patch(&["space", name], false)),
            "{name} off"
        );
    }
}

#[test]
fn a_song_says_what_its_tracks_ask_for() {
    let mut song = song(&[], &[(0, 1), (1, 1), (2, 1), (3, 1), (4, 1)]);
    let strip = |volume, pan| {
        Some(Strip {
            volume,
            pan,
            ..Strip::default()
        })
    };
    song.studio = Some(Arc::new(Studio {
        tracks: vec![strip(0.5, 0.0), strip(1.0, 0.0), strip(1.0, -0.5)],
        ..Studio::default()
    }));
    let lane = |target, points: usize| Lane {
        target,
        off: false,
        points: vec![Point::default(); points],
        extras: Default::default(),
    };
    let pattern = Arc::make_mut(&mut song.patterns[0]);
    for (track, list) in [
        (1, vec![lane(Target::Pan, 0)]),
        (3, vec![lane(Target::Volume, 2)]),
        (4, vec![lane(Target::Macro(1), 1)]),
    ] {
        pattern.tracks[track].lanes = Some(Arc::new(Lanes {
            list,
            ..Lanes::default()
        }));
    }
    let uses = StripUse::of_song(&song);
    assert_eq!(uses[..6], [VOLUME, REST, PAN, VOLUME, PAN, REST]);
}

// ---- a bank and its strips -----------------------------------------------------

struct Rig {
    bank: VoiceBank,
    strips: Option<TrackStrips>,
    head: u64,
}

type Stereo = (Vec<f32>, Vec<f32>);

impl Rig {
    /// Slot 1 with this patch, played by tracks 0 and 1 (or as `cells` says).
    fn new(patch: &str, asks: &[StripUse], cells: &[(usize, u8)]) -> Rig {
        let patches = [patch.to_string(), patch.to_string()];
        let program = NativeProgram::build(&song(&patches, cells)).unwrap();
        let mut uses = [REST; MAX_TRACKS];
        uses[..asks.len()].copy_from_slice(asks);
        let paths = CellPaths::plan(&program, &uses, |_| CellPaths::follows_level(patch));
        let slots = [1, 2].map(|slot| BankSlot {
            slot,
            patch: Arc::from(patch),
            volume: 0.9,
        });
        let sends = MidiBank::general_midi().settings();
        let sends = Some((&sends.reverb, &sends.chorus));
        Rig {
            bank: VoiceBank::build_with(&slots, &paths, RATE, &NativeBuild::default()).unwrap(),
            strips: Some(TrackStrips::new(RATE, sends).unwrap()),
            head: 0,
        }
    }

    /// The same without strips, as a song that has none is played.
    fn bare(patch: &str) -> Rig {
        let mut rig = Rig::new(patch, &[], &[(0, 1)]);
        rig.strips = None;
        rig
    }

    fn command(&mut self, track: usize, seconds: f64, command: NativeCommand) {
        let ctx = NativeCtx {
            time: seconds,
            order: 0,
            pattern: 0,
            row: 0,
            track,
            instrument: 1,
            tick_seconds: 0.02,
        };
        self.bank.command(self.head, &ctx, &command);
    }

    fn note(&mut self, track: usize, seconds: f64, note: f64) {
        self.command(
            track,
            seconds,
            NativeCommand::NoteOn {
                midi: note,
                velocity: 100,
                frequency: 440.0 * ((note - 69.0) / 12.0).exp2(),
                pan: None,
                offset: None,
            },
        );
    }

    fn set(&mut self, track: usize, values: StripValues) {
        self.strips.as_mut().unwrap().set(track, &values);
    }

    fn block(&mut self, l: &mut [f32; BLOCK], r: &mut [f32; BLOCK]) {
        match &mut self.strips {
            Some(strips) => self.bank.render_tracks(self.head, l, r, strips),
            None => self.bank.render_block(self.head, l, r),
        }
        self.head += BLOCK as u64;
    }

    fn render(&mut self, blocks: usize) -> Stereo {
        let (mut left, mut right) = (Vec::new(), Vec::new());
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        for _ in 0..blocks {
            self.block(&mut l, &mut r);
            left.extend_from_slice(&l);
            right.extend_from_slice(&r);
        }
        (left, right)
    }

    /// Notes on the tracks, and how they sound.
    fn play(&mut self, notes: &[(usize, f64, f64)], blocks: usize) -> Stereo {
        for &(track, seconds, note) in notes {
            self.note(track, seconds, note);
        }
        self.render(blocks)
    }
}

fn bits(x: &Stereo) -> Vec<u32> {
    x.0.iter().chain(&x.1).map(|s| s.to_bits()).collect()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
}

fn volume(volume: f32) -> StripValues {
    StripValues {
        volume,
        ..StripValues::default()
    }
}

fn pan(pan: f32) -> StripValues {
    StripValues {
        pan,
        ..StripValues::default()
    }
}

fn tone() -> String {
    Patch::new("tone").json().to_string()
}

/// A steady constant: what a level does to it is seen sample by sample.
fn steady() -> String {
    Patch::steady("steady").to_string()
}

/// A patch of the instrument library, with a filter, an envelope and random phases.
fn strings() -> String {
    let bank = MidiBank::general_midi();
    let mut patch: Value =
        serde_json::from_str(&bank.song_patch(bank.program(0, 0, 48).unwrap())).unwrap();
    patch.as_object_mut().unwrap().remove("playing");
    patch.to_string()
}

const SHARED: [(usize, u8); 2] = [(0, 1), (1, 1)];
const ALONE: [(usize, u8); 1] = [(0, 1)];
/// Tracks 0 and 1 in turn and together.
const NOTES: [(usize, f64, f64); 4] = [
    (0, 0.0, 60.0),
    (1, 0.05, 64.0),
    (0, 0.2, 67.0),
    (1, 0.22, 48.0),
];

#[test]
fn a_strip_at_rest_changes_no_sample() {
    let patch = strings();
    let expected = bits(&Rig::bare(&patch).play(&NOTES, 200));
    // On the slot's engine through the strip, and with the volume in the voices.
    for (asks, cells) in [([PAN, REST], &ALONE[..]), ([VOLUME, VOLUME], &SHARED)] {
        let mut rig = Rig::new(&patch, &asks, cells);
        assert!(bits(&rig.play(&NOTES, 200)) == expected, "{asks:?}");
    }
}

/// Test 13 of the plan: the first lane of a track changes the way its sound goes, and not how
/// loud it is.
#[test]
fn a_track_is_as_loud_on_every_path() {
    let patch = strings();
    let own_notes = [(0, 0.0, 60.0), (0, 0.2, 67.0)];
    let level = |mut rig: Rig| {
        let (l, r) = rig.play(&own_notes, 200);
        20.0 * rms(&l).max(rms(&r)).log10()
    };
    let before = level(Rig::bare(&patch));
    for (asks, cells) in [
        ([PAN, REST], &ALONE[..]),
        ([VOLUME, REST], &SHARED),
        ([PAN, REST], &SHARED),
    ] {
        let after = level(Rig::new(&patch, &asks, cells));
        assert!(
            (after - before).abs() < 0.1,
            "{asks:?}: {before} dB, then {after}"
        );
    }
}

#[test]
fn the_volume_and_the_pan_are_what_they_say() {
    let settled = |values, asks, cells: &[_]| {
        let mut rig = Rig::new(&steady(), &[asks], cells);
        rig.set(0, values);
        let (l, r) = rig.play(&[(0, 0.0, 60.0)], 40);
        (l[40 * BLOCK - 1], r[40 * BLOCK - 1])
    };
    let (full, _) = settled(volume(1.0), PAN, &ALONE);
    let near = |a: (f32, f32), b: (f32, f32)| {
        let far = (a.0 - b.0 * full).abs().max((a.1 - b.1 * full).abs());
        assert!(far < 1e-4 * full, "{a:?} is not {b:?} of {full}");
    };
    let root = std::f32::consts::SQRT_2;
    for asks in [VOLUME, PAN] {
        for cells in [&ALONE[..], &SHARED] {
            near(settled(volume(0.5), asks, cells), (0.5, 0.5));
            near(settled(volume(2.0), asks, cells), (2.0, 2.0));
            near(settled(volume(0.0), asks, cells), (0.0, 0.0));
        }
    }
    for cells in [&ALONE[..], &SHARED] {
        near(settled(pan(-1.0), PAN, cells), (root, 0.0));
        near(settled(pan(1.0), PAN, cells), (0.0, root));
        let third = settled(pan(1.0 / 3.0), PAN, cells);
        let power = (third.0 * third.0 + third.1 * third.1) / (2.0 * full * full);
        assert!((power - 1.0).abs() < 1e-3 && third.1 > third.0, "{third:?}");
    }
}

/// Test 14 of the plan: what is done to one track is not heard of the other, on one slot.
#[test]
fn a_strip_moves_its_own_track_only() {
    let patch = strings();
    let one = |track| {
        let notes: Vec<_> = NOTES.into_iter().filter(|n| n.0 == track).collect();
        notes
    };
    // An engine of the first track's own: the second is what it is alone, bit for bit.
    let alone = Rig::bare(&patch).play(&one(1), 200);
    let mut rig = Rig::new(&patch, &[PAN, REST], &SHARED);
    rig.set(
        0,
        StripValues {
            volume: 0.0,
            pan: 0.7,
            ..StripValues::default()
        },
    );
    assert!(bits(&rig.play(&NOTES, 200)) == bits(&alone));

    // The volume in the voices of one engine: the sum of the two at their volumes. (A patch
    // whose voices do not depend on which of them plays.)
    let patch = tone();
    let both = |a: f32, b: f32| {
        let mut rig = Rig::new(&patch, &[VOLUME, VOLUME], &SHARED);
        rig.set(0, volume(a));
        rig.set(1, volume(b));
        rig.play(&NOTES, 200).0
    };
    let (first, second, mixed) = (both(1.0, 0.0), both(0.0, 1.0), both(0.5, 1.5));
    assert!(rms(&first) > 0.05 && rms(&second) > 0.05);
    for i in 0..mixed.len() {
        let sum = 0.5 * first[i] + 1.5 * second[i];
        assert!((mixed[i] - sum).abs() < 1e-5, "{i}: {} not {sum}", mixed[i]);
    }
}

/// A square lane, eight times a second from silence to twice the level and across the whole
/// width, taken over every 32 frames as a lane is.
#[test]
fn faders_that_jump_do_not_click() {
    // 4 ms, one pole: this is the most of the way it goes in a sample.
    let fastest = 1.0 - (-1.0 / (0.004 * RATE)).exp();
    for (asks, cells, which) in [
        (VOLUME, &ALONE[..], "volume"),
        (VOLUME, &SHARED, "volume"),
        (PAN, &SHARED, "pan"),
        (PAN, &ALONE, "pan"),
    ] {
        let mut rig = Rig::new(&steady(), &[asks], cells);
        rig.note(0, 0.0, 60.0);
        let settled = rig.render(20).0[20 * BLOCK - 1];
        let mut out = (Vec::new(), Vec::new());
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        for block in 0..375 {
            for quarter in 0..4 {
                let frame = block * BLOCK + quarter * 32;
                let high = (frame / 3_000) & 1 == 0;
                let values = match which {
                    "pan" => pan(if high { 1.0 } else { -1.0 }),
                    _ => volume(if high { 2.0 } else { 0.0 }),
                };
                let strips = rig.strips.as_mut().unwrap();
                strips.fill(0, quarter * 32);
                strips.set(0, &values);
            }
            rig.block(&mut l, &mut r);
            out.0.extend_from_slice(&l);
            out.1.extend_from_slice(&r);
        }
        let (lowest, highest) = (
            out.0.iter().copied().fold(f32::MAX, f32::min),
            out.0.iter().copied().fold(0.0, f32::max),
        );
        assert!(lowest < 0.01 * settled, "{which}: {lowest}");
        assert!(highest > 1.4 * settled, "{which}: {highest}");
        let most = 2.0 * settled * fastest * 1.01;
        for side in [&out.0, &out.1] {
            let step = common::largest_step(side);
            assert!(
                step <= most,
                "{which} {cells:?}: a step of {step}, over {most}"
            );
        }
    }
}

#[test]
fn a_silent_tracks_fader_is_there_at_its_first_note() {
    for cells in [&ALONE[..], &SHARED] {
        let mut rig = Rig::new(&steady(), &[VOLUME], cells);
        // Asleep: the engines ring for a while after they are built.
        rig.render(400);
        rig.set(0, volume(0.25));
        rig.render(1);
        let at = rig.head as f64 / RATE as f64;
        rig.note(0, at, 60.0);
        let (l, _) = rig.render(10);
        let last = l[10 * BLOCK - 1];
        assert!(
            l.iter().all(|x| *x <= last * 1.0001) && last > 0.0,
            "it starts at {} and settles at {last}",
            l.iter().copied().fold(0.0, f32::max)
        );
    }
}

#[test]
fn the_sends_give_the_reverb_a_share_and_the_patch_says_how_much() {
    let after_the_note = |reverb: f32, takes: f32| {
        let mut patch: Value = serde_json::from_str(&tone()).unwrap();
        patch["playing"] = json!({"dynamics": 0.5, "reverb": takes});
        let mut rig = Rig::new(&patch.to_string(), &[PAN], &ALONE);
        rig.set(
            0,
            StripValues {
                reverb,
                ..StripValues::default()
            },
        );
        rig.note(0, 0.0, 72.0);
        rig.command(0, 0.1, NativeCommand::NoteOff { midi: None });
        let (l, _) = rig.render(200);
        rms(&l[100 * BLOCK..])
    };
    let half = after_the_note(0.5, 1.0);
    assert!(half > 1e-3, "nothing comes back: {half}");
    assert_eq!(after_the_note(0.0, 1.0), 0.0);
    assert_eq!(after_the_note(0.5, 0.0), 0.0);
    let twice = after_the_note(0.5, 2.0);
    assert!((twice / half - 2.0).abs() < 0.01, "{twice} and {half}");
}

/// What a song says of the shared reverb: nothing is the reverb MIDI files are played with, bit
/// for bit, and every setting is heard, from the start and while it plays.
#[test]
fn a_song_sets_the_reverb_its_tracks_share() {
    let bank = MidiBank::general_midi();
    let reverb = &bank.settings().reverb;
    let usual = Returns::default();
    let of = |key: &str| reverb.params.iter().find(|(k, _)| k == key).unwrap().1;
    assert_eq!(reverb.effect, "space");
    assert_eq!(
        (of("style"), of("decay"), of("predelay"), of("high_cut")),
        (usual.style as f32, usual.decay, usual.predelay, usual.tone),
        "a song that says nothing is not played with the bank's reverb"
    );

    let mut song = song(&[tone()], &[(0, 1)]);
    let wet = Strip {
        reverb: 1.0,
        chorus: 0.5,
        ..Strip::default()
    };
    let with = |returns: Option<Returns>| {
        let mut song = song.clone();
        song.studio = Some(Arc::new(Studio {
            tracks: vec![Some(wet)],
            returns,
            ..Studio::default()
        }));
        song
    };
    let plain = played(&with(None));
    assert!(bits(&played(&with(Some(usual)))) == bits(&plain));
    let set = |change: &dyn Fn(&mut Returns)| {
        let mut returns = usual;
        change(&mut returns);
        returns
    };
    let mut heard = vec![plain.clone()];
    for returns in [
        set(&|r| r.reverb = 0.5),
        set(&|r| r.chorus = 0.0),
        set(&|r| r.style = 0),
        set(&|r| r.decay = 6.0),
        set(&|r| r.predelay = 80.0),
        set(&|r| r.tone = 2000.0),
    ] {
        let from_the_start = played(&with(Some(returns)));
        assert!(
            heard.iter().all(|h| bits(h) != bits(&from_the_start)),
            "{returns:?} is not heard"
        );
        heard.push(from_the_start);
        // By hand, in the middle.
        let options = SongOptions::default();
        let build = NativeBuild::default();
        let mut player = NativeSongPlayer::new(with(None), RATE, options, true, &build).unwrap();
        player.control(SongControl::Play);
        let (mut l, mut r) = (vec![0.0; 24_000], vec![0.0; 24_000]);
        player.render(&mut l, &mut r);
        player.live(LiveControl::Returns(returns));
        player.render(&mut l, &mut r);
        assert!(l[..] != plain.0[24_000..48_000], "{returns:?} by hand");
        assert!(l.iter().chain(&r).all(|x| x.is_finite() && x.abs() < 4.0));
    }
    // With both down the tracks are as dry as without the sends.
    let none = set(&|r| (r.reverb, r.chorus) = (0.0, 0.0));
    let off = played(&with(Some(none)));
    song.studio = studio(vec![None]);
    let dry = played(&song);
    let apart = dry.0.iter().zip(&off.0).map(|(a, b)| (a - b).abs());
    assert!(apart.fold(0.0, f32::max) < 1e-6);
}

#[test]
fn the_meters_and_the_scopes_are_behind_the_fader() {
    for (asks, cells) in [(VOLUME, &ALONE[..]), (VOLUME, &SHARED), (PAN, &SHARED)] {
        let read = |level| {
            let mut rig = Rig::new(&steady(), &[asks], cells);
            rig.bank.set_capture(true);
            rig.set(0, volume(level));
            rig.note(0, 0.0, 60.0);
            rig.render(20);
            (
                rig.bank.track_peaks()[0],
                rig.bank.track_scope(0)[BLOCK - 1],
            )
        };
        let (full, half) = (read(1.0), read(0.5));
        assert!((half.0 / full.0 - 0.5).abs() < 1e-3, "{half:?} of {full:?}");
        assert!((half.1 / full.1 - 0.5).abs() < 1e-3, "{half:?} of {full:?}");
    }
}

/// A hand on a knob of the instrument and a macro in any track's cells reach every engine of
/// the slot, as they reach every voice of it without strips.
#[test]
fn the_engines_of_a_slot_stay_one_instrument() {
    let patch = {
        let mut patch: Value = Patch::steady_by("steady", Some(1));
        patch["synthState"]["macros"]["values"] = json!([0.0, 1.0, 0.0, 0.0]);
        patch.to_string()
    };
    let mut rig = Rig::new(&patch, &[PAN, REST], &SHARED);
    rig.set(0, pan(-1.0));
    rig.note(0, 0.0, 60.0);
    rig.note(1, 0.0, 60.0);
    let sides = |rig: &mut Rig| {
        let (l, r) = rig.render(40);
        (l[40 * BLOCK - 1] - r[40 * BLOCK - 1], r[40 * BLOCK - 1])
    };
    // The first track is on the left alone, the second in the middle.
    let (first, second) = sides(&mut rig);
    assert!(first > 0.1 && second > 0.1, "{first} {second}");
    let now = rig.head as f64 / RATE as f64;
    rig.command(
        1,
        now,
        NativeCommand::Macro {
            index: 1,
            value: 0.5,
            ramp: None,
        },
    );
    let (a, b) = sides(&mut rig);
    assert!((a / first - 0.5).abs() < 1e-3 && (b / second - 0.5).abs() < 1e-3);
    rig.bank
        .edit_param(rig.head, 1, ParamEdit::gain(0.45))
        .unwrap();
    let (a, b) = sides(&mut rig);
    assert!((a / first - 0.25).abs() < 1e-3 && (b / second - 0.25).abs() < 1e-3);
}

/// Paths can change while the song plays: at rest it is not heard, and a track whose engine
/// is not there yet says so and plays on the slot's.
#[test]
fn a_path_that_changes_at_rest_is_not_heard() {
    let patch = strings();
    let expected = bits(&Rig::bare(&patch).play(&NOTES, 200));
    let mut rig = Rig::new(&patch, &[], &SHARED);
    for &(track, seconds, note) in &NOTES {
        rig.note(track, seconds, note);
    }
    let mut out = rig.render(60);
    for (asks, lacks) in [([VOLUME, REST], 0), ([PAN, REST], 1)] {
        let paths = plan(&SHARED, &asks, false);
        rig.bank.set_paths(&paths);
        assert_eq!(rig.bank.lacks(&paths).count(), lacks);
        let more = rig.render(70);
        out.0.extend(more.0);
        out.1.extend(more.1);
    }
    assert!(bits(&out) == expected);
}

// ---- a song --------------------------------------------------------------------

fn studio(tracks: Vec<Option<Strip>>) -> Option<Arc<Studio>> {
    Some(Arc::new(Studio {
        tracks,
        ..Studio::default()
    }))
}

fn played(song: &NativeSong) -> Stereo {
    let mut source = open_native(song.clone(), RATE, SongOptions::default(), false).unwrap();
    let (mut l, mut r) = (vec![0.0; 48_000], vec![0.0; 48_000]);
    source.render(&mut l, &mut r);
    (l, r)
}

#[test]
fn a_songs_studio_sets_the_strips_of_its_tracks() {
    let mut song = song(&[tone(), tone()], &[(0, 1), (1, 1), (2, 2)]);
    let bare = played(&song);
    // A studio with nothing off its rest has no strips.
    song.studio = studio(vec![None, Some(Strip::default())]);
    assert!(bits(&played(&song)) == bits(&bare));

    // Silence on the shared slot leaves the third track, hard left.
    let silent = Some(Strip {
        volume: 0.0,
        ..Strip::default()
    });
    let left = Some(Strip {
        pan: -1.0,
        volume: 0.5,
        ..Strip::default()
    });
    song.studio = studio(vec![silent, silent, left]);
    let (l, r) = played(&song);
    assert!(r.iter().all(|x| x.abs() < 1e-6));
    assert!(rms(&l) > 0.02);

    let player = |song: &NativeSong| {
        NativeSongPlayer::new(
            song.clone(),
            RATE,
            SongOptions::default(),
            true,
            &NativeBuild::default(),
        )
        .unwrap()
    };
    let dry = player(&song).tail_frames();
    song.studio = studio(vec![Some(Strip {
        reverb: 0.4,
        ..Strip::default()
    })]);
    assert!(
        player(&song).tail_frames() > dry,
        "the hall rings on after the end"
    );
}

/// 32 tracks on 32 engines, bare and with every value of every strip moving.
#[test]
#[ignore = "a measurement: run it by hand, in a release build"]
fn what_moving_strips_cost() {
    let patches = vec![tone(); 32];
    let cells: Vec<_> = (0..32).map(|t| (t, t as u8 + 1)).collect();
    let program = NativeProgram::build(&song(&patches, &cells)).unwrap();
    let slots: Vec<_> = (1..=32)
        .map(|slot| BankSlot {
            slot,
            patch: Arc::from(tone()),
            volume: 1.0,
        })
        .collect();
    let sends = MidiBank::general_midi().settings();
    let time = |moving: bool| {
        let uses = [if moving { PAN } else { REST }; MAX_TRACKS];
        let paths = CellPaths::plan(&program, &uses, |_| false);
        let mut bank =
            VoiceBank::build_with(&slots, &paths, RATE, &NativeBuild::default()).unwrap();
        let mut strips = TrackStrips::new(RATE, Some((&sends.reverb, &sends.chorus))).unwrap();
        for track in 0..32 {
            let ctx = NativeCtx {
                time: 0.0,
                order: 0,
                pattern: 0,
                row: 0,
                track,
                instrument: track as u8 + 1,
                tick_seconds: 0.02,
            };
            let note = NativeCommand::NoteOn {
                midi: 60.0,
                velocity: 100,
                frequency: 261.6,
                pan: None,
                offset: None,
            };
            bank.command(0, &ctx, &note);
        }
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        let blocks = 4_000u64;
        let started = std::time::Instant::now();
        for block in 0..blocks {
            if !moving {
                bank.render_block(block * BLOCK as u64, &mut l, &mut r);
                continue;
            }
            for quarter in 0..4 {
                let x = ((block * 4 + quarter) % 64) as f32 / 64.0;
                for track in 0..32 {
                    strips.fill(track, quarter as usize * 32);
                    let values = StripValues {
                        volume: 2.0 * x,
                        pan: x,
                        reverb: x,
                        chorus: x,
                        ..StripValues::default()
                    };
                    strips.set(track, &values);
                }
            }
            bank.render_tracks(block * BLOCK as u64, &mut l, &mut r, &mut strips);
        }
        started.elapsed().as_secs_f64() / blocks as f64 * 1e6
    };
    let (bare, moving) = (time(false), time(true));
    let block = BLOCK as f64 / RATE as f64 * 1e6;
    println!(
        "a block of 32 tracks: {bare:.0} us bare, {moving:.0} us with every strip moving, the two \
         sends included: {:.2} % of real time more",
        (moving - bare) / block * 100.0
    );
}

/// The rows a player tells of are the ones the cells play on: a tick 0 falls on the frame the
/// bank starts a cell of that row, and one row begins where the last one ends.
#[test]
fn the_rows_are_on_the_frames_of_the_cells() {
    let mut song = song(&[tone()], &[(0, 1), (0, 1), (0, 1), (0, 1)]);
    // A tempo whose rows are no whole number of frames.
    song.bpm = Number::from(131);
    let mut player = NativeSongPlayer::new(
        song,
        RATE,
        SongOptions::default(),
        true,
        &NativeBuild::default(),
    )
    .unwrap();
    assert_eq!(player.row_spans().iter().count(), 0);
    player.control(SongControl::Play);
    let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
    let (mut notes, mut wraps, mut last) = (0, 0, None);
    for _ in 0..1_500 {
        player.render(&mut l, &mut r);
        let head = player.head();
        let spans = player.row_spans();
        let row = *spans.at(head).expect("a row at the first frame to come");
        let inside: Vec<_> = spans.within(head, head + BLOCK as u64).copied().collect();
        assert_eq!(inside[0], row);
        assert!(inside.len() <= 2);
        let note = player.bank().last_note().unwrap();
        let of_note = spans
            .iter()
            .find(|span| span.frames(RATE as f64).0 == note.frame);
        // (Later the row has left the ring.)
        if player.bank().notes_started() != notes {
            notes = player.bank().notes_started();
            assert_eq!(of_note.expect("no row starts with the note").row % 4, 0);
        }
        let all: Vec<_> = spans.iter().copied().collect();
        for pair in all.windows(2) {
            assert_eq!(pair[0].frames(RATE as f64).1, pair[1].frames(RATE as f64).0);
            assert_eq!(pair[0].clock + 240, pair[1].clock);
        }
        if last != Some(row) {
            wraps += row.wrap as u32;
            assert_eq!(row.wrap, row.row == 0 && row.clock > 0);
            last = Some(row);
        }
    }
    assert!(wraps >= 1 && notes > 5, "{wraps} rounds, {notes} notes");
    player.control(SongControl::Stop);
    assert_eq!(player.row_spans().iter().count(), 0);
}

// ---- the audio thread ----------------------------------------------------------

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static CALLS: Cell<u64> = const { Cell::new(0) };
}

/// Counts what a thread that switched counting on asks for and gives back.
struct Counting;

fn count_one() {
    if COUNTING.with(Cell::get) {
        CALLS.with(|n| n.set(n.get() + 1));
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_one();
        System.alloc(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_one();
        System.realloc(ptr, layout, new_size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count_one();
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn moving_strips_and_paths_allocate_nothing() {
    let mut rig = Rig::new(&strings(), &[PAN, VOLUME], &SHARED);
    let rest = CellPaths::default();
    let paths = plan(&SHARED, &[VOLUME, VOLUME], false);
    CALLS.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
    for i in 0..300 {
        let at = rig.head as f64 / RATE as f64;
        if i % 20 == 0 {
            rig.note(i / 20 % 2, at, 50.0 + (i / 10) as f64);
        }
        let x = (i % 16) as f32 / 16.0;
        for track in 0..2 {
            let strips = rig.strips.as_mut().unwrap();
            strips.fill(track, 32);
            strips.set(
                track,
                &StripValues {
                    volume: 2.0 * x,
                    pan: 1.0 - x,
                    reverb: x,
                    chorus: 1.0 - x,
                    ..StripValues::default()
                },
            );
        }
        rig.bank.set_paths(if i % 50 < 25 { &paths } else { &rest });
        rig.block(&mut l, &mut r);
    }
    COUNTING.with(|c| c.set(false));
    assert_eq!(CALLS.with(Cell::get), 0);
}

#[test]
fn a_song_with_strips_allocates_nothing_while_it_plays() {
    let mut song = song(&[tone(), strings()], &[(0, 1), (1, 1), (2, 2)]);
    let strip = Strip {
        volume: 0.7,
        pan: 0.4,
        reverb: 0.3,
        ..Strip::default()
    };
    song.studio = studio(vec![Some(strip), Some(strip), None]);
    let mut player = NativeSongPlayer::new(
        song,
        RATE,
        SongOptions::default(),
        true,
        &NativeBuild::default(),
    )
    .unwrap();
    let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
    let mut peak = 0.0f32;
    CALLS.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    for round in 0..3 {
        player.control(SongControl::Play);
        // Two rounds of the pattern, and a stop in the middle of a note.
        for _ in 0..1_600 + round * 7 {
            player.render(&mut l, &mut r);
            peak = l.iter().fold(peak, |peak, x| peak.max(x.abs()));
        }
        player.control(SongControl::Stop);
        player.render(&mut l, &mut r);
    }
    COUNTING.with(|c| c.set(false));
    assert_eq!(CALLS.with(Cell::get), 0);
    assert!(peak > 0.05);
}
