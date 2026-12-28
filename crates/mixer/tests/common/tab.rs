//! Notes as a tab has them.
#![allow(dead_code)]

use std::sync::Arc;

use cubed_tracker::native::tab::Play;
use cubed_tracker::native::{
    clip::{Note, NoteClip},
    NativeSong,
};
use serde_json::Value;

/// `(tick, length, string, pitch, velocity, how)`; the ids count from 1.
pub type Fret = (u16, u16, u8, u8, u8, Value);

pub fn notes(list: &[Fret]) -> Vec<Note> {
    let list = list.iter().enumerate();
    list.map(|(i, (tick, len, string, pitch, vel, how))| {
        let mut play = Play::from_json(how).unwrap();
        play.string = *string;
        Note {
            tick: *tick,
            len: *len,
            pitch: *pitch,
            vel: *vel,
            mute: false,
            id: i as u32 + 1,
            play,
        }
    })
    .collect()
}

pub fn clip(slot: u8, list: &[Fret]) -> NoteClip {
    let mut clip = NoteClip::new(slot);
    clip.notes = notes(list);
    clip
}

pub fn put(song: &mut NativeSong, pattern: usize, track: usize, clip: NoteClip) {
    Arc::make_mut(&mut song.patterns[pattern]).tracks[track].clip = Some(Arc::new(clip));
}
