//! The filter, the saturation and the bitcrusher: the classic sound to the bit, what
//! the newer settings promise, and that nothing gets stuck.

use cubed_dsp::biquad::{Biquad, CascadedBiquad, FilterType};
use cubed_dsp::graph::{ModulationSource, ModulationTransformation, ModulationType};
use cubed_dsp::nodes::{Bitcrusher, FilterCollection, FilterResponse, FilterSlope, Saturation};
use cubed_dsp::traits::{AudioNode, Inputs, Outputs, PortId, StereoEffect};
use std::f32::consts::{PI, TAU};

#[cfg(feature = "native-host")]
#[allow(dead_code)]
mod common;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

const TYPES: [FilterType; 9] = [
    FilterType::LowPass,
    FilterType::HighPass,
    FilterType::BandPass,
    FilterType::Notch,
    FilterType::Peaking,
    FilterType::LowShelf,
    FilterType::HighShelf,
    FilterType::Ladder,
    FilterType::Comb,
];

/// What reaches the filter's inputs; an empty one is not connected.
#[derive(Default)]
struct Wires {
    audio: Vec<f32>,
    cutoff: Vec<f32>,
    resonance: Vec<f32>,
    pitch: Vec<f32>,
}

fn play(filter: &mut FilterCollection, wires: &Wires) -> Vec<f32> {
    let mut out = vec![0.0; wires.audio.len()];
    for (k, out) in out.chunks_mut(BLOCK).enumerate() {
        let at = k * BLOCK;
        let frames = out.len();
        let sources: Vec<(PortId, [ModulationSource<'_>; 1])> = [
            (PortId::AudioInput0, &wires.audio),
            (PortId::CutoffMod, &wires.cutoff),
            (PortId::ResonanceMod, &wires.resonance),
            (PortId::GlobalFrequency, &wires.pitch),
        ]
        .into_iter()
        .filter(|(_, signal)| !signal.is_empty())
        .map(|(port, signal)| {
            let source = ModulationSource {
                buffer: &signal[at..at + frames],
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            };
            (port, [source])
        })
        .collect();
        let mut inputs = Inputs::new();
        for (port, source) in &sources {
            inputs.insert(*port, &source[..]);
        }
        let mut outputs = Outputs::new();
        outputs.insert(PortId::AudioOutput0, out);
        filter.process(&inputs, &mut outputs, frames);
    }
    out
}

fn sine(hz: f32, level: f32, frames: usize, rate: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| level * (std::f64::consts::TAU * hz as f64 * i as f64 / rate as f64).sin() as f32)
        .collect()
}

fn impulse(frames: usize) -> Vec<f32> {
    let mut x = vec![0.0; frames];
    x[0] = 0.5;
    x
}

/// Level and phase of a frequency, through a Hann window.
fn partial(x: &[f32], hz: f64, rate: f32) -> (f64, f64) {
    let (mut re, mut im, mut sum) = (0.0f64, 0.0f64, 0.0f64);
    let turn = std::f64::consts::TAU;
    for (i, s) in x.iter().enumerate() {
        let window = 0.5 - 0.5 * (turn * i as f64 / x.len() as f64).cos();
        let angle = turn * hz * i as f64 / rate as f64;
        re += window * *s as f64 * angle.cos();
        im -= window * *s as f64 * angle.sin();
        sum += window;
    }
    (2.0 * re.hypot(im) / sum, im.atan2(re))
}

fn level_db(x: &[f32], hz: f32, rate: f32) -> f64 {
    20.0 * partial(x, hz as f64, rate).0.max(1e-9).log10()
}

/// How many cents a tone near `hz` is off it, by how fast its phase runs away.
fn cents_off(x: &[f32], hz: f32, rate: f32) -> f64 {
    let turn = std::f64::consts::TAU;
    let window = 4_096.min(x.len() / 2);
    let hop = 32;
    let mut run = 0.0;
    let steps = (x.len() - window) / hop;
    let mut before = partial(&x[..window], hz as f64, rate).1;
    for k in 1..=steps {
        let from = k * hop;
        let phase = partial(&x[from..from + window], hz as f64, rate).1;
        let expected = turn * hz as f64 * hop as f64 / rate as f64;
        let moved = phase - before - expected;
        run += moved - turn * (moved / turn).round();
        before = phase;
    }
    let off = run / (steps * hop) as f64 / turn * rate as f64;
    1200.0 * (1.0 + off / hz as f64).log2()
}

fn exact(filter_type: FilterType, slope: FilterSlope, rate: f32) -> FilterCollection {
    let mut filter = FilterCollection::new(rate);
    filter.set_filter_type(filter_type);
    filter.set_filter_slope(slope);
    filter.set_response(FilterResponse::Exact);
    filter.set_gain_db(0.0);
    filter
}

// ---------------------------------------------------------------------------
// The classic response

/// The classic filter a sample at a time, as it was first written.
struct Plain {
    filter_type: FilterType,
    slope: FilterSlope,
    rate: f32,
    cutoff: f32,
    resonance: f32,
    gain_db: f32,
    tracking: f32,
    comb_hz: f32,
    damping: f32,

    smooth: (f32, f32),
    single: Biquad,
    pair: CascadedBiquad,
    stages: [f32; 4],
    fed_back: f32,
    line: Vec<f32>,
    at: usize,
    damped: f32,
    dc: (f32, f32),
}

impl Plain {
    fn new(filter_type: FilterType, slope: FilterSlope, rate: f32) -> Plain {
        Plain {
            filter_type,
            slope,
            rate,
            cutoff: 3_000.0,
            resonance: 0.6,
            gain_db: 6.0,
            tracking: 0.4,
            comb_hz: 330.0,
            damping: 0.3,
            smooth: (3_000.0, 0.6),
            single: Biquad::new(filter_type, rate, 100.0, 1.0, 0.0),
            pair: CascadedBiquad::new_with_gain_split(filter_type, rate, 100.0, 1.0, 0.0, 0.0),
            stages: [0.0; 4],
            fed_back: 0.0,
            line: vec![0.0; 9_608],
            at: 0,
            damped: 0.0,
            dc: (0.0, 0.0),
        }
    }

    fn twin(&self) -> FilterCollection {
        let mut filter = FilterCollection::new(self.rate);
        filter.set_filter_type(self.filter_type);
        filter.set_filter_slope(self.slope);
        filter.set_params(self.cutoff, self.resonance);
        filter.set_gain_db(self.gain_db);
        filter.set_keyboard_tracking_sensitivity(self.tracking);
        filter.set_comb_target_frequency(self.comb_hz);
        filter.set_comb_dampening(self.damping);
        AudioNode::reset(&mut filter);
        filter
    }

    fn play(&mut self, wires: &Wires) -> Vec<f32> {
        let gain = 10f32.powf(self.gain_db / 20.0);
        let highest = self.rate * 0.49;
        (0..wires.audio.len())
            .map(|i| {
                let ratio = 440.0f32.max(10.0) / 440.0 * (wires.pitch[i].max(10.0) / 440.0);
                let track = ((1.0 - self.tracking) + ratio * self.tracking).max(0.0);
                let cutoff = ((self.cutoff + wires.cutoff[i]) * track).clamp(10.0, highest);
                let resonance = (self.resonance + wires.resonance[i]).clamp(0.0, 1.0);
                let follow = |held: f32, to: f32| held * (1.0 - 0.02) + to * 0.02;
                self.smooth = (
                    follow(self.smooth.0, cutoff).clamp(10.0, highest),
                    follow(self.smooth.1, resonance).clamp(0.0, 1.0),
                );
                let x = wires.audio[i];
                let y = match self.filter_type {
                    FilterType::Ladder => self.ladder(x),
                    FilterType::Comb => self.comb(x, (self.comb_hz * track).clamp(10.0, highest)),
                    _ => self.biquads(x),
                };
                y * gain
            })
            .collect()
    }

    fn biquads(&mut self, x: f32) -> f32 {
        let (cutoff, resonance) = self.smooth;
        let q = 0.5 + resonance.powf(1.7) * 11.5;
        let far = |a: f32, b: f32| (a - b).abs() > 1e-4;
        if self.slope == FilterSlope::Db12 {
            let held = &mut self.single;
            if far(held.frequency, cutoff) || far(held.q, q) || far(held.gain_db, self.gain_db) {
                (held.frequency, held.q, held.gain_db) = (cutoff, q, self.gain_db);
                held.update_coefficients();
            }
            return held.process(x);
        }
        let q = q.sqrt().max(0.501);
        let CascadedBiquad { first, second } = &mut self.pair;
        if far(first.frequency, cutoff) || far(first.q, q) || far(second.gain_db, self.gain_db) {
            (first.frequency, first.q, first.gain_db) = (cutoff, q, 0.0);
            (second.frequency, second.q, second.gain_db) = (cutoff, q, self.gain_db);
            first.update_coefficients();
            second.update_coefficients();
        }
        second.process(first.process(x))
    }

    fn ladder(&mut self, x: f32) -> f32 {
        let g = (PI * self.smooth.0 / self.rate).tan();
        let k = self.smooth.1.powf(1.8) * 4.0;
        let mut v = (x * (1.0 + 0.5 * k * 0.5) - k * self.fed_back).clamp(-2.0, 2.0);
        for s in &mut self.stages {
            v = (*s + g * v) * (1.0 / (1.0 + g));
            *s = 2.0 * v - *s;
        }
        // tanh from a table of 1024 between -6 and 6.
        let step = (6.0f32 - -6.0) / 1023.0;
        let entry = |i: usize| (-6.0 + i as f32 * step).tanh();
        let at = ((v * 1.2).clamp(-6.0, 6.0) - -6.0) * (1.0 / 12.0) * 1023.0;
        let index = (at as usize).min(1022);
        let part = at - index as f32;
        self.fed_back = entry(index).mul_add(1.0 - part, entry(index + 1) * part);
        v
    }

    fn comb(&mut self, x: f32, hz: f32) -> f32 {
        let (resonance, size) = (self.smooth.1.min(0.995), self.line.len());
        let delay = (self.rate / hz).max(2.0);
        let part = delay - delay.floor();
        let read = |back: usize| self.line[(self.at + size - back) % size];
        let (near, far) = (read(delay as usize), read(delay as usize + 1));
        let delayed = near.mul_add(1.0 - part, far * part);
        self.damped = self.damped * self.damping + delayed * (1.0 - self.damping);
        let y = x + self.damped * resonance;
        self.line[self.at] = y;
        self.at = (self.at + 1) % size;
        self.dc = (y, y - self.dc.0 + 0.995 * self.dc.1);
        self.dc.1
    }
}

/// Every type and slope with everything moving, and the tail down to nothing.
#[test]
fn the_classic_response_is_the_plain_filter_to_the_bit() {
    let frames = 60 * BLOCK;
    let mut seed = 0x2545_f491u32;
    let mut noise = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    for filter_type in TYPES {
        for slope in [FilterSlope::Db12, FilterSlope::Db24] {
            for rate in [48_000.0, 96_000.0] {
                let slow = |hz: f32, i: usize| (TAU * hz * i as f32 / rate).sin();
                let wires = Wires {
                    audio: (0..frames)
                        .map(|i| if i < frames / 2 { 0.8 * noise() } else { 0.0 })
                        .collect(),
                    cutoff: (0..frames)
                        .map(|i| 2_900.0 * slow(9.0, i) + 90.0 * noise())
                        .collect(),
                    resonance: (0..frames).map(|i| 0.5 * slow(5.0, i)).collect(),
                    pitch: (0..frames).map(|i| 330.0 + 200.0 * slow(3.0, i)).collect(),
                };
                let mut plain = Plain::new(filter_type, slope, rate);
                let fast = play(&mut plain.twin(), &wires);
                let slow = plain.play(&wires);
                let differ = (0..frames).find(|&i| fast[i].to_bits() != slow[i].to_bits());
                assert_eq!(differ, None, "{filter_type:?} {slope:?} at {rate}");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The exact response

#[test]
fn a_peak_and_a_shelf_have_the_gain_asked_for() {
    for (filter_type, inside, outside) in [
        (FilterType::Peaking, 1_000.0, 40.0),
        (FilterType::LowShelf, 40.0, 16_000.0),
        (FilterType::HighShelf, 16_000.0, 40.0),
    ] {
        for slope in [FilterSlope::Db12, FilterSlope::Db24] {
            for asked in [-12.0, 6.0, 12.0] {
                let level = |hz: f32| {
                    let mut filter = exact(filter_type, slope, RATE);
                    filter.set_params(1_000.0, 0.2);
                    filter.set_gain_db(asked);
                    let out = play(
                        &mut filter,
                        &Wires {
                            audio: sine(hz, 0.01, 9_600, RATE),
                            ..Wires::default()
                        },
                    );
                    level_db(&out[4_800..], hz, RATE) + 40.0
                };
                let (inside, outside) = (level(inside), level(outside));
                assert!(
                    (inside - asked as f64).abs() < 0.2 && outside.abs() < 0.2,
                    "{filter_type:?} {slope:?}: {inside:.2} dB for {asked}, {outside:.2} outside"
                );
            }
        }
    }
}

/// The ladder at full resonance as a tone.
fn whistle(cutoff: f32, rate: f32, oversampling: u32, set: impl Fn(&mut Wires)) -> Vec<f32> {
    let mut filter = exact(FilterType::Ladder, FilterSlope::Db24, rate);
    filter.set_params(cutoff, 1.0);
    filter.set_oversampling(oversampling);
    let mut wires = Wires {
        audio: impulse((0.4 * rate) as usize),
        ..Wires::default()
    };
    set(&mut wires);
    filter.set_keyboard_tracking_sensitivity(if wires.pitch.is_empty() { 0.0 } else { 1.0 });
    let out = play(&mut filter, &wires);
    // Once it has settled.
    out[(0.25 * rate) as usize..].to_vec()
}

#[test]
fn the_ladder_rings_at_its_cutoff_at_any_rate() {
    for rate in [48_000.0, 96_000.0] {
        for oversampling in [1, 2] {
            for cutoff in [220.0, 2_000.0, 9_000.0] {
                let tone = whistle(cutoff, rate, oversampling, |_| ());
                let off = cents_off(&tone, cutoff, rate);
                let level = level_db(&tone, cutoff, rate);
                assert!(
                    off.abs() < 3.0 && (-4.0..0.0).contains(&level),
                    "{cutoff} Hz at {rate} x{oversampling}: {off:.1} cents, {level:.1} dB"
                );
            }
        }
    }
}

/// A cutoff that moves at twice its own frequency pumps energy into a filter that
/// is not made for it.
#[test]
fn a_cutoff_modulated_at_audio_rate_does_not_blow_up() {
    for filter_type in TYPES {
        for slope in [FilterSlope::Db12, FilterSlope::Db24] {
            for (hz, octaves) in [(50.0, 3.0), (500.0, 2.0), (2_000.0, 1.0), (7_000.0, 3.0)] {
                let mut filter = exact(filter_type, slope, RATE);
                filter.set_params(1_000.0, 0.7);
                filter.set_comb_target_frequency(440.0);
                let wires = Wires {
                    audio: sine(220.0, 0.5, 24_000, RATE),
                    cutoff: sine(hz, octaves, 24_000, RATE),
                    ..Wires::default()
                };
                let out = play(&mut filter, &wires);
                let peak = out.iter().fold(0.0f32, |a, b| a.max(b.abs()));
                assert!(peak < 4.0, "{filter_type:?} {slope:?} at {hz} Hz: {peak:e}");
            }
        }
    }
}

/// A ladder that is wide open holds more than it lets out: that must not come out
/// when the cutoff drops.
#[test]
fn a_ladder_that_shuts_at_once_does_not_burst() {
    for resonance in [0.5, 0.9, 1.0] {
        for hz in [400.0, 3_000.0, 11_000.0] {
            let mut filter = exact(FilterType::Ladder, FilterSlope::Db24, RATE);
            filter.set_params(8_000.0, resonance);
            let flip = |x: f32| if x < 0.0 { -3.0 } else { 3.0 };
            let wires = Wires {
                audio: sine(220.0, 0.5, 48_000, RATE),
                cutoff: sine(hz, 1.0, 48_000, RATE).into_iter().map(flip).collect(),
                ..Wires::default()
            };
            let out = play(&mut filter, &wires);
            let peak = out.iter().fold(0.0f32, |a, b| a.max(b.abs()));
            assert!(peak < 3.5, "resonance {resonance} at {hz} Hz: {peak}");
        }
    }
}

/// A notch at 60 Hz is a notch: single precision is enough where the classic
/// filter's is not.
#[test]
fn a_low_cutoff_is_as_exact_as_a_high_one() {
    for cutoff in [60.0, 1_000.0] {
        let mut filter = exact(FilterType::Notch, FilterSlope::Db12, RATE);
        filter.set_params(cutoff, 0.5);
        let wires = Wires {
            audio: sine(cutoff, 0.5, 96_000, RATE),
            ..Wires::default()
        };
        let out = play(&mut filter, &wires);
        let left = level_db(&out[48_000..], cutoff, RATE);
        assert!(left < -90.0, "{cutoff} Hz: {left:.0} dB are left");
    }
}

#[test]
fn a_new_gain_of_a_peak_glides_in() {
    let mut filter = exact(FilterType::Peaking, FilterSlope::Db12, RATE);
    filter.set_params(220.0, 0.2);
    let wires = Wires {
        audio: sine(220.0, 0.2, 20 * BLOCK, RATE),
        ..Wires::default()
    };
    let steepest = |x: &[f32]| {
        x.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max)
    };
    play(&mut filter, &wires);
    filter.set_gain_db(6.0);
    let during = steepest(&play(&mut filter, &wires)[..4 * BLOCK]);
    let after = steepest(&play(&mut filter, &wires)[10 * BLOCK..]);
    assert!(during < 1.3 * after, "{during} {after}");
}

#[test]
fn the_ladder_has_the_slope_it_is_set_to() {
    for (slope, wanted) in [(FilterSlope::Db12, 12.0), (FilterSlope::Db24, 24.0)] {
        let level = |hz: f32| {
            let mut filter = exact(FilterType::Ladder, slope, RATE);
            filter.set_params(250.0, 0.0);
            let wires = Wires {
                audio: sine(hz, 0.5, 9_600, RATE),
                ..Wires::default()
            };
            level_db(&play(&mut filter, &wires)[4_800..], hz, RATE)
        };
        let fall = level(2_000.0) - level(4_000.0);
        assert!(
            (fall - wanted).abs() < 1.0,
            "{slope:?}: {fall:.1} dB an octave"
        );
    }
}

#[test]
fn cutoff_modulation_is_in_octaves_and_tracking_follows_the_note() {
    for octaves in [-2.0f32, -1.0, 0.5, 2.0] {
        let wanted = 880.0 * 2f32.powf(octaves);
        let bent = whistle(880.0, RATE, 1, |w| w.cutoff = vec![octaves; w.audio.len()]);
        let note = 440.0 * 2f32.powf(octaves);
        let tracked = whistle(880.0, RATE, 1, |w| w.pitch = vec![note; w.audio.len()]);
        for (what, tone) in [("modulated", bent), ("tracked", tracked)] {
            let off = cents_off(&tone, wanted, RATE);
            assert!(off.abs() < 3.0, "{what} by {octaves}: {off:.1} cents");
        }
    }
}

#[test]
fn a_comb_is_in_tune_whatever_its_damping() {
    for pitch in [110.0, 440.0, 880.0] {
        for damping in [0.0, 0.3, 0.6] {
            let mut filter = exact(FilterType::Comb, FilterSlope::Db24, RATE);
            filter.set_params(1_000.0, 1.0);
            filter.set_comb_target_frequency(pitch);
            filter.set_comb_dampening(damping);
            let out = play(
                &mut filter,
                &Wires {
                    audio: impulse(9_600),
                    ..Wires::default()
                },
            );
            let off = cents_off(&out[600..9_000], pitch, RATE);
            assert!(off.abs() < 3.0, "{pitch} Hz damped {damping}: {off:.1}");
        }
    }
}

// ---------------------------------------------------------------------------
// The ladder's drive and its oversampling

/// The level of what is in a sound besides the harmonics of `bin` (of its last
/// `size` frames), against that partial, in dB. The harmonics up to `size / 2`
/// fall on multiples of it.
fn aliasing_db(x: &[f32], bin: usize, size: usize) -> f64 {
    use rustfft::{num_complex::Complex, FftPlanner};
    let x = &x[x.len() - size..];
    let mut spectrum: Vec<Complex<f64>> = x.iter().map(|s| Complex::new(*s as f64, 0.0)).collect();
    FftPlanner::new()
        .plan_fft_forward(size)
        .process(&mut spectrum);
    let loudest = (8..size / 2)
        .filter(|k| k % bin != 0)
        .map(|k| spectrum[k].norm())
        .fold(1e-9, f64::max);
    20.0 * (loudest / spectrum[bin].norm()).log10()
}

const SIZE: usize = 8_192;

fn driven(bin: usize, drive: f32, oversampling: u32) -> Vec<f32> {
    let mut filter = exact(FilterType::Ladder, FilterSlope::Db24, RATE);
    filter.set_params(18_000.0, 0.2);
    filter.set_drive(drive);
    filter.set_oversampling(oversampling);
    let hz = bin as f32 * RATE / SIZE as f32;
    play(
        &mut filter,
        &Wires {
            audio: sine(hz, 0.5, 2 * SIZE, RATE),
            ..Wires::default()
        },
    )
}

#[test]
fn drive_adds_harmonics_at_about_the_same_level() {
    let bin = 35;
    let hz = bin as f32 * RATE / SIZE as f32;
    let third = |x: &[f32]| level_db(&x[SIZE..], 3.0 * hz, RATE) - level_db(&x[SIZE..], hz, RATE);
    let peak = |x: &[f32]| x[SIZE..].iter().fold(0.0f32, |a, b| a.max(b.abs()));
    let clean = driven(bin, 0.0, 1);
    assert!(third(&clean) < -45.0, "clean: {:.1}", third(&clean));
    let mut before = third(&clean);
    for drive in [0.4, 0.7, 1.0] {
        let sound = driven(bin, drive, 1);
        assert!(
            third(&sound) > before + 3.0,
            "{drive}: {:.1}",
            third(&sound)
        );
        assert!((0.8..1.5).contains(&(peak(&sound) / peak(&clean))));
        before = third(&sound);
    }
}

#[test]
fn oversampling_takes_the_aliasing_out_of_a_driven_ladder() {
    let bin = 427; // 2.5 kHz
    let once = aliasing_db(&driven(bin, 1.0, 1), bin, SIZE);
    let twice = aliasing_db(&driven(bin, 1.0, 2), bin, SIZE);
    assert!(twice < -80.0 && twice < once - 30.0, "{once:.0} {twice:.0}");
}

// ---------------------------------------------------------------------------
// Nothing gets stuck

#[test]
fn a_nan_or_an_infinity_is_gone_with_its_block() {
    for filter_type in TYPES {
        for response in [FilterResponse::Classic, FilterResponse::Exact] {
            for oversampling in [1, 2] {
                for poison in [f32::NAN, f32::INFINITY, f32::MAX] {
                    for port in 0..3 {
                        let mut filter = FilterCollection::new(RATE);
                        filter.set_filter_type(filter_type);
                        filter.set_filter_slope(FilterSlope::Db24);
                        filter.set_response(response);
                        filter.set_oversampling(oversampling);
                        filter.set_drive(0.5);
                        filter.set_params(1_000.0, 0.5);
                        let mut wires = Wires {
                            audio: sine(220.0, 0.5, 60 * BLOCK, RATE),
                            cutoff: vec![0.0; 60 * BLOCK],
                            resonance: vec![0.0; 60 * BLOCK],
                            pitch: vec![],
                        };
                        let hit = 3 * BLOCK + 17;
                        match port {
                            0 => wires.audio[hit] = poison,
                            1 => wires.cutoff[hit] = poison,
                            _ => wires.resonance[hit] = poison,
                        }
                        let out = play(&mut filter, &wires);
                        let what = format!("{filter_type:?} {response:?} {poison} at {port}");
                        assert!(out.iter().all(|s| s.is_finite()), "{what}");
                        let late = &out[50 * BLOCK..];
                        let peak = late.iter().fold(0.0f32, |a, b| a.max(b.abs()));
                        assert!((0.001..4.0).contains(&peak), "{what}: {peak}");
                    }
                }
            }
        }
    }
}

/// A tail ends in zeros, not in denormals, which cost many times as much.
#[test]
fn a_tail_ends_in_silence() {
    for filter_type in TYPES {
        for oversampling in [1, 2] {
            let mut filter = exact(filter_type, FilterSlope::Db24, RATE);
            filter.set_params(200.0, 0.5);
            filter.set_oversampling(oversampling);
            let wires = Wires {
                audio: impulse(4 * 48_000),
                ..Wires::default()
            };
            let out = play(&mut filter, &wires);
            assert!(out.iter().all(|s| !s.is_subnormal()), "{filter_type:?}");
            let end = &out[3 * 48_000..];
            assert!(
                end.iter().all(|s| *s == 0.0),
                "{filter_type:?}: {:e}",
                end[0]
            );
        }
    }
}

#[test]
fn settings_out_of_range_are_held_to_it() {
    let extremes = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30, 0.0];
    let audio = sine(220.0, 0.5, 8 * BLOCK, RATE);
    for filter_type in TYPES {
        for response in [FilterResponse::Classic, FilterResponse::Exact] {
            for value in extremes {
                let mut filter = FilterCollection::new(RATE);
                filter.set_filter_type(filter_type);
                filter.set_response(response);
                filter.set_params(value, value);
                filter.set_gain_db(value.min(20.0));
                filter.set_drive(value);
                filter.set_comb_target_frequency(value);
                filter.set_comb_dampening(value);
                filter.set_keyboard_tracking_sensitivity(value);
                let out = play(
                    &mut filter,
                    &Wires {
                        audio: audio.clone(),
                        ..Wires::default()
                    },
                );
                assert!(
                    out.iter().all(|s| s.is_finite() && s.abs() < 1e3),
                    "{filter_type:?} {response:?} {value}"
                );
            }
        }
    }
    let effects: [Box<dyn Fn(f32) -> Box<dyn StereoEffect>>; 2] = [
        Box::new(|value| {
            let mut effect = Saturation::new(value, value);
            effect.set_drive(value);
            effect.set_mix(value);
            Box::new(effect)
        }),
        Box::new(|value| {
            let mut effect = Bitcrusher::new(value as u8, value as usize, value);
            effect.set_mix(value);
            Box::new(effect)
        }),
    ];
    for effect in &effects {
        for value in extremes {
            let (mut left, mut right) = (audio.clone(), audio.clone());
            effect(value).process_stereo(&mut left, &mut right);
            assert!(
                left.iter().all(|s| s.is_finite() && s.abs() < 4.0),
                "{value}"
            );
        }
    }
}

#[test]
fn a_filter_that_is_off_lets_the_sound_through() {
    let mut filter = FilterCollection::new(RATE);
    filter.set_params(200.0, 0.9);
    filter.set_gain_db(24.0);
    filter.set_bypassed(true);
    let audio = sine(3_000.0, 0.5, 4 * BLOCK, RATE);
    let wires = Wires {
        audio: audio.clone(),
        ..Wires::default()
    };
    assert_eq!(play(&mut filter, &wires), audio);
    filter.set_bypassed(false);
    assert_ne!(play(&mut filter, &wires), audio);
}

/// A gain set while a sound plays glides over the next block.
#[test]
fn a_new_gain_does_not_step() {
    let mut filter = FilterCollection::new(RATE);
    filter.set_gain_db(0.0);
    let wires = Wires {
        audio: vec![0.5; 40 * BLOCK],
        ..Wires::default()
    };
    let before = *play(&mut filter, &wires).last().unwrap();
    filter.set_gain_db(12.0);
    let after = play(&mut filter, &wires);
    assert!((after[BLOCK] - before * 3.98).abs() < 0.01);
    let mut held = before;
    for s in &after[..BLOCK] {
        assert!((s - held).abs() < 0.02, "{held} to {s}");
        held = *s;
    }
}

// ---------------------------------------------------------------------------
// Nothing allocates

/// Counts what a thread allocates and frees.
struct Counting;

thread_local! {
    static COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        let _ = COUNT.try_with(|c| c.set(c.get() + 1));
        std::alloc::System.alloc(layout)
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: std::alloc::Layout) {
        let _ = COUNT.try_with(|c| c.set(c.get() + 1));
        std::alloc::System.dealloc(at, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Rendering, and every setting an edit can change between two blocks.
#[test]
fn neither_rendering_nor_an_edit_allocates() {
    let audio = sine(220.0, 0.5, BLOCK, RATE);
    let bend = sine(900.0, 1.0, BLOCK, RATE);
    let mut filter = FilterCollection::new(RATE);
    let mut saturation = Saturation::new(2.0, 0.5);
    let mut crusher = Bitcrusher::new(8, 3, 0.5);
    let source = |buffer| ModulationSource {
        buffer,
        amount: 1.0,
        mod_type: ModulationType::Additive,
        transformation: ModulationTransformation::None,
    };
    let (audio_in, cutoff_in) = ([source(&audio[..])], [source(&bend[..])]);
    let mut inputs = Inputs::new();
    inputs.insert(PortId::AudioInput0, &audio_in[..]);
    inputs.insert(PortId::CutoffMod, &cutoff_in[..]);
    let (mut left, mut right) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);

    let before = COUNT.with(|c| c.get());
    for k in 0..2 * 2 * 2 * 2 * TYPES.len() {
        filter.set_filter_type(TYPES[k / 16]);
        filter.set_filter_slope(match k & 1 {
            0 => FilterSlope::Db12,
            _ => FilterSlope::Db24,
        });
        filter.set_response(FilterResponse::from_code((k >> 1 & 1) as u8));
        filter.set_oversampling(1 + (k as u32 >> 2 & 1));
        filter.set_drive((k >> 3 & 1) as f32 * 0.5);
        filter.set_gain_db(k as f32 * 0.1);
        filter.set_bypassed(k % 5 == 0);
        saturation.set_oversampling(1 + (k as u32 & 1));
        saturation.set_drive(1.0 + k as f32 * 0.02);
        crusher.set_centered(k & 1 == 1);
        for _ in 0..3 {
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut left);
            filter.process(&inputs, &mut outputs, BLOCK);
            drop(outputs);
            saturation.process_stereo(&mut left, &mut right);
            crusher.process_stereo(&mut left, &mut right);
        }
    }
    assert_eq!(COUNT.with(|c| c.get()) - before, 0);
}

// ---------------------------------------------------------------------------
// The effects

fn through(effect: &mut dyn StereoEffect, x: &[f32]) -> Vec<f32> {
    let (mut left, mut right) = (x.to_vec(), x.to_vec());
    for (left, right) in left.chunks_mut(BLOCK).zip(right.chunks_mut(BLOCK)) {
        effect.process_stereo(left, right);
    }
    let same = |(l, r): (&f32, &f32)| l.to_bits() == r.to_bits() || l.is_nan() && r.is_nan();
    assert!(left.iter().zip(&right).all(same), "the sides differ");
    left
}

#[test]
fn an_oversampled_saturation_is_the_same_curve_without_the_aliasing() {
    let bin = 853; // 5 kHz
    let hz = bin as f32 * RATE / SIZE as f32;
    let x = sine(hz, 0.8, 2 * SIZE, RATE);
    for drive in [1.0, 2.0, 4.0] {
        let mut once = Saturation::new(drive, 1.0);
        let mut twice = Saturation::new(drive, 1.0);
        twice.set_oversampling(2);
        let (once, twice) = (through(&mut once, &x), through(&mut twice, &x));
        let (a, b) = (
            aliasing_db(&once, bin, SIZE),
            aliasing_db(&twice, bin, SIZE),
        );
        assert!(b < a - 35.0, "drive {drive}: {a:.0} to {b:.0} dB");
        let level = |x: &[f32]| level_db(&x[SIZE..], hz, RATE);
        assert!((level(&once) - level(&twice)).abs() < 0.05);
    }
}

#[test]
fn an_oversampled_saturation_forgets_a_nan() {
    // The biggest number there is rings out, which takes a moment.
    for (poison, blocks) in [(f32::NAN, 1), (f32::INFINITY, 1), (f32::MAX, 5)] {
        let mut x = sine(220.0, 0.5, 12 * BLOCK, RATE);
        x[BLOCK + 9] = poison;
        let mut effect = Saturation::new(2.0, 0.5);
        effect.set_oversampling(2);
        let out = through(&mut effect, &x);
        let late = &out[(1 + blocks) * BLOCK..];
        assert!(late.iter().all(|s| s.abs() < 1.0), "{poison}");
        assert!(late.iter().any(|s| s.abs() > 0.1), "{poison}");
    }
}

/// The dry sound is held back as the wet one is: no comb filter between them.
#[test]
fn a_mixed_oversampled_saturation_keeps_its_top() {
    for hz in [1_000.0, 9_000.0, 18_000.0] {
        let level = |mix: f32| {
            let mut effect = Saturation::new(0.5, mix);
            effect.set_oversampling(2);
            level_db(
                &through(&mut effect, &sine(hz, 0.01, 9_600, RATE))[4_800..],
                hz,
                RATE,
            )
        };
        let (dry, wet, half) = (level(0.0), level(1.0), level(0.5));
        assert!(
            half > dry.min(wet) - 0.05,
            "{hz}: {dry:.2} {half:.2} {wet:.2}"
        );
        assert!((dry + 40.0).abs() < 0.1, "{hz}: {dry:.2}");
    }
}

#[test]
fn a_crusher_falls_silent_and_wakes_in_step() {
    let tone = sine(220.0, 0.5, 40 * BLOCK, RATE);
    let silence = vec![0.0; 40 * BLOCK];
    for centered in [false, true] {
        let mut crusher = Bitcrusher::new(8, 3, 0.7);
        crusher.set_centered(centered);
        through(&mut crusher, &tone);
        let tail = through(&mut crusher, &silence);
        let memory = crusher.memory_samples().unwrap();
        assert!(
            tail[memory + 2 * BLOCK..].iter().all(|s| *s == 0.0),
            "centered {centered}: {:e}",
            tail.last().unwrap()
        );
        // Nothing but a sound's own end is crushed away: the next one starts as if
        // the crusher had never been shut.
        let again = through(&mut crusher, &tone);
        let mut other = Bitcrusher::new(8, 3, 0.7);
        other.set_centered(centered);
        other.skip(80 * BLOCK);
        let first = tone.iter().position(|s| *s != 0.0).unwrap().max(3);
        assert_eq!(again[first..], through(&mut other, &tone)[first..]);
    }
}

#[test]
fn a_centered_crusher_treats_both_halves_alike_and_adds_nothing_to_silence() {
    for bits in [1, 2, 4, 8, 16, 24] {
        let mut crusher = Bitcrusher::new(bits, 1, 1.0);
        crusher.set_centered(true);
        assert_eq!(through(&mut crusher, &[0.0; 8]), vec![0.0; 8]);
        let x: Vec<f32> = (0..512).map(|i| i as f32 / 400.0).collect();
        let up = through(&mut crusher, &x);
        let down = through(&mut crusher, &x.iter().map(|x| -x).collect::<Vec<_>>());
        let step = 2.0 / 2f32.powi(bits as i32);
        for ((x, up), down) in x.iter().zip(&up).zip(&down) {
            assert_eq!(*up, -*down, "{bits} bits at {x}");
            assert!((up - x.min(1.0)).abs() <= 0.5 * step + 1e-6);
        }
    }
}

// ---------------------------------------------------------------------------
// In a patch

#[cfg(feature = "native-host")]
mod in_a_patch {
    use super::common::{basic_patch, engine_with, play, FILTER, OSCILLATOR};
    use super::{level_db, BLOCK, RATE};
    use cubed_dsp::audio_engine::native::AudioEngine;
    use cubed_dsp::live::{node_key, ParamEdit};
    use cubed_dsp::{catalog, AutomationFrame};
    use serde_json::{json, Value};

    fn with_filter(changes: Value) -> Value {
        let mut patch = basic_patch(1);
        let filter = &mut patch["synthState"]["filters"][FILTER];
        for (key, value) in changes.as_object().unwrap() {
            filter[key] = value.clone();
        }
        patch
    }

    #[test]
    fn a_filter_is_switched_off_by_its_patch() {
        let sound = |changes: Value| play(&mut engine_with(&with_filter(changes)), 220.0, 60, 0);
        let top = |x: &[f32]| level_db(&x[30 * BLOCK..], 220.0 * 20.0, RATE);
        let on = sound(json!({"cutoff": 200, "active": true}));
        let off = sound(json!({"cutoff": 200, "active": false}));
        assert!(top(&off) > top(&on) + 30.0, "{} {}", top(&off), top(&on));

        // A patch that does not say has it on.
        let mut silent = with_filter(json!({"cutoff": 200}));
        let state = silent["synthState"]["filters"][FILTER].as_object_mut();
        state.unwrap().remove("active");
        assert_eq!(play(&mut engine_with(&silent), 220.0, 60, 0), on);
    }

    #[test]
    fn a_patch_from_before_the_new_settings_has_the_classic_ones() {
        let old = basic_patch(1);
        let new = with_filter(json!({"drive": 0, "response": 0, "oversampling": 1}));
        let sound = |patch: &Value| play(&mut engine_with(patch), 220.0, 60, 30);
        assert_eq!(sound(&old), sound(&new));
    }

    /// Every new setting reaches the sound, by a patch and by an edit alike.
    #[test]
    fn the_new_settings_are_heard() {
        let ladder =
            json!({"filter_type": 6, "cutoff": 3000, "resonance": 0.7, "keytracking": 0.5});
        let base = with_filter(ladder);
        let sound = |patch: &Value| play(&mut engine_with(patch), 330.0, 40, 0);
        for (key, value) in [("drive", 0.8), ("response", 1.0), ("oversampling", 2.0)] {
            let mut patch = base.clone();
            patch["synthState"]["filters"][FILTER][key] = match key {
                "drive" => json!(value),
                _ => json!(value as u32),
            };
            let set = sound(&patch);
            assert_ne!(set, sound(&base), "{key}");
            // The same engine by an edit made before it plays.
            let mut engine = engine_with(&base);
            edit(&mut engine, "filter", FILTER, key, value);
            play(&mut engine, 330.0, 0, 40);
            assert_eq!(
                engine.param_value(
                    node_key(FILTER).unwrap(),
                    catalog::node_spec("filter")
                        .unwrap()
                        .param_index(key)
                        .unwrap() as u16,
                ),
                Some(value),
                "{key}"
            );
        }
    }

    fn edit(engine: &mut AudioEngine, kind: &str, id: &str, key: &str, value: f32) {
        let spec = catalog::node_spec(kind).unwrap();
        let param = spec.param_index(key).unwrap() as u16;
        let node = node_key(id).unwrap();
        engine.edit_param(ParamEdit { node, param, value }).unwrap();
    }

    /// The biggest step between two samples, before, while and after an edit is made to
    /// a sine: a click is a bigger one.
    #[test]
    fn edits_of_the_new_settings_do_not_click() {
        let mut worst = Vec::new();
        for (kind, key, from, to) in [
            ("filter", "active", 1.0, 0.0),
            ("filter", "drive", 0.0, 1.0),
            ("filter", "drive", 0.3, 0.5),
            ("filter", "drive", 0.02, 0.0),
            ("filter", "gain", 0.3, 0.8),
            ("filter", "response", 0.0, 1.0),
            ("filter", "oversampling", 1.0, 2.0),
            ("saturation", "drive", 2.0, 4.0),
            ("saturation", "mix", 0.4, 0.6),
            ("saturation", "oversampling", 1.0, 2.0),
            ("bitcrusher", "mix", 0.4, 0.6),
            ("bitcrusher", "quantizer", 0.0, 1.0),
        ] {
            let mut patch = with_filter(json!({"filter_type": 6, "resonance": 0.4}));
            let synth = &mut patch["synthState"];
            synth["compressors"] = json!({"10005": {"id": "10005", "active": false, "thresholdDb": -12, "ratio": 4, "attackMs": 10, "releaseMs": 80, "makeupGainDb": 3, "mix": 0.5}});
            synth["oscillators"][OSCILLATOR]["waveform"] = json!(0);
            let (table, id, mut state) = match kind {
                "saturation" => ("saturations", "10006", json!({"drive": 2.0, "mix": 1.0})),
                "bitcrusher" => (
                    "bitcrushers",
                    "10007",
                    json!({"bits": 16, "downsampleFactor": 1, "mix": 1.0}),
                ),
                _ => ("filters", FILTER, synth["filters"][FILTER].clone()),
            };
            state["id"] = json!(id);
            state["active"] = json!(true);
            state[key] = match key {
                "active" => json!(from != 0.0),
                "drive" | "mix" | "gain" => json!(from),
                _ => json!(from as u32),
            };
            synth[table] = json!({ id: state });
            let mut engine = engine_with(&patch);
            let mut frame = AutomationFrame::with_dimensions(1, 4, BLOCK);
            let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
            let mut last = 0.0;
            let mut step = |engine: &mut AudioEngine, blocks: usize| {
                let mut most = 0.0f32;
                for _ in 0..blocks {
                    frame.set_voice_values(0, 1.0, 220.0, 1.0, 1.0);
                    engine.process_with_frame(&frame, 1.0, &mut l, &mut r);
                    for s in &l {
                        most = most.max((s - last).abs());
                        last = *s;
                    }
                }
                most
            };
            step(&mut engine, 120);
            let before = step(&mut engine, 12);
            edit(&mut engine, kind, id, key, to);
            let during = step(&mut engine, 40);
            step(&mut engine, 80);
            let after = step(&mut engine, 12);
            let ratio = during / before.max(after);
            if !(ratio < 1.6) {
                worst.push(format!("{kind}.{key} {from} to {to}: {ratio:.2}"));
            }
        }
        assert!(worst.is_empty(), "clicks: {worst:#?}");
    }

    #[test]
    fn a_crushed_patch_ends_in_silence() {
        for quantizer in [0, 1] {
            let mut patch = basic_patch(1);
            patch["synthState"]["bitcrushers"] = json!({"10007": {
                "id": "10007", "active": true, "bits": 6, "downsampleFactor": 3, "mix": 0.8,
                "quantizer": quantizer,
            }});
            let out = play(&mut engine_with(&patch), 220.0, 60, 700);
            let end = out[740 * BLOCK..]
                .iter()
                .fold(0.0f32, |a, b| a.max(b.abs()));
            assert!(end < 1e-6, "quantizer {quantizer}: {end:e}");
        }
    }
}
