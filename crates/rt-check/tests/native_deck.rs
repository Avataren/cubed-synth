//! A native song with clips and lanes that is edited while it plays: nothing on the audio
//! thread allocates or frees. Every kind of block is delivered and every live control sent,
//! again and again, with keys, seeks into held notes, the metronome and the count-in; what a
//! block replaces is freed on the other side. And nothing that arrives, however wrong, makes
//! the player panic or sound without an end.

use std::sync::Arc;

use cubed_dsp::catalog::{automation, node_spec};
use cubed_dsp::live::ParamEdit;
use cubed_dsp::patch_edit::PatchDoc;
use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::{
    CellEngine, ClipPlay, LaneNodes, LanesPlay, LiveControl, NativeBuild, NativeSongPlayer,
    SongData, SongNeeds, SongOptions, SongPlay, SongPlayer, SongProgram, SongSends,
};
use cubed_mixer::{SongControl, SongLoop};
use cubed_rt_check::{allocations_during, trace_allocations, CountingAllocator};
use cubed_tracker::native::tab::{
    Bend, BendPoint, Damp, Harmonic, Play, Reach, Shake, SlideIn, SlideOut, Strike, Stroke,
};
use cubed_tracker::native::{
    clip::{Lane, Lanes, Note, NoteClip, Point},
    Meter, NativeEntry, NativePattern, NativeProgram, NativeSong, Output, Returns, Strip, Target,
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
const BLOCKS_PER_SECOND: usize = RATE as usize / BLOCK;
const TRACKS: usize = 6;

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
            0.0,
            -1.0,
            1e-40,
        ];
        match self.next(12) as usize {
            i if i < odd.len() => odd[i],
            _ => 4.0 * self.unit() - 2.0,
        }
    }
}

/// Four instruments of the bank: two of them with effects of their own.
const BAND: [u8; 4] = [0, 48, 81, 89];
/// And four that know what a string is: a nylon guitar, a clean one, a lead that plays one note
/// at a time, and a bass.
const GUITARS: [u8; 4] = [24, 27, 29, 33];

/// Four instruments and a drum kit; notes, lanes and cells on six tracks of three patterns.
fn song(programs: [u8; 4]) -> NativeSong {
    let bank = MidiBank::general_midi();
    let mut song = NativeSong::empty();
    song.patterns.clear();
    song.sequence.clear();
    let mut patches: Vec<String> = programs
        .map(|p| bank.song_patch(bank.program(0, 0, p).unwrap()).to_string())
        .into();
    patches.push(bank.kit_patch(&bank.kits()[0]));
    for (i, patch) in patches.iter().enumerate() {
        song.patches
            .push((format!("s{i}"), Arc::from(patch.as_str())));
        song.slots[i].patch_id = Some(format!("s{i}"));
    }
    let mut dice = Dice(0xDEC4);
    for p in 0..3 {
        let mut pattern = NativePattern::new(format!("p{p}"), "P", 16, TRACKS);
        for (t, track) in pattern.tracks.iter_mut().enumerate() {
            // Cells on the fourth track, and drums as cells on the last.
            if t == 3 || t == 5 {
                for row in 0..16 {
                    let mut entry = NativeEntry::new(row);
                    entry.note = Some(["C-3", "D-3", "F#3"][row as usize % 3].into());
                    entry.instrument = Some(if t == 3 { "01" } else { "05" }.into());
                    let effect = ["C20", "A0F", "437", "E93", "M80", "GFF"][row as usize % 6];
                    entry.macro_ = Some(effect.into());
                    track.entries.push(entry);
                }
            } else {
                track.clip = Some(Arc::new(clip(&mut dice, slot_of(t), 120)));
            }
            let lanes = Lanes {
                list: lanes_of(&patches, t, &mut dice),
                ..Lanes::default()
            };
            track.lanes = Some(Arc::new(lanes));
        }
        song.patterns.push(Arc::new(pattern));
        song.sequence.push(format!("p{p}"));
    }
    song.current_pattern_id = Some("p0".into());
    song
}

fn slot_of(track: usize) -> u8 {
    [1, 2, 3, 1, 5, 5][track]
}

fn one<T: Copy>(all: &[(T, &str)], dice: &mut Dice) -> T {
    all[dice.next(all.len() as u64) as usize].0
}

/// How a note is played; for every other one, in no way of its own.
fn play(dice: &mut Dice) -> Play {
    if dice.next(2) == 0 {
        return Play::default();
    }
    let points: Vec<_> = (0..dice.next(9) as u8)
        .map(|i| BendPoint {
            at: i * 30,
            cents: dice.next(2_401) as i16 - 1_200,
        })
        .collect();
    let harmonic = one(Harmonic::ALL, dice);
    let trill = [0, 0, 0, 2, -12][dice.next(5) as usize];
    Play {
        string: dice.next(7) as u8,
        reach: one(Reach::ALL, dice),
        slide_in: one(SlideIn::ALL, dice),
        slide_out: one(SlideOut::ALL, dice),
        bend: Bend::new(&points).unwrap(),
        vibrato: one(Shake::ALL, dice),
        damp: one(Damp::ALL, dice),
        harmonic,
        partial: match harmonic {
            Harmonic::None => 0,
            _ => 2 + dice.next(8) as u8,
        },
        strike: one(Strike::ALL, dice),
        stroke: one(Stroke::ALL, dice),
        ring: dice.next(3) == 0,
        staccato: dice.next(3) == 0,
        late: [0, 0, 17, 240][dice.next(4) as usize],
        tremolo: [0, 0, 0, 20, 120][dice.next(5) as usize],
        trill,
        trill_ticks: match trill {
            0 => 0,
            _ => 20 + dice.next(200) as u16,
        },
        ..Play::default()
    }
}

fn some_notes(dice: &mut Dice, count: usize) -> Vec<Note> {
    let note = |i: usize| Note {
        tick: dice.next(3_840) as u16,
        len: 1 + dice.next(if i & 7 == 0 { 8_000 } else { 400 }) as u16,
        pitch: 30 + dice.next(60) as u8,
        vel: 1 + dice.next(127) as u8,
        mute: dice.next(20) == 0,
        id: i as u32 + 1,
        play: play(dice),
    };
    let mut notes: Vec<_> = (0..count).map(note).collect();
    notes.sort_by_key(|n| (n.tick, n.pitch));
    notes
}

fn clip(dice: &mut Dice, slot: u8, count: usize) -> NoteClip {
    let mut clip = NoteClip::new(slot);
    clip.notes = some_notes(dice, count);
    clip
}

/// Every kind of lane a strip has, and two parameters of the track's instrument.
fn lanes_of(patches: &[String], track: usize, dice: &mut Dice) -> Vec<Lane> {
    let slot = slot_of(track);
    let mut targets: Vec<String> = [
        "volume", "pan", "pitch", "macro1", "macro2", "macro3", "macro4", "reverb", "chorus",
    ]
    .map(String::from)
    .into();
    let doc = PatchDoc::from_json(&patches[slot as usize - 1]).unwrap();
    let mut left = 4;
    for node in doc.nodes() {
        let Some(spec) = node_spec(&node.type_name) else {
            continue;
        };
        for param in spec.params {
            if left > 0 && automation(&node.type_name, param).is_some() && dice.next(3) == 0 {
                targets.push(format!("{slot}/{}/{}", node.id, param.key));
                left -= 1;
            }
        }
    }
    let lane = |target: String| {
        let mut lane = Lane::new(Target::parse(&target).unwrap());
        lane.points = (0..24)
            .map(|i| Point {
                tick: i * 160,
                hold: dice.next(4) == 0,
                curve: 2.0 * dice.unit() - 1.0,
                value: 2.0 * dice.unit() - 0.5,
                id: i as u32 + 1,
            })
            .collect();
        lane
    };
    targets.into_iter().map(lane).collect()
}

fn player(song: &NativeSong, looped: bool) -> NativeSongPlayer {
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let options = SongOptions {
        looped,
        ..SongOptions::default()
    };
    let build = NativeBuild {
        armed: vec![(0, 1), (0, 2), (4, 5)],
        ..NativeBuild::default()
    };
    NativeSongPlayer::new(song.clone(), RATE, options, true, &build).unwrap()
}

/// A block of the player, and what is done before it.
fn quiet(
    player: &mut NativeSongPlayer,
    what: &str,
    before: impl FnOnce(&mut NativeSongPlayer),
) -> f32 {
    let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    let events = allocations_during(|| {
        before(player);
        player.render(&mut l, &mut r);
    });
    assert_eq!(events, 0, "{what}: {events} allocations or frees");
    assert!(l.iter().chain(&r).all(|x| x.is_finite()), "{what}");
    l.iter().chain(&r).fold(0.0, |a, x| a.max(x.abs()))
}

#[test]
fn a_song_of_clips_and_every_lane_plays() {
    let mut player = player(&song(BAND), true);
    quiet(&mut player, "play", |p| p.control(SongControl::Play));
    let mut loud = 0.0f32;
    for block in 0..10 * BLOCKS_PER_SECOND {
        loud = loud.max(quiet(&mut player, &format!("block {block}"), |_| {}));
    }
    assert!(loud > 0.05, "{loud}");
}

/// Sixty exchanged clips of 4,096 notes a second for a minute, as while notes are dragged, with
/// lanes beside them: the first blocks, too, so nothing grows on its first use.
#[test]
fn a_drag_of_a_minute_frees_nothing_on_the_audio_thread() {
    let song = song(BAND);
    let mut player = player(&song, true);
    let nodes = LaneNodes::of_song(&song);
    let mut dice = Dice(0xD7A6);
    // (Built ahead, as another thread does it.)
    let clips: Vec<_> = (0..8)
        .map(|_| Arc::new(ClipPlay::new(&clip(&mut dice, 2, 4_096))))
        .collect();
    let patches: Vec<String> = song.patches.iter().map(|p| p.1.to_string()).collect();
    let lanes: Vec<_> = (0..8)
        .map(|_| {
            let lanes = Lanes {
                list: lanes_of(&patches, 1, &mut dice),
                ..Lanes::default()
            };
            Arc::new(LanesPlay::new(&lanes, &nodes))
        })
        .collect();
    quiet(&mut player, "play", |p| p.control(SongControl::Play));
    let seconds = if cfg!(debug_assertions) { 5 } else { 60 };
    let mut returned = 0;
    for i in 0..seconds * 60 {
        // Each goes in as the only one who holds it, but for the list here.
        let mut a = SongData::Clip {
            pattern: (i / 50 % 3) as u16,
            track: 1,
            clip: Some(clips[i % 8].clone()),
        };
        let mut b = SongData::Lanes {
            pattern: (i / 50 % 3) as u16,
            track: 1,
            lanes: Some(lanes[i % 8].clone()),
        };
        quiet(&mut player, "drag", |p| {
            p.deliver(&mut a);
            p.deliver(&mut b);
        });
        returned += matches!(a, SongData::Clip { clip: Some(_), .. }) as usize;
        for _ in 0..5 {
            quiet(&mut player, "after", |_| {});
        }
    }
    assert_eq!(returned, seconds * 60, "each clip came back for the next");
}

/// Blocks of every kind.
fn blocks(songs: &[NativeSong; 2], needs: &SongNeeds, dice: &mut Dice) -> Vec<SongData> {
    let build = NativeBuild::default();
    let mut data = Vec::new();
    let song = &songs[dice.next(2) as usize];
    let slot = 1 + dice_slot(dice);
    match dice.next(6) {
        0 => {
            let engine = &needs.engines[dice.next(needs.engines.len() as u64) as usize];
            data.push(SongData::Engine(engine.build(RATE, build.seed).unwrap()));
        }
        1 => {
            let empty = NativeSong::empty();
            let program = NativeProgram::build(&empty).unwrap();
            let empty = SongNeeds::of(&empty, &program, &build);
            let news = needs.news(&empty);
            data.extend(news.paths.map(|paths| SongData::Paths(Box::new(paths))));
            for (slot, track) in &news.cells {
                let engine = CellEngine::build(slot, *track, RATE, &build).unwrap();
                data.push(SongData::Cells(engine));
            }
        }
        2 => data.push(SongData::Sends(Box::new(
            SongSends::of_the_bank(RATE).unwrap(),
        ))),
        3 => data.push(SongData::Program(Box::new(SongProgram {
            program: NativeProgram::build(song).unwrap(),
            play: SongPlay::of_song(song),
            keep: dice.next(2) == 0,
            moves: None,
        }))),
        4 => data.push(SongData::Clip {
            pattern: dice.next(4) as u16,
            track: dice.next(8) as u8,
            clip: (dice.next(4) > 0).then(|| Arc::new(ClipPlay::new(&clip(dice, slot, 200)))),
        }),
        _ => data.push(SongData::Nothing),
    }
    data
}

fn dice_slot(dice: &mut Dice) -> u8 {
    dice.next(5) as u8
}

fn control(dice: &mut Dice, wild: bool) -> LiveControl {
    let track = dice.next(if wild { 256 } else { TRACKS as u64 }) as u8;
    let pitch = dice.next(if wild { 256 } else { 100 }) as u8;
    let mut value = |most: f32| {
        if wild {
            dice.wild()
        } else {
            most * dice.unit()
        }
    };
    let (a, b, c, d) = (value(1.0), value(1.0), value(1.0), value(1.0));
    let meter = Meter {
        rows_per_beat: dice.next(if wild { 256 } else { 8 }) as u8,
        rows_per_bar: dice.next(if wild { 65_536 } else { 64 }) as u16,
    };
    match dice.next(14) {
        0 => LiveControl::Strip {
            track,
            strip: Strip {
                volume: a,
                pan: b,
                reverb: c,
                chorus: d,
            },
        },
        1 => LiveControl::Output((dice.next(3) > 0).then_some(Output {
            level: a,
            limiter: dice.next(2) == 0,
        })),
        // (The other half of the meters' share.)
        2 if dice.next(2) == 0 => LiveControl::Returns(Returns {
            reverb: a,
            chorus: b,
            style: dice.next(7) as u8,
            decay: c * 10.0,
            predelay: d * 100.0,
            tone: 9000.0 * a,
        }),
        2 => LiveControl::Meter {
            pattern: (dice.next(2) == 0).then_some(dice.next(5) as u16),
            meter,
        },
        3..=5 => LiveControl::KeyOn {
            track,
            slot: if wild {
                d as i32 as u8
            } else {
                [1, 2, 5][dice.next(3) as usize]
            },
            pitch,
            velocity: dice.next(256) as u8,
            touch: dice.next(3) as f32 / 2.0,
        },
        6 => LiveControl::KeyOff { track, pitch },
        7 => LiveControl::Bend {
            track,
            semitones: if dice.next(3) == 0 { f32::NAN } else { a },
        },
        8 => LiveControl::Macro {
            track,
            index: dice.next(if wild { 256 } else { 4 }) as u8,
            value: b,
        },
        9 => LiveControl::Pedal {
            track,
            down: dice.next(2) == 0,
        },
        10 => LiveControl::Metronome { level: a },
        11 | 12 => LiveControl::Pluck {
            track,
            slot: if wild {
                d as i32 as u8
            } else {
                1 + dice.next(4) as u8
            },
            pitch,
            velocity: dice.next(256) as u8,
            touch: a,
            len: dice.next(if wild { 65_536 } else { 2_000 }) as u16,
            play: play(dice),
        },
        _ if dice.next(4) == 0 => LiveControl::CountIn {
            beats: dice.next(if wild { 256 } else { 3 }) as u8,
        },
        _ if dice.next(4) == 0 => LiveControl::Hush {
            tracks: dice.next(if wild { u32::MAX as u64 } else { 4 }) as u32,
        },
        _ => LiveControl::NoteLimit(dice.next(if wild { 65_536 } else { 64 }) as u16),
    }
}

fn transport(dice: &mut Dice) -> SongControl {
    let order = dice.next(4) as u16;
    let row = dice.next(18) as u16;
    match dice.next(12) {
        0 => SongControl::Stop,
        1..=3 => SongControl::Play,
        4 | 5 => SongControl::Seek { order, row },
        6 => SongControl::Loop(SongLoop::Pattern { order }),
        7 => SongControl::Loop(SongLoop::Range {
            order,
            row0: row,
            row1: row + dice.next(6) as u16,
        }),
        8 => SongControl::Loop(SongLoop::None),
        9 => SongControl::MuteMask(dice.next(64) as u32),
        10 => SongControl::SetPatchParam {
            instrument: 1 + dice_slot(dice),
            edit: ParamEdit {
                node: dice.next(1 << 40) as u128,
                param: dice.next(20) as u16,
                value: dice.unit(),
            },
        },
        _ => SongControl::PreviewOn {
            instrument: 1 + dice_slot(dice),
            note: dice.next(128) as u8,
            velocity: dice.unit(),
            duration: dice.next(10_000) as u32,
        },
    }
}

/// Anything at any time. `seed` and `wild`: whether the numbers are any at all.
fn storm(programs: [u8; 4], seed: u64, wild: bool, rounds: usize) {
    let song = song(programs);
    let mut other = song.clone();
    other.patterns.remove(1);
    other.sequence = vec!["p2".into(), "p0".into(), "p2".into()];
    let songs = [song.clone(), other];
    let program = NativeProgram::build(&song).unwrap();
    let needs = SongNeeds::of(&song, &program, &NativeBuild::default());
    let mut player = player(&song, true);
    let mut dice = Dice(seed);
    quiet(&mut player, "play", |p| p.control(SongControl::Play));
    for round in 0..rounds {
        let mut data = if dice.next(4) == 0 {
            blocks(&songs, &needs, &mut dice)
        } else {
            Vec::new()
        };
        let controls: Vec<_> = (0..dice.next(4))
            .map(|_| control(&mut dice, wild))
            .collect();
        let transport = (dice.next(6) == 0).then(|| transport(&mut dice));
        let what = format!("round {round} of {seed}: {controls:?}, {transport:?}");
        quiet(&mut player, &what, |p| {
            for data in &mut data {
                p.deliver(data);
            }
            for control in &controls {
                p.live(*control);
            }
            if let Some(transport) = transport {
                p.control(transport);
            }
        });
        for _ in 0..dice.next(12) {
            quiet(&mut player, &what, |_| {});
        }
    }
    // Everything is let go, and then there is silence.
    quiet(&mut player, "stop", |p| {
        p.control(SongControl::Stop);
        p.control(SongControl::PreviewOff);
        for track in 0..32 {
            p.live(LiveControl::Pedal { track, down: false });
            p.live(LiveControl::KeyOff { track, pitch: 255 });
        }
    });
    let mut last = 1.0;
    for _ in 0..12 * BLOCKS_PER_SECOND {
        last = quiet(&mut player, "tail", |_| {});
    }
    assert!(last < 1e-3, "it still sounds: {last}");
    assert_eq!(player.deck_load().1, 0);
}

#[test]
fn everything_at_once_allocates_nothing() {
    std::thread::scope(|scope| {
        for seed in 1..=4 {
            scope.spawn(move || storm(BAND, seed * 0x9E37, false, 1_500));
        }
    });
}

/// The same on guitars, where a note reaches into the strings.
#[test]
fn a_storm_of_tabs_allocates_nothing() {
    std::thread::scope(|scope| {
        for seed in 1..=4 {
            scope.spawn(move || storm(GUITARS, seed * 0xA11D, seed % 2 == 0, 1_500));
        }
    });
}

#[test]
fn wrong_numbers_break_nothing() {
    std::thread::scope(|scope| {
        for seed in 1..=4 {
            scope.spawn(move || storm(BAND, seed * 0xB5C1, true, 1_500));
        }
    });
}
