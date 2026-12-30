//! What native songs sound like, as one number each, and what they cost: for a change that is not
//! to be heard. Two builds that give the same table play the same samples.
//!
//! cargo run --release -p cubed-mixer --features songs --example song_sums -- [--seconds 30] [--handled] song.cmod song.mid ...
//!
//! `--handled` does to the song as it plays what a hand does in the Studio (mutes, solos, faders,
//! keys, previews, the output, the metronome, seek, stop and play), at the same frames in each run;
//! the levels of the tracks are in the sum then as well.
//!
//! A MIDI file is made into a song as the Studio does it, and `gm:27` or `gm:27.64` is a phrase on
//! that sound of the General MIDI bank (program and variation). The columns: a sum over all samples
//! of both sides, bit for bit; millions of instructions for a second of sound (Linux on
//! x86-64); the peak; the song.

use std::sync::Arc;

use cubed_mixer::midi::MidiBank;
use cubed_mixer::songs::{import_midi, ImportOptions, NativeBuild, NativeSongPlayer};
use cubed_mixer::songs::{LiveControl, SongOptions, SongPlayer};
use cubed_mixer::SongControl;
use cubed_tracker::native::clip::{Note, NoteClip};
use cubed_tracker::native::{read_cmod, NativePattern, NativeSong, Output, Returns, Strip};

#[allow(dead_code, unused_imports)]
#[path = "common/counters.rs"]
mod counters;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

fn main() {
    let (mut seconds, mut handled, mut songs) = (30.0f32, false, Vec::new());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--seconds" {
            let given = args.next().and_then(|x| x.parse().ok());
            seconds = given.expect("--seconds takes a number");
        } else if arg == "--handled" {
            handled = true;
        } else {
            songs.push(arg);
        }
    }
    let counters = counters::Counters::open();
    for path in songs {
        match sum(&path, seconds, handled, counters.as_ref()) {
            Ok(line) => println!("{line}  {path}"),
            Err(why) => println!("{why}  {path}"),
        }
    }
}

/// Notes alone, over each other, on one key again and again, and chords, in a pattern of 64 rows.
fn phrase(sound: &str) -> Option<NativeSong> {
    let (program, bank) = sound.split_once('.').unwrap_or((sound, "0"));
    let bank_of = MidiBank::general_midi();
    let program = bank_of.program(bank.parse().ok()?, 0, program.parse().ok()?)?;
    let mut song = NativeSong::empty();
    song.patches
        .push(("p".into(), Arc::from(bank_of.song_patch(program))));
    song.slots[0].patch_id = Some("p".into());
    let mut pattern = NativePattern::new("a".to_string(), "A", 64, 1);
    let mut clip = NoteClip::new(1);
    let keys = [
        40, 47, 52, 56, 59, 64, 52, 52, 45, 57, 60, 64, 69, 76, 40, 40,
    ];
    for i in 0..64u16 {
        let chord = if i % 16 == 15 { 4 } else { 1 };
        for n in 0..chord {
            clip.notes.push(Note {
                tick: i * 240 + 11 * (i % 5),
                len: [100, 230, 700, 1_400, 240][i as usize % 5],
                pitch: keys[(i as usize + n * 2) % keys.len()] + n as u8,
                vel: 40 + (i * 29 % 88) as u8,
                id: (i * 8) as u32 + n as u32 + 1,
                ..Note::default()
            });
        }
    }
    pattern.tracks[0].clip = Some(Arc::new(clip));
    song.patterns = vec![Arc::new(pattern)];
    song.sequence = vec!["a".into()];
    song.current_pattern_id = Some("a".into());
    Some(song)
}

/// What a hand does at the start of block `block`: one thing every 0.17 s, in turn.
fn hand(player: &mut NativeSongPlayer, block: usize) {
    if !block.is_multiple_of(64) {
        return;
    }
    let step = block / 64;
    let track = (step / 24 % 6) as u8;
    let mut live = |control| player.live(control);
    let strip = |volume, pan, reverb, chorus| LiveControl::Strip {
        track,
        strip: Strip {
            volume,
            pan,
            reverb,
            chorus,
        },
    };
    let output = |level, limiter| LiveControl::Output(Some(Output { level, limiter }));
    match step % 24 {
        1 => live(strip(0.6, 0.3, 0.2, 0.0)),
        2 => player.control(SongControl::MuteMask(1 << track)),
        4 => player.control(SongControl::MuteMask(0)),
        5 => player.control(SongControl::SoloMask(1 << track | 2)),
        7 => player.control(SongControl::SoloMask(0)),
        8 => live(LiveControl::KeyOn {
            track,
            slot: 1,
            pitch: 60 + track,
            velocity: 90,
            touch: 0.5,
        }),
        9 => player.control(SongControl::PreviewOn {
            instrument: 1 + track,
            note: 64,
            velocity: 0.8,
            duration: 9_000,
        }),
        10 => live(LiveControl::KeyOff { track, pitch: 255 }),
        11 => live(output(0.7, false)),
        12 => live(output(1.4, true)),
        13 => live(LiveControl::Returns(Returns {
            reverb: 0.8,
            ..Returns::default()
        })),
        14 => live(LiveControl::Metronome { level: 0.4 }),
        15 => live(LiveControl::Metronome { level: 0.0 }),
        16 => player.control(SongControl::Seek { order: 0, row: 4 }),
        18 => player.control(SongControl::Stop),
        20 => player.control(SongControl::Play),
        21 => live(strip(1.0, 0.0, 0.0, 0.4)),
        22 => live(LiveControl::Output(None)),
        23 => live(strip(1.0, 0.0, 0.0, 0.0)),
        _ => {}
    }
}

fn sum(
    path: &str,
    seconds: f32,
    handled: bool,
    counters: Option<&counters::Counters>,
) -> Result<String, String> {
    let read = || std::fs::read(path).map_err(|e| e.to_string());
    let song = if let Some(sound) = path.strip_prefix("gm:") {
        phrase(sound).ok_or("no such sound")?
    } else if path.to_lowercase().ends_with(".mid") {
        import_midi(&read()?, "song", &ImportOptions::default())?.song
    } else {
        read_cmod(&read()?).map_err(|e| e.to_string())?
    };
    let options = SongOptions::default();
    let mut player = NativeSongPlayer::new(song, RATE, options, true, &NativeBuild::default())?;
    player.control(SongControl::Play);
    let count = || counters.map_or(0, |c| c.read()[0]);
    let (mut sum, mut peak, mut spent) = (0xcbf2_9ce4_8422_2325u64, 0.0f32, 0);
    for block in 0..(seconds * RATE) as usize / BLOCK {
        if handled {
            hand(&mut player, block);
        }
        let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let before = count();
        player.render(&mut left, &mut right);
        spent += count() - before;
        let mut add = |x: f32| sum = (sum ^ x.to_bits() as u64).wrapping_mul(0x0000_0100_0000_01b3);
        for x in left.iter().chain(&right) {
            add(*x);
            peak = peak.max(x.abs());
        }
        if handled {
            let mut levels = [0.0; 33];
            player.levels(&mut levels[..32]);
            levels.into_iter().for_each(add);
        }
    }
    let cost = spent as f64 / seconds as f64 / 1e6;
    Ok(format!("{sum:016x} {cost:8.2} {peak:6.3}"))
}
