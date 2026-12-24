//! Arithmetic for control signals and sounds: two signals made one, bent to a
//! curve, moved, held within limits and slowed down.
//!
//! What a patch needs it for: velocity times an envelope; an envelope as a sweep
//! in octaves (the `Octaves` curve into a cutoff in Hz, as `Vca`: equal steps of
//! the envelope are equal intervals, which is how a sweep sounds even); a
//! threshold; a value taken at the note's start; steps on a scale; a slower or a
//! lopsided version of another signal.
//!
//! The order is fixed: the operation, steps, curve, offset, limits, slew. With
//! nothing connected B is 1, so `b_amount` is then the constant that A is
//! multiplied by, added to or compared with.

use super::kit::{self, exp2, Edge, Gate, Lane};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const OP: usize = 1;
const A_AMOUNT: usize = 2;
const B_AMOUNT: usize = 3;
const BLEND: usize = 4;
const STEPS: usize = 5;
const CURVE: usize = 6;
const BEND: usize = 7;
const RANGE: usize = 8;
const OFFSET: usize = 9;
const LOW: usize = 10;
const HIGH: usize = 11;
const RISE: usize = 12;
const FALL: usize = 13;

const MULTIPLY: usize = 0;
const ADD: usize = 1;
const SUBTRACT: usize = 2;
const MIN: usize = 3;
const MAX: usize = 4;
const CROSSFADE: usize = 5;
const COMPARE: usize = 6;

const LINEAR: usize = 0;
const POWER: usize = 1;
const OCTAVES: usize = 2;
const ABSOLUTE: usize = 3;

/// The most either output holds: five octaves up as a factor.
const LIMIT: f64 = 32.0;
/// The shortest slew, which is none.
const INSTANT: f64 = 0.0005;
/// A comparison lets go this far under the level it took hold at, so that a
/// signal lingering there does not chatter.
const HYSTERESIS: f32 = 0.02;

/// `log2(x)` for a normal positive `x`, within 2e-7 of it.
#[inline(always)]
pub(super) fn log2(x: f32) -> f32 {
    // x = m * 2^e with m within sqrt(1/2)..sqrt(2), where the series of
    // atanh((m - 1) / (m + 1)) needs four terms.
    let bits = x.to_bits() as i32;
    let e = (bits - 0x3f35_04f3) >> 23;
    let m = f32::from_bits((bits - (e << 23)) as u32);
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    let p = 0.412_198_57_f32;
    let p = p * t2 + 0.577_078_04;
    let p = p * t2 + 0.961_796_7;
    let p = p * t2 + 2.885_39;
    p * t + e as f32
}

/// The nearest whole number, for anything a control signal holds.
#[inline(always)]
fn round(x: f32) -> f32 {
    const ROUND: f32 = 12_582_912.0;
    (x + ROUND) - ROUND
}

pub struct Combine {
    sample_rate: f64,
    op: usize,
    curve: usize,
    steps: f32,
    a_amount: Lane,
    b_amount: Lane,
    blend: Lane,
    bend: Lane,
    range: Lane,
    offset: Lane,
    low: Lane,
    high: Lane,
    /// How far the slew goes towards its input in a frame, up and down.
    rise: f64,
    fall: f64,
    a: Vec<f32>,
    b: Vec<f32>,
    gate: Gate,
    /// The clock's level, for its rising edge.
    clock: f32,
    held: Option<f32>,
    above: bool,
    /// In double precision: a slow slew's steps are too small for a single.
    slewed: Option<f64>,
}

impl Combine {
    /// The operation, into `a`.
    fn operate(&mut self, inputs: &Inputs<'_>, frames: usize) {
        let b_connected = kit::connected(inputs, PortId::AudioInput1);
        let (a, b) = (&mut self.a[..frames], &mut self.b[..frames]);
        kit::mix_input(inputs, PortId::AudioInput0, a);
        if b_connected {
            kit::mix_input(inputs, PortId::AudioInput1, b);
        } else {
            b.fill(1.0);
        }
        let amounts = self.a_amount.fill(inputs, frames);
        a.iter_mut().zip(amounts).for_each(|(x, k)| *x *= k);
        let amounts = self.b_amount.fill(inputs, frames);
        b.iter_mut().zip(amounts).for_each(|(x, k)| *x *= k);
        // The gate is watched whatever the operation: a change to sample and hold
        // in the middle of a note is no new note.
        let edge = {
            let mut from = 0;
            let mut on = None;
            while let Some((i, edge)) = self.gate.next(inputs, PortId::CombinedGate, from, frames) {
                if edge == Edge::On {
                    on = Some(on.unwrap_or(i));
                }
                from = i + 1;
            }
            on
        };
        let pairs = a.iter_mut().zip(b.iter());
        match self.op {
            MULTIPLY => pairs.for_each(|(a, b)| *a *= b),
            ADD => pairs.for_each(|(a, b)| *a += b),
            SUBTRACT => pairs.for_each(|(a, b)| *a -= b),
            MIN => pairs.for_each(|(a, b)| *a = if *a < *b { *a } else { *b }),
            MAX => pairs.for_each(|(a, b)| *a = if *a > *b { *a } else { *b }),
            CROSSFADE => {
                let blend = self.blend.fill(inputs, frames);
                for (a, (b, t)) in a.iter_mut().zip(b.iter().zip(blend)) {
                    *a += (*b - *a) * t;
                }
            }
            COMPARE => {
                for (a, b) in pairs {
                    let level = if self.above {
                        *b - HYSTERESIS * b.abs()
                    } else {
                        *b
                    };
                    self.above = *a > level;
                    *a = self.above as u8 as f32;
                }
            }
            _ => {
                // Sample and hold. Without a clock each note takes a value; until
                // the first there is what came in first.
                let mut held = self.held;
                for (i, (a, b)) in pairs.enumerate() {
                    let take = if b_connected {
                        self.clock <= 0.5 && *b > 0.5
                    } else {
                        edge == Some(i)
                    };
                    self.clock = *b;
                    if (take || held.is_none()) && a.is_finite() {
                        held = Some(*a);
                    }
                    *a = held.unwrap_or(0.0);
                }
                self.held = held;
            }
        }
        // What is no number is nothing.
        for x in a {
            *x = if x.abs() < 1e6 { *x } else { 0.0 };
        }
    }
}

impl VoiceModule for Combine {
    const SPEC: NodeSpec = NodeSpec::module(
        "combine",
        "Combine",
        Category::Modulator,
        &[
            // A control input takes a sound too, and a sound's output may go into
            // either: so all of them carry whatever it is.
            modulated(PortId::AudioInput0, "A"),
            modulated(PortId::AudioInput1, "B"),
            system(PortId::CombinedGate, "Gate"),
            modulated(PortId::ParamMod1, "A amount"),
            modulated(PortId::ParamMod2, "B amount"),
            modulated(PortId::ParamMod3, "Blend"),
            modulated(PortId::ParamMod4, "Range"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Out"),
            audio_out(PortId::AudioOutput1, "Before curve"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration(
                "op",
                "Operation",
                &[
                    "Multiply",
                    "Add",
                    "Subtract",
                    "Lower of",
                    "Higher of",
                    "Crossfade",
                    "Compare",
                    "Sample and hold",
                ],
                MULTIPLY,
            ),
            ParamSpec::float("a_amount", "A amount", 0.0, 4.0, 1.0).modulated_by(PortId::ParamMod1),
            ParamSpec::float("b_amount", "B amount", 0.0, 4.0, 1.0).modulated_by(PortId::ParamMod2),
            ParamSpec::float("blend", "Blend", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod3),
            ParamSpec::int("steps", "Steps per unit", 0.0, 48.0, 0.0),
            ParamSpec::enumeration(
                "curve",
                "Curve",
                &["Linear", "Power", "Octaves", "Absolute", "S-curve"],
                LINEAR,
            ),
            ParamSpec::float("bend", "Bend", -1.0, 1.0, 0.0),
            ParamSpec::float("range", "Range", 0.0, 8.0, 1.0)
                .unit("oct")
                .modulated_by(PortId::ParamMod4),
            ParamSpec::float("offset", "Offset", -2.0, 2.0, 0.0),
            ParamSpec::float("low", "Lowest", -LIMIT, LIMIT, -LIMIT),
            ParamSpec::float("high", "Highest", -LIMIT, LIMIT, LIMIT),
            ParamSpec::float("rise", "Rise", INSTANT, 5.0, INSTANT)
                .unit("s")
                .log(),
            ParamSpec::float("fall", "Fall", INSTANT, 5.0, INSTANT)
                .unit("s")
                .log(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Combine {
            sample_rate: ctx.sample_rate as f64,
            op: MULTIPLY,
            curve: LINEAR,
            steps: 0.0,
            a_amount: lane(A_AMOUNT),
            b_amount: lane(B_AMOUNT),
            blend: lane(BLEND),
            bend: lane(BEND),
            range: lane(RANGE),
            offset: lane(OFFSET),
            low: lane(LOW),
            high: lane(HIGH),
            rise: 1.0,
            fall: 1.0,
            a: vec![0.0; ctx.block_size],
            b: vec![0.0; ctx.block_size],
            gate: Gate::default(),
            clock: 0.0,
            held: None,
            above: false,
            slewed: None,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        // How much of the way a slew of `value` seconds covers in a frame.
        let slew = |rate: f64| {
            if value <= INSTANT as f32 * 1.001 {
                1.0
            } else {
                -(-1.0 / (value as f64 * rate)).exp_m1()
            }
        };
        match index {
            OP => self.op = value as usize,
            A_AMOUNT => self.a_amount.set(value),
            B_AMOUNT => self.b_amount.set(value),
            BLEND => self.blend.set(value),
            STEPS => self.steps = value,
            CURVE => self.curve = value as usize,
            BEND => self.bend.set(value),
            RANGE => self.range.set(value),
            OFFSET => self.offset.set(value),
            LOW => self.low.set(value),
            HIGH => self.high.set(value),
            RISE => self.rise = slew(self.sample_rate),
            FALL => self.fall = slew(self.sample_rate),
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.a.len());
        self.operate(inputs, frames);
        let x = &mut self.a[..frames];
        if let Some(out) = outputs.get_mut(&PortId::AudioOutput1) {
            for (o, x) in out.iter_mut().zip(x.iter()) {
                *o = x.max(-LIMIT as f32).min(LIMIT as f32);
            }
        }
        if self.steps > 0.0 {
            let (steps, step) = (self.steps, 1.0 / self.steps);
            x.iter_mut().for_each(|x| *x = round(*x * steps) * step);
        }
        match self.curve {
            LINEAR => {}
            POWER => {
                // x^p on either side of 0, p a quarter to four.
                let bend = self.bend.fill(inputs, frames);
                for (x, bend) in x.iter_mut().zip(bend) {
                    let size = exp2(exp2(2.0 * bend) * log2(x.abs().max(1e-12)));
                    let size = if x.abs() > 1e-12 { size } else { 0.0 };
                    *x = size.copysign(*x);
                }
            }
            OCTAVES => {
                let range = self.range.fill(inputs, frames);
                for (x, range) in x.iter_mut().zip(range) {
                    *x = exp2(*x * range);
                }
            }
            ABSOLUTE => x.iter_mut().for_each(|x| *x = x.abs()),
            _ => {
                for x in x.iter_mut() {
                    let t = x.max(0.0).min(1.0);
                    *x = t * t * (3.0 - 2.0 * t);
                }
            }
        }
        let offset = self.offset.fill(inputs, frames);
        let low = self.low.fill(inputs, frames);
        let high = self.high.fill(inputs, frames);
        for i in 0..frames {
            x[i] = (x[i] + offset[i]).max(low[i]).min(high[i]);
        }
        if let [first, .., last] | [first @ last] = *x {
            if self.rise >= 1.0 && self.fall >= 1.0 {
                self.slewed = Some(last as f64);
            } else {
                let mut y = self.slewed.unwrap_or(first as f64);
                for x in x.iter_mut() {
                    let way = *x as f64 - y;
                    y += way * if way > 0.0 { self.rise } else { self.fall };
                    *x = y as f32;
                }
                // Down to nothing and not further, into the denormals.
                self.slewed = Some(if y.abs() < 1e-15 { 0.0 } else { y });
            }
        }
        if let Some(out) = outputs.get_mut(&PortId::AudioOutput0) {
            out[..frames].copy_from_slice(x);
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.clock = 0.0;
        self.held = None;
        self.above = false;
        self.slewed = None;
        for lane in [
            &mut self.a_amount,
            &mut self.b_amount,
            &mut self.blend,
            &mut self.bend,
            &mut self.range,
            &mut self.offset,
            &mut self.low,
            &mut self.high,
        ] {
            lane.snap();
        }
    }

    fn bypass(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        super::pass_through(inputs, PortId::AudioInput0, outputs, frames);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use crate::modules::{ModuleNode, VoiceNode};
    use crate::traits::AudioNode;

    const RATE: f32 = 48_000.0;
    const BLOCK: usize = 128;

    fn source(buffer: &[f32], mod_type: ModulationType) -> [ModulationSource<'_>; 1] {
        [ModulationSource {
            buffer,
            amount: 1.0,
            mod_type,
            transformation: ModulationTransformation::None,
        }]
    }

    fn node(settings: &[(&str, f32)]) -> VoiceNode<Combine> {
        let mut node = VoiceNode::new(&Context {
            sample_rate: RATE,
            block_size: BLOCK,
            seed: 1,
        });
        for (key, value) in settings {
            node.set_param(Combine::SPEC.param_index(key).expect("a setting"), *value);
        }
        node
    }

    /// Both outputs for whole signals at some of the inputs.
    fn run(
        node: &mut VoiceNode<Combine>,
        signals: &[(PortId, &[f32])],
        frames: usize,
    ) -> (Vec<f32>, Vec<f32>) {
        let (mut out, mut before) = (vec![0.0; frames], vec![0.0; frames]);
        for at in (0..frames).step_by(BLOCK) {
            let end = (at + BLOCK).min(frames);
            let sources: Vec<_> = signals
                .iter()
                .map(|(port, x)| (*port, source(&x[at..end], ModulationType::Additive)))
                .collect();
            let mut inputs = Inputs::new();
            for (port, source) in &sources {
                inputs.insert(*port, source);
            }
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut out[at..end]);
            outputs.insert(PortId::AudioOutput1, &mut before[at..end]);
            node.process(&inputs, &mut outputs, end - at);
        }
        (out, before)
    }

    fn noise(seed: u64, n: usize) -> Vec<f32> {
        let mut rng = kit::Rng::new(seed);
        (0..n).map(|_| 2.0 * rng.bipolar()).collect()
    }

    const A: PortId = PortId::AudioInput0;
    const B: PortId = PortId::AudioInput1;

    #[test]
    fn every_operation_is_the_arithmetic_it_says() {
        let (a, b) = (noise(1, 1_000), noise(2, 1_000));
        let ops: [fn(f32, f32) -> f32; 6] = [
            |a, b| a * b,
            |a, b| a + b,
            |a, b| a - b,
            f32::min,
            f32::max,
            |a, b| a + 0.25 * (b - a),
        ];
        for (op, f) in ops.into_iter().enumerate() {
            let settings = [
                ("op", op as f32),
                ("a_amount", 0.5),
                ("b_amount", 3.0),
                ("blend", 0.25),
            ];
            let (both, _) = run(&mut node(&settings), &[(A, &a), (B, &b)], 1_000);
            // B with nothing connected is 1, times its amount.
            let (alone, _) = run(&mut node(&settings), &[(A, &a)], 1_000);
            for i in 0..1_000 {
                let want = f(0.5 * a[i], 3.0 * b[i]);
                assert!((both[i] - want).abs() < 1e-5, "op {op}, frame {i}");
                let want = f(0.5 * a[i], 3.0);
                assert!((alone[i] - want).abs() < 1e-5, "op {op}, frame {i}");
            }
        }
        // As it is when it is added to a patch it changes nothing.
        assert_eq!(run(&mut node(&[]), &[(A, &a)], 1_000).0, a);
    }

    #[test]
    fn a_comparison_does_not_chatter() {
        let n = 4_800;
        // Up and down through 0.5 once, with a little noise on it.
        let hiss = noise(3, n);
        let a: Vec<f32> = (0..n)
            .map(|i| {
                let up = i.min(n - i) as f32 / (n / 2) as f32;
                up + 0.002 * hiss[i]
            })
            .collect();
        let settings = [("op", COMPARE as f32), ("b_amount", 0.5)];
        let (out, _) = run(&mut node(&settings), &[(A, &a)], n);
        assert!(out.iter().all(|x| *x == 0.0 || *x == 1.0));
        let edges = out.windows(2).filter(|w| w[0] != w[1]).count();
        assert_eq!(edges, 2);
        let on = out.iter().filter(|x| **x == 1.0).count();
        assert!((on as f32 / n as f32 - 0.5).abs() < 0.02, "{on}");
        // At a threshold of nothing it still lets go.
        let settings = [("op", COMPARE as f32), ("b_amount", 0.0)];
        let (out, _) = run(&mut node(&settings), &[(A, &[0.0, 0.1, 0.0])], 3);
        assert_eq!(out, [0.0, 1.0, 0.0]);
    }

    #[test]
    fn sample_and_hold_takes_a_value_on_the_very_frame() {
        let a: Vec<f32> = (0..1_000).map(|i| i as f32 * 1e-3).collect();
        // By the note.
        let gate: Vec<f32> = (0..1_000)
            .map(|i| (matches!(i, 100..=299 | 333..)) as u8 as f32)
            .collect();
        let settings = [("op", 7.0)];
        let signals = [(A, &a[..]), (PortId::CombinedGate, &gate[..])];
        let (held, _) = run(&mut node(&settings), &signals, 1_000);
        for (i, x) in held.iter().enumerate() {
            let want = match i {
                ..100 => a[0],
                100..333 => a[100],
                _ => a[333],
            };
            assert_eq!(*x, want, "frame {i}");
        }
        // By a clock.
        let clock: Vec<f32> = (0..1_000)
            .map(|i| if i % 250 < 125 { -1.0 } else { 1.0 })
            .collect();
        let (held, _) = run(&mut node(&settings), &[(A, &a), (B, &clock)], 1_000);
        for i in 125..1_000 {
            assert_eq!(held[i], a[(i - 125) / 250 * 250 + 125], "frame {i}");
        }
    }

    #[test]
    fn the_curves_are_exact_and_sound_at_their_ends() {
        let a = noise(4, 1_000);
        let curve = |settings: &[(&str, f32)], f: &dyn Fn(f64) -> f64| {
            let (out, before) = run(&mut node(settings), &[(A, &a)], 1_000);
            assert_eq!(before, a, "the other output is as it was before the curve");
            for (x, y) in a.iter().zip(out) {
                let want = f(*x as f64);
                let e = (y as f64 - want).abs();
                assert!(e < 3e-6 * want.abs().max(1.0), "{settings:?}: {x} to {y}");
            }
        };
        for bend in [-1.0f32, -0.3, 0.0, 0.5, 1.0] {
            let p = 4f64.powf(bend as f64);
            curve(&[("curve", 1.0), ("bend", bend)], &|x| {
                x.abs().powf(p).copysign(x)
            });
        }
        curve(&[("curve", 2.0), ("range", 2.5)], &|x| (2.5 * x).exp2());
        curve(&[("curve", 3.0)], &|x| x.abs());
        curve(&[("curve", 4.0), ("offset", -0.5)], &|x| {
            let x = x.clamp(0.0, 1.0);
            x * x * (3.0 - 2.0 * x) - 0.5
        });
        curve(&[("steps", 12.0)], &|x| (x * 12.0).round() / 12.0);
        curve(&[("low", -0.5), ("high", 1.25)], &|x| x.clamp(-0.5, 1.25));
        // A power of nothing is nothing, on both sides.
        let edge = [0.0, -0.0, 1e-30, -1e-30, 1.0, -1.0];
        for bend in [-1.0, 1.0] {
            let settings = [("curve", 1.0), ("bend", bend)];
            let (out, _) = run(&mut node(&settings), &[(A, &edge)], 6);
            for (x, y) in edge.iter().zip(out) {
                assert!((x - y).abs() < 1e-6, "{x} to {y}");
            }
        }
    }

    #[test]
    fn velocity_times_an_envelope_sweeps_in_octaves() {
        // Four octaves at full velocity, two at half, and evenly in time.
        let envelope: Vec<f32> = (0..=1_000).map(|i| i as f32 * 1e-3).collect();
        for velocity in [1.0f32, 0.5] {
            let velocity_in = vec![velocity; 1_001];
            let settings = [("curve", 2.0), ("range", 4.0)];
            let signals = [(A, &envelope[..]), (B, &velocity_in[..])];
            let (factor, _) = run(&mut node(&settings), &signals, 1_001);
            for (i, f) in factor.iter().enumerate() {
                let octaves = 4.0 * velocity * i as f32 * 1e-3;
                assert!((f.log2() - octaves).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn a_slew_takes_its_time_each_way_and_starts_where_the_signal_is() {
        let mut step = vec![1.0; 9_600];
        step[4_800..].fill(0.0);
        let settings = [("rise", 0.01), ("fall", 0.02)];
        let mut slow = node(&settings);
        let (out, _) = run(&mut slow, &[(A, &step)], 9_600);
        assert_eq!(out[0], 1.0, "nothing to come from");
        let at = |seconds: f32| out[4_799 + (seconds * RATE) as usize];
        assert!((at(0.02) - (-1.0f32).exp()).abs() < 1e-3, "{}", at(0.02));
        let (up, _) = run(&mut slow, &[(A, &step)], 4_800);
        let from = out[9_599];
        let want = 1.0 - (1.0 - from) * (-1.0f32).exp();
        let got = up[(0.01 * RATE) as usize - 1];
        assert!((got - want).abs() < 1e-3, "{got} for {want}");
        // It gets there, and its way down ends.
        let (rest, _) = run(&mut slow, &[(A, &vec![0.0; 96_000])], 96_000);
        assert_eq!(rest[95_999], 0.0);
    }

    #[test]
    fn what_is_no_number_is_nothing_and_leaves_no_trace() {
        let mut a = vec![0.5; 256];
        a[..64].fill(f32::NAN);
        a[64] = f32::INFINITY;
        for op in 0..8 {
            let settings = [("op", op as f32), ("rise", 0.001), ("fall", 0.001)];
            let (out, _) = run(&mut node(&settings), &[(A, &a)], 256);
            assert!(out.iter().all(|x| x.abs() < 2.0), "op {op}");
            let clean = vec![0.5; 9_600];
            let (after, _) = run(&mut node(&settings), &[(A, &clean)], 9_600);
            let mut dirty = node(&settings);
            run(&mut dirty, &[(A, &a)], 256);
            let (settled, _) = run(&mut dirty, &[(A, &clean)], 9_600);
            let last = |x: &[f32]| x[x.len() - 1];
            assert!((last(&after) - last(&settled)).abs() < 1e-6, "op {op}");
        }
    }

    #[test]
    fn a_setting_turned_while_it_plays_does_not_jump() {
        let a = vec![1.0; 128 * 64];
        for (key, to) in [("a_amount", 4.0), ("offset", 2.0), ("range", 0.0)] {
            let curve = if key == "range" { OCTAVES } else { LINEAR };
            let mut node = node(&[("curve", curve as f32)]);
            let (before, _) = run(&mut node, &[(A, &a)], 1_280);
            node.set_param(Combine::SPEC.param_index(key).unwrap(), to);
            let (after, _) = run(&mut node, &[(A, &a)], a.len());
            let whole = (after[after.len() - 1] - before[0]).abs();
            let mut last = before[1_279];
            for x in after {
                assert!((x - last).abs() < 0.02 * whole, "{key}: {last} to {x}");
                last = x;
            }
        }
    }
}
