//! What comes over the wire to a playing native song, and what stands in a song's file, may be
//! anything: the player goes on, and what it puts out stays a sound.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod common;

use std::sync::Arc;

use clip_song::*;
use common::Patch;
use cubed_mixer::songs::{
    ClipPlay, LanePlay, LaneTarget, LanesPlay, LiveControl, NativeBuild, NativeSongPlayer,
    ParamLane, SongData, SongOptions, SongPlayer, Spot,
};
use cubed_mixer::{wire, Command, SongCell, SongControl, SourceEvent, VoiceId};
use cubed_tracker::native::tab::{
    Bend, BendPoint, Damp, Harmonic, Play, Reach, Shake, SlideIn, SlideOut, Strike, Stroke,
};
use cubed_tracker::native::{
    read_cmod_json, to_json, Meter, NativeSong, Note, Output, Strip, WriteMode,
};
use serde_json::{json, Value};

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() >> 20) as usize % n
    }

    /// A small one, one at a limit, or any.
    fn byte(&mut self, usual: u8) -> u8 {
        match self.below(8) {
            0 => 255,
            1 => self.next() as u8,
            _ => self.below(usual as usize + 1) as u8,
        }
    }

    fn word(&mut self, usual: u16) -> u16 {
        match self.below(12) {
            0 => u16::MAX,
            1 => self.next() as u16,
            _ => self.below(usual as usize + 1) as u16,
        }
    }

    fn value(&mut self) -> f32 {
        match self.below(12) {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            3 => f32::from_bits(self.next() as u32),
            4 => -1e30,
            _ => self.below(4001) as f32 / 2000.0 - 1.0,
        }
    }

    fn one<T: Copy>(&mut self, all: &[(T, &str)]) -> T {
        all[self.below(all.len())].0
    }

    /// How a note is played: for every other one in no way of its own, and for one in twelve in
    /// a way that nobody plays.
    fn play(&mut self) -> Play {
        if self.below(2) == 0 {
            return Play::default();
        }
        let strange = self.below(6) == 0;
        let points: Vec<_> = (0..self.below(9) as u8)
            .map(|i| BendPoint {
                at: i * 30,
                cents: self.below(2401) as i16 - 1200,
            })
            .collect();
        let harmonic = self.one(Harmonic::ALL);
        let trill = self.below(5) as i8 - 2;
        Play {
            string: match strange {
                true => self.byte(12),
                false => 1 + self.below(6) as u8,
            },
            reach: self.one(Reach::ALL),
            slide_in: self.one(SlideIn::ALL),
            slide_out: self.one(SlideOut::ALL),
            bend: Bend::new(&points).unwrap(),
            vibrato: self.one(Shake::ALL),
            damp: self.one(Damp::ALL),
            harmonic,
            partial: match harmonic {
                _ if strange => self.byte(20),
                Harmonic::None => 0,
                _ => 2 + self.below(8) as u8,
            },
            strike: self.one(Strike::ALL),
            stroke: self.one(Stroke::ALL),
            ring: self.below(3) == 0,
            staccato: self.below(3) == 0,
            late: match strange {
                true => self.word(300),
                false => self.below(240) as u16,
            },
            tremolo: match self.below(4) {
                0 if strange => self.word(30),
                0 => 20 + self.below(200) as u16,
                _ => 0,
            },
            trill,
            trill_ticks: match trill {
                _ if strange => self.word(30),
                0 => 0,
                _ => 20 + self.below(200) as u16,
            },
            ..Play::default()
        }
    }

    fn data(&mut self) -> SongData {
        let (pattern, track) = (self.word(1), self.byte(3));
        if self.below(2) == 0 {
            let notes = (0..self.below(40)).map(|id| Note {
                tick: self.word(3839),
                len: self.word(2000),
                pitch: self.byte(127) & 127,
                vel: self.byte(127),
                mute: self.below(9) == 0,
                id: id as u32 & 15,
                play: self.play(),
            });
            let notes = notes.collect();
            let clip = Some(Arc::new(
                ClipPlay::of_notes(self.byte(2), notes).with_touch(self.value()),
            ));
            return SongData::Clip {
                pattern,
                track,
                clip,
            };
        }
        let list = (0..self.below(6)).filter_map(|_| {
            let target = match self.below(9) {
                0 => LaneTarget::Volume,
                1 => LaneTarget::Pan,
                2 => LaneTarget::Pitch,
                m @ 3..=6 => LaneTarget::Macro(m as u8 - 3),
                7 => LaneTarget::Reverb,
                _ => LaneTarget::Param(ParamLane::from_number(
                    self.byte(3),
                    self.below(3) as u128,
                    self.word(40),
                    self.word(20),
                )?),
            };
            let spots = (0..1 + self.below(12)).map(|_| Spot {
                tick: self.word(3839),
                hold: self.below(3) == 0,
                curve: self.value(),
                at: self.value(),
            });
            LanePlay::of_spots(target, spots.collect())
        });
        let lanes = Some(Arc::new(LanesPlay::of(list.collect())));
        SongData::Lanes {
            pattern,
            track,
            lanes,
        }
    }

    fn live(&mut self) -> LiveControl {
        let track = self.byte(3);
        match self.below(13) {
            0 => LiveControl::Strip {
                track,
                strip: Strip {
                    volume: self.value(),
                    pan: self.value(),
                    reverb: self.value(),
                    chorus: self.value(),
                },
            },
            1 => LiveControl::Output(Some(Output {
                level: self.value(),
                limiter: self.below(2) == 0,
            })),
            2 => LiveControl::Meter {
                pattern: (self.below(2) == 0).then(|| self.word(1)),
                meter: Meter {
                    rows_per_beat: self.byte(4),
                    rows_per_bar: self.word(16),
                },
            },
            3 | 4 => LiveControl::KeyOn {
                track,
                slot: self.byte(2),
                pitch: self.byte(127),
                velocity: self.byte(127),
                touch: self.value(),
            },
            5 => LiveControl::KeyOff {
                track,
                pitch: self.byte(127),
            },
            6 => LiveControl::Bend {
                track,
                semitones: self.value() * 30.0,
            },
            7 => LiveControl::Macro {
                track,
                index: self.byte(3),
                value: self.value(),
            },
            8 => LiveControl::Pedal {
                track,
                down: self.below(2) == 0,
            },
            9 => LiveControl::Metronome {
                level: self.value(),
            },
            10 | 11 => LiveControl::Pluck {
                track,
                slot: self.byte(2),
                pitch: self.byte(127),
                velocity: self.byte(127),
                touch: self.value(),
                len: self.word(2000),
                play: self.play(),
            },
            _ => match self.below(2) {
                0 => LiveControl::CountIn {
                    beats: self.byte(3),
                },
                1 => LiveControl::Hush {
                    tracks: self.word(16) as u32,
                },
                _ => LiveControl::NoteLimit(self.word(48)),
            },
        }
    }

    fn control(&mut self) -> SongControl {
        match self.below(10) {
            0 => SongControl::Play,
            1 => SongControl::Stop,
            2 => SongControl::Seek {
                order: self.word(1),
                row: self.word(15),
            },
            3 => SongControl::Loop(cubed_mixer::SongLoop::Range {
                order: self.word(1),
                row0: self.word(15),
                row1: self.word(15),
            }),
            4 => SongControl::Looped(self.below(2) == 0),
            5 => SongControl::PreviewOn {
                instrument: self.byte(2),
                note: self.byte(127),
                velocity: self.value(),
                duration: self.next() as u32 >> self.below(32),
            },
            6 => SongControl::PreviewOff,
            7 => SongControl::MuteMask(self.next() as u32 & self.next() as u32),
            8 => SongControl::SoloMask(self.next() as u32 & self.next() as u32 & 7),
            _ => SongControl::SetCell(SongCell {
                pattern: self.word(1),
                row: self.word(15),
                channel: self.byte(3),
                note: self.byte(127),
                period: self.word(100),
                instrument: self.byte(3),
                volume: self.byte(255),
                effect: self.byte(20),
                param: self.byte(255),
            }),
        }
    }
}

fn plain() -> String {
    Patch::steady("plain").to_string()
}

fn apply(player: &mut NativeSongPlayer, command: Command) {
    match command {
        Command::SongData { mut data, .. } => player.deliver(&mut data),
        Command::SongLive { control, .. } => player.live(control),
        Command::SourceEvent {
            event: SourceEvent::Song(control),
            ..
        } => player.control(control),
        _ => {}
    }
}

#[test]
fn whatever_comes_over_the_wire_the_song_goes_on() {
    let voice = VoiceId(7);
    let seconds = std::env::var("WIRE_FUZZ").map_or(2, |s| s.parse().unwrap());
    let started = std::time::Instant::now();
    let mut round = 0;
    let (mut read, mut refused) = (0, 0);
    while started.elapsed().as_secs() < seconds {
        round += 1;
        let mut dice = Dice(round * 0x9E37_79B9 + 1);
        let mut song = song(&[plain(), plain()], &[16, 9], 4);
        put(&mut song, 0, 0, clip(1, &[(0, 3840, 60, 100)]));
        put(&mut song, 1, 1, clip(2, &[(0, 3840, 64, 100)]));
        cells(
            &mut song,
            0,
            2,
            &[(0, "C-4", 1, "", ""), (4, "E-4", 2, "80", "")],
        );
        let mut rig = Rig::new(&song);
        rig.player.control(SongControl::Play);
        for step in 0..150 {
            for _ in 0..dice.below(5) {
                let command = match dice.below(3) {
                    0 => Command::SongData {
                        voice,
                        data: Box::new(dice.data()),
                    },
                    1 => Command::SongLive {
                        voice,
                        control: dice.live(),
                    },
                    _ => Command::SourceEvent {
                        voice,
                        event: SourceEvent::Song(dice.control()),
                    },
                };
                let mut bytes = Vec::new();
                assert!(wire::encode(&command, &mut bytes));
                if dice.below(3) == 0 {
                    // A lie or two in it, and the end of it missing.
                    for _ in 0..1 + dice.below(3) {
                        let at = 9 + dice.below(bytes.len().saturating_sub(9).max(1));
                        if let Some(byte) = bytes.get_mut(at) {
                            *byte = dice.byte(8);
                        }
                    }
                    if dice.below(4) == 0 {
                        bytes.truncate(dice.below(bytes.len()));
                    }
                }
                for command in wire::decode(&bytes) {
                    match command {
                        Ok(command) => {
                            read += 1;
                            apply(&mut rig.player, command);
                        }
                        Err(_) => refused += 1,
                    }
                }
            }
            rig.run(1 + dice.below(2_000));
            let (l, r) = (&rig.left, &rig.right);
            let from = l.len().saturating_sub(2_100);
            for x in l[from..].iter().chain(&r[from..]) {
                assert!(
                    x.is_finite() && x.abs() < 100.0,
                    "round {round}, step {step}: {x}"
                );
            }
        }
    }
    println!("{round} songs, {read} messages read, {refused} refused");
}

/// One thing in the file is something else.
fn spoil(json: &mut Value, dice: &mut Dice) {
    let step = |n: usize, dice: &mut Dice| (n > 0).then(|| dice.below(n));
    // (Not too often right at the top, where all is refused.)
    let deep = 1 + dice.below(9);
    let mut at = json;
    for _ in 0..deep {
        let place = match at {
            Value::Object(map) => step(map.len(), dice).and_then(|i| map.values_mut().nth(i)),
            Value::Array(list) => step(list.len(), dice).map(|i| &mut list[i]),
            _ => None,
        };
        // (A way that ends is the place.)
        match place {
            Some(place) => at = place,
            None => return,
        }
    }
    let other = match dice.below(16) {
        0 => json!(null),
        1 => json!(-1),
        2 => json!(1e300),
        3 => json!(-1e300),
        4 => json!(u64::MAX),
        5 => json!(""),
        6 => json!([]),
        7 => json!({}),
        8 => json!("C-9"),
        9 => json!(true),
        10 => json!(65_535),
        11 => json!(256),
        12 => json!(0),
        13 => json!([at.clone(), at.clone(), at.clone()]),
        _ => match at.as_f64() {
            Some(x) => json!(x * [0.5, 2.0, -1.0, 1_000.0][dice.below(4)]),
            None => json!("x"),
        },
    };
    *at = other;
}

/// A song with a bit of everything.
fn a_song() -> NativeSong {
    let mut kit = Patch::steady("kit");
    let sound = kit.clone();
    kit["kit"] = json!({"name": "k", "program": 0, "patches": {"s": sound}, "keys": [
        {"key": 36, "patch": "s", "gain": 0.5, "note": 60, "pan": 0.2, "group": 1, "polyphony": 2},
        {"key": 38, "patch": "s", "gain": 0.5, "note": 50, "one_shot": true, "reverb": 0.5},
    ]});
    let mut lead = Patch::steady("lead");
    lead["playing"] = json!({"gain": 0.3, "mono": true, "legato": true, "glide": 0.05,
        "vibrato": {"rate": 5.0, "depth": 0.2, "delay": 0.1, "wheel": 0.5}});
    let mut song = song(&[plain(), lead.to_string(), kit.to_string()], &[16, 9], 4);
    put(
        &mut song,
        0,
        0,
        clip(1, &[(0, 3840, 60, 100), (400, 20, 64, 1)]),
    );
    put(
        &mut song,
        1,
        1,
        clip(2, &[(0, 700, 64, 100), (500, 9_000, 67, 90)]),
    );
    put(
        &mut song,
        0,
        3,
        clip(3, &[(0, 60, 36, 100), (480, 60, 38, 100)]),
    );
    cells(
        &mut song,
        0,
        2,
        &[(0, "C-4", 1, "", ""), (4, "E-4", 3, "80", "A0F")],
    );
    let lanes = ["volume", "pan", "pitch", "macro1", "reverb"];
    let points = [(0, 0.5, false), (900, 1.0, true), (2_000, 0.0, false)];
    let lanes = lanes.map(|to| lane(to, &points)).into();
    put_lanes(&mut song, 0, 0, lanes);
    let given = Strip {
        volume: 0.8,
        pan: -0.5,
        reverb: 0.2,
        chorus: 0.1,
    };
    strip(&mut song, 1, given);
    Arc::make_mut(song.studio.as_mut().unwrap()).output = Some(Output {
        level: 0.9,
        limiter: true,
    });
    song
}

#[test]
fn a_file_with_anything_in_it_is_played_or_says_why_not() {
    let seconds = std::env::var("FILE_FUZZ").map_or(2, |s| s.parse().unwrap());
    let started = std::time::Instant::now();
    let good: Value =
        serde_json::from_str(&to_json(&a_song(), WriteMode::Lossless).unwrap()).unwrap();
    let mut dice = Dice(0x5DEE_CE66_D1CE_4E5B);
    let (mut played, mut refused, mut unread) = (0, 0, 0);
    while started.elapsed().as_secs() < seconds {
        let mut file = good.clone();
        for _ in 0..1 + dice.below(4) {
            spoil(&mut file, &mut dice);
        }
        let text = file.to_string();
        let song = match read_cmod_json(&text) {
            Ok(song) => song,
            Err(why) => {
                assert!(why.len() > 5 && why.len() < 400, "{why}");
                unread += 1;
                continue;
            }
        };
        // What is written of it is a song again.
        let again = to_json(&song, WriteMode::Lossless).unwrap_or_else(|e| panic!("{e}: {text}"));
        read_cmod_json(&again).unwrap_or_else(|e| panic!("{e}: {text}"));
        let options = SongOptions {
            looped: true,
            ..SongOptions::default()
        };
        let player = NativeSongPlayer::new(song, RATE, options, true, &NativeBuild::default());
        let mut player = match player {
            Ok(player) => player,
            Err(why) => {
                assert!(why.len() > 5 && why.len() < 400, "{why}");
                refused += 1;
                continue;
            }
        };
        played += 1;
        player.control(SongControl::Play);
        for block in 0..400 {
            let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
            if block == 200 {
                player.control(SongControl::Seek { order: 1, row: 3 });
            }
            player.render(&mut l, &mut r);
            let sound = l.iter().chain(&r).all(|x| x.is_finite() && x.abs() < 1e3);
            assert!(sound, "{text}");
        }
    }
    println!("{played} played, {refused} refused by the player, {unread} by the reader");
}
