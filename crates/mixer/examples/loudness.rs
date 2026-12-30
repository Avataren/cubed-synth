//! How loud WAV files are, and what the end of a mastering chain makes of them: loudness, true
//! peak and range, then for each target the gain found from the table, what the table says will
//! come out, and what does come out of the effect `loudness`. Files are read as streams.
//!
//! cargo run --release -p cubed-mixer --example loudness -- FILE.wav ... [--target -14,-11] [--ceiling -1] [--most 6]

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::time::Instant;

use cubed_mixer::effects::{Effect, EffectKind};
use cubed_mixer::loudness::{HopSums, LoudnessTable, Target};

const BLOCK: usize = 128;

/// The samples of a WAV file, 16-bit or 32-bit float, one or two channels.
struct Wav {
    file: BufReader<File>,
    data: u64,
    left: u64,
    bytes: usize,
    channels: usize,
    rate: f32,
}

impl Wav {
    fn open(path: &str) -> std::io::Result<Wav> {
        let mut file = BufReader::new(File::open(path)?);
        let mut head = [0u8; 12];
        file.read_exact(&mut head)?;
        let (mut bytes, mut channels, mut rate) = (0, 0, 0.0);
        loop {
            let mut chunk = [0u8; 8];
            file.read_exact(&mut chunk)?;
            let size = u32::from_le_bytes(chunk[4..].try_into().expect("four")) as u64;
            if &chunk[..4] == b"data" {
                let data = file.stream_position()?;
                assert!(matches!(bytes, 2 | 4), "16-bit or 32-bit float only");
                return Ok(Wav {
                    file,
                    data,
                    left: size,
                    bytes,
                    channels,
                    rate,
                });
            }
            let mut body = vec![0u8; (size + size % 2) as usize];
            file.read_exact(&mut body)?;
            if &chunk[..4] == b"fmt " {
                channels = u16::from_le_bytes([body[2], body[3]]) as usize;
                rate = u32::from_le_bytes(body[4..8].try_into().expect("four")) as f32;
                bytes = u16::from_le_bytes([body[14], body[15]]) as usize / 8;
            }
        }
    }

    /// Calls `each` with every block of the file, from its start.
    fn blocks(&mut self, mut each: impl FnMut(&mut [f32], &mut [f32])) -> std::io::Result<()> {
        self.file.seek(SeekFrom::Start(self.data))?;
        let frame = self.bytes * self.channels;
        let mut raw = vec![0u8; BLOCK * frame];
        let mut left = self.left as usize / frame;
        while left > 0 {
            let n = left.min(BLOCK);
            self.file.read_exact(&mut raw[..n * frame])?;
            let sample = |at: usize| match self.bytes {
                2 => i16::from_le_bytes([raw[at], raw[at + 1]]) as f32 / 32_768.0,
                _ => f32::from_le_bytes(raw[at..at + 4].try_into().expect("four")),
            };
            let side = |side: usize| {
                let side = side.min(self.channels - 1);
                let mut out = [0.0f32; BLOCK];
                for (i, x) in out[..n].iter_mut().enumerate() {
                    *x = sample(i * frame + side * self.bytes);
                }
                out
            };
            let (mut l, mut r) = (side(0), side(1));
            each(&mut l[..n], &mut r[..n]);
            left -= n;
        }
        Ok(())
    }
}

fn main() -> std::io::Result<()> {
    let (mut files, mut targets, mut base) = (Vec::new(), Vec::new(), Target::default());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut number = || args.next().expect("a number");
        match arg.as_str() {
            "--target" => {
                let list = number();
                targets = list.split(',').map(|t| t.parse().expect("LUFS")).collect();
            }
            "--ceiling" => base.ceiling_db = number().parse().expect("dB"),
            "--most" => base.most_db = number().parse().expect("dB"),
            _ => files.push(arg),
        }
    }
    for path in files {
        let mut wav = Wav::open(&path)?;
        let mut table = LoudnessTable::new(wav.rate);
        let mut live = HopSums::new(wav.rate);
        let (mut full, mut meter, mut frames) = (0.0, 0.0, 0);
        wav.blocks(|l, r| {
            let start = Instant::now();
            table.run(l, r);
            let middle = Instant::now();
            live.run(l, r, |hop| {
                std::hint::black_box(hop);
            });
            full += (middle - start).as_secs_f64();
            meter += middle.elapsed().as_secs_f64();
            frames += l.len();
        })?;
        let mix = table.measured();
        println!(
            "{path}: {:.1} s, {:.2} LUFS, {:.2} dBTP, range {:.1} LU, input {:+.1} dB",
            mix.seconds,
            mix.lufs,
            mix.true_peak,
            mix.range,
            table.input_db()
        );
        let ns = |seconds: f64| seconds * 1e9 / frames as f64;
        println!(
            "  measuring costs {:.1} ns a frame, the meter {:.1}",
            ns(full),
            ns(meter)
        );
        for target_lufs in &targets {
            let target = Target {
                target_lufs: *target_lufs,
                ..base
            };
            let start = Instant::now();
            let solved = table.solve(&target);
            let took = start.elapsed().as_secs_f64() * 1e3;

            let mut effect = Effect::new(EffectKind::Loudness);
            effect.set("ceiling_db", target.ceiling_db);
            effect.set("release_ms", target.release_ms);
            effect.set("gain_db", solved.gain_db);
            let mut insert = effect.build(wav.rate, BLOCK);
            let mut after = LoudnessTable::new(wav.rate);
            let (mut cost, mut most) = (0.0, 0.0f32);
            let mut over = f32::MIN;
            wav.blocks(|l, r| {
                let start = Instant::now();
                insert.process(l, r);
                cost += start.elapsed().as_secs_f64();
                most = most.max(insert.reduction_db());
                over = l.iter().chain(&*r).fold(over, |m, x| m.max(x.abs()));
                after.run(l, r);
            })?;
            let got = after.measured();
            println!(
                "  {target_lufs} LUFS: gain {:+.2} dB (found in {took:.1} ms), limiter {:.1} dB{}; \
                 {:.2} LUFS foretold, {:.2} came out ({:+.3}); {:.3} dBTP, samples {:.3} dB; \
                 at most {most:.1} dB taken; {:.1} ns a frame",
                solved.gain_db,
                solved.reduction_db,
                if solved.limited { ", its most" } else { "" },
                solved.lufs,
                got.lufs,
                got.lufs - solved.lufs,
                got.true_peak,
                20.0 * over.log10(),
                ns(cost),
            );
        }
    }
    Ok(())
}
