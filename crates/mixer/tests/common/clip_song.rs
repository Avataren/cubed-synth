//! Native songs with clips and lanes, and a player of them that keeps what it hears.
#![allow(dead_code)]

use std::sync::Arc;

use cubed_mixer::songs::{NativeBuild, NativeSongPlayer, SongData, SongOptions, SongPlayer};
use cubed_tracker::native::{
    clip::{Lane, Lanes, Note, NoteClip, Point},
    NativeEntry, NativePattern, NativeSong, Number, Strip, Target,
};

pub const RATE: f32 = 48_000.0;
pub const BLOCK: usize = 128;
/// A row at 125 beats a minute and speed 6: 0.12 s.
pub const ROW: usize = 5_760;

/// Patterns `p0`, `p1` and so on, of these many rows, played in order, with patches in the
/// slots from 1 on.
pub fn song(patches: &[String], rows: &[u32], tracks: usize) -> NativeSong {
    let mut song = NativeSong::empty();
    for (i, patch) in patches.iter().enumerate() {
        let id = format!("patch{i}");
        song.patches.push((id.clone(), Arc::from(patch.as_str())));
        song.slots[i].patch_id = Some(id);
    }
    let id = |i: usize| format!("p{i}");
    let pattern = |(i, rows): (usize, &u32)| NativePattern::new(id(i), "P", *rows, tracks);
    let patterns = rows.iter().enumerate().map(pattern);
    song.patterns = patterns.map(Arc::new).collect();
    song.sequence = (0..rows.len()).map(id).collect();
    song.current_pattern_id = Some(id(0));
    song.bpm = Number::from(125);
    song.initial_speed = 6;
    song
}

/// `(tick, length, pitch, velocity)`; the ids count from 1.
pub fn notes(notes: &[(u16, u16, u8, u8)]) -> Vec<Note> {
    let notes = notes.iter().enumerate();
    notes
        .map(|(i, &(tick, len, pitch, vel))| Note {
            tick,
            len,
            pitch,
            vel,
            mute: false,
            id: i as u32 + 1,
            play: cubed_tracker::native::tab::Play::default(),
        })
        .collect()
}

pub fn clip(slot: u8, list: &[(u16, u16, u8, u8)]) -> NoteClip {
    let mut clip = NoteClip::new(slot);
    clip.notes = notes(list);
    clip
}

pub fn put(song: &mut NativeSong, pattern: usize, track: usize, clip: NoteClip) {
    Arc::make_mut(&mut song.patterns[pattern]).tracks[track].clip = Some(Arc::new(clip));
}

/// `(tick, value, hold)`.
pub fn lane(target: &str, points: &[(u16, f32, bool)]) -> Lane {
    let mut lane = Lane::new(Target::parse(target).expect(target));
    let points = points.iter().enumerate();
    lane.points = points
        .map(|(i, &(tick, value, hold))| Point {
            tick,
            hold,
            curve: 0.0,
            value,
            id: i as u32 + 1,
        })
        .collect();
    lane
}

pub fn put_lanes(song: &mut NativeSong, pattern: usize, track: usize, list: Vec<Lane>) {
    let lanes = Lanes {
        list,
        ..Lanes::default()
    };
    Arc::make_mut(&mut song.patterns[pattern]).tracks[track].lanes = Some(Arc::new(lanes));
}

/// `(row, note, instrument, volume, effect)`; an empty text is an empty column.
pub fn cells(
    song: &mut NativeSong,
    pattern: usize,
    track: usize,
    cells: &[(u32, &str, u8, &str, &str)],
) {
    let track = &mut Arc::make_mut(&mut song.patterns[pattern]).tracks[track];
    let text = |s: &str| (!s.is_empty()).then(|| s.into());
    for &(row, note, instrument, volume, effect) in cells {
        let mut entry = NativeEntry::new(row);
        entry.note = text(note);
        entry.instrument = (instrument > 0).then(|| format!("{instrument:02}"));
        entry.volume = text(volume);
        entry.macro_ = text(effect);
        track.entries.push(entry);
    }
}

pub fn strip(song: &mut NativeSong, track: usize, strip: Strip) {
    let studio = Arc::make_mut(song.studio.get_or_insert_with(Default::default));
    if studio.tracks.len() <= track {
        studio.tracks.resize(track + 1, None);
    }
    studio.tracks[track] = Some(strip);
}

/// A player that is rendered block by block, and everything it made.
pub struct Rig {
    pub player: NativeSongPlayer,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

impl Rig {
    pub fn new(song: &NativeSong) -> Rig {
        Rig::with(song, true, &NativeBuild::default())
    }

    pub fn with(song: &NativeSong, looped: bool, build: &NativeBuild) -> Rig {
        let options = SongOptions {
            looped,
            ..SongOptions::default()
        };
        let player = NativeSongPlayer::new(song.clone(), RATE, options, true, build).unwrap();
        Rig {
            player,
            left: Vec::new(),
            right: Vec::new(),
        }
    }

    /// Renders until this many frames were made in all (whole blocks).
    pub fn run_to(&mut self, frames: usize) -> &mut Rig {
        while self.left.len() < frames {
            let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
            self.player.render(&mut l, &mut r);
            self.left.extend(l);
            self.right.extend(r);
        }
        self
    }

    pub fn run(&mut self, frames: usize) -> &mut Rig {
        self.run_to(self.left.len() + frames)
    }

    pub fn deliver(&mut self, mut data: SongData) -> SongData {
        self.player.deliver(&mut data);
        data
    }

    /// The frames at which the sound goes from nothing to something, seen on `left`.
    pub fn onsets(&self) -> Vec<usize> {
        onsets(&self.left)
    }
}

/// Where the sound starts after silence.
pub fn onsets(sound: &[f32]) -> Vec<usize> {
    let mut silent = usize::MAX / 2;
    let mut starts = Vec::new();
    for (i, x) in sound.iter().enumerate() {
        if x.abs() > 1e-6 {
            if silent > 32 {
                starts.push(i);
            }
            silent = 0;
        } else {
            silent += 1;
        }
    }
    starts
}

pub fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
}

pub fn db(a: f32, b: f32) -> f32 {
    20.0 * (a / b).log10()
}
