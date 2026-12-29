//! What the tests of the struck and shaken things have in common: one key, and measures of
//! what it gave.

use super::{Context, ModuleNode, VoiceModule, VoiceNode};
use crate::breath::Breath;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::traits::{AudioNode, Inputs, Outputs, PortId};

const BLOCK: usize = 128;

pub struct Rig<M: VoiceModule> {
    node: VoiceNode<M>,
    rate: f32,
    velocity: f32,
    breath: Breath,
    /// The note that is played.
    pub hz: f32,
}

impl<M: VoiceModule> Rig<M> {
    pub fn new(rate: f32, settings: &[(&str, f32)]) -> Self {
        let ctx = Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed: 7,
        };
        let mut rig = Rig {
            node: VoiceNode::new(&ctx),
            rate,
            velocity: 1.0,
            breath: Breath::default(),
            hz: 220.0,
        };
        for (key, value) in settings {
            rig.set(key, *value);
        }
        rig
    }

    pub fn set(&mut self, key: &str, value: f32) {
        let index = M::SPEC.params.iter().position(|p| p.key == key);
        ModuleNode::set_param(&mut self.node, index.expect("a setting"), value);
    }

    /// The next `seconds` of the left side, the key down or not.
    fn play(&mut self, gate: f32, seconds: f32) -> Vec<f32> {
        let mut out = Vec::new();
        while out.len() < (seconds * self.rate) as usize {
            let (hz, gate, velocity) = ([self.hz; BLOCK], [gate; BLOCK], [self.velocity; BLOCK]);
            let source = |buffer| {
                [ModulationSource {
                    buffer,
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                }]
            };
            let sources = [
                (PortId::GlobalFrequency, source(&hz[..])),
                (PortId::CombinedGate, source(&gate[..])),
                (PortId::GlobalVelocity, source(&velocity[..])),
            ];
            let mut inputs = Inputs::new();
            for (port, source) in &sources {
                inputs.insert(*port, source);
            }
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            {
                let mut outputs = Outputs::new();
                outputs.insert(PortId::AudioOutput0, &mut left);
                outputs.insert(PortId::AudioOutput1, &mut right);
                self.node.process(&inputs, &mut outputs, BLOCK);
            }
            out.extend_from_slice(&left);
        }
        out
    }

    /// The next `seconds` with the key still down.
    pub fn hold(&mut self, seconds: f32) -> Vec<f32> {
        self.play(1.0, seconds)
    }

    /// How far the breath is down from now on, in dB.
    pub fn breathe(&mut self, down: f32) {
        (self.breath.from, self.breath.to) = (down, down);
        self.node.breathe(&self.breath);
    }

    /// Goes on to a note of this velocity under the same breath.
    pub fn join(&mut self, velocity: f32) {
        self.velocity = velocity;
        self.breath.joined += 1;
        self.node.breathe(&self.breath);
    }

    /// What is still heard with the key up.
    pub fn rest(&mut self, seconds: f32) -> Vec<f32> {
        self.play(0.0, seconds)
    }

    /// Whether the voice may be given to another note.
    pub fn is_done(&mut self) -> bool {
        !self.node.module().keeps_sounding()
    }

    /// One blow, from its first frame on.
    pub fn blow(&mut self, velocity: f32, seconds: f32) -> Vec<f32> {
        self.play(0.0, 0.01);
        self.velocity = velocity;
        self.play(1.0, seconds)
    }
}

pub fn energy(x: &[f32]) -> f32 {
    x.iter().map(|x| x * x).sum()
}

pub fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |most, x| most.max(x.abs()))
}

/// How many dB `a` has over `b`.
pub fn over(a: f32, b: f32) -> f32 {
    10.0 * (a / b.max(1e-20)).log10()
}

/// The middle of the spectrum in Hz: the root of the energy of the slope over that of the wave.
pub fn center(x: &[f32], rate: f32) -> f32 {
    let slope: f32 = x.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum();
    rate * (slope / energy(x).max(1e-20)).sqrt() / std::f32::consts::TAU
}

/// The energy of the part of `x` around `hz`, under a Hann window over all of it.
pub fn part(x: &[f32], hz: f32, rate: f32) -> f32 {
    use std::f64::consts::TAU;
    let (turn, whole) = (TAU * hz as f64 / rate as f64, x.len() as f64);
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (i, x) in x.iter().enumerate() {
        let i = i as f64;
        let x = *x as f64 * (1.0 - (TAU * (i + 0.5) / whole).cos());
        re += x * (turn * i).cos();
        im += x * (turn * i).sin();
    }
    ((re * re + im * im) / whole) as f32
}
