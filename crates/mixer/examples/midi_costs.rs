//! What MIDI songs cost to play, a line for each, in numbers another process on the
//! computer does not change.
//!
//! cargo run --release -p cubed-mixer --features songs --example midi_costs --
//!     [--bank bank.json] [--rate 48000] [--seconds 30] [--voices 64] [--unheard 72] [--flush]
//!     song.mid ...
//!
//! The columns: millions of instructions and of cycles for a second of sound; the share of
//! real time by the clock, which is only true on a quiet computer; the most voices and
//! their average; the engines; the block that took the most instructions, in thousands;
//! the longest block in microseconds; the time to build. A table of songs that is made
//! twice has the same instructions to a thousandth, so a change of the synth that saves
//! one percent is seen in it.
//!
//! Only the rendering is counted. `--unheard` gives up what is so many dB under the mix
//! (`SynthOptions::unheard_db`; 0 is never, as without it). `--flush` lets the processor take
//! numbers too small to matter (denormals) as zero, to see what they cost. The counters are
//! Linux's on x86-64 (`kernel.perf_event_paranoid` of 2 or less); elsewhere the first two
//! columns are zeros.

use std::sync::Arc;
use std::time::{Duration, Instant};

use cubed_midi::{MidiFile, Sequence};
use cubed_mixer::midi::{MidiBank, MidiSongPlayer, SynthOptions, BLOCK};
use cubed_mixer::songs::SongPlayer;
use cubed_mixer::SongControl;

#[path = "common/counters.rs"]
mod counters;

use counters::Counters;

struct Options {
    songs: Vec<String>,
    bank: Option<String>,
    rate: f32,
    seconds: f64,
    voices: usize,
    unheard: Option<f32>,
    flush: bool,
}

fn options() -> Result<Options, String> {
    let mut options = Options {
        songs: Vec::new(),
        bank: None,
        rate: 48_000.0,
        seconds: 30.0,
        voices: SynthOptions::default().max_voices,
        unheard: SynthOptions::default().unheard_db,
        flush: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} takes a value"));
        let number = |text: String| text.parse::<f64>().map_err(|_| format!("'{text}'?"));
        match arg.as_str() {
            "--bank" => options.bank = Some(value()?),
            "--rate" => options.rate = number(value()?)? as f32,
            "--seconds" => options.seconds = number(value()?)?,
            "--voices" => options.voices = number(value()?)? as usize,
            "--unheard" => options.unheard = Some(number(value()?)? as f32).filter(|db| *db > 0.0),
            "--flush" => options.flush = true,
            _ => options.songs.push(arg),
        }
    }
    if options.songs.is_empty() {
        return Err("name one or more MIDI files".into());
    }
    Ok(options)
}

fn main() {
    if let Err(why) = options().and_then(run) {
        eprintln!("midi_costs: {why}");
        std::process::exit(1);
    }
}

fn run(options: Options) -> Result<(), String> {
    let read = |path: &String| std::fs::read(path).map_err(|e| format!("{path}: {e}"));
    let own;
    let bank = match &options.bank {
        Some(path) => {
            let json = String::from_utf8(read(path)?).map_err(|e| format!("{path}: {e}"))?;
            own = MidiBank::parse(&json).map_err(|e| format!("{path}: {e}"))?;
            &own
        }
        None => MidiBank::general_midi(),
    };
    let counters = Counters::open();
    if counters.is_none() {
        eprintln!("midi_costs: no counters here, only the clock");
    }
    if options.flush {
        counters::flush_denormals();
    }
    println!("Minstr/s Mcycl/s  %clock  most  mean  eng  worst-k  worst-us  build-ms  song");
    for path in &options.songs {
        match cost(path, bank, &options, counters.as_ref()) {
            Ok(line) => println!("{line}"),
            Err(why) => eprintln!("midi_costs: {why}"),
        }
    }
    Ok(())
}

fn cost(
    path: &String,
    bank: &MidiBank,
    options: &Options,
    counters: Option<&Counters>,
) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let file = MidiFile::parse(&bytes).map_err(|e| format!("{path}: {e}"))?;
    let synth = SynthOptions {
        max_voices: options.voices,
        unheard_db: options.unheard,
        ..SynthOptions::default()
    };
    let started = Instant::now();
    let sequence = Arc::new(Sequence::new(&file));
    let mut player = MidiSongPlayer::new(sequence, bank, options.rate, &synth)?;
    let build = started.elapsed();
    player.set_looped(false);
    player.control(SongControl::Play);
    let count = || counters.map_or([0; 2], Counters::read);

    let (mut spent, mut longest) = (Duration::ZERO, Duration::ZERO);
    let (mut all, mut worst) = ([0u64; 2], 0u64);
    let (mut most, mut voices, mut blocks) = (0usize, 0u64, 0u64);
    let limit = (options.seconds * options.rate as f64 / BLOCK as f64) as u64;
    while !player.ended() && blocks < limit {
        let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let started = Instant::now();
        let before = count();
        player.render(&mut left, &mut right);
        let after = count();
        let took = started.elapsed();
        spent += took;
        longest = longest.max(took);
        for i in 0..2 {
            all[i] += after[i].wrapping_sub(before[i]);
        }
        worst = worst.max(after[0].wrapping_sub(before[0]));
        most = most.max(player.synth().voices());
        voices += player.synth().voices() as u64;
        blocks += 1;
    }
    let seconds = blocks as f64 * BLOCK as f64 / options.rate as f64;
    Ok(format!(
        "{:8.1} {:7.1} {:7.2} {:5} {:5.1} {:4} {:8.0} {:9.0} {:9.0}  {path}",
        all[0] as f64 / seconds / 1e6,
        all[1] as f64 / seconds / 1e6,
        100.0 * spent.as_secs_f64() / seconds,
        most,
        voices as f64 / blocks.max(1) as f64,
        player.synth().engines(),
        worst as f64 / 1e3,
        longest.as_secs_f64() * 1e6,
        build.as_secs_f64() * 1e3,
    ))
}
