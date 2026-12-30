//! What effects make of the loudness of a sound: `loudness` does what the table of a song
//! foretold (the loudness, the ceiling and the work of its limiter), and a compressor that makes
//! up for itself leaves a track as loud as it was.

use cubed_mixer::effects::{Effect, EffectKind};
use cubed_mixer::loudness::{LoudnessTable, Target};

const RATE: f32 = 48_000.0;
const SECONDS: usize = 12;

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as i32 as f32 / 2_147_483_648.0
    }
}

/// Three pieces with little in common: drums over a bass, chords that swell, a thin line with
/// rests.
fn songs() -> Vec<(&'static str, [Vec<f32>; 2])> {
    let song = |play: &mut dyn FnMut(f32) -> [f32; 2]| -> [Vec<f32>; 2] {
        let frames = SECONDS * RATE as usize;
        let sound: Vec<[f32; 2]> = (0..frames).map(|i| play(i as f32 / RATE)).collect();
        [0, 1].map(|side| sound.iter().map(|x| x[side]).collect())
    };
    let wave = |hz: f32, t: f32| (std::f32::consts::TAU * (hz * t).fract()).sin();
    let mut hiss = Noise(1);
    let drums = song(&mut |t| {
        let (kick, snare) = (t % 0.5, (t + 0.25) % 0.5);
        let low = 0.5 * (-kick * 18.0).exp() * wave(55.0 + 60.0 * (-kick * 40.0).exp(), kick);
        let high = 0.4 * (-snare * 25.0).exp() * hiss.next();
        let bass = 0.2 * wave(82.4, t) + 0.08 * wave(164.8, t);
        [low + high + bass, low + 0.7 * high + bass]
    });
    let chords = song(&mut |t| {
        let swell = 0.03 + 0.05 * (1.0 - (t / 3.0).fract());
        let of = |detune: f32| {
            let notes = [220.0, 277.2, 329.6, 440.0];
            notes.map(|hz| wave(hz * detune, t)).iter().sum::<f32>() * swell
        };
        [of(1.0), of(1.003)]
    });
    let mut breath = Noise(7);
    let line = song(&mut |t| {
        let note = t % 1.5;
        let on = if note < 1.0 { (-note * 3.0).exp() } else { 0.0 };
        let x = on * (0.25 * wave(880.0, t) + 0.02 * breath.next());
        [x, 0.6 * x]
    });
    vec![("drums", drums), ("chords", chords), ("a line", line)]
}

#[test]
fn what_the_table_foretells_comes_out() {
    let mut limited = 0;
    for (name, [left, right]) in songs() {
        let mut table = LoudnessTable::new(RATE);
        table.run(&left, &right);
        for target_lufs in [-16.0, -12.0, -9.0, -6.0] {
            let target = Target {
                target_lufs,
                ..Target::default()
            };
            let solved = table.solve(&target);
            let mut effect = Effect::new(EffectKind::Loudness);
            assert!(effect.set("gain_db", solved.gain_db));
            assert!(effect.set("ceiling_db", target.ceiling_db));
            assert!(effect.set("release_ms", target.release_ms));
            let mut insert = effect.build(RATE, 128);
            let mut after = LoudnessTable::new(RATE);
            let mut most = 0.0f32;
            for (l, r) in left.chunks(128).zip(right.chunks(128)) {
                let (mut l, mut r) = (l.to_vec(), r.to_vec());
                insert.process(&mut l, &mut r);
                most = most.max(insert.reduction_db());
                after.run(&l, &r);
            }
            let got = after.measured();
            println!(
                "{name}, {target_lufs}: foretold {:.2} LUFS {:.2} dBTP, came {:.2} LUFS {:.2} dBTP, \
                 {:.1} dB taken ({most:.1} at most){}",
                solved.lufs,
                solved.true_peak,
                got.lufs,
                got.true_peak,
                solved.reduction_db,
                if solved.limited { ", limited" } else { "" },
            );
            assert!((got.lufs - solved.lufs).abs() < 0.15, "{name}: {got:?}");
            assert!((got.true_peak - solved.true_peak).abs() < 0.1, "{name}");
            assert!(got.true_peak <= target.ceiling_db + 0.05, "{name}");
            if solved.limited {
                limited += 1;
                assert!(solved.lufs < target_lufs - 0.01);
                assert!((solved.reduction_db - target.most_db).abs() < 0.05);
            } else {
                assert!((solved.lufs - target_lufs).abs() < 0.01, "{name}");
            }
        }
    }
    assert!(limited > 0, "no song came to the most the limiter may take");
}

/// The gain that brings a track to the level a chain is made for: nineteen of twenty of its
/// peaks in 10 ms, as far as they are over -60 dB, are under -8 dB.
fn nominal(track: &[Vec<f32>; 2]) -> f32 {
    let mut peaks: Vec<f32> = track[0]
        .chunks(480)
        .zip(track[1].chunks(480))
        .map(|(l, r)| l.iter().chain(r).fold(0.0f32, |m, x| m.max(x.abs())))
        .filter(|peak| *peak > 1e-3)
        .collect();
    peaks.sort_by(f32::total_cmp);
    10f32.powf(-8.0 / 20.0) / peaks[peaks.len() * 95 / 100]
}

#[test]
fn a_compressor_makes_up_for_itself() {
    let mut worst = (0.0f32, String::new());
    for (name, mut track) in songs() {
        let gain = nominal(&track);
        track.iter_mut().flatten().for_each(|x| *x *= gain);
        let loudness = |sides: [&[f32]; 2]| {
            let mut table = LoudnessTable::new(RATE);
            table.run(sides[0], sides[1]);
            table.measured().lufs
        };
        let before = loudness([&track[0], &track[1]]);
        for (threshold, ratio, attack, release) in [
            (-14.0, 2.0, 30.0, 150.0),
            (-16.0, 3.0, 8.0, 120.0),
            (-18.0, 4.0, 10.0, 120.0),
            (-20.0, 3.0, 5.0, 80.0),
            (-22.0, 2.0, 20.0, 200.0),
            (-24.0, 2.5, 10.0, 100.0),
            (-26.0, 6.0, 10.0, 120.0),
        ] {
            let mut effect = Effect::new(EffectKind::Compressor);
            for (key, value) in [
                ("threshold_db", threshold),
                ("ratio", ratio),
                ("attack_ms", attack),
                ("release_ms", release),
                ("mode", 1.0),
                ("auto_gain", 1.0),
            ] {
                assert!(effect.set(key, value));
            }
            let mut insert = effect.build(RATE, 128);
            let mut out = track.clone();
            let [left, right] = &mut out;
            for (l, r) in left.chunks_mut(128).zip(right.chunks_mut(128)) {
                insert.process(l, r);
            }
            let change = loudness([&out[0], &out[1]]) - before;
            println!("{name}, {threshold} dB, {ratio}, {attack} ms, {release} ms: {change:+.2} LU");
            if change.abs() > worst.0.abs() {
                worst = (change, format!("{name}, {threshold} dB, {ratio}"));
            }
        }
    }
    println!("at most {:+.2} LU: {}", worst.0, worst.1);
    assert!(worst.0.abs() < 1.0, "{} LU: {}", worst.0, worst.1);
}
