//! What a player adds to a note, as control signals: a vibrato that waits, opens
//! and is never quite even; a value of the note's own; the key, in octaves; a slow
//! wandering, as of an instrument that is not quite in tune with itself.
//!
//! It is what an envelope into an LFO does, less the machine: singers and string
//! players start a vibrato late, widen it over some cycles, gather a little speed
//! while they do, and vary its rate by about a twentieth and its width by a tenth
//! from cycle to cycle and from note to note. `human` scales all of that.
//!
//! The pitch comes from [`VoiceModule::note`]. A `GlobalFrequency` input would
//! close a loop as soon as the vibrato moves the voice's pitch, and a graph with a
//! loop is silent.

use super::combine::log2;
use super::kit::{self, sin_cycle, Edge, Gate, Lane, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{control_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Note, Outputs, PortId};

const SHAPE: usize = 1;
const RATE: usize = 2;
const DEPTH: usize = 3;
const BIAS: usize = 4;
const DELAY: usize = 5;
const FADE: usize = 6;
const PHASE: usize = 7;
const RETRIGGER: usize = 8;
const HUMAN: usize = 9;
const RANDOM_AMOUNT: usize = 10;
const KEY_CENTRE: usize = 11;
const KEY_AMOUNT: usize = 12;
const DRIFT_AMOUNT: usize = 13;
const DRIFT_RATE: usize = 14;

const SINE: usize = 0;
const TRIANGLE: usize = 1;
const RAMP_UP: usize = 2;
const RAMP_DOWN: usize = 3;
const SQUARE: usize = 4;
const STEPS: usize = 5;

/// Frames between two points of the outputs, which are straight lines in between:
/// for a sine at 6 Hz that is 100 dB from the curve.
const TICK: usize = 32;
/// How long the corners of the shapes that jump take: short for a rhythm, long
/// enough not to click in a gain.
const CORNER_SECONDS: f32 = 0.003;
/// What a new note finds of the last one's vibrato is gone in a few of these.
const HANDOFF_SECONDS: f32 = 0.003;
/// How fast the unevenness changes: a little slower than the vibrato's cycles.
const RATE_WANDER_HZ: f32 = 1.7;
const DEPTH_WANDER_HZ: f32 = 2.3;

/// A random curve through a new point every cycle, within -1..1.
struct Wander {
    rng: Rng,
    from: f32,
    to: f32,
    phase: f32,
}

impl Wander {
    fn new(seed: u64) -> Wander {
        let mut rng = Rng::new(seed);
        Wander {
            from: rng.bipolar(),
            to: rng.bipolar(),
            phase: rng.unit(),
            rng,
        }
    }

    fn advance(&mut self, cycles: f32) -> f32 {
        self.phase += cycles;
        if self.phase >= 1.0 {
            self.phase = self.phase.fract();
            self.from = self.to;
            self.to = self.rng.bipolar();
        }
        self.from + (self.to - self.from) * smooth(self.phase)
    }
}

/// 0 to 1, starting and ending level.
fn smooth(x: f32) -> f32 {
    let x = x.max(0.0).min(1.0);
    x * x * (3.0 - 2.0 * x)
}

/// An output: a straight line from point to point.
#[derive(Clone, Copy, Default)]
struct Line {
    at: f32,
    step: f32,
}

impl Line {
    fn towards(&mut self, next: f32) {
        self.step = (next - self.at) / TICK as f32;
    }

    /// Jumps to the point.
    fn arrive(&mut self) {
        self.at += self.step * TICK as f32;
        self.step = 0.0;
    }

    fn write(&self, out: Option<&mut [f32]>) {
        for (i, o) in out.into_iter().flatten().enumerate() {
            *o = self.at + self.step * (i + 1) as f32;
        }
    }
}

/// What a note draws when it starts, each within -1..1.
#[derive(Clone, Copy, Default)]
struct Draw {
    delay: f32,
    rate: f32,
    depth: f32,
}

/// All that moves, a tick at a time.
struct Player {
    tick_seconds: f32,
    shape: usize,
    phase_offset: f32,
    retrigger: bool,
    human: f32,
    fade: f32,
    drift_rate: f32,

    /// Nothing has been put out yet: the first values are there at once.
    fresh: bool,
    /// Frames until the lines reach their points.
    left: usize,
    notes: Rng,
    draw: Draw,
    /// Since the note started, in seconds, as far as it matters.
    time: f32,
    phase: f32,
    /// The random shapes' values: of the last cycle, this one and the next.
    levels: [f32; 3],
    shapes: Rng,
    uneven_rate: Wander,
    uneven_depth: Wander,
    /// The last note's vibrato, fading.
    handoff: f32,
    handoff_decay: f32,
    /// The last note's random value and this one's, and how far it has got.
    random: [f32; 2],
    random_at: f32,
    drift: [Wander; 2],
    vibrato_line: Line,
    random_line: Line,
    drift_line: Line,
}

impl Player {
    fn new(ctx: &Context) -> Player {
        let tick_seconds = TICK as f32 / ctx.sample_rate;
        // A stream for each use, so that none shifts another's numbers.
        let seed = |k: u64| ctx.seed ^ k.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut player = Player {
            tick_seconds,
            shape: SINE,
            phase_offset: 0.0,
            retrigger: true,
            human: 0.0,
            fade: 0.0,
            drift_rate: 0.0,
            fresh: true,
            left: 0,
            notes: Rng::new(seed(1)),
            draw: Draw::default(),
            time: 0.0,
            phase: 0.0,
            levels: [0.0; 3],
            shapes: Rng::new(seed(2)),
            uneven_rate: Wander::new(seed(3)),
            uneven_depth: Wander::new(seed(4)),
            handoff: 0.0,
            handoff_decay: 1.0 - kit::time_coef(HANDOFF_SECONDS, 1.0 / tick_seconds),
            random: [0.0; 2],
            random_at: 1.0,
            drift: [Wander::new(seed(5)), Wander::new(seed(6))],
            vibrato_line: Line::default(),
            random_line: Line::default(),
            drift_line: Line::default(),
        };
        player.reset();
        player
    }

    /// Back to where no note has been played. The random streams go on: a host resets
    /// a voice after every note, and the next is to be another one.
    fn reset(&mut self) {
        // Where a vibrato that no note restarts starts: another place per voice.
        self.phase = self.notes.unit();
        self.random = [self.notes.bipolar(); 2];
        self.random_at = 1.0;
        self.levels = std::array::from_fn(|_| self.shapes.bipolar());
        self.draw = Draw::default();
        // Closed until a note starts.
        self.time = f32::NEG_INFINITY;
        self.handoff = 0.0;
        self.left = 0;
        self.fresh = true;
        self.vibrato_line = Line::default();
    }

    fn start_note(&mut self) {
        self.draw = Draw {
            delay: self.notes.bipolar(),
            rate: self.notes.bipolar(),
            depth: self.notes.bipolar(),
        };
        self.random = [self.random_now(), self.notes.bipolar()];
        self.random_at = 0.0;
        // (Drawn either way, so the switch does not change the other values.)
        let start = self.notes.bipolar();
        if self.retrigger {
            self.phase = (self.phase_offset + 0.1 * self.human * start).rem_euclid(1.0);
        }
        self.time = 0.0;
        self.handoff = self.vibrato_line.at;
        self.left = 0;
    }

    fn random_now(&self) -> f32 {
        self.random[0] + (self.random[1] - self.random[0]) * smooth(self.random_at)
    }

    /// The shape at the present phase, -1..1. `corner` is the part of a cycle its
    /// jumps take.
    fn wave(&self, corner: f32) -> f32 {
        let p = self.phase;
        let triangle = 1.0 - 4.0 * ((p + 0.25).fract() - 0.5).abs();
        let back = 1.0 - corner;
        let ramp = if p < back {
            2.0 * p / back - 1.0
        } else {
            1.0 - 2.0 * (p - back) / corner
        };
        let [last, this, next] = self.levels;
        match self.shape {
            SINE => sin_cycle(p),
            TRIANGLE => triangle,
            RAMP_UP => ramp,
            RAMP_DOWN => -ramp,
            SQUARE => (triangle / (2.0 * corner)).max(-1.0).min(1.0),
            STEPS => last + (this - last) * smooth(p / corner),
            _ => this + (next - this) * smooth(p),
        }
    }

    /// Goes on by a tick and points the lines at where the outputs are then.
    /// `i` is the frame of the block the settings are read at.
    fn tick(&mut self, i: usize, settings: &Settings<'_>) {
        let dt = self.tick_seconds;
        let human = self.human;
        // (Ten seconds are past the longest delay and fade.)
        self.time = (self.time + dt).min(10.0);

        // How far the vibrato is open.
        let delay = settings.delay[i] * (1.0 + 0.3 * human * self.draw.delay);
        let open = smooth((self.time - delay) / self.fade.max(CORNER_SECONDS));
        // Up to a quarter of an octave faster or slower a note, 15 % within it,
        // and 12 % behind while it opens.
        let uneven = self.uneven_rate.advance(RATE_WANDER_HZ * dt);
        let rate = settings.rate[i]
            * kit::exp2(0.25 * human * self.draw.rate)
            * (1.0 + human * (0.15 * uneven - 0.12 * (1.0 - open)));
        self.phase += rate * dt;
        if self.phase >= 1.0 {
            self.phase = self.phase.fract();
            self.levels = [self.levels[1], self.levels[2], self.shapes.bipolar()];
        }
        // (Around the depth that is set, so a wide cycle goes a little past it.)
        let uneven = self.uneven_depth.advance(DEPTH_WANDER_HZ * dt);
        let depth = settings.depth[i]
            * (1.0 + 0.3 * human * self.draw.depth)
            * (1.0 + 0.3 * human * uneven);
        let bias = settings.bias[i];
        let corner = (rate * CORNER_SECONDS).max(1e-6).min(0.25);
        let wave = (self.wave(corner) + bias) / (1.0 + bias.abs());
        self.handoff *= self.handoff_decay;
        if self.handoff.abs() < 1e-7 {
            self.handoff = 0.0;
        }
        self.vibrato_line
            .towards(open * depth * wave + self.handoff);

        self.random_at = (self.random_at + dt / CORNER_SECONDS).min(1.0);
        self.random_line
            .towards(self.random_now() * settings.random[i]);

        // A slow wave and a smaller, quicker one on it, as slow noises are.
        let [slow, quick] = &mut self.drift;
        let wander =
            slow.advance(self.drift_rate * dt) + 0.5 * quick.advance(2.7 * self.drift_rate * dt);
        self.drift_line
            .towards(wander * (1.0 / 1.5) * settings.drift[i]);
        if self.fresh {
            self.fresh = false;
            self.random_line.arrive();
            self.drift_line.arrive();
        }
        self.left = TICK;
    }
}

/// The block's settings, per frame.
struct Settings<'a> {
    rate: &'a [f32],
    depth: &'a [f32],
    bias: &'a [f32],
    delay: &'a [f32],
    random: &'a [f32],
    drift: &'a [f32],
}

pub struct Performance {
    rate: Lane,
    depth: Lane,
    bias: Lane,
    delay: Lane,
    random_amount: Lane,
    key_amount: Lane,
    drift_amount: Lane,
    /// The key centre in octaves above 1 Hz.
    centre: f32,
    gate: Gate,
    player: Player,
    /// The note's frequencies, one per frame, and whether they are all the same.
    hz: Vec<f32>,
    steady: bool,
}

impl VoiceModule for Performance {
    const SPEC: NodeSpec = NodeSpec::module(
        "performance",
        "Performance",
        Category::Modulator,
        &[
            system(PortId::CombinedGate, "Gate"),
            modulated(PortId::ParamMod1, "Depth"),
            modulated(PortId::ParamMod2, "Rate"),
            modulated(PortId::ParamMod3, "Delay"),
            modulated(PortId::ParamMod4, "Drift"),
        ],
        &[
            control_out(PortId::AudioOutput0, "Vibrato"),
            control_out(PortId::AudioOutput1, "Random"),
            control_out(PortId::AudioOutput2, "Key"),
            control_out(PortId::AudioOutput3, "Drift"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration(
                "shape",
                "Shape",
                &[
                    "Sine",
                    "Triangle",
                    "Ramp up",
                    "Ramp down",
                    "Square",
                    "Random steps",
                    "Random curve",
                ],
                SINE,
            ),
            ParamSpec::float("rate", "Rate", 0.1, 20.0, 5.5)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("depth", "Depth", 0.0, 1.0, 1.0).modulated_by(PortId::ParamMod1),
            ParamSpec::float("bias", "Below / above", -1.0, 1.0, 0.0),
            ParamSpec::float("delay", "Delay", 0.0, 3.0, 0.25)
                .unit("s")
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("fade", "Fade in", 0.0, 3.0, 0.5).unit("s"),
            ParamSpec::float("phase", "Start phase", 0.0, 1.0, 0.0),
            ParamSpec::boolean("retrigger", "Restart per note", true),
            ParamSpec::float("human", "Human", 0.0, 1.0, 0.3),
            ParamSpec::float("random_amount", "Random", 0.0, 1.0, 1.0),
            ParamSpec::int("key_centre", "Key centre", 0.0, 127.0, 60.0),
            ParamSpec::float("key_amount", "Key", -2.0, 2.0, 1.0),
            ParamSpec::float("drift_amount", "Drift", 0.0, 1.0, 1.0)
                .modulated_by(PortId::ParamMod4),
            ParamSpec::float("drift_rate", "Drift rate", 0.05, 5.0, 0.5)
                .unit("Hz")
                .log(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Performance {
            rate: lane(RATE),
            depth: lane(DEPTH),
            bias: lane(BIAS),
            delay: lane(DELAY),
            random_amount: lane(RANDOM_AMOUNT),
            key_amount: lane(KEY_AMOUNT),
            drift_amount: lane(DRIFT_AMOUNT),
            centre: 0.0,
            gate: Gate::default(),
            player: Player::new(ctx),
            hz: vec![440.0; ctx.block_size],
            steady: true,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let player = &mut self.player;
        match index {
            SHAPE => player.shape = value as usize,
            RATE => self.rate.set(value),
            DEPTH => self.depth.set(value),
            BIAS => self.bias.set(value),
            DELAY => self.delay.set(value),
            FADE => player.fade = value,
            PHASE => player.phase_offset = value,
            RETRIGGER => player.retrigger = value != 0.0,
            HUMAN => player.human = value,
            RANDOM_AMOUNT => self.random_amount.set(value),
            KEY_CENTRE => self.centre = 440f32.log2() + (value - 69.0) / 12.0,
            KEY_AMOUNT => self.key_amount.set(value),
            DRIFT_AMOUNT => self.drift_amount.set(value),
            DRIFT_RATE => player.drift_rate = value,
            _ => {}
        }
    }

    fn note(&mut self, note: &Note<'_>) {
        let Some(last) = note.frequency.last() else {
            return;
        };
        self.steady = note.frequency.iter().all(|f| f == last);
        let n = note.frequency.len().min(self.hz.len());
        self.hz[..n].copy_from_slice(&note.frequency[..n]);
        self.hz[n..].fill(*last);
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.hz.len());
        let [vibrato, random, key, drift] = outputs.get_disjoint_mut([
            &PortId::AudioOutput0,
            &PortId::AudioOutput1,
            &PortId::AudioOutput2,
            &PortId::AudioOutput3,
        ]);
        if let Some(out) = key {
            // The pitch's own steps and bends: nothing is smoothed here.
            let octaves = |hz: f32| log2(hz.max(1.0).min(96_000.0)) - self.centre;
            let amount = self.key_amount.fill(inputs, frames);
            if self.steady {
                let key = octaves(self.hz[0]);
                out.iter_mut().zip(amount).for_each(|(o, k)| *o = key * k);
            } else {
                for ((o, hz), k) in out.iter_mut().zip(&self.hz).zip(amount) {
                    *o = octaves(*hz) * k;
                }
            }
        }

        let settings = Settings {
            rate: self.rate.fill(inputs, frames),
            depth: self.depth.fill(inputs, frames),
            bias: self.bias.fill(inputs, frames),
            delay: self.delay.fill(inputs, frames),
            random: self.random_amount.fill(inputs, frames),
            drift: self.drift_amount.fill(inputs, frames),
        };
        let player = &mut self.player;
        let mut outs = [vibrato, random, drift].map(|o| o.map(|o| &mut o[..frames]));
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        let mut at = 0;
        while at < frames {
            if let Some((i, kind)) = edge.filter(|(i, _)| *i == at) {
                if kind == Edge::On {
                    player.start_note();
                }
                edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
            }
            if player.left == 0 {
                player.tick(at, &settings);
            }
            let until = edge.map_or(frames, |(i, _)| i);
            let n = player.left.min(until - at);
            let lines = [
                &mut player.vibrato_line,
                &mut player.random_line,
                &mut player.drift_line,
            ];
            for (line, out) in lines.into_iter().zip(&mut outs) {
                line.write(out.as_deref_mut().map(|o| &mut o[at..at + n]));
                line.at += line.step * n as f32;
            }
            player.left -= n;
            at += n;
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.player.reset();
        for lane in [
            &mut self.rate,
            &mut self.depth,
            &mut self.bias,
            &mut self.delay,
            &mut self.random_amount,
            &mut self.key_amount,
            &mut self.drift_amount,
        ] {
            lane.snap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::beat::Beat;
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use crate::modules::{ModuleNode, VoiceNode};
    use crate::traits::AudioNode;

    const BLOCK: usize = 128;

    struct Rig {
        node: VoiceNode<Performance>,
        rate: f32,
        clock: usize,
    }

    /// Vibrato, random, key and drift.
    type Out = [Vec<f32>; 4];

    impl Rig {
        fn new(rate: f32, seed: u64, settings: &[(&str, f32)]) -> Rig {
            let mut node = VoiceNode::new(&Context {
                sample_rate: rate,
                block_size: BLOCK,
                seed,
            });
            for (key, value) in settings {
                let index = Performance::SPEC.param_index(key).expect("a setting");
                node.set_param(index, *value);
            }
            Rig {
                node,
                rate,
                clock: 0,
            }
        }

        /// Plays with the gate as `gate` has it at a frame, and `hz` likewise.
        fn play(
            &mut self,
            seconds: f32,
            gate: impl Fn(usize) -> bool,
            hz: impl Fn(usize) -> f32,
        ) -> Out {
            let mut out: Out = Default::default();
            let end = self.clock + (seconds * self.rate) as usize;
            while self.clock < end {
                let at = |i: usize| self.clock + i;
                let level: Vec<f32> = (0..BLOCK).map(|i| gate(at(i)) as u8 as f32).collect();
                let frequency: Vec<f32> = (0..BLOCK).map(|i| hz(at(i))).collect();
                self.node.note(&Note {
                    frequency: &frequency,
                    key: None,
                    count: 0,
                    beat: Beat::default(),
                    touch: Default::default(),
                    phrase: Default::default(),
                });
                let source = [ModulationSource {
                    buffer: &level,
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                }];
                let mut inputs = Inputs::new();
                inputs.insert(PortId::CombinedGate, &source);
                let mut buffers = [[0.0f32; BLOCK]; 4];
                let mut outputs = Outputs::new();
                for (port, buffer) in Performance::SPEC.outputs.iter().zip(&mut buffers) {
                    outputs.insert(port.port, buffer);
                }
                self.node.process(&inputs, &mut outputs, BLOCK);
                for (all, block) in out.iter_mut().zip(buffers) {
                    all.extend(block);
                }
                self.clock += BLOCK;
            }
            out
        }
    }

    /// The frames at which `x` goes up through 0.
    fn upward(x: &[f32]) -> Vec<usize> {
        let up = |i: &usize| x[*i - 1] <= 0.0 && x[*i] > 0.0;
        (1..x.len()).filter(up).collect()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    fn steepest(x: &[f32]) -> f32 {
        x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
    }

    #[test]
    fn the_vibrato_waits_opens_and_keeps_its_rate() {
        let settings = [
            ("human", 0.0),
            ("rate", 6.0),
            ("delay", 0.5),
            ("fade", 0.4),
            ("depth", 0.8),
        ];
        for rate in [44_100.0, 96_000.0] {
            let mut rig = Rig::new(rate, 3, &settings);
            let [vibrato, ..] = rig.play(3.0, |_| true, |_| 220.0);
            let at = |seconds: f32| (seconds * rate) as usize;
            assert!(peak(&vibrato[..at(0.5)]) < 1e-6, "still while it waits");
            let half = peak(&vibrato[at(0.62)..at(0.78)]);
            assert!((0.2..0.7).contains(&half), "half open: {half}");
            let open = &vibrato[at(1.0)..];
            assert!((peak(open) - 0.8).abs() < 0.002, "{}", peak(open));
            let up = upward(open);
            let period = (up[up.len() - 1] - up[0]) as f32 / (up.len() - 1) as f32;
            let hz = rate / period;
            assert!((hz / 6.0 - 1.0).abs() < 1e-3, "{hz} Hz");
        }
    }

    /// Each note's rate and depth once open, and when it opened.
    fn notes(human: f32) -> Vec<(f32, f32)> {
        const RATE: f32 = 48_000.0;
        let settings = [("human", human), ("delay", 0.1), ("fade", 0.2)];
        let mut rig = Rig::new(RATE, 5, &settings);
        let gate = |i: usize| i % 72_000 < 66_000;
        let [vibrato, ..] = rig.play(1.5 * 24.0, gate, |_| 220.0);
        let rate_and_depth = |note: &[f32]| {
            let open = &note[24_000..66_000];
            let up = upward(open);
            let cycles = (up.len() - 1) as f32;
            let hz = RATE * cycles / (up[up.len() - 1] - up[0]) as f32;
            (hz, peak(open))
        };
        vibrato.chunks_exact(72_000).map(rate_and_depth).collect()
    }

    #[test]
    fn no_two_notes_are_alike_unless_it_is_told_to_be_a_machine() {
        for (hz, depth) in notes(0.0) {
            assert!((hz - 5.5).abs() < 0.01 && (depth - 1.0).abs() < 0.002);
        }
        // What is measured of players: some 5 % in rate and 10 % in depth.
        let played = notes(0.3);
        let spread = |x: &[f32]| {
            let mean = x.iter().sum::<f32>() / x.len() as f32;
            let square = x.iter().map(|v| (v - mean).powi(2)).sum::<f32>();
            ((square / x.len() as f32).sqrt() / mean, mean)
        };
        let (rates, depths): (Vec<f32>, Vec<f32>) = played.into_iter().unzip();
        let (spread_hz, hz) = spread(&rates);
        let (spread_depth, depth) = spread(&depths);
        assert!((hz / 5.5 - 1.0).abs() < 0.04, "{hz}");
        assert!((0.015..0.07).contains(&spread_hz), "{spread_hz}");
        assert!((0.9..1.15).contains(&depth), "{depth}");
        assert!((0.03..0.12).contains(&spread_depth), "{spread_depth}");
    }

    #[test]
    fn every_note_has_a_random_value_of_its_own_and_holds_it() {
        const RATE: f32 = 48_000.0;
        let gate = |i: usize| i % 2_400 < 1_800;
        let mut values = Vec::new();
        for seed in 0..4 {
            let mut rig = Rig::new(RATE, seed, &[]);
            let [_, random, ..] = rig.play(5.0, gate, |_| 220.0);
            assert!(steepest(&random) < 0.025, "it goes there, in 3 ms");
            for note in random.chunks_exact(2_400) {
                let held = &note[200..];
                assert!(held.iter().all(|v| (v - held[0]).abs() < 1e-6));
                values.push(held[0]);
            }
        }
        let n = values.len() as f32;
        let mean = values.iter().sum::<f32>() / n;
        let power = values.iter().map(|v| v * v).sum::<f32>() / n;
        assert!(mean.abs() < 0.1 && (power - 1.0 / 3.0).abs() < 0.06);
        let alike = values.windows(2).filter(|w| w[0] == w[1]).count();
        assert_eq!(alike, 0);
    }

    /// A host that gives each note a voice at rest resets it after every note.
    #[test]
    fn notes_differ_on_a_voice_that_is_reset_between_them() {
        let mut rig = Rig::new(48_000.0, 6, &[("human", 1.0), ("delay", 0.1)]);
        let mut played: Vec<Out> = Vec::new();
        for _ in 0..4 {
            played.push(rig.play(0.6, |_| true, |_| 220.0));
            rig.node.reset();
        }
        for pair in played.windows(2) {
            for (which, name) in [(0, "vibrato"), (1, "random"), (3, "drift")] {
                let pairs = pair[0][which].iter().zip(&pair[1][which]);
                let far = pairs.fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
                assert!(far > 0.05, "{name}: {far}");
            }
        }
    }

    #[test]
    fn the_key_is_in_octaves_and_follows_a_bend_at_once() {
        let mut rig = Rig::new(48_000.0, 1, &[("key_centre", 69.0)]);
        for (hz, octaves) in [(440.0, 0.0), (32.703, -3.75), (4_186.01, 3.25)] {
            let [_, _, key, _] = rig.play(0.01, |_| true, |_| hz);
            assert!(key.iter().all(|k| (k - octaves).abs() < 1e-4), "{hz}");
        }
        let bend = |i: usize| 440.0 * (i as f32 * 1e-5).exp2();
        let start = rig.clock;
        let [_, _, key, _] = rig.play(0.5, |_| true, bend);
        for (i, k) in key.iter().enumerate() {
            assert!((k - (start + i) as f32 * 1e-5).abs() < 2e-5, "frame {i}");
        }
        let mut half = Rig::new(48_000.0, 1, &[("key_centre", 69.0), ("key_amount", -0.5)]);
        let [_, _, key, _] = half.play(0.01, |_| true, |_| 880.0);
        assert!((key[0] + 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_note_starts_on_its_frame() {
        // The same note at two places in a block is the same signal, moved.
        let settings = [("delay", 0.0), ("fade", 0.0), ("drift_amount", 0.0)];
        let play = |start: usize| {
            let mut rig = Rig::new(48_000.0, 9, &settings);
            let [vibrato, random, ..] = rig.play(0.5, |i| i >= start, |_| 220.0);
            (vibrato[start..].to_vec(), random[start..].to_vec())
        };
        // (Ticks run from the start of the sound, so that these are 3 and 40 of
        // them in: the wandering is as far along.)
        let (a, b) = (play(96), play(96));
        assert_eq!(a, b);
        let moved = play(96 + 5);
        let far = |a: &[f32], b: &[f32]| {
            let pairs = a.iter().zip(b);
            pairs.fold(0.0f32, |m, (a, b)| m.max((a - b).abs()))
        };
        assert!(far(&a.0, &moved.0) < 5e-3, "{}", far(&a.0, &moved.0));
        assert!(far(&a.1, &moved.1) < 1e-6, "{}", far(&a.1, &moved.1));
    }

    #[test]
    fn a_new_note_in_the_middle_of_a_vibrato_does_not_jump() {
        for shape in 0..7 {
            let settings = [("shape", shape as f32), ("delay", 0.0), ("fade", 0.1)];
            let mut rig = Rig::new(48_000.0, 4, &settings);
            // Struck again every 0.31 s, wherever the vibrato is.
            let gate = |i: usize| i % 14_880 > 60;
            let [vibrato, ..] = rig.play(6.0, gate, |_| 220.0);
            // A square's edge: 2 in 3 ms, and what the humans add.
            assert!(
                steepest(&vibrato) < 0.024,
                "{shape}: {}",
                steepest(&vibrato)
            );
        }
    }

    #[test]
    fn every_shape_fills_its_range_and_bias_moves_it_to_one_side() {
        for shape in 0..7 {
            for (bias, low, high) in [(0.0, -1.0, 1.0), (1.0, 0.0, 1.0), (-1.0, -1.0, 0.0)] {
                let settings = [
                    ("shape", shape as f32),
                    ("bias", bias),
                    ("rate", 8.0),
                    ("human", 0.0),
                    ("delay", 0.0),
                    ("fade", 0.0),
                ];
                let mut rig = Rig::new(48_000.0, 2, &settings);
                let [vibrato, ..] = rig.play(8.0, |_| true, |_| 220.0);
                let open = &vibrato[960..];
                let least = open.iter().fold(f32::MAX, |m, v| m.min(*v));
                let most = open.iter().fold(f32::MIN, |m, v| m.max(*v));
                assert!(least >= low - 1e-4 && least < low + 0.1, "{shape} {least}");
                assert!(most <= high + 1e-4 && most > high - 0.1, "{shape} {most}");
            }
        }
    }

    #[test]
    fn the_drift_is_slow_stays_in_range_and_is_each_voices_own() {
        let drift = |seed| {
            let mut rig = Rig::new(48_000.0, seed, &[]);
            let [.., drift] = rig.play(60.0, |_| true, |_| 220.0);
            drift
        };
        let (a, b) = (drift(1), drift(2));
        for x in [&a, &b] {
            let rms = (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
            assert!((0.2..0.5).contains(&rms) && peak(x) <= 1.0, "{rms}");
            // Less than its whole range in a third of a second.
            assert!(steepest(x) < 2.0 / 16_000.0, "{}", steepest(x));
        }
        let product: f32 = a.iter().zip(&b).map(|(a, b)| a * b).sum();
        assert!((product / a.len() as f32).abs() < 0.05, "unrelated");
    }

    #[test]
    fn the_sample_rate_changes_nothing() {
        let play = |rate: f32| {
            let mut rig = Rig::new(rate, 8, &[]);
            let gate = move |i: usize| (i as f32 / rate) % 1.0 < 0.9;
            rig.play(4.0, gate, |_| 220.0)
        };
        let (low, high) = (play(48_000.0), play(96_000.0));
        for (name, (low, high)) in ["vibrato", "random", "key", "drift"]
            .iter()
            .zip(low.iter().zip(&high))
        {
            let far = (0..low.len())
                .step_by(480)
                .map(|i| (low[i] - high[2 * i]).abs())
                .fold(0.0f32, f32::max);
            assert!(far < 0.06, "{name}: {far}");
        }
    }
}
