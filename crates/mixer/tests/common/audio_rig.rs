//! Playing a song with recordings in a test, and looking at what came out.

#![allow(dead_code)]

use cubed_mixer::songs::{LiveControl, MonitorMode, SongPlayer};
use cubed_mixer::SongControl;
use cubed_tracker::native::NativeSong;

use crate::audio_song::{listener, CENTRE};
use crate::clip_song::{song, Rig};

/// Frames of a seam.
pub const SEAM: usize = 96;
pub const SCALE: f32 = CENTRE / 32_768.0;

/// Patterns of 16 rows, three tracks, and the bare input as instrument 1.
pub fn empty(patterns: usize) -> NativeSong {
    song(&[listener().to_json()], &vec![16; patterns], 3)
}

pub fn playing(song: &NativeSong) -> Rig {
    let mut rig = Rig::new(song);
    rig.player.control(SongControl::Play);
    rig
}

pub fn seek(rig: &mut Rig, order: u16, row: u16) {
    rig.player.control(SongControl::Seek { order, row });
}

pub fn monitor(rig: &mut Rig, track: u8, mode: MonitorMode) {
    rig.player.live(LiveControl::Monitor { track, mode });
}

/// The largest difference of two stretches.
pub fn apart(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).fold(0.0, |m, (a, b)| m.max((a - b).abs()))
}

pub fn largest_step(x: &[f32]) -> f32 {
    x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
}

pub fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, x| m.max(x.abs()))
}

/// Checks that the frames of `sound` from `at` on are those of a ramp from `first` on, once the
/// seam is over.
pub fn assert_ramp(sound: &[f32], at: usize, first: usize, frames: usize, what: &str) {
    for i in SEAM..frames {
        let there = sound[at + i] / SCALE;
        let expected = (first + i + 1) as f32;
        assert!(
            (there - expected).abs() < 0.02,
            "{what}: frame {i} is {there}, not {expected}"
        );
    }
}
