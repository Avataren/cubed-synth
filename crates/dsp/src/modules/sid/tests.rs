//! The whole node: notes at their pitch, their beginnings and ends, and what the settings do.

use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};

/// A key that goes down: when (seconds), until when, its frequency and velocity. One that begins
/// while another is held takes over its voice and strikes again.
pub(super) type Key = (f32, f32, f32, f32);

pub(super) struct Rig {
    pub node: SidVoice,
    pub rate: f32,
    pub block: usize,
    pub clock: usize,
    /// Wires to its inputs: the port and what it carries at a moment.
    pub wires: Vec<(PortId, fn(f32) -> f32)>,
}

impl Rig {
    pub fn new(rate: f32, settings: &str) -> Rig {
        Rig::with(rate, 128, 3, settings)
    }

    pub fn with(rate: f32, block: usize, seed: u64, settings: &str) -> Rig {
        let ctx = Context {
            sample_rate: rate,
            block_size: block,
            seed,
        };
        let mut rig = Rig {
            node: SidVoice::new(&ctx),
            rate,
            block,
            clock: 0,
            wires: Vec::new(),
        };
        rig.set("gain=1 velocity=0");
        rig.set(settings);
        rig
    }

    pub fn set(&mut self, settings: &str) {
        for word in settings.split_whitespace() {
            let (key, value) = word.split_once('=').unwrap();
            let index = SidVoice::SPEC.params.iter().position(|p| p.key == key);
            let value = value.parse().unwrap();
            self.node.set_param(index.expect(key), value);
        }
    }

    pub fn play(&mut self, seconds: f32, keys: &[Key]) -> Vec<f32> {
        let mut out = Vec::new();
        for _ in 0..(seconds * self.rate / self.block as f32).ceil() as usize {
            let at = |i: usize| (self.clock + i) as f32 / self.rate;
            let of = |i: usize| {
                let begun = keys.iter().rev().find(|k| k.0 <= at(i));
                begun.copied().unwrap_or((0.0, 0.0, 220.0, 1.0))
            };
            let frames = 0..self.block;
            let hz: Vec<f32> = frames.clone().map(|i| of(i).2).collect();
            let velocity: Vec<f32> = frames.clone().map(|i| of(i).3).collect();
            // (A key that takes over opens the gate with a value of its own.)
            let gate: Vec<f32> = (frames.clone())
                .map(|i| {
                    let begun = keys.iter().filter(|k| k.0 <= at(i)).count();
                    let down = keys[..begun].last().is_some_and(|k| at(i) < k.1);
                    let first = begun > 0 && at(i) - keys[begun - 1].0 < 1.0 / self.rate;
                    f32::from(down && !(first && begun > 1 && keys[begun - 2].1 > at(i)))
                })
                .collect();
            let wires: Vec<(PortId, Vec<f32>)> = (self.wires.iter())
                .map(|(port, wire)| (*port, frames.clone().map(|i| wire(at(i))).collect()))
                .collect();
            let source = |buffer| {
                [ModulationSource {
                    buffer,
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                }]
            };
            let (hz, velocity, gate) = (source(&hz), source(&velocity), source(&gate));
            let wires: Vec<_> = (wires.iter())
                .map(|(port, buffer)| (*port, source(buffer)))
                .collect();
            let mut inputs = Inputs::new();
            inputs.insert(PortId::GlobalFrequency, &hz);
            inputs.insert(PortId::GlobalVelocity, &velocity);
            inputs.insert(PortId::CombinedGate, &gate);
            for (port, wire) in &wires {
                inputs.insert(*port, wire);
            }
            let from = out.len();
            out.resize(from + self.block, 0.0);
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut out[from..]);
            self.node.render(&inputs, &mut outputs, self.block);
            self.clock += self.block;
        }
        out
    }
}

pub(super) fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
}

pub(super) fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

pub(super) fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |peak, x| peak.max(x.abs()))
}

/// The frequency of a wave that goes up through its middle once a period: between the first and the
/// last time it does.
pub(super) fn hz(x: &[f32], rate: f32) -> f64 {
    let (low, high) = (x.iter()).fold((f32::MAX, f32::MIN), |(l, h), x| (l.min(*x), h.max(*x)));
    let middle = 0.5 * (low + high);
    let ups: Vec<f64> = (1..x.len())
        .filter(|i| x[i - 1] < middle && x[*i] >= middle)
        .map(|i| i as f64 - f64::from((x[i] - middle) / (x[i] - x[i - 1])))
        .collect();
    let periods = ups.len().max(2) - 1;
    f64::from(rate) * periods as f64 / (ups[ups.len() - 1] - ups[0])
}

pub(super) fn cents(is: f64, meant: f64) -> f64 {
    1200.0 * (is / meant).log2()
}

fn key_hz(midi: i32) -> f64 {
    440.0 * (f64::from(midi - 69) / 12.0).exp2()
}

/// A plain triangle that is there at once and stays.
pub(super) const TRIANGLE: &str = "w1_wave=17 attack=0 sustain=15 release=0";

/// Every key has its pitch, from its first frame on and held, on both chips; above the chip's
/// highest note, 3849 Hz, that of an octave lower.
#[test]
fn the_pitch_is_the_keys() {
    let rate = 48_000.0;
    let mut worst = [0.0f64; 2];
    for chip in 0..6 {
        for midi in (21..=108).step_by(if chip < 2 { 1 } else { 12 }) {
            let mut rig = Rig::new(rate, &format!("{TRIANGLE} chip={chip}"));
            let meant = key_hz(midi);
            let keys = [(0.0, 9.0, meant as f32, 1.0)];
            let meant = if midi > 106 { meant / 2.0 } else { meant };
            let mut x = rig.play(0.001, &keys);
            let first = rig.node.core.written(0);
            x.extend(rig.play(1.0, &keys));
            assert_eq!(
                first,
                rig.node.core.written(0),
                "{midi}: the register moved"
            );
            // The first five periods: beside themselves half a period earlier, for they lie on
            // what is left of the note's beginning.
            let period = f64::from(rate) / meant;
            let half = (period / 2.0) as usize;
            let start: Vec<f32> = (half..(5.5 * period) as usize + 2)
                .map(|i| x[i] - x[i - half])
                .collect();
            let held = &x[(0.2 * rate) as usize..];
            // The register has steps of 0.0587 Hz: 1.8 cents at the lowest key.
            let steps = cents(meant + 0.03, meant);
            for (i, (x, most)) in [(held, 0.5), (&start[..], 12.0)].into_iter().enumerate() {
                let off = cents(hz(x, rate), meant).abs();
                assert!(
                    off < steps + most,
                    "chip {chip}, key {midi}, {i}: {off} cents"
                );
                worst[i] = worst[i].max(off - steps);
            }
        }
    }
    println!("beside the register's step at most {worst:.2?} cents, held and at the start");
}
