//! What a tab sounds like: every way to play a note on a string, by itself, and a few phrases,
//! each on instruments of the General MIDI bank. Writes a WAV file for every sheet, and says
//! what is heard when.
//!
//! `cargo run --release -p cubed-mixer --features songs --example tab_sounds -- DIR SHEET ..`
//! (the sheets are in `examples/tab_sounds`).
//!
//! A sheet is text: `program bpm tuning` in its first line, then pieces: a title behind `#`, with
//! the rows it takes, and a line for every note: row, length in rows, string, fret, and how it is
//! played as [`Play::from_json`] reads it. (A row is a sixteenth.) A line that begins with a `*`
//! is a note that a second track plays, with the program behind the tuning.

use std::sync::Arc;

use cubed_dsp::wav::encode_wav_i16;
use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::{NativeBuild, NativeSongPlayer, SongOptions, SongPlayer};
use cubed_mixer::SongControl;
use cubed_tracker::native::tab::{Fretboard, Harmonic, Play};
use cubed_tracker::native::{
    clip::{Note, NoteClip},
    NativePattern, NativeSong, Number,
};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
/// The level of every file.
const LOUD: f32 = 0.07;

struct Piece {
    title: String,
    rows: u32,
    notes: [Vec<Note>; 2],
}

fn read(text: &str) -> (Vec<u8>, u32, Vec<Piece>) {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let head: Vec<&str> = lines.next().expect("a head").split_whitespace().collect();
    let bpm = head[1].parse().expect("a tempo");
    let tuning: Vec<u8> = head[2].split(',').map(|k| k.parse().unwrap()).collect();
    let programs = [head[0]].into_iter().chain(head.get(3).copied());
    let programs = programs.map(|p| p.parse().unwrap()).collect();
    let board = Fretboard::new(tuning, 0, 24).unwrap();
    let mut pieces: Vec<Piece> = Vec::new();
    for line in lines {
        if let Some(title) = line.strip_prefix('#') {
            let (rows, title) = title.trim().split_once(' ').unwrap();
            pieces.push(Piece {
                title: title.to_owned(),
                rows: rows.parse().unwrap(),
                notes: Default::default(),
            });
            continue;
        }
        let (track, line) = match line.strip_prefix('*') {
            Some(line) => (1, line.trim()),
            None => (0, line),
        };
        let mut words = line.splitn(6, ' ');
        let mut number = || -> f32 { words.next().unwrap().parse().expect(line) };
        let (row, len, string, fret) = (number(), number(), number() as u8, number() as u8);
        let vel = words.next().map_or(96, |v| v.parse().expect(line));
        let how = words.next().unwrap_or("{}");
        let how = serde_json::from_str(how).expect(line);
        let mut play = Play::from_json(&how).expect(line);
        play.string = string;
        let mut pitch = board.pitch(string, fret).expect(line);
        if play.harmonic != Harmonic::None {
            pitch += (12.0 * (play.partial as f32).log2()).round() as u8;
        }
        let notes = &mut pieces.last_mut().expect("a title").notes[track];
        notes.push(Note {
            tick: (row * 240.0).round() as u16,
            len: (len * 240.0).round() as u16,
            pitch,
            vel,
            mute: false,
            id: notes.len() as u32 + 1,
            play,
        });
    }
    (programs, bpm, pieces)
}

fn song(programs: &[u8], bpm: u32, pieces: &[Piece]) -> NativeSong {
    let bank = MidiBank::general_midi();
    let mut song = NativeSong::empty();
    for (i, program) in programs.iter().enumerate() {
        let patch = bank.song_patch(bank.program(0, 0, *program).expect("a program"));
        let id = format!("s{i}");
        song.patches
            .push((id.clone(), Arc::from(patch.to_string())));
        song.slots[i].patch_id = Some(id);
    }
    song.patterns.clear();
    song.sequence.clear();
    for (i, piece) in pieces.iter().enumerate() {
        let mut pattern = NativePattern::new(format!("p{i}"), "P", piece.rows, 2);
        for (t, notes) in piece.notes.iter().enumerate() {
            let mut clip = NoteClip::new(t as u8 + 1);
            clip.notes = notes.clone();
            clip.notes.sort_by_key(|n| n.tick);
            pattern.tracks[t].clip = (!notes.is_empty()).then(|| Arc::new(clip));
        }
        song.patterns.push(Arc::new(pattern));
        song.sequence.push(format!("p{i}"));
    }
    song.current_pattern_id = Some("p0".into());
    song.bpm = Number::from(bpm);
    song.initial_speed = 6;
    song
}

/// How loud the parts are where something is played: the lows count less, and what is 20 dB
/// under the rest does not count.
fn loudness(sound: &[f32]) -> f32 {
    let cut = 1.0 - (-std::f32::consts::TAU * 120.0 / RATE).exp();
    let mut low = [0.0f32; 2];
    let high: Vec<f32> = sound
        .chunks(2)
        .map(|s| {
            let x = 0.5 * (s[0] + s[1]);
            low[0] += cut * (x - low[0]);
            let y = x - low[0];
            low[1] += cut * (y - low[1]);
            y - low[1]
        })
        .collect();
    let power = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32;
    let blocks: Vec<f32> = high.chunks(RATE as usize * 2 / 5).map(power).collect();
    let most = blocks.iter().fold(0.0f32, |a, b| a.max(*b));
    let heard: Vec<f32> = blocks.into_iter().filter(|b| *b > 0.01 * most).collect();
    (heard.iter().sum::<f32>() / heard.len().max(1) as f32)
        .sqrt()
        .max(1e-6)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(args.next().expect("a folder"));
    let sheets: Vec<String> = args.collect();
    std::fs::create_dir_all(&dir).unwrap();
    for path in sheets {
        let text = std::fs::read_to_string(&path).expect(&path);
        let name = std::path::Path::new(&path).file_stem().unwrap();
        let name = name.to_str().unwrap();
        let (programs, bpm, pieces) = read(&text);
        let song = song(&programs, bpm, &pieces);
        let mut player = NativeSongPlayer::new(
            song,
            RATE,
            SongOptions::default(),
            true,
            &NativeBuild::default(),
        )
        .unwrap();
        player.control(SongControl::Play);
        let row = 15.0 / bpm as f32;
        println!("{name}.flac");
        let mut at = 0.0;
        for piece in &pieces {
            println!("  {}:{:04.1}  {}", at as u32 / 60, at % 60.0, piece.title);
            at += piece.rows as f32 * row;
        }
        let mut sound = Vec::new();
        let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        while (sound.len() as f32) < 2.0 * RATE * (at + 1.5) {
            player.render(&mut l, &mut r);
            sound.extend(l.iter().zip(&r).flat_map(|(l, r)| [*l, *r]));
        }
        let peak = sound.iter().fold(0.0f32, |a, x| a.max(x.abs()));
        // (The files are heard one after the other: all as loud, and none at the edge.)
        let gain = (LOUD / loudness(&sound)).min(0.89 / peak.max(1e-6));
        println!("  (peak {peak:.2}, written {:+.1} dB)", 20.0 * gain.log10());
        sound.iter_mut().for_each(|x| *x *= gain);
        let wav = encode_wav_i16(&sound, 2, RATE as u32);
        std::fs::write(dir.join(format!("{name}.wav")), wav).unwrap();
    }
}
