//! The node as a synth plays it.

use std::f64::consts::TAU;

use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::modules::steps::song::Song;

const RATE: f32 = 48_000.0;

/// What is played: at each frame it is told of, a key (Hz and velocity) or none.
struct Rig {
    node: OplVoice,
    song: Song,
    block: usize,
    at: usize,
    hz: f32,
    velocity: f32,
    down: bool,
}

/// Two operators of which only the second is heard: a sine that stands.
const SINE: &str = "op1_level=0 op2_sustain=15 op2_release=15 velocity=0";

impl Rig {
    fn at_rate(rate: f32, settings: &str) -> Rig {
        let mut rig = Rig {
            node: OplVoice::new(&Context {
                sample_rate: rate,
                block_size: 128,
                seed: 3,
            }),
            song: Song::new(rate, 120.0),
            block: 128,
            at: 0,
            hz: 220.0,
            velocity: 1.0,
            down: false,
        };
        rig.set(settings);
        rig
    }

    fn new(settings: &str) -> Rig {
        Rig::at_rate(RATE, &format!("gain=1 {settings}"))
    }

    fn set(&mut self, settings: &str) {
        for word in settings.split_whitespace() {
            let (key, value) = word.split_once('=').unwrap();
            let index = OplVoice::SPEC.param_index(key).expect(key);
            let value: f32 = value.parse().unwrap();
            assert_eq!(PARAMS[index].sanitize(value), value, "{key}");
            self.node.set_param(index, value);
        }
    }

    fn on(&mut self, note: f32) -> &mut Rig {
        self.hz = hz(note);
        self.down = true;
        self
    }

    fn off(&mut self) -> &mut Rig {
        self.down = false;
        self
    }

    fn frames(&mut self, frames: usize) -> [Vec<f32>; 2] {
        let mut out = [Vec::new(), Vec::new()];
        while out[0].len() < frames {
            let n = self.block.min(frames - out[0].len());
            self.node.note(&Note {
                frequency: &[],
                key: None,
                count: 0,
                beat: self.song.beat(self.at, n),
                touch: Default::default(),
                phrase: Default::default(),
            });
            let ports = [
                (PortId::GlobalFrequency, self.hz),
                (PortId::CombinedGate, self.down as u8 as f32),
                (PortId::GlobalVelocity, self.velocity),
            ];
            let buffers = ports.map(|(port, value)| (port, vec![value; n]));
            let sources = buffers.each_ref().map(|(port, buffer)| {
                let source = ModulationSource {
                    buffer: buffer.as_slice(),
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                };
                (*port, [source])
            });
            let mut inputs = Inputs::new();
            for (port, source) in &sources {
                inputs.insert(*port, source);
            }
            let mut sides = [vec![0.0; n], vec![0.0; n]];
            let mut outputs = Outputs::new();
            let [l, r] = &mut sides;
            outputs.insert(PortId::AudioOutput0, l);
            outputs.insert(PortId::AudioOutput1, r);
            self.node.render(&inputs, &mut outputs, n);
            self.at += n;
            for (all, side) in out.iter_mut().zip(sides) {
                all.extend(side);
            }
        }
        out
    }

    /// The left side for so many seconds.
    fn play(&mut self, seconds: f64) -> Vec<f32> {
        let [left, _] = self.frames((seconds * self.song.rate as f64).round() as usize);
        left
    }
}

fn hz(note: f32) -> f32 {
    440.0 * ((note - 69.0) / 12.0).exp2()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, s| m.max(s.abs()))
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

/// How far the tone in `x` is from `hz`, in cents: by how its phase moves from the first half to the
/// second.
fn cents(x: &[f32], hz: f64, rate: f64) -> f64 {
    let half = x.len() / 2;
    let turn = |x: &[f32], from: usize| {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let w = 0.5 - 0.5 * (TAU * i as f64 / x.len() as f64).cos();
            let at = TAU * hz * (from + i) as f64 / rate;
            re += w * *v as f64 * at.cos();
            im -= w * *v as f64 * at.sin();
        }
        im.atan2(re) / TAU
    };
    let mut moved = turn(&x[half..2 * half], half) - turn(&x[..half], 0);
    moved -= moved.round();
    1200.0 * (1.0 + moved * rate / half as f64 / hz).log2()
}

/// Every key the chip reaches, its first periods and held, at the rates there are.
#[test]
fn it_is_in_tune_from_the_first_period_on() {
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        let mut worst = (0.0f64, 0.0f64);
        for note in 12..=114 {
            let mut rig = Rig::at_rate(rate, SINE);
            let x = rig.on(note as f32).play(0.7);
            let hz = hz(note as f32) as f64;
            // Eight periods from the start (after the filter's delay), and a third of a second later.
            let first = ((8.0 / hz * rate as f64) as usize).max(400);
            let start = cents(&x[16..16 + first], hz, rate as f64);
            let held = cents(&x[x.len() - x.len() / 2..], hz, rate as f64);
            println!("{rate} {note}: {start:.2} {held:.2}");
            worst = (worst.0.max(start.abs()), worst.1.max(held.abs()));
        }
        println!("{rate}: {worst:?} cents at the most");
        assert!(worst.0 < 4.0 && worst.1 < 2.7, "{rate}: {worst:?} cents");
    }
}

#[test]
fn a_note_ends_and_costs_nothing_then() {
    for settings in [
        SINE,
        "",
        "mode=1 connection=1 connection2=1",
        "mode=2 second_semi=7 pan=1 pan2=2",
        "drum=1",
        "drum=2",
        "drum=3",
        "drum=4",
        "drum=5",
        "chip=1",
        // No release at all.
        "op2_release=0",
        "op2_attack=0 op2_release=0",
        "op2_level=0 op2_release=0",
    ] {
        let mut rig = Rig::new(settings);
        rig.on(60.0).play(0.3);
        assert!(rig.node.keeps_sounding() || settings.contains("attack=0"));
        let x = rig.off().play(4.0);
        assert!(!rig.node.keeps_sounding(), "{settings} hangs");
        let end = x.iter().rposition(|x| *x != 0.0).unwrap_or(0);
        println!("{settings}: {} ms", end * 1000 / RATE as usize);
        // It is not cut off.
        assert!(x[end].abs() < 1e-4, "{settings}: {}", x[end]);
    }
    // One that does not hold is over under the key.
    let mut rig = Rig::new("op2_hold=0 op2_decay=8 op2_sustain=8 op2_release=8");
    let x = rig.on(60.0).play(2.0);
    assert!(peak(&x) > 0.3 && !rig.node.keeps_sounding());
    assert_eq!(peak(&rig.off().play(0.1)), 0.0);
    assert!(peak(&rig.on(60.0).play(0.1)) > 0.3, "and struck again");
}
