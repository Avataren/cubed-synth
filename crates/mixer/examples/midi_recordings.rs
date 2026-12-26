//! What a song costs with its notes recorded and without, round by round.
//!
//! cargo run --release -p cubed-mixer --features songs --example midi_recordings --
//!     [--megabytes 64] [--rounds 2] [--seconds 0] [--voices 64] [--rate 48000] song.mid ...
//!
//! cargo run --release -p cubed-mixer --features songs --example midi_recordings --
//!     --stems out.f32 [--megabytes 64] [--rounds 2] [--seconds 0] [--seed N] song.mid
//!
//! The song goes round, as it does in a game. For each round: millions of instructions for a
//! second of sound without recordings and with them, what that saves, the same in cycles, the
//! block that took the most of each, and the share of the notes that came from memory. 0 seconds
//! is a round of the song as long as it is. A counter of Linux on x86-64 is needed for the
//! numbers (`kernel.perf_event_paranoid` of 2 or less); only the rendering is counted.
//!
//! `--stems` writes the last round instead, each channel by itself (32 bit floats, sixteen to a
//! frame, without reverb), to hold a recorded song against a live one: 0 megabytes are no
//! recordings, and how far two seeds are apart is what the synth varies by itself.

use std::sync::Arc;
use std::time::Instant;

use cubed_midi::{MidiFile, Sequence};
use cubed_mixer::midi::{MidiBank, MidiSongPlayer, Recordings, SynthOptions, BLOCK};
use cubed_mixer::songs::SongPlayer;
use cubed_mixer::SongControl;

#[path = "common/counters.rs"]
mod counters;

use counters::{flush_denormals, Counters};

struct Options {
    songs: Vec<String>,
    megabytes: u16,
    rounds: usize,
    seconds: f64,
    voices: usize,
    rate: f32,
    seed: u64,
    stems: Option<String>,
}

fn options() -> Result<Options, String> {
    let mut options = Options {
        songs: Vec::new(),
        megabytes: 64,
        rounds: 2,
        seconds: 0.0,
        voices: SynthOptions::default().max_voices,
        rate: 48_000.0,
        seed: SynthOptions::default().seed,
        stems: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} takes a value"));
        let mut number = || {
            let text = value()?;
            text.parse::<f64>().map_err(|_| format!("'{text}'?"))
        };
        match arg.as_str() {
            "--megabytes" => options.megabytes = number()? as u16,
            "--rounds" => options.rounds = number()? as usize,
            "--seconds" => options.seconds = number()?,
            "--voices" => options.voices = number()? as usize,
            "--rate" => options.rate = number()? as f32,
            "--seed" => options.seed = number()? as u64,
            "--stems" => options.stems = Some(value()?),
            _ => options.songs.push(arg),
        }
    }
    if options.songs.is_empty() {
        return Err("name one or more MIDI files".into());
    }
    Ok(options)
}

/// A round: instructions and cycles, and the most of a block.
#[derive(Clone, Copy, Default)]
struct Round {
    spent: [u64; 2],
    worst: [u64; 2],
    longest_us: f64,
    notes: [u64; 3],
}

fn main() {
    // As the audio thread does.
    flush_denormals();
    if let Err(why) = options().and_then(run) {
        eprintln!("midi_recordings: {why}");
        std::process::exit(1);
    }
}

fn read(path: &str) -> Result<Arc<Sequence>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let file = MidiFile::parse(&bytes).map_err(|e| format!("{path}: {e}"))?;
    Ok(Arc::new(Sequence::new(&file)))
}

fn player(
    sequence: &Arc<Sequence>,
    options: &Options,
    recordings: Recordings,
) -> Result<MidiSongPlayer, String> {
    let synth = SynthOptions {
        max_voices: options.voices,
        seed: options.seed,
        recordings,
        ..SynthOptions::default()
    };
    let bank = MidiBank::general_midi();
    MidiSongPlayer::new(sequence.clone(), bank, options.rate, &synth)
}

fn stems(options: &Options, out: &str) -> Result<(), String> {
    let sequence = read(&options.songs[0])?;
    let recordings = match options.megabytes {
        0 => Recordings::Off,
        megabytes => Recordings::On { megabytes },
    };
    let mut player = player(&sequence, options, recordings)?;
    player.set_scopes(true);
    player.control(SongControl::Play);
    let blocks = (length(&sequence, options) * options.rate as f64 / BLOCK as f64) as usize;
    let mut bytes = Vec::with_capacity(blocks * BLOCK * 64);
    for round in 0..options.rounds {
        for _ in 0..blocks {
            let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
            player.render(&mut left, &mut right);
            if round + 1 < options.rounds {
                continue;
            }
            for frame in 0..BLOCK {
                for channel in 0..16 {
                    bytes.extend(player.synth().scope(channel)[frame].to_le_bytes());
                }
            }
        }
    }
    std::fs::write(out, bytes).map_err(|e| format!("{out}: {e}"))
}

fn run(options: Options) -> Result<(), String> {
    if let Some(out) = &options.stems {
        return stems(&options, out);
    }
    let counters = Counters::open();
    if counters.is_none() {
        eprintln!("midi_recordings: no counters here, only the clock");
    }
    println!(
        "round | Minstr/s off    on saved | Mcycl/s off    on saved | dearest block off    on \
         (k instr) | longest us off    on | notes played % | build ms off  on | song"
    );
    for path in &options.songs {
        let sequence = read(path)?;
        // What is made once, the bank and the tables of its patches, is not timed.
        player(&sequence, &options, Recordings::Off)?;
        let on = Recordings::On {
            megabytes: options.megabytes,
        };
        let (off, built_off, _) = play(&sequence, &options, Recordings::Off, counters.as_ref())?;
        let (on, built_on, status) = play(&sequence, &options, on, counters.as_ref())?;
        let seconds = length(&sequence, &options);
        for (n, (off, on)) in off.iter().zip(&on).enumerate() {
            let rate = |x: u64| x as f64 / seconds / 1e6;
            let saved =
                |i: usize| 100.0 * (1.0 - on.spent[i] as f64 / (off.spent[i] as f64).max(1.0));
            let notes: u64 = on.notes.iter().sum();
            println!(
                "{:5} | {:12.1} {:5.1} {:5.1} | {:11.1} {:5.1} {:5.1} | {:17.0} {:5.0} | {:14.0} {:5.0} | {:14.1} | {:12.0} {:3.0} | {path}",
                n + 1,
                rate(off.spent[0]),
                rate(on.spent[0]),
                saved(0),
                rate(off.spent[1]),
                rate(on.spent[1]),
                saved(1),
                off.worst[0] as f64 / 1e3,
                on.worst[0] as f64 / 1e3,
                off.longest_us,
                on.longest_us,
                100.0 * on.notes[0] as f64 / notes.max(1) as f64,
                built_off,
                built_on,
            );
        }
        println!("      {status}");
    }
    Ok(())
}

fn length(sequence: &Sequence, options: &Options) -> f64 {
    if options.seconds > 0.0 {
        options.seconds
    } else {
        sequence.duration()
    }
}

fn play(
    sequence: &Arc<Sequence>,
    options: &Options,
    recordings: Recordings,
    counters: Option<&Counters>,
) -> Result<(Vec<Round>, f64, String), String> {
    let started = Instant::now();
    let mut player = player(sequence, options, recordings)?;
    let built = started.elapsed().as_secs_f64() * 1e3;
    player.control(SongControl::Play);
    let blocks = (length(sequence, options) * options.rate as f64 / BLOCK as f64) as u64;
    let count = || counters.map_or([0; 2], Counters::read);
    let mut rounds = Vec::new();
    let mut before = [0; 3];
    for _ in 0..options.rounds {
        let mut round = Round::default();
        for _ in 0..blocks {
            let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
            let started = Instant::now();
            let from = count();
            player.render(&mut left, &mut right);
            let to = count();
            let took = started.elapsed().as_secs_f64() * 1e6;
            round.longest_us = round.longest_us.max(took);
            for i in 0..2 {
                let spent = to[i].wrapping_sub(from[i]);
                round.spent[i] += spent;
                round.worst[i] = round.worst[i].max(spent);
            }
        }
        if let Some(status) = player.synth().recordings() {
            let notes = [status.played, status.kept, status.live];
            round.notes = std::array::from_fn(|i| notes[i] - before[i]);
            before = notes;
        }
        rounds.push(round);
    }
    let status = player.synth().recordings().map_or(String::new(), |s| {
        format!(
            "{:.1} MB taken, {:.1} used by {} takes; notes played {}, made into takes {}, live {}",
            s.taken as f64 / 1e6,
            s.used as f64 / 1e6,
            s.takes,
            s.played,
            s.kept,
            s.live
        )
    });
    Ok((rounds, built, status))
}
