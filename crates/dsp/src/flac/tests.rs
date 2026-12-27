//! The codec against itself, against the `flac` program where it is installed, and against
//! damaged files.

use super::*;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 32) as usize) % n
    }

    /// From -1 to 1.
    fn wave(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }
}

/// Something like a voice: a buzz of a wandering pitch, breath, and pauses.
fn voice(frames: usize, level: f64, seed: u64) -> Vec<i16> {
    let mut rng = Rng(seed);
    let (mut phase, mut low, mut out) = (0.0f64, 0.0, Vec::new());
    for i in 0..frames {
        let t = i as f64 / 48_000.0;
        phase = (phase + (140.0 + 30.0 * (t * 2.1).sin()) / 48_000.0).fract();
        let on = ((t * 1.3).sin() + 0.4).clamp(0.0, 1.0);
        let source = (0.5 - phase) * on + 0.02 * rng.wave() * (0.1 + on);
        low += 0.15 * (source - low);
        out.push((low * level * 60_000.0).clamp(-32_768.0, 32_767.0) as i16);
    }
    out
}

fn noise(count: usize, seed: u64) -> Vec<i16> {
    let mut rng = Rng(seed);
    (0..count).map(|_| rng.next() as i16).collect()
}

/// Sounds that each ask for something else: `(name, samples, channels)`.
fn sounds() -> Vec<(&'static str, Vec<i16>, u8)> {
    let v = voice(30_000, 0.5, 7);
    let pair = |f: &dyn Fn(usize, i16) -> [i16; 2]| -> Vec<i16> {
        v.iter().enumerate().flat_map(|(i, &x)| f(i, x)).collect()
    };
    let extremes: Vec<i16> = (0..9001)
        .map(|i| if (i / 3) % 2 == 0 { i16::MIN } else { i16::MAX })
        .collect();
    let opposite: Vec<i16> = (0..9000)
        .flat_map(|i| match i / 5 % 2 {
            0 => [i16::MIN, i16::MAX],
            _ => [i16::MAX, i16::MIN],
        })
        .collect();
    let mut out = vec![
        ("voice", v.clone(), 1),
        ("quiet voice", voice(20_000, 0.002, 3), 1),
        ("one side", pair(&|_, x| [x, 0]), 2),
        ("both the same", pair(&|_, x| [x, x]), 2),
        (
            "nearly the same",
            pair(&|i, x| [x, x.wrapping_add((i % 5) as i16)]),
            2,
        ),
        (
            "against each other",
            pair(&|_, x| [x, x.saturating_neg()]),
            2,
        ),
        ("silence", vec![0; 10_000], 1),
        ("silence of two", vec![0; 10_000], 2),
        ("a level", vec![-1234; 4096], 1),
        ("noise", noise(12_345, 5), 1),
        ("noise of two", noise(12_346, 6), 2),
        ("full scale", extremes, 1),
        ("full scale, opposite", opposite, 2),
        ("eight bits", v.iter().map(|x| x & !0xFF).collect(), 1),
        ("a ramp", (0..70_000).map(|i| i as i16).collect(), 1),
        (
            "a click",
            (0..8192)
                .map(|i| if i == 5000 { i16::MIN } else { 0 })
                .collect(),
            1,
        ),
        ("nothing", vec![], 1),
    ];
    for n in [
        1, 2, 3, 4, 5, 15, 16, 17, 47, 48, 49, 4095, 4096, 4097, 8192, 8193,
    ] {
        out.push(("a few", v[9000..9000 + n].to_vec(), 1));
        out.push(("a few of two", noise(2 * n, n as u64), 2));
    }
    out
}

fn same(name: &str, samples: &[i16], channels: u8, rate: u32) -> Vec<u8> {
    let bytes = encode(samples, channels, rate);
    let frames = samples.len() / channels as usize;
    let back = decode(&bytes, frames).unwrap_or_else(|e| panic!("{name} ({frames}): {e}"));
    assert_eq!((back.channels, back.rate), (channels, rate), "{name}");
    assert!(back.samples == samples, "{name} ({frames}) is not the same");
    assert_eq!(back.frames(), frames);
    bytes
}

#[test]
fn what_is_written_is_read_back() {
    for (name, samples, channels) in sounds() {
        let bytes = same(name, &samples, channels, 48_000);
        // Never more than the samples and a little for every block.
        let blocks = samples.len() / 4096 + 1;
        assert!(
            bytes.len() <= 2 * samples.len() + 20 * blocks + 42,
            "{name}"
        );
        assert_eq!(bytes, encode(&samples, channels, 48_000), "{name}");
    }
    for rate in [
        1, 8000, 11_025, 44_100, 47_999, 65_535, 65_536, 96_000, 192_000, 655_350,
    ] {
        same("a rate", &noise(5000, 1), 1, rate);
    }
}

#[test]
fn sound_that_comes_in_parts_gives_the_same_file() {
    let mut rng = Rng(77);
    for (name, samples, channels) in sounds() {
        let whole = encode(&samples, channels, 48_000);
        let each = channels as usize;
        // (Steps of one frame take long: a part of the sounds will do for them.)
        for step in [1, 4095, 4096, 4097, 10_000, 0] {
            let mut encoder = Encoder::new(channels, 48_000, samples.len() / each);
            let mut left = &samples[..];
            while !left.is_empty() {
                // (Samples, not frames, now and then: they are put together again.)
                let count = match step {
                    0 => 1 + rng.below(9000 * each),
                    step => step * each,
                };
                let (now, after) = left.split_at(count.min(left.len()));
                let before = encoder.written().len();
                encoder.add(now);
                left = after;
                assert_eq!(encoder.samples(), samples.len() - left.len());
                // What is written stays, and no block waits that is whole.
                let blocks = encoder.samples() / (4096 * each);
                let written = encoder.written();
                assert!(before <= written.len());
                assert!(blocks == 0 || written.len() > Encoder::HEAD, "{name}");
                assert!(written[Encoder::HEAD..] == whole[Encoder::HEAD..written.len()]);
            }
            assert!(encoder.finish() == whole, "{name} by {step}");
        }
    }
    // Half a frame at the end is none, as in one go.
    let mut encoder = Encoder::new(2, 48_000, 0);
    encoder.add(&[1, 2, 3, 4]);
    encoder.add(&[5]);
    assert_eq!(encoder.finish(), encode(&[1, 2, 3, 4], 2, 48_000));
}

#[test]
fn random_sounds_come_back() {
    let mut rng = Rng(99);
    for round in 0..150 {
        let channels = 1 + rng.below(2) as u8;
        let n = rng.below(9000) * channels as usize;
        let mut samples = vec![0i16; n];
        let mut at = 0;
        while at < n {
            // A stretch of one kind.
            let end = (at + 1 + rng.below(3000)).min(n);
            let level = 1 << rng.below(16);
            let kind = rng.below(5);
            let step = rng.wave() * 0.5;
            for (i, s) in samples[at..end].iter_mut().enumerate() {
                let x = match kind {
                    0 => 0.0,
                    1 => rng.wave(),
                    2 => (i as f64 * step).sin(),
                    3 => (i as f64 * step).sin() + 0.01 * rng.wave(),
                    _ => step * 2.0,
                };
                *s = (x * level as f64) as i16;
            }
            at = end;
        }
        same(&format!("round {round}"), &samples, channels, 44_100);
    }
}

#[test]
fn small_for_what_is_there() {
    let v = voice(480_000, 0.5, 11);
    let size = encode(&v, 1, 48_000).len() as f64 / (2 * v.len()) as f64;
    assert!(size < 0.55, "{size}");
    let both: Vec<i16> = v.iter().flat_map(|&x| [x, x]).collect();
    let twice = encode(&both, 2, 48_000).len() as f64 / (2 * v.len()) as f64;
    assert!(twice < size + 0.01, "{twice}");
    assert!(encode(&vec![0; 480_000], 1, 48_000).len() < 2000);
}

#[test]
fn the_checksums_are_those_of_the_format() {
    assert_eq!(bits::crc8(b"123456789"), 0xF4);
    assert_eq!(bits::crc16(b"123456789"), 0xFEE8);
    let hex = |samples: &[i16]| -> String {
        let sum = md5::Md5::new().finish(samples);
        sum.iter().map(|b| format!("{b:02x}")).collect()
    };
    assert_eq!(hex(&[]), "d41d8cd98f00b204e9800998ecf8427e");
    // "abcdefghijklmnopqrstuvwxyz"
    let text: Vec<i16> = (0..13).map(|i| 0x6261 + i * 0x0202).collect();
    assert_eq!(hex(&text), "c3fcd3d76192e4007dfb496cca67e13b");
}

#[test]
fn a_damaged_file_is_an_error_and_no_more() {
    let mut rng = Rng(4242);
    for (name, samples, channels) in sounds() {
        if samples.len() > 40_000 || samples.is_empty() {
            continue;
        }
        let frames = samples.len() / channels as usize;
        let good = encode(&samples, channels, 48_000);
        for _ in 0..60 {
            let mut bytes = good.clone();
            // (The 16 bytes of the MD5 and the sizes and the rate before it are not checked.)
            let at = 42 + rng.below(bytes.len() - 42);
            bytes[at] ^= 1 << rng.below(8);
            assert!(decode(&bytes, frames).is_err(), "{name}: {at}");
            let mut cut = good.clone();
            cut.truncate(rng.below(good.len()));
            assert!(decode(&cut, frames).is_err(), "{name}");
        }
        assert!(decode(&good, frames - 1).is_err(), "{name}");
        // Anything at all.
        for _ in 0..60 {
            let mut bytes = good.clone();
            for _ in 0..1 + rng.below(8) {
                let at = rng.below(bytes.len().min(200));
                bytes[at] = rng.next() as u8;
            }
            if let Ok(sound) = decode(&bytes, 50_000) {
                assert!(sound.frames() <= 50_000);
            }
        }
    }
    for text in [
        &b""[..],
        b"fLaC",
        b"RIFF",
        b"fLaC\x80\0\0\0",
        b"fLaC\x80\0\0\x22",
    ] {
        assert!(decode(text, 100).is_err());
    }
}

/// Frames whose checksums are right and whose content is random: what the checksums would keep
/// from the reader of the samples.
#[test]
fn random_frames_do_not_break_the_reader() {
    let mut rng = Rng(77);
    let head = |channels: u8| {
        let mut file = encode(&vec![0; channels as usize], channels, 48_000);
        file.truncate(42);
        // The length is not known.
        file[21] &= 0xF0;
        file[22..26].fill(0);
        file
    };
    let mut read = 0;
    for round in 0..40_000 {
        let channels = 1 + (round % 2) as u8;
        let pair = if channels == 1 {
            0
        } else {
            [1, 8, 9, 10][rng.below(4)]
        };
        let mut frame = vec![0xFF, 0xF8, 0x60, pair << 4 | 8, 0, rng.below(80) as u8];
        frame.push(bits::crc8(&frame));
        let kinds = [0, 2, 16, 18, 20, 22, 24, 64, 66, 80, 90, 126, 17, 3, 5];
        frame.push(kinds[rng.below(kinds.len())]);
        for _ in 0..rng.below(400) {
            let sparse = rng.next() as u8 & rng.next() as u8;
            frame.push(if round % 3 == 0 {
                sparse
            } else {
                rng.next() as u8
            });
        }
        // Where the frame ends is only known when it is read: a sum behind every byte would
        // do, so the first that fits is tried.
        let mut file = head(channels);
        let from = file.len();
        for end in (8..frame.len()).step_by(1 + frame.len() / 12) {
            file.truncate(from);
            file.extend(&frame[..end]);
            file.extend(bits::crc16(&frame[..end]).to_be_bytes());
            read += decode(&file, 1000).is_ok() as usize;
        }
    }
    assert!(read > 20, "{read}");
}

// ------------------------------------------------------------- the `flac` program

/// A new folder that goes away with this.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("cubed-flac-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn flac(args: &[&str], files: &[&Path]) {
    let out = Command::new("flac")
        .arg("-s")
        .args(args)
        .args(files)
        .output();
    let out = out.unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "flac {args:?} {files:?}: {said}");
}

fn there_is_flac() -> bool {
    let there = Command::new("flac").arg("--version").output().is_ok();
    if !there {
        eprintln!("the flac program is not installed: not compared with it");
    }
    there
}

fn raw(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

#[test]
fn the_flac_program_reads_what_is_written() {
    if !there_is_flac() {
        return;
    }
    let folder = Folder::new("ours");
    for (i, (name, samples, channels)) in sounds().into_iter().enumerate() {
        if samples.is_empty() {
            continue;
        }
        let file = folder.0.join(format!("{i}.flac"));
        let back = folder.0.join(format!("{i}.raw"));
        std::fs::write(&file, encode(&samples, channels, 48_000)).unwrap();
        // (`-w`: a warning is an error too, the checksum of all samples among them.)
        flac(&["-t", "-w"], &[&file]);
        let form = [
            "-d",
            "-f",
            "--force-raw-format",
            "--endian=little",
            "--sign=signed",
            "-o",
        ];
        flac(&form, &[&back, &file]);
        assert!(std::fs::read(&back).unwrap() == raw(&samples), "{name}");
    }
}

#[test]
fn what_the_flac_program_writes_is_read() {
    if !there_is_flac() {
        return;
    }
    let folder = Folder::new("theirs");
    let settings: [&[&str]; 14] = [
        &["-0"],
        &["-3"],
        &["-5"],
        &["-8"],
        &["-8", "-e", "-p"],
        &["--lax", "-l", "32", "-b", "4608", "-r", "15"],
        &["--lax", "-l", "20", "-q", "15", "-b", "65535"],
        &["-l", "0", "-b", "192"],
        &["-b", "1000", "-m"],
        &["-b", "576", "-M", "-l", "6"],
        &["-b", "16", "-l", "0"],
        &["--no-seektable", "--no-padding", "-r", "0"],
        &["-T", "TITLE=x", "-S", "10x"],
        &["--disable-fixed-subframes", "--disable-constant-subframes"],
    ];
    for (i, (name, samples, channels)) in sounds().into_iter().enumerate() {
        let source = folder.0.join(format!("{i}.raw"));
        std::fs::write(&source, raw(&samples)).unwrap();
        let count = format!("--channels={channels}");
        for setting in settings {
            if samples.is_empty() || (samples.len() < 5000 && setting.len() == 2 && i % 3 != 0) {
                continue;
            }
            let file = folder.0.join(format!("{i}.flac"));
            let form = [
                "-f",
                "--force-raw-format",
                "--endian=little",
                "--sign=signed",
                "--bps=16",
                "--sample-rate=44100",
                &count,
            ];
            let args: Vec<&str> = form.iter().chain(setting).copied().chain(["-o"]).collect();
            flac(&args, &[&file, &source]);
            let bytes = std::fs::read(&file).unwrap();
            let sound = decode(&bytes, samples.len()).unwrap_or_else(|e| {
                panic!("{name} {setting:?}: {e}");
            });
            assert_eq!((sound.channels, sound.rate), (channels, 44_100));
            assert!(sound.samples == samples, "{name} {setting:?}");
        }
    }
}
