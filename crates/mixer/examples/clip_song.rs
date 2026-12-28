//! Writes a song as someone makes one in a DAW: twelve tracks of notes and lanes in four patterns,
//! each on a General MIDI instrument of its own, and the drum kit. With a second file, the same
//! song an edit later, with a track and an instrument more. For checks of the worklet
//! (`crates/worklet/test/native_cost.mjs`) and of what the page does with a song.
//!
//! cargo run --release -p cubed-mixer --features songs --example clip_song -- song.cmod [edited.cmod]

use std::sync::Arc;

use cubed_mixer::midi::MidiBank;
use cubed_tracker::native::clip::{Note, NoteClip};
use cubed_tracker::native::{write_cmod, NativePattern, NativeSong};

/// Rows of a pattern, and its ticks.
const ROWS: u16 = 64;
const LENGTH: usize = ROWS as usize * 240;
const PATTERNS: usize = 4;
/// Program, lowest key, notes of a pattern, their length in ticks and in time from each other.
const TRACKS: [(u8, u8, usize, u16, usize); 11] = [
    (0, 60, 64, 460, 240),      // piano
    (4, 52, 32, 900, 480),      // electric piano
    (11, 72, 32, 240, 480),     // vibraphone
    (24, 48, 64, 300, 240),     // guitar
    (33, 31, 32, 440, 480),     // bass
    (48, 55, 12, 3_800, 1_280), // strings
    (52, 60, 12, 3_800, 1_280), // choir
    (61, 53, 16, 700, 960),     // brass
    (73, 74, 32, 440, 480),     // flute
    (81, 64, 48, 220, 320),     // lead
    (89, 48, 12, 3_800, 1_280), // pad
];

fn notes(track: usize, pattern: usize) -> Vec<Note> {
    let (_, low, count, len, apart) = TRACKS[track];
    let steps = [0, 7, 3, 10, 5, 12, 2, 8];
    (0..count)
        .map(|i| Note {
            tick: ((i * apart) % LENGTH) as u16,
            len,
            pitch: low + steps[(i * 3 + pattern + track) % steps.len()],
            vel: 70 + (i * 13 % 40) as u8,
            mute: false,
            id: i as u32 + 1,
            play: cubed_tracker::native::tab::Play::default(),
        })
        .collect()
}

fn drums() -> Vec<Note> {
    let hit = |i: usize, pitch, vel| Note {
        tick: (i * 240) as u16,
        len: 120,
        pitch,
        vel,
        mute: false,
        id: 0,
        play: cubed_tracker::native::tab::Play::default(),
    };
    let mut notes: Vec<_> = (0..ROWS as usize)
        .flat_map(|i| {
            let other = match i % 8 {
                0 => Some(hit(i, 36, 110)),
                4 => Some(hit(i, 38, 100)),
                _ => None,
            };
            [Some(hit(i, 42, 60 + (i % 4 * 10) as u8)), other]
        })
        .flatten()
        .collect();
    for (note, id) in notes.iter_mut().zip(1..) {
        note.id = id;
    }
    notes.sort_by_key(|n| (n.tick, n.pitch));
    notes
}

fn song(more: bool) -> NativeSong {
    let bank = MidiBank::general_midi();
    let patch = |p| bank.song_patch(bank.program(0, 0, p).expect("a program"));
    let mut patches: Vec<Arc<str>> = TRACKS.iter().map(|t| Arc::from(&*patch(t.0))).collect();
    patches.push(Arc::from(bank.kit_patch(&bank.kits()[0])));
    if more {
        patches.push(Arc::from(&*patch(12)));
    }
    let tracks = patches.len();
    let mut song = NativeSong::empty();
    song.title = "Twelve tracks".into();
    for (i, patch) in patches.into_iter().enumerate() {
        let id = format!("s{i}");
        song.slots[i].patch_id = Some(id.clone());
        song.patches.push((id, patch));
    }
    song.patterns.clear();
    song.sequence.clear();
    for p in 0..PATTERNS {
        let id = format!("p{p}");
        let mut pattern = NativePattern::new(&id, "", ROWS as u32, tracks);
        for (t, track) in pattern.tracks.iter_mut().enumerate() {
            let mut clip = NoteClip::new(t as u8 + 1);
            clip.notes = match t {
                0..=10 => notes(t, p),
                11 => drums(),
                _ => notes(2, p),
            };
            track.clip = Some(Arc::new(clip));
        }
        song.patterns.push(Arc::new(pattern));
        song.sequence.push(id);
    }
    song.current_pattern_id = song.sequence.first().cloned();
    song
}

fn main() -> Result<(), String> {
    let files: Vec<_> = std::env::args().skip(1).collect();
    if files.is_empty() {
        return Err("say where to write the song".into());
    }
    for (file, more) in files.iter().zip([false, true]) {
        let bytes = write_cmod(&song(more))?;
        std::fs::write(file, &bytes).map_err(|err| format!("{file}: {err}"))?;
        println!("{file}: {} bytes", bytes.len());
    }
    Ok(())
}
