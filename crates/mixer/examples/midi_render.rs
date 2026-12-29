//! Renders a MIDI file to a WAV file and says what it took.
//!
//! cargo run --release -p cubed-mixer --features songs --example midi_render --
//!     (song.mid | --dense) [out.wav] [--bank bank.json] [--rate 48000] [--seconds N]
//!     [--voices 64] [--unheard 72]
//!
//! cargo run --release -p cubed-mixer --features songs --example midi_render --
//!     --levels [--bank bank.json]
//!
//! Prints the title, each channel's instruments with the channel's peak, what the
//! bank has no sound for, the peak and loudness of the mix, how many voices
//! sounded, and what it cost: the time to build, the share of real time, the
//! worst block. `--dense` plays a song written to be heavy instead of a file.
//!
//! `--unheard` gives up what is so many dB under the mix (`SynthOptions::unheard_db`), which a
//! player does only if it is told to.
//!
//! A bank may be a file of an instrument's voices too, as a DX7's `.syx`: program 0 is the first.
//! `general:dx7` is the set of General MIDI sounds of a synth, and `general:dx7=list.json` the
//! same from another list.
//! Or it is the name of a classic synth (`juno106`, `tr808`, ..): its own sounds, a program each,
//! and its drum kits.
//!
//! `--levels` is for whoever makes a bank: one note of every program and drum, with
//! its peak and loudness before the bank's `level`, what a sounding voice costs and
//! what its engine takes to build, and then what [`MidiBank::warnings`] says.

use std::sync::Arc;
use std::time::{Duration, Instant};

use cubed_midi::{Message, MidiFile, Sequence};
use cubed_mixer::midi::{
    classic_bank, voice_bank, LiveSounds, MidiBank, MidiSet, MidiSongPlayer, MidiSynth,
    SynthOptions, BLOCK,
};
use cubed_mixer::songs::SongPlayer;
use cubed_mixer::SongControl;

#[path = "../tests/common/midi_songs.rs"]
mod midi_songs;

struct Options {
    song: Option<String>,
    out: Option<String>,
    bank: Option<String>,
    rate: f32,
    seconds: Option<f64>,
    voices: usize,
    unheard: Option<f32>,
    levels: bool,
}

fn options() -> Result<Options, String> {
    let mut options = Options {
        song: None,
        out: None,
        bank: None,
        rate: 48_000.0,
        seconds: None,
        voices: SynthOptions::default().max_voices,
        unheard: SynthOptions::default().unheard_db,
        levels: false,
    };
    let mut dense = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} takes a value"));
        let number = |text: String| text.parse::<f64>().map_err(|_| format!("'{text}'?"));
        match arg.as_str() {
            "--dense" => dense = true,
            "--levels" => options.levels = true,
            "--bank" => options.bank = Some(value()?),
            "--rate" => options.rate = number(value()?)? as f32,
            "--seconds" => options.seconds = Some(number(value()?)?),
            "--voices" => options.voices = number(value()?)? as usize,
            "--unheard" => options.unheard = Some(number(value()?)? as f32),
            _ if !dense && options.song.is_none() => options.song = Some(arg),
            _ if options.out.is_none() => options.out = Some(arg),
            _ => return Err(format!("what is '{arg}'?")),
        }
    }
    if options.song.is_none() && !dense && !options.levels {
        return Err("name a MIDI file, or --dense or --levels".into());
    }
    Ok(options)
}

fn main() {
    if let Err(why) = options().and_then(run) {
        eprintln!("midi_render: {why}");
        std::process::exit(1);
    }
}

fn run(options: Options) -> Result<(), String> {
    let read = |path: &String| std::fs::read(path).map_err(|e| format!("{path}: {e}"));
    let own;
    let started = Instant::now();
    let bank = match &options.bank {
        Some(name) => {
            own = match general(name).or_else(|| classic_bank(name)) {
                Some(bank) => bank?,
                None if name.to_lowercase().ends_with(".json") => {
                    let json =
                        String::from_utf8(read(name)?).map_err(|e| format!("{name}: {e}"))?;
                    MidiBank::parse(&json).map_err(|e| format!("{name}: {e}"))?
                }
                None => voice_bank(name, &read(name)?).map_err(|e| format!("{name}: {e}"))?,
            };
            &own
        }
        None => MidiBank::general_midi(),
    };
    println!(
        "bank read in {:.1} ms",
        started.elapsed().as_secs_f32() * 1e3
    );
    if options.levels {
        return levels(bank, options.rate);
    }
    let file = match &options.song {
        Some(path) => MidiFile::parse(&read(path)?).map_err(|e| format!("{path}: {e}"))?,
        None => midi_songs::dense(16),
    };
    let sequence = Arc::new(Sequence::new(&file));
    let synth = SynthOptions {
        max_voices: options.voices,
        unheard_db: options.unheard,
        ..SynthOptions::default()
    };
    let started = Instant::now();
    let mut player = MidiSongPlayer::new(sequence.clone(), bank, options.rate, &synth)?;
    let build = started.elapsed();
    player.set_looped(false);
    player.control(SongControl::Play);

    let mut sound: [Vec<f32>; 2] = Default::default();
    let mut peaks = [0.0f32; 16];
    let (mut most, mut voices, mut blocks) = (0, 0u64, 0u64);
    let (mut spent, mut worst) = (Duration::ZERO, Duration::ZERO);
    while !player.ended() {
        let done = sound[0].len() as f64 / options.rate as f64;
        if options.seconds.is_some_and(|limit| done >= limit) {
            break;
        }
        let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let started = Instant::now();
        player.render(&mut left, &mut right);
        let took = started.elapsed();
        spent += took;
        worst = worst.max(took);
        sound[0].extend(left);
        sound[1].extend(right);
        for (peak, level) in peaks.iter_mut().zip(player.synth().levels()) {
            *peak = peak.max(*level);
        }
        most = most.max(player.synth().voices());
        voices += player.synth().voices() as u64;
        blocks += 1;
    }

    println!("{}", player.title().unwrap_or("(no title)"));
    for channel in 0..16u8 {
        let on_it = player.instruments().filter(|i| i.channel == channel);
        let names: Vec<&str> = on_it.map(|i| i.name.as_str()).collect();
        if !names.is_empty() {
            println!(
                "  channel {:2}  {:6.1} dB  {}",
                channel + 1,
                db(peaks[channel as usize]),
                names.join(", ")
            );
        }
    }
    for missing in player.missing().list() {
        println!("  the bank has nothing for {missing:?}");
    }
    let seconds = sound[0].len() as f64 / options.rate as f64;
    let top = sound.iter().flatten().fold(0.0f32, |a, x| a.max(x.abs()));
    println!(
        "{seconds:.1} s (written {:.1}), peak {:.1} dB, loudness {:.1} LUFS",
        sequence.duration(),
        db(top),
        loudness(&[&sound[0], &sound[1]], options.rate as f64)
    );
    println!(
        "voices: {most} at most, {:.1} on average; {} engines built in {:.0} ms",
        voices as f64 / blocks.max(1) as f64,
        player.synth().engines(),
        build.as_secs_f64() * 1e3,
    );
    let block = BLOCK as f64 / options.rate as f64;
    println!(
        "cost: {:.1} % of real time ({:.0} times faster), worst block {:.0} us of {:.0}",
        100.0 * spent.as_secs_f64() / seconds,
        seconds / spent.as_secs_f64(),
        worst.as_secs_f64() * 1e6,
        block * 1e6
    );
    if let Some(path) = &options.out {
        std::fs::write(path, wav(&sound, options.rate as u32))
            .map_err(|e| format!("{path}: {e}"))?;
        println!("wrote {path}");
    }
    Ok(())
}

/// The bank of a set of General MIDI sounds, `general:dx7`, or of a list for one,
/// `general:dx7=list.json`.
fn general(name: &str) -> Option<Result<MidiBank, String>> {
    let (set, list) = match name.strip_prefix("general:")?.split_once('=') {
        Some((set, list)) => (set, Some(list)),
        None => (&name["general:".len()..], None),
    };
    let Some(set) = MidiSet::from_name(set) else {
        return Some(Err(format!("there is no set '{set}'")));
    };
    Some(match list.map(std::fs::read_to_string) {
        Some(Ok(list)) => set.read(&list),
        Some(Err(e)) => Err(e.to_string()),
        None => Ok(set.bank().clone()),
    })
}

/// One note of everything in a bank.
fn levels(bank: &MidiBank, rate: f32) -> Result<(), String> {
    println!("     peak   loudness  a voice  build");
    let print = |name: &str, sounds: LiveSounds, channel: u8, key: u8| -> Result<(), String> {
        let started = Instant::now();
        let mut synth = MidiSynth::new(bank, sounds.uses(), rate, &SynthOptions::default())?;
        let build = started.elapsed();
        synth.set_scopes(true);
        for (controller, value) in [(7, 127), (91, 0), (93, 0)] {
            synth.message(0, midi_songs::cc(channel, controller, value));
        }
        synth.message(0, midi_songs::on(channel, key, 127));
        let mut sound = Vec::new();
        let mut cost = Duration::MAX;
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        // Two seconds, let go after one and a half.
        let seconds = |s: f32| (s * rate / BLOCK as f32) as usize;
        for block in 0..seconds(2.0) {
            if block == seconds(1.5) {
                let velocity = 64;
                synth.message(
                    0,
                    Message::NoteOff {
                        channel,
                        key,
                        velocity,
                    },
                );
            }
            let started = Instant::now();
            synth.render(&mut left, &mut right);
            if synth.voices() > 0 {
                cost = cost.min(started.elapsed());
            }
            // Both sides, each 3 dB down at the centre, over two.
            sound.extend(
                synth
                    .scope(channel)
                    .iter()
                    .map(|x| x * std::f32::consts::SQRT_2),
            );
        }
        let top = sound.iter().fold(0.0f32, |a, x| a.max(x.abs()));
        println!(
            "{:6.1} dB {:6.1} LUFS {:5.1} us {:3.0} ms  {name}",
            db(top),
            loudness(&[&sound], rate as f64),
            cost.as_secs_f64() * 1e6,
            build.as_secs_f64() * 1e3,
        );
        Ok(())
    };
    for program in bank.programs() {
        let (msb, lsb) = program.banks[0];
        let sounds = LiveSounds::new().program(0, (msb, lsb), program.program);
        let name = format!("{} ({msb}/{lsb} {})", program.name, program.program);
        print(&name, sounds, 0, 60)?;
    }
    for kit in bank.kits() {
        for key in kit.keys() {
            let sounds = LiveSounds::new().kit(9, kit.program, 1 << key);
            let drum = kit.drum(key).map_or("", |d| &d.name);
            print(&format!("{} {key}: {drum}", kit.name), sounds, 9, key)?;
        }
    }
    for warning in bank.warnings() {
        println!("note: {warning}");
    }
    Ok(())
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

/// Loudness by ITU-R BS.1770: K-weighted, over blocks of 0.4 s, those of silence
/// and those 10 dB under the rest left out.
fn loudness(sound: &[&[f32]], rate: f64) -> f64 {
    let window = (0.4 * rate) as usize;
    let hop = window / 4;
    let weighted: Vec<Vec<f64>> = sound.iter().map(|side| k_weighted(side, rate)).collect();
    let mut powers = Vec::new();
    let mut at = 0;
    while at + window <= weighted[0].len() {
        let power = |side: &Vec<f64>| side[at..at + window].iter().map(|x| x * x).sum::<f64>();
        powers.push(weighted.iter().map(power).sum::<f64>() / window as f64);
        at += hop;
    }
    let lufs = |power: f64| -0.691 + 10.0 * power.max(1e-12).log10();
    let mean = |gate: f64| {
        let loud: Vec<f64> = powers.iter().copied().filter(|p| lufs(*p) > gate).collect();
        loud.iter().sum::<f64>() / loud.len().max(1) as f64
    };
    lufs(mean(lufs(mean(-70.0)) - 10.0))
}

/// The standard's two filters: a shelf for the head, then a high-pass.
fn k_weighted(side: &[f32], rate: f64) -> Vec<f64> {
    let biquad = |input: Vec<f64>, b: [f64; 3], a: [f64; 2]| -> Vec<f64> {
        let (mut x, mut y) = ([0.0; 2], [0.0; 2]);
        let step = |now: f64| {
            let out = b[0] * now + b[1] * x[0] + b[2] * x[1] - a[0] * y[0] - a[1] * y[1];
            x = [now, x[0]];
            y = [out, y[0]];
            out
        };
        input.into_iter().map(step).collect()
    };
    let k = (std::f64::consts::PI * 1_681.974_450_955_533 / rate).tan();
    let (vh, q) = (1.584_864_701_130_855f64, 0.707_175_236_955_419_6);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    let shelf = [
        (vh + vb * k / q + k * k) / a0,
        2.0 * (k * k - vh) / a0,
        (vh - vb * k / q + k * k) / a0,
    ];
    let shelf_poles = [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0];
    let first = biquad(side.iter().map(|x| *x as f64).collect(), shelf, shelf_poles);
    let k = (std::f64::consts::PI * 38.135_470_876_024_44 / rate).tan();
    let q = 0.500_327_037_323_877_3;
    let a0 = 1.0 + k / q + k * k;
    let poles = [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0];
    biquad(first, [1.0, -2.0, 1.0], poles)
}

/// A WAV file of 32-bit floats.
fn wav(sound: &[Vec<f32>; 2], rate: u32) -> Vec<u8> {
    let data = sound[0].len() as u32 * 8;
    let mut out = Vec::with_capacity(data as usize + 44);
    out.extend(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    // Floats, two channels.
    out.extend(3u16.to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * 8).to_le_bytes());
    out.extend(8u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    for (left, right) in sound[0].iter().zip(&sound[1]) {
        out.extend(left.to_le_bytes());
        out.extend(right.to_le_bytes());
    }
    out
}
