//! How small and how fast the FLAC codec is on WAV files, next to the `flac` program if it is
//! there: `cargo run --release -p cubed-dsp --example flac_size -- a.wav b.wav`.

use std::process::Command;
use std::time::Instant;

use cubed_dsp::{flac, wav};

/// Seconds of the fastest of a few runs.
fn timed<T>(mut run: impl FnMut() -> T) -> (f64, T) {
    let mut best = f64::MAX;
    let mut last = run();
    for _ in 0..5 {
        let start = Instant::now();
        last = run();
        best = best.min(start.elapsed().as_secs_f64());
    }
    (best, last)
}

fn main() {
    println!("seconds  ch   ours  flac -5  flac -8   encode   decode  (times real time)");
    for file in std::env::args().skip(1) {
        let bytes = std::fs::read(&file).expect("a file");
        let sound = wav::decode_wav(&bytes).expect("a WAV file");
        let channels = sound.channels.min(2) as u8;
        let samples: Vec<i16> = sound
            .samples
            .chunks_exact(sound.channels as usize)
            .flat_map(|f| &f[..channels as usize])
            .map(|s| (s * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16)
            .collect();
        let frames = samples.len() / channels as usize;
        let seconds = frames as f64 / sound.rate as f64;
        let (encode, packed) = timed(|| flac::encode(&samples, channels, sound.rate));
        let (decode, back) = timed(|| flac::decode(&packed, frames).expect("our own file"));
        assert!(back.samples == samples);

        let folder = std::env::temp_dir().join(format!("cubed-flac-size-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let theirs = |setting: &str| -> Option<f64> {
            let (from, to) = (folder.join("a.wav"), folder.join("a.flac"));
            let floats: Vec<f32> = samples.iter().map(|&s| s as f32 / 32_768.0).collect();
            let wav = wav::encode_wav_i16(&floats, channels as usize, sound.rate);
            std::fs::write(&from, wav).ok()?;
            let mut program = Command::new("flac");
            program.args(["-s", "-f", "--no-padding", "--no-seektable", setting, "-o"]);
            program.args([&to, &from]).status().ok()?;
            Some(std::fs::metadata(&to).ok()?.len() as f64)
        };
        let part = |size: f64| 100.0 * size / (2 * samples.len()) as f64;
        println!(
            "{seconds:7.1} {channels:3} {:5.1}% {:7.1}% {:7.1}% {:8.0} {:8.0}  {file}",
            part(packed.len() as f64),
            theirs("-5").map_or(f64::NAN, part),
            theirs("-8").map_or(f64::NAN, part),
            seconds / encode,
            seconds / decode,
        );
        let _ = std::fs::remove_dir_all(&folder);
    }
}
