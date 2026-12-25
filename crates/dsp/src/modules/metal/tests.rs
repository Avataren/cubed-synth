use rustfft::{num_complex::Complex32, FftPlanner};

use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::modules;
use crate::seed::with_deterministic;

const BLOCK: usize = 128;
const RATE: f32 = 48_000.0;

/// Strokes on a piece of metal with `settings` ("key=value ...") at gain 1.
struct Take<'a> {
    settings: &'a str,
    seconds: f32,
    rate: f32,
    note: f32,
    /// When, how hard, and how long the gate is open, in seconds.
    hits: &'a [(f32, f32, f32)],
    /// A longer or a shorter decay that is set after a tenth of a second.
    then: Option<f32>,
}

const TAKE: Take<'static> = Take {
    settings: "",
    seconds: 1.0,
    rate: RATE,
    note: 440.0,
    hits: &[(0.0, 1.0, 0.1)],
    then: None,
};

impl Take<'_> {
    /// Left and right.
    fn play(&self) -> [Vec<f32>; 2] {
        let mut node = with_deterministic(1, || modules::build("metal", self.rate, BLOCK).unwrap());
        let module = node.as_module().unwrap();
        for word in format!("gain=1 {}", self.settings).split_whitespace() {
            let (key, value) = word.split_once('=').unwrap();
            let index = module.spec().param_index(key);
            let index = index.unwrap_or_else(|| panic!("no {key}"));
            module.set_param(index, value.parse().unwrap());
        }
        let frame = |seconds: f32| (seconds * self.rate) as usize;
        let frames = frame(self.seconds).next_multiple_of(BLOCK);
        let (mut gate, mut velocity) = (vec![0.0f32; frames], vec![1.0f32; frames]);
        for (at, force, length) in self.hits {
            let (on, off) = (frame(*at), frame(at + length).min(frames));
            velocity[on..].fill(*force);
            gate[on.saturating_sub(1)] = 0.0;
            gate[on..off].fill(1.0);
        }
        let note = vec![self.note; BLOCK];
        let mut out = [vec![0.0; frames], vec![0.0; frames]];
        let [left, right] = &mut out;
        for at in (0..frames).step_by(BLOCK) {
            if let Some(decay) = self.then.filter(|_| at >= frame(0.1)) {
                node.as_module().unwrap().set_param(DECAY, decay);
            }
            let block = at..at + BLOCK;
            let gate = [source(&gate[block.clone()])];
            let velocity = [source(&velocity[block.clone()])];
            let note = [source(&note)];
            let mut inputs = Inputs::new();
            inputs.insert(PortId::CombinedGate, &gate);
            inputs.insert(PortId::GlobalVelocity, &velocity);
            inputs.insert(PortId::GlobalFrequency, &note);
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut left[block.clone()]);
            outputs.insert(PortId::AudioOutput1, &mut right[block]);
            node.process(&inputs, &mut outputs, BLOCK);
        }
        out
    }

    fn left(&self) -> Vec<f32> {
        let [left, _] = self.play();
        left
    }
}

fn source(buffer: &[f32]) -> ModulationSource<'_> {
    ModulationSource {
        buffer,
        amount: 1.0,
        mod_type: ModulationType::Additive,
        transformation: ModulationTransformation::None,
    }
}

fn db(power: f32) -> f32 {
    10.0 * (power + 1e-20).log10()
}

fn level(x: &[f32]) -> f32 {
    db(x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32)
}

/// Seconds `from..to` of a sound at [`RATE`].
fn part(x: &[f32], from: f32, to: f32) -> &[f32] {
    &x[(from * RATE) as usize..(to * RATE) as usize]
}

/// The power of each bin of a Hann-windowed piece, and a bin's width in Hz.
fn spectrum(x: &[f32]) -> (Vec<f32>, f32) {
    let n = x.len().next_power_of_two();
    let mut bins = vec![Complex32::default(); n];
    let step = std::f32::consts::TAU / x.len() as f32;
    for (i, x) in x.iter().enumerate() {
        bins[i].re = x * (0.5 - 0.5 * (step * (i as f32 + 0.5)).cos());
    }
    FftPlanner::new().plan_fft_forward(n).process(&mut bins);
    let power = bins[..n / 2].iter().map(|c| c.norm_sqr() + 1e-20);
    (power.collect(), RATE / n as f32)
}

/// What a piece of sound has between two frequencies, in dB.
fn band(x: &[f32], low: f32, high: f32) -> f32 {
    let (power, bin) = spectrum(x);
    db(power[(low / bin) as usize..(high / bin) as usize]
        .iter()
        .sum())
}

/// The middle of the power, in Hz.
fn centre(x: &[f32]) -> f32 {
    let (power, bin) = spectrum(x);
    let all: f32 = power.iter().sum();
    let weighed = power.iter().enumerate().map(|(i, p)| i as f32 * bin * p);
    weighed.sum::<f32>() / all
}

fn alike(a: &[f32], b: &[f32]) -> f32 {
    let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()
}

#[test]
fn a_plate_keeps_its_lines_from_stroke_to_stroke_and_they_stand_still() {
    // The hit, the wash and the next hit: the same fine lines. Noise has others each time.
    let x = Take {
        settings: "kind=2 decay=6 variation=0.4",
        seconds: 2.4,
        hits: &[(0.0, 1.0, 0.1), (1.2, 1.0, 0.1)],
        ..TAKE
    }
    .left();
    let lines = |from: f32| {
        let (power, bin) = spectrum(part(&x, from, from + 0.3));
        let levels = &power[(2_000.0 / bin) as usize..(9_000.0 / bin) as usize];
        let levels: Vec<f32> = levels.iter().map(|p| db(*p)).collect();
        // (Against what is around them.)
        let near = |i: usize| {
            let around = &levels[i.saturating_sub(40)..(i + 40).min(levels.len())];
            around.iter().sum::<f32>() / around.len() as f32
        };
        (0..levels.len())
            .map(|i| levels[i] - near(i))
            .collect::<Vec<f32>>()
    };
    let (early, late, next) = (lines(0.15), lines(0.6), lines(1.35));
    assert!(alike(&early, &late) > 0.4, "{}", alike(&early, &late));
    assert!(alike(&early, &next) > 0.4, "{}", alike(&early, &next));
    let waves = alike(part(&x, 0.05, 0.3), part(&x, 1.25, 1.5));
    assert!(
        waves.abs() < 0.5,
        "two strokes are the same wave, by {waves}"
    );
}

#[test]
fn the_highs_die_first_and_the_decay_is_what_it_says() {
    let x = Take {
        settings: "kind=2 decay=2 bloom=0 stick=0",
        seconds: 1.5,
        ..TAKE
    }
    .left();
    let lost = |low: f32, high: f32| {
        band(part(&x, 0.1, 0.3), low, high) - band(part(&x, 0.9, 1.1), low, high)
    };
    let (middle, high) = (lost(700.0, 1_400.0), lost(8_000.0, 14_000.0));
    // 60 dB in two seconds are 24 in 0.8.
    assert!((middle - 24.0).abs() < 6.0, "{middle} dB at 1 kHz");
    assert!(high > middle + 8.0, "{high} dB above 8 kHz, {middle} at 1");
}

#[test]
fn a_soft_stroke_is_quieter_and_darker_on_every_piece() {
    for kind in 0..KINDS {
        let settings = format!("kind={kind} decay=1 vel_tone=0.6");
        let stroke = |velocity: f32| {
            Take {
                settings: &settings,
                seconds: 0.4,
                hits: &[(0.0, velocity, 0.1)],
                ..TAKE
            }
            .left()
        };
        let (soft, hard) = (stroke(0.3), stroke(1.0));
        let louder = level(&hard) - level(&soft);
        assert!((10.0..30.0).contains(&louder), "{kind}: {louder} dB");
        assert!(centre(&hard) > 1.05 * centre(&soft), "{kind}");
    }
}

#[test]
fn equal_strokes_are_equally_loud() {
    let hits: Vec<_> = (0..12).map(|i| (0.3 * i as f32, 0.8, 0.1)).collect();
    for kind in 0..KINDS {
        let settings = format!("kind={kind} decay=0.3 variation=0.4");
        let x = Take {
            settings: &settings,
            seconds: 3.6,
            hits: &hits,
            ..TAKE
        }
        .left();
        let levels: Vec<f32> = hits
            .iter()
            .map(|(at, ..)| level(part(&x, *at, at + 0.2)))
            .collect();
        let (low, high) = levels.iter().fold((0.0f32, -200.0f32), |(low, high), l| {
            (low.min(*l), high.max(*l))
        });
        assert!(high - low < 4.0, "{kind}: from {low} to {high} dB");
    }
}

#[test]
fn a_swell_is_loudest_at_its_end() {
    let x = Take {
        settings: "kind=2 swell=1 decay=0.2 stick=0 variation=0",
        seconds: 1.6,
        ..TAKE
    }
    .left();
    let [early, late, end, after] =
        [(0.1, 0.3), (0.7, 0.8), (0.9, 1.0), (1.3, 1.5)].map(|(a, b)| level(part(&x, a, b)));
    assert!(late > early + 8.0 && end > late, "{early} {late} {end}");
    assert!(after < end - 30.0, "{after} after {end}");
}

#[test]
fn a_swell_does_not_lift_what_rings_from_before() {
    let settings = "kind=0 swell=0.05 decay=0.5 stick=0";
    let hits: Vec<_> = (0..12).map(|i| (0.08 * i as f32, 1.0, 0.05)).collect();
    let peak = |hits| {
        let take = Take {
            settings,
            hits,
            ..TAKE
        };
        take.left().iter().fold(0.0f32, |m, x| m.max(x.abs()))
    };
    let (one, many) = (peak(&hits[..1]), peak(&hits));
    assert!(many < 2.0 * one, "{one} alone, {many} in a row");
}

#[test]
fn a_piece_that_tracks_the_key_has_its_lowest_tone_there() {
    for (kind, note) in [(5, 300.0), (6, 700.0), (10, 1_200.0)] {
        let settings = format!("kind={kind} keytrack=1 decay=2 strike=0 stick=0");
        let x = Take {
            settings: &settings,
            note,
            ..TAKE
        }
        .left();
        let (power, bin) = spectrum(&x);
        let near = &power[(0.7 * note / bin) as usize..(1.3 * note / bin) as usize];
        let i = (0..near.len())
            .max_by(|a, b| near[*a].total_cmp(&near[*b]))
            .unwrap();
        let hz = 0.7 * note + i as f32 * bin;
        assert!((hz / note - 1.0).abs() < 0.02, "{kind}: {hz} Hz for {note}");
    }
}

#[test]
fn a_hand_stops_it() {
    let take = |settings| Take {
        settings,
        seconds: 1.0,
        hits: &[(0.0, 1.0, 0.3)],
        ..TAKE
    };
    let ringing = take("kind=2 decay=5").left();
    let stopped = take("kind=2 decay=5 play=1 damp_time=0.1").left();
    let late = |x: &[f32]| level(part(x, 0.5, 0.8));
    assert!(late(&stopped) < late(&ringing) - 40.0);
}

#[test]
fn a_longer_decay_turned_up_while_it_rings_lets_nothing_grow() {
    for kind in 0..KINDS {
        let x = Take {
            settings: &format!("kind={kind} decay=0.3 damping=0.6"),
            seconds: 2.0,
            then: Some(20.0),
            ..TAKE
        }
        .left();
        let [first, last] = [(0.1, 0.3), (1.7, 1.9)].map(|(a, b)| level(part(&x, a, b)));
        assert!(last < first, "{kind}: {last} dB after {first}");
    }
}

#[test]
fn every_piece_at_any_rate_and_size_is_sound_and_ends() {
    for rate in [8_000.0, 11_025.0, 22_050.0, 44_100.0, 96_000.0, 192_000.0] {
        for kind in 0..KINDS {
            for (size, note) in [(0.4, 12_000.0), (1.0, 440.0), (2.5, 8.0)] {
                let settings =
                    format!("kind={kind} size={size} keytrack=1 decay=0.05 sizzle=1 hold=0.02");
                let [left, right] = Take {
                    settings: &settings,
                    rate,
                    note,
                    ..TAKE
                }
                .play();
                let peak = left.iter().chain(&right).fold(0.0f32, |m, x| {
                    assert!(x.is_finite());
                    m.max(x.abs())
                });
                let what = format!("{settings} at {rate} Hz, note {note}");
                assert!(peak < 8.0, "{what}: {peak}");
                let end = &left[left.len() - 256..];
                assert!(end.iter().all(|x| *x == 0.0), "{what} goes on");
            }
        }
    }
}

#[test]
fn a_piece_is_as_loud_at_every_rate() {
    for kind in 0..KINDS {
        // (What a lower rate cannot carry is not missed: no band above 16 kHz.)
        let settings = format!("kind={kind} decay=1 brightness=0.3 stick=0 variation=0");
        let [a, b, c] = [44_100.0, 48_000.0, 96_000.0].map(|rate| {
            let take = Take {
                settings: &settings,
                rate,
                ..TAKE
            };
            level(&take.left())
        });
        assert!(
            (a - b).abs() < 2.5 && (c - b).abs() < 2.5,
            "{kind}: {a} {b} {c} dB"
        );
    }
}

#[test]
fn a_punch_is_an_outburst_and_the_ring_after_it_is_the_same() {
    let take = |punch: f32, hits: &'static [(f32, f32, f32)]| {
        Take {
            settings: &format!("kind=2 decay=3 stick=0 variation=0 punch={punch}"),
            seconds: 1.6,
            hits,
            ..TAKE
        }
        .left()
    };
    let level = |x: &[f32], from: f32, to: f32| band(part(x, from, to), 200.0, 12_000.0);
    let once: &[_] = &[(0.0, 1.0, 0.1)];
    let (plain, hard) = (take(0.0, once), take(1.0, once));
    let first = level(&hard, 0.0, 0.03) - level(&plain, 0.0, 0.03);
    assert!((5.0..16.0).contains(&first), "{first} dB more at first");
    let after = level(&hard, 0.4, 1.4) - level(&plain, 0.4, 1.4);
    assert!(after.abs() < 1.5, "{after} dB more once it rings");
    // What is struck softly while it rings loudly goes on ringing.
    let (soft, alone) = (take(1.0, &[(0.0, 1.0, 0.1), (0.5, 0.15, 0.1)]), hard);
    let hushed = level(&soft, 0.8, 1.4) - level(&alone, 0.8, 1.4);
    assert!(hushed > -1.5, "a tap takes {hushed} dB of the ring");
}
