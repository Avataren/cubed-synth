//! A native song whose effects are edited while it plays: nothing on the audio thread allocates or
//! frees, whatever is delivered, set, watched, fetched, asleep or woken. What is taken out is freed
//! on the other side. And nothing that arrives, however wrong, makes a sound without an end.

use std::sync::Arc;

use cubed_dsp::chain_effects::ChainKind;
use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::{
    LiveControl, NativeBuild, NativeSongPlayer, SongData, SongFollow, SongOptions, SongPlayer,
};
use cubed_mixer::{SongControl, SongMeters};
use cubed_rt_check::{allocations_during, trace_allocations, CountingAllocator};
use cubed_tracker::native::{
    clip::{Note, NoteClip},
    Chain, ChainEffect, Key, NativePattern, NativeSong, Output, Place,
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
const TRACKS: usize = 4;

/// Numbers that look random and are the same every time.
struct Dice(u64);

impl Dice {
    fn next(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % below.max(1)
    }

    fn unit(&mut self) -> f32 {
        self.next(1_000) as f32 / 999.0
    }

    /// A number as it may come over a wire: anything at all.
    fn wild(&mut self) -> f32 {
        let odd = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            1e30,
            -1e30,
            1e-40,
        ];
        match self.next(12) as usize {
            i if i < odd.len() => odd[i],
            _ => 100.0 * self.unit() - 50.0,
        }
    }

    fn place(&mut self) -> Place {
        match self.next(TRACKS as u64 + 1) as usize {
            TRACKS => Place::Song,
            track => Place::Track(track as u8),
        }
    }
}

/// Four tracks, each with a clip of its own.
fn song() -> NativeSong {
    let bank = MidiBank::general_midi();
    let mut song = NativeSong::empty();
    for (i, program) in [0, 33, 48, 81].into_iter().enumerate() {
        let patch = bank.song_patch(bank.program(0, 0, program).unwrap());
        let id = format!("s{i}");
        song.patches
            .push((id.clone(), Arc::from(patch.to_string())));
        song.slots[i].patch_id = Some(id);
    }
    let mut pattern = NativePattern::new("p", "P", 32, TRACKS);
    for (t, track) in pattern.tracks.iter_mut().enumerate() {
        let mut clip = NoteClip::new(t as u8 + 1);
        let note = |i: u16| Note {
            tick: i * 480,
            len: 400,
            pitch: 48 + 5 * t as u8 + i as u8,
            vel: 100,
            mute: false,
            id: i as u32 + 1,
            play: Default::default(),
        };
        clip.notes = (0..8).map(note).collect();
        track.clip = Some(Arc::new(clip));
    }
    song.patterns = vec![Arc::new(pattern)];
    song.sequence = vec!["p".into()];
    song.current_pattern_id = Some("p".into());
    let studio = Arc::make_mut(song.studio.get_or_insert_with(Default::default));
    studio.output = Some(Output {
        level: 0.7,
        limiter: true,
    });
    song
}

fn effect(dice: &mut Dice, id: u32) -> ChainEffect {
    let kinds = ChainKind::ALL;
    let mut effect = ChainEffect::new(kinds[id as usize % kinds.len()]).numbered(id);
    for i in 0..dice.next(4) {
        let count = effect.kind().map_or(0, |kind| kind.params().len());
        let at = dice.next(count as u64) as usize;
        effect.set(at, dice.unit() * 10f32.powi(i as i32));
    }
    effect.off = dice.next(5) == 0;
    // (Often the listening goes round in a ring.)
    let track = [None, Some(0), Some(1), Some(2)][dice.next(4) as usize];
    effect.key = (dice.next(4) == 0).then(|| Key {
        track,
        ..Key::default()
    });
    effect
}

/// The effects of a place, some of those it has had before among them.
fn chain(dice: &mut Dice, place: Place) -> Chain {
    let first = match place {
        Place::Track(track) => 1 + 40 * track as u32,
        Place::Song => 1 + 40 * TRACKS as u32,
    };
    let mut chain = Chain {
        input_db: 6.0 * dice.unit(),
        off: dice.next(8) == 0,
        ..Chain::default()
    };
    for _ in 0..dice.next(10).min(8) {
        let id = first + dice.next(30) as u32;
        if chain.effects.iter().all(|e| e.id != id) {
            let effect = effect(dice, id);
            chain.effects.push(effect);
        }
    }
    chain
}

fn control(dice: &mut Dice) -> LiveControl {
    let place = dice.place();
    let id = dice.next(200) as u32;
    match dice.next(9) {
        0..=2 => LiveControl::Effect {
            place,
            id,
            param: dice.next(56) as u8,
            value: dice.wild(),
        },
        3 => LiveControl::EffectOff {
            place,
            id,
            off: dice.next(2) == 0,
        },
        4 => LiveControl::ChainHead {
            place,
            input_db: dice.wild(),
            off: dice.next(3) == 0,
        },
        5 => LiveControl::Watch((dice.next(4) > 0).then_some((place, id))),
        6 => LiveControl::Compare((dice.next(3) > 0).then_some((dice.next(2) == 0, dice.wild()))),
        7 => LiveControl::Listen((dice.next(3) > 0).then_some(id)),
        _ => LiveControl::MeterReset,
    }
}

fn transport(dice: &mut Dice) -> SongControl {
    match dice.next(6) {
        0 => SongControl::Stop,
        1 => SongControl::Seek {
            order: 0,
            row: dice.next(32) as u16,
        },
        2 => SongControl::MuteMask(dice.next(16) as u32),
        3 => SongControl::Meters(dice.next(3) > 0),
        _ => SongControl::Play,
    }
}

#[test]
fn effects_are_edited_without_an_allocation() {
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let song = song();
    let build = NativeBuild::default();
    let options = SongOptions::default();
    let mut player = NativeSongPlayer::new(song.clone(), RATE, options, true, &build).unwrap();
    let mut follow = SongFollow::new(song, build, RATE);
    let cells = SongPlayer::meters(&player).unwrap();
    let mut dice = Dice(0xFADE);
    let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    let (mut allocated, mut most) = (0, 0.0f32);
    player.control(SongControl::Play);
    let rounds = if cfg!(debug_assertions) { 150 } else { 1_500 };
    for round in 0..rounds {
        let mut blocks = Vec::new();
        for _ in 0..dice.next(3) {
            let place = dice.place();
            let to = chain(&mut dice, place);
            blocks.extend(follow.chain(place, Some(&to)).unwrap());
        }
        if dice.next(3) == 0 {
            blocks.push(SongData::Nothing);
        }
        let controls: Vec<_> = (0..dice.next(6)).map(|_| control(&mut dice)).collect();
        let moves = (dice.next(4) == 0).then(|| transport(&mut dice));
        let long = [1, 4, 40, 400][dice.next(4) as usize];
        allocated += allocations_during(|| {
            for data in &mut blocks {
                player.deliver(data);
            }
            for control in &controls {
                player.live(*control);
            }
            if let Some(control) = moves {
                player.control(control);
            }
            for _ in 0..long {
                player.render(&mut left, &mut right);
                let peak = left.iter().chain(&right).map(|x| x.abs());
                most = peak.fold(most, |most, x| if x <= most { most } else { x });
            }
            let mut meters = SongMeters::default();
            cells.read(&mut meters);
            cells.watched(&mut left);
        });
        assert_eq!(allocated, 0, "round {round}");
        assert!(most.is_finite(), "round {round}");
    }
    assert!(most > 0.01, "it sounds");
    println!("{rounds} rounds, the loudest sample {most}");
}

#[test]
fn effects_go_to_sleep_and_wake_without_an_allocation() {
    let mut song = song();
    let studio = Arc::make_mut(song.studio.as_mut().unwrap());
    let list = [ChainKind::Delay, ChainKind::Space, ChainKind::Equalizer];
    let list = list.into_iter().zip(1..);
    let row = Chain {
        effects: list
            .map(|(kind, id)| ChainEffect::new(kind).numbered(id))
            .collect(),
        ..Chain::default()
    };
    studio.chains.tracks = vec![Some(Arc::new(row))];
    let options = SongOptions {
        looped: false,
        ..SongOptions::default()
    };
    let build = NativeBuild::default();
    let mut player = NativeSongPlayer::new(song, RATE, options, true, &build).unwrap();
    let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    let mut run = |player: &mut NativeSongPlayer, seconds: f32| {
        let mut peak = 0.0f32;
        let allocated = allocations_during(|| {
            for _ in 0..(seconds * RATE) as usize / BLOCK {
                player.render(&mut left, &mut right);
                peak = left.iter().fold(0.0, |most, x| most.max(x.abs()));
            }
        });
        assert_eq!(allocated, 0);
        peak
    };
    for _ in 0..2 {
        player.control(SongControl::Play);
        assert!(run(&mut player, 1.0) > 0.0);
        player.control(SongControl::Stop);
        run(&mut player, 20.0);
        assert_eq!(run(&mut player, 0.1), 0.0, "all of it sleeps");
    }
}
