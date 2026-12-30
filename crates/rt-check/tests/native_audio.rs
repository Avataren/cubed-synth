//! A native song with recordings that is played, edited and monitored through: nothing on the
//! audio thread allocates or frees, and nothing that arrives, however wrong, makes the player
//! panic or sound without an end.

#[path = "../../mixer/tests/common/audio_song.rs"]
mod audio_song;

use std::sync::Arc;

use audio_song::{listener, record, recording, sine, take};
use cubed_mixer::songs::{
    AudioPlay, AudioPlayClip, AudioPlayTrack, LiveControl, MonitorMode, NativeBuild,
    NativeSongPlayer, SongData, SongFollow, SongOptions, SongPlay, SongPlayer, SongProgram,
    SongUpdate, StepDone,
};
use cubed_mixer::{SongControl, SongLoop};
use cubed_rt_check::{allocations_during, trace_allocations, CountingAllocator};
use cubed_tracker::native::{
    clip::{Note, NoteClip},
    NativePattern, NativeProgram, NativeSong, Number, Recording, SongTimes,
};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

/// Numbers that look random and are the same every time.
struct Dice(u64);

impl Dice {
    fn next(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % below.max(1)
    }

    fn unit(&mut self) -> f64 {
        self.next(1_000) as f64 / 999.0
    }

    /// A number as it may come over a wire: anything at all.
    fn wild(&mut self) -> f64 {
        let odd = [f64::NAN, f64::INFINITY, -f64::INFINITY, 1e300, -1e300, 0.0];
        match self.next(10) as usize {
            i if i < odd.len() => odd[i],
            _ => 4.0 * self.unit() - 1.0,
        }
    }
}

fn recordings() -> Vec<Arc<Recording>> {
    [44_100.0, 48_000.0, 47_998.6, 96_000.0]
        .into_iter()
        .enumerate()
        .map(|(i, rate)| {
            recording(
                &format!("r{i}"),
                sine(150.0 * (i + 1) as f64, rate, 2.0),
                rate,
            )
        })
        .collect()
}

/// Two tracks with recordings and a third with notes on the instrument that hears them.
fn song(bpm: u32) -> NativeSong {
    let mut song = NativeSong::empty();
    let patch: Arc<str> = Arc::from(listener().to_json().as_str());
    song.patches.push(("listener".into(), patch));
    song.slots[0].patch_id = Some("listener".into());
    song.bpm = Number::from(bpm);
    song.patterns.clear();
    song.sequence.clear();
    for p in 0..3 {
        let mut pattern = NativePattern::new(format!("p{p}"), "P", 16, 3);
        let mut clip = NoteClip::new(1);
        clip.notes = (0..12)
            .map(|i| Note {
                tick: i * 300,
                len: 200,
                pitch: 50 + i as u8,
                vel: 100,
                mute: false,
                id: i as u32 + 1,
                play: cubed_tracker::native::tab::Play::default(),
            })
            .collect();
        for t in [1, 2] {
            pattern.tracks[t].clip = Some(Arc::new(clip.clone()));
        }
        song.patterns.push(Arc::new(pattern));
        song.sequence.push(format!("p{p}"));
    }
    song.current_pattern_id = Some("p0".into());
    let mut dice = Dice(7);
    let clips = (0..40)
        .map(|i| {
            let place = (dice.next(3) as u16, dice.next(3_840) as u32);
            let sound = format!("r{}", i % 4);
            let mut clip = take(i % 2, place, 0.01 + dice.unit(), &sound);
            clip.takes[0].from = dice.unit();
            (clip.fade_in, clip.fade_out) = (0.1 * dice.unit(), 0.1 * dice.unit());
            clip
        })
        .collect();
    record(&mut song, 1, &recordings(), clips);
    song
}

fn player(song: &NativeSong) -> NativeSongPlayer {
    let build = NativeBuild::default();
    NativeSongPlayer::new(song.clone(), RATE, SongOptions::default(), true, &build).unwrap()
}

/// Does something and renders a block (of any length) that hears something, without a single
/// allocation; the loudest of it.
fn quiet(
    player: &mut NativeSongPlayer,
    n: usize,
    what: &str,
    act: impl FnOnce(&mut NativeSongPlayer),
) -> f32 {
    let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    let input = [0.2f32; BLOCK];
    trace_allocations(std::env::var_os("CUBED_RT_TRACE").is_some());
    let count = allocations_during(|| {
        act(player);
        player.hear(&input[..n], &input[..n]);
        player.render(&mut l[..n], &mut r[..n]);
    });
    assert_eq!(count, 0, "{what} allocates");
    let loudest = l.iter().chain(&r).fold(0.0f32, |m, x| {
        assert!(x.is_finite(), "{what}: {x}");
        m.max(x.abs())
    });
    assert!(loudest < 200.0, "{what}: {loudest}");
    loudest
}

/// Clips with anything in them, on tracks there are and are not.
fn wild_play(dice: &mut Dice, sounds: &[Arc<Recording>], times: &SongTimes) -> AudioPlay {
    let clip = |dice: &mut Dice| AudioPlayClip {
        id: dice.next(30) as u32,
        order: dice.next(5) as u16,
        tick: dice.next(5_000) as u32,
        seconds: dice.wild(),
        from: dice.wild(),
        gain: dice.wild() as f32,
        fade_in: dice.wild(),
        fade_out: dice.wild(),
        recording: match dice.next(5) as usize {
            i if i < sounds.len() => sounds[i].clone(),
            _ => Arc::new(Recording::missing(3, dice.wild(), 9, 1.0, 5_000)),
        },
    };
    let tracks: Vec<_> = (0..4)
        .map(|_| AudioPlayTrack {
            track: [0, 1, 2, 200][dice.next(4) as usize],
            slot: [1, 1, 2, 0, 255][dice.next(5) as usize],
            clips: (0..dice.next(60)).map(|_| clip(dice)).collect(),
        })
        .collect();
    AudioPlay::of_tracks(tracks, times.clone(), RATE)
}

fn storm(seed: u64, wild: bool, blocks: usize) {
    let mut dice = Dice(seed);
    let songs = [song(125), song(70), song(250)];
    let sounds = recordings();
    let mut player = player(&songs[0]);
    quiet(&mut player, BLOCK, "play", |p| p.control(SongControl::Play));
    let mut loudest = 0.0f32;
    let mut now = 0;
    for block in 0..blocks {
        // (What is delivered is made, and what comes back is freed, outside of what is counted.)
        let mut data = SongData::Nothing;
        let mut more = SongData::Nothing;
        let (track, order) = (dice.next(4) as u8, dice.next(4) as u16);
        let (row, kind) = (dice.next(16) as u16, dice.next(40));
        let times = SongTimes::new(&songs[now]);
        match kind {
            0 | 1 if wild => {
                let play = wild_play(&mut dice, &sounds, &times);
                data = SongData::Audio(Some(Arc::new(play)));
            }
            0..=2 => {
                let play = AudioPlay::new(&songs[now], &times, RATE).unwrap();
                let lost = dice.next(3) == 0;
                let play = play.with_recordings(|old| {
                    lost.then(|| Arc::new(old.with_samples(Arc::default())))
                });
                data = SongData::Audio(Some(Arc::new(play)));
            }
            3 => {
                now = dice.next(3) as usize;
                data = SongData::Program(Box::new(SongProgram {
                    play: SongPlay::of_song(&songs[now]),
                    program: NativeProgram::build(&songs[now]).unwrap(),
                    keep: false,
                    moves: None,
                }));
                if dice.next(4) != 0 {
                    let play = AudioPlay::new(&songs[now], &SongTimes::new(&songs[now]), RATE);
                    more = SongData::Audio(play.map(Arc::new));
                }
            }
            4 if dice.next(4) == 0 => data = SongData::Audio(None),
            _ => {}
        }
        let mode = [MonitorMode::Off, MonitorMode::With, MonitorMode::Only][dice.next(3) as usize];
        let on = dice.next(2) == 0;
        let n = match dice.next(4) {
            0 => 1 + dice.next(BLOCK as u64) as usize,
            _ => BLOCK,
        };
        let act = |p: &mut NativeSongPlayer| {
            p.deliver(&mut data);
            p.deliver(&mut more);
            match kind {
                5 | 6 => p.live(LiveControl::Monitor { track, mode }),
                7 => p.control(SongControl::Seek { order, row }),
                8 => p.control(SongControl::Loop(SongLoop::Pattern { order })),
                9 => p.control(SongControl::Loop(SongLoop::None)),
                10 => p.control(SongControl::Stop),
                11..=13 => p.control(SongControl::Play),
                14 => p.control(SongControl::Mute { channel: track, on }),
                15 | 16 => p.live(LiveControl::KeyOn {
                    track,
                    slot: 1,
                    pitch: 40 + row as u8,
                    velocity: 90,
                    touch: 1.0,
                }),
                17 | 18 => p.live(LiveControl::KeyOff { track, pitch: 255 }),
                19 => p.live(LiveControl::Pedal { track, down: on }),
                20 => p.live(LiveControl::Hush { tracks: 7 }),
                21 => p.control(SongControl::Timing {
                    tempo: 60 + 10 * order as u8,
                    speed: 3 + track,
                }),
                22 => p.control(SongControl::PreviewOn {
                    instrument: 1,
                    note: 60,
                    velocity: 1.0,
                    duration: 0,
                }),
                23 => p.control(SongControl::PreviewOff),
                _ => {}
            }
        };
        let what = format!("block {block}, {kind}");
        loudest = loudest.max(quiet(&mut player, n, &what, act));
    }
    assert!(loudest > 0.05, "{loudest}");
    // However it was left: with everything let go of, it is silent again.
    for track in 0..4 {
        quiet(&mut player, BLOCK, "off", |p| {
            p.live(LiveControl::Pedal { track, down: false });
            p.live(LiveControl::KeyOff { track, pitch: 255 });
            p.live(LiveControl::Monitor {
                track,
                mode: MonitorMode::Off,
            });
        });
    }
    quiet(&mut player, BLOCK, "stop", |p| {
        p.control(SongControl::PreviewOff);
        p.control(SongControl::Stop);
    });
    for _ in 0..400 {
        quiet(&mut player, BLOCK, "after", |_| {});
    }
    assert_eq!(quiet(&mut player, BLOCK, "the end", |_| {}), 0.0);
    assert_eq!(player.deck_load().1, 0, "no voice is left open");
    assert!(!player.listens());
}

#[test]
fn everything_at_once_allocates_nothing() {
    std::thread::scope(|scope| {
        for seed in 1..=4 {
            scope.spawn(move || storm(seed * 0x9E37, false, 3_000));
        }
    });
}

#[test]
fn wrong_numbers_break_nothing() {
    std::thread::scope(|scope| {
        for seed in 1..=4 {
            scope.spawn(move || storm(seed * 0xB5C1, true, 3_000));
        }
    });
}

/// As a host updates a song: what the player gives back is freed elsewhere.
#[test]
fn updates_of_the_song_allocate_nothing_where_they_are_heard() {
    let mut player = player(&song(125));
    let mut follow = SongFollow::new(song(125), NativeBuild::default(), RATE);
    quiet(&mut player, BLOCK, "play", |p| p.control(SongControl::Play));
    for bpm in [100, 125, 200] {
        let update = SongUpdate {
            song: song(bpm),
            armed: vec![(2, 1)],
            extra_slots: Vec::new(),
            heard: Vec::new(),
            turned: Vec::new(),
        };
        for step in follow.update(update).unwrap() {
            match follow.take(step).unwrap() {
                StepDone::Data(mut data) => {
                    quiet(&mut player, BLOCK, "deliver", |p| p.deliver(&mut data));
                }
                StepDone::Control(control) => {
                    quiet(&mut player, BLOCK, "control", |p| p.live(control));
                }
            }
        }
        for _ in 0..200 {
            quiet(&mut player, BLOCK, "after", |_| {});
        }
    }
}
