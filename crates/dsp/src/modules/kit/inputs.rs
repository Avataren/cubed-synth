//! What reaches a module: sounds, settings that something may move, the pitch, the gate and the
//! velocity.
//!
//! Most of what is wired to a voice holds still: a macro nobody turns, a gate that stays open, the
//! pitch of a held note. Every reader here looks for that first and then works out one value and not
//! a block of them. The numbers are the same either way, to the bit.

use cubed_simd::fast;

use crate::catalog::{Curve, NodeSpec, ParamSpec};
use crate::graph::{ModulationSource, ModulationType};
use crate::traits::{Inputs, PortId};

use super::super::Context;
use super::{exp2, semitones, time_coef};

/// The sound at an audio input: its sources, each times its amount, added up.
/// Silence if nothing is connected.
pub fn mix_input(inputs: &Inputs<'_>, port: PortId, out: &mut [f32]) {
    out.fill(0.0);
    for source in inputs.get(&port).unwrap_or(&[]) {
        add_source(source, out);
    }
}

/// Whether anything is connected to `port`.
#[inline]
pub fn connected(inputs: &Inputs<'_>, port: PortId) -> bool {
    inputs.get(&port).is_some_and(|sources| !sources.is_empty())
}

/// The one number a block holds, if it holds one all through. (A NaN is none.)
#[inline]
pub fn flat(block: &[f32]) -> Option<f32> {
    let (first, last) = (*block.first()?, *block.last()?);
    // What moves mostly ends somewhere else than it began.
    let bits = first.to_bits();
    if last.to_bits() != bits || first.is_nan() {
        return None;
    }
    let apart = (block.iter()).fold(0, |apart, x| apart | (x.to_bits() ^ bits));
    (apart == 0).then_some(first)
}

fn add_source(source: &ModulationSource<'_>, out: &mut [f32]) {
    let (amount, transform) = (source.amount, source.transformation);
    for (o, x) in out.iter_mut().zip(source.buffer) {
        *o += transform.apply(*x) * amount;
    }
}

/// What reaches a control input, as what it adds and what it multiplies by: the
/// engine's rule, `(setting + add) * mul`. False if nothing is connected.
pub fn modulation(inputs: &Inputs<'_>, port: PortId, add: &mut [f32], mul: &mut [f32]) -> bool {
    if !connected(inputs, port) {
        return false;
    }
    add.fill(0.0);
    mul.fill(1.0);
    for source in inputs.get(&port).unwrap_or(&[]) {
        let (amount, transform) = (source.amount, source.transformation);
        match source.mod_type {
            ModulationType::Additive => add_source(source, add),
            ModulationType::VCA => {
                for (m, x) in mul.iter_mut().zip(source.buffer) {
                    *m *= transform.apply(*x) * amount;
                }
            }
            ModulationType::Bipolar => {
                for (m, x) in mul.iter_mut().zip(source.buffer) {
                    *m *= 1.0 + transform.apply(*x) * amount;
                }
            }
        }
    }
    true
}

/// As [`modulation`] with one number for each, where every source holds still for `frames`.
fn flat_modulation(sources: &[ModulationSource<'_>], frames: usize) -> Option<(f32, f32)> {
    let (mut add, mut mul) = (0.0f32, 1.0f32);
    for source in sources {
        let x = flat(source.buffer.get(..frames)?)?;
        let x = source.transformation.apply(x) * source.amount;
        match source.mod_type {
            ModulationType::Additive => add += x,
            ModulationType::VCA => mul *= x,
            ModulationType::Bipolar => mul *= 1.0 + x,
        }
    }
    Some((add, mul))
}

/// A parameter as the node hears it over a block: its setting, smoothed, moved by
/// what its input port (`modulated_by` in the spec) brings.
///
/// Modulation works on the parameter's *position* in its range, 0 to 1 along its
/// curve, so an additive amount of 1 is the whole range whatever the unit, and a
/// step on a logarithmic parameter (a cutoff) is the same interval everywhere.
/// The result stays within the range.
pub struct Lane {
    param: &'static ParamSpec,
    target: f32,
    current: f32,
    primed: bool,
    /// Per frame, how much of the way to the target is left.
    decay: f32,
    add: Vec<f32>,
    mul: Vec<f32>,
    values: Vec<f32>,
    /// The bits of the number that all of `values` holds from the block before.
    held: Option<u32>,
    constant: Option<f32>,
}

/// How long a setting takes to cover 63 % of a step.
const LANE_SECONDS: f32 = 0.005;

impl Lane {
    /// Parameter `index` of a module's spec.
    pub fn of(spec: &NodeSpec, index: usize, ctx: &Context) -> Lane {
        let param = &spec.params[index];
        let at = param.position(param.default as f32);
        Lane {
            param,
            target: at,
            current: at,
            primed: false,
            decay: 1.0 - time_coef(LANE_SECONDS, ctx.sample_rate),
            add: vec![0.0; ctx.block_size],
            mul: vec![1.0; ctx.block_size],
            values: vec![param.default as f32; ctx.block_size],
            held: None,
            constant: None,
        }
    }

    /// The setting changed (in the parameter's unit).
    pub fn set(&mut self, value: f32) {
        self.target = self.param.position(value);
        if !self.primed {
            self.current = self.target;
        }
    }

    /// The setting without modulation, in the parameter's unit.
    pub fn setting(&self) -> f32 {
        self.param.value_at(self.target)
    }

    /// Jumps to the setting, as do the ones that come before the next block: for a
    /// module's `reset`.
    pub fn snap(&mut self) {
        self.current = self.target;
        self.primed = false;
    }

    /// Works out the block and returns its values, one per frame.
    pub fn fill(&mut self, inputs: &Inputs<'_>, frames: usize) -> &[f32] {
        let frames = frames.min(self.values.len());
        self.primed = true;
        let from = self.current;
        let mut to = self.target;
        if (to - from).abs() > 1e-5 {
            to += (from - to) * self.decay.powi(frames as i32);
        }
        self.current = to;
        self.constant = None;
        let sources = self.param.modulated_by.and_then(|port| inputs.get(&port));
        let sources = sources.unwrap_or(&[]);
        if from == to && sources.is_empty() {
            let value = self.param.value_at(to);
            self.hold(value);
            self.constant = Some(value);
        } else if let Some((add, mul)) = (flat_modulation(sources, frames)).filter(|_| from == to) {
            // Nodes are not told: a node's short way for a constant may round differently, and a
            // knob on its way through the same values would then sound different from one at rest.
            let mut value = [zero_to_one((from + 0.0 + add) * mul)];
            to_values(self.param, &mut value);
            self.hold(value[0]);
        } else {
            self.move_along(inputs, from, to, frames);
        }
        &self.values[..frames]
    }

    /// Has every value be this one, which they mostly are already.
    fn hold(&mut self, value: f32) {
        let bits = Some(value.to_bits());
        if self.held != bits {
            self.values.fill(value);
            self.held = bits;
        }
    }

    /// The block's values, each worked out: the setting on its way, or a source that moves.
    fn move_along(&mut self, inputs: &Inputs<'_>, from: f32, to: f32, frames: usize) {
        self.held = None;
        let (add, mul) = (&mut self.add[..frames], &mut self.mul[..frames]);
        let moved =
            (self.param.modulated_by).is_some_and(|port| modulation(inputs, port, add, mul));
        let step = (to - from) / frames.max(1) as f32;
        let values = &mut self.values[..frames];
        if moved {
            for i in 0..frames {
                let at = from + step * (i + 1) as f32;
                // `max` first: a NaN becomes 0.
                values[i] = zero_to_one((at + add[i]) * mul[i]);
            }
        } else {
            for (i, v) in values.iter_mut().enumerate() {
                *v = from + step * (i + 1) as f32;
            }
        }
        to_values(self.param, values);
    }

    /// The value at `frame` of the block, after [`fill`](Lane::fill).
    #[inline]
    pub fn at(&self, frame: usize) -> f32 {
        self.values
            .get(frame)
            .copied()
            .unwrap_or(self.param.min as f32)
    }

    /// The block's one value if it does not move, after [`fill`](Lane::fill): a
    /// node may take a cheaper path then.
    #[inline]
    pub fn constant(&self) -> Option<f32> {
        self.constant
    }
}

/// A position held to a parameter's range; 0 for what is no number.
#[inline(always)]
fn zero_to_one(at: f32) -> f32 {
    fast::min(fast::max(at, 0.0), 1.0)
}

/// Turns positions in a parameter's range into its values.
#[inline(always)]
fn to_values(param: &ParamSpec, at: &mut [f32]) {
    let (min, max) = (param.min as f32, param.max as f32);
    match param.curve {
        Curve::Linear => {
            for v in at.iter_mut() {
                *v = min + *v * (max - min);
            }
        }
        Curve::Log => {
            let octaves = (max / min).log2();
            for v in at.iter_mut() {
                *v = min * exp2(*v * octaves);
            }
        }
    }
}

/// The pitch a generator plays: the voice's (`GlobalFrequency`), times and plus
/// what `FrequencyMod` brings, moved by `DetuneMod` in semitones, all as the
/// built-in oscillators read them, and by a tuning of the node's own.
pub struct Pitch {
    ratio: f32,
    add: Vec<f32>,
    mul: Vec<f32>,
    hz: Vec<f32>,
    max_hz: f32,
    /// The bits of the number that all of `hz` holds from the block before.
    held: Option<u32>,
    constant: Option<f32>,
}

impl Pitch {
    pub fn new(ctx: &Context) -> Pitch {
        Pitch {
            ratio: 1.0,
            add: vec![0.0; ctx.block_size],
            mul: vec![1.0; ctx.block_size],
            hz: vec![440.0; ctx.block_size],
            max_hz: 0.49 * ctx.sample_rate,
            held: None,
            constant: None,
        }
    }

    /// The node's own tuning, in semitones.
    pub fn tune(&mut self, semitones: f32) {
        self.ratio = (semitones / 12.0).exp2();
    }

    /// The block's frequencies in Hz, one per frame, within 1 Hz and just under
    /// half the sample rate.
    pub fn fill(&mut self, inputs: &Inputs<'_>, frames: usize) -> &[f32] {
        let frames = frames.min(self.hz.len());
        let base: &[f32] = match inputs.get(&PortId::GlobalFrequency) {
            Some([source, ..]) if !source.buffer.is_empty() => source.buffer,
            _ => &[440.0],
        };
        let still =
            !connected(inputs, PortId::FrequencyMod) && !connected(inputs, PortId::DetuneMod);
        self.constant = (flat(base).filter(|_| still && frames > 0))
            .map(|hz| fast::min(fast::max(hz * self.ratio, 1.0), self.max_hz));
        match self.constant {
            Some(hz) if self.held == Some(hz.to_bits()) => {}
            Some(hz) => {
                self.hz.fill(hz);
                self.held = Some(hz.to_bits());
            }
            None => self.move_along(inputs, base, frames),
        }
        &self.hz[..frames]
    }

    /// The block's frequencies, each worked out.
    fn move_along(&mut self, inputs: &Inputs<'_>, base: &[f32], frames: usize) {
        self.held = None;
        let (add, mul) = (&mut self.add[..frames], &mut self.mul[..frames]);
        let hz = &mut self.hz[..frames];
        let n = base.len().min(frames);
        hz[..n].copy_from_slice(&base[..n]);
        hz[n..].fill(base[base.len() - 1]);
        for h in hz.iter_mut() {
            *h *= self.ratio;
        }
        if modulation(inputs, PortId::FrequencyMod, add, mul) {
            for i in 0..frames {
                hz[i] = (hz[i] + add[i]) * mul[i];
            }
        }
        if modulation(inputs, PortId::DetuneMod, add, mul) {
            for i in 0..frames {
                hz[i] *= semitones(add[i] * mul[i]);
            }
        }
        for h in hz.iter_mut() {
            *h = fast::min(fast::max(*h, 1.0), self.max_hz);
        }
    }

    /// The frequency at `frame` of the block, after `fill`.
    #[inline]
    pub fn at(&self, frame: usize) -> f32 {
        self.hz.get(frame).copied().unwrap_or(440.0)
    }

    /// The block's one frequency if it does not move, after `fill`.
    #[inline]
    pub fn constant(&self) -> Option<f32> {
        self.constant
    }
}

/// The voice's gate (`GlobalGate` or `CombinedGate`, whichever the node has) as
/// edges.
#[derive(Default)]
pub struct Gate {
    level: f32,
}

/// What the gate does at a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// The note starts here.
    On,
    /// The note is let go here.
    Off,
}

impl Gate {
    pub fn is_on(&self) -> bool {
        self.level > 0.0
    }

    pub fn reset(&mut self) {
        self.level = 0.0;
    }

    /// The first edge at frame `from` or later, and its frame. Render up to it,
    /// act on it, and ask again from the frame after it.
    pub fn next(
        &mut self,
        inputs: &Inputs<'_>,
        port: PortId,
        from: usize,
        frames: usize,
    ) -> Option<(usize, Edge)> {
        let sources = inputs.get(&port).unwrap_or(&[]);
        let was = self.is_on();
        // Nearly every block: the gate is up all through, or down.
        let still = (sources.iter()).try_fold(0.0, |level, source| {
            Some(level + flat(source.buffer.get(from..frames)?)? * source.amount)
        });
        if let Some(level) = still.filter(|_| from < frames) {
            self.level = level;
            let edge = if was { Edge::Off } else { Edge::On };
            return (self.is_on() != was).then_some((from, edge));
        }
        for i in from..frames {
            let level: f32 = sources
                .iter()
                .map(|s| s.buffer.get(i).copied().unwrap_or(0.0) * s.amount)
                .sum();
            self.level = level;
            if self.is_on() != was {
                return Some((i, if was { Edge::Off } else { Edge::On }));
            }
        }
        None
    }
}

/// How hard the note is struck, 0 to 1, as the `GlobalVelocity` input has it at
/// `frame` (read it where the gate opens and keep it: the next note's comes
/// early for a voice that still rings). 1 if nothing is connected, and for a 0: a
/// host that plays no velocities sends that, and no note is struck with it.
pub fn velocity(inputs: &Inputs<'_>, frame: usize) -> f32 {
    told_velocity(inputs, frame).unwrap_or(1.0)
}

/// The same for a node that has something better to do than strike as hard as it can when
/// nobody says.
pub fn told_velocity(inputs: &Inputs<'_>, frame: usize) -> Option<f32> {
    let sources = inputs.get(&PortId::GlobalVelocity)?;
    let level: f32 = sources
        .iter()
        .map(|s| s.buffer.get(frame).copied().unwrap_or(0.0) * s.amount)
        .sum();
    (level > 0.0).then(|| level.min(1.0))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::ModulationTransformation;
    use crate::modules::ring_mod::RingMod;
    use crate::modules::zdf_filter::ZdfFilter;
    use crate::modules::VoiceModule;

    const RATE: f32 = 48_000.0;

    fn source(buffer: &[f32], amount: f32, mod_type: ModulationType) -> ModulationSource<'_> {
        ModulationSource {
            buffer,
            amount,
            mod_type,
            transformation: ModulationTransformation::None,
        }
    }

    #[test]
    fn a_lane_glides_to_its_setting_and_takes_modulation() {
        let ctx = Context {
            sample_rate: RATE,
            block_size: 128,
            seed: 1,
        };
        // Depth, 0..1, modulated by ParamMod1.
        let mut lane = Lane::of(&RingMod::SPEC, 2, &ctx);
        let none = Inputs::new();
        lane.set(0.25);
        assert_eq!(
            lane.fill(&none, 128)[0],
            0.25,
            "a first setting is there at once"
        );
        assert_eq!(lane.constant(), Some(0.25));
        lane.set(0.75);
        let mut last = 0.25;
        for _ in 0..40 {
            for v in lane.fill(&none, 128) {
                assert!(*v >= last && *v - last < 0.01, "smooth: {last} to {v}");
                last = *v;
            }
        }
        assert_eq!(lane.constant(), Some(0.75));
        let half = [0.5; 128];
        let sources = [
            source(&half, 0.2, ModulationType::Additive),
            source(&half, 1.0, ModulationType::VCA),
        ];
        let mut inputs = Inputs::new();
        inputs.insert(PortId::ParamMod1, &sources);
        assert!((lane.fill(&inputs, 128)[5] - 0.425).abs() < 1e-6);
        assert_eq!(lane.constant(), None);
        // A NaN from a source does not get through.
        let bad = [f32::NAN; 128];
        let sources = [source(&bad, 1.0, ModulationType::Additive)];
        let mut inputs = Inputs::new();
        inputs.insert(PortId::ParamMod1, &sources);
        assert!(lane.fill(&inputs, 128).iter().all(|v| v.is_finite()));
    }

    #[test]
    fn the_gate_finds_every_edge() {
        let mut level = [0.0; 64];
        level[10..20].fill(1.0);
        level[40..].fill(0.8);
        let sources = [source(&level, 1.0, ModulationType::Additive)];
        let mut inputs = Inputs::new();
        inputs.insert(PortId::GlobalGate, &sources);
        let mut gate = Gate::default();
        let mut edges = Vec::new();
        let mut at = 0;
        while let Some((i, edge)) = gate.next(&inputs, PortId::GlobalGate, at, 64) {
            edges.push((i, edge));
            at = i + 1;
        }
        assert_eq!(edges, [(10, Edge::On), (20, Edge::Off), (40, Edge::On)]);
        assert!(gate.is_on());
    }

    /// Blocks as a voice's controls bring them: still ones, a step, a ramp, rubbish.
    fn blocks() -> Vec<[f32; 128]> {
        let mut blocks: Vec<_> = [0.0, -0.0, 0.3, 1.0, -0.7, 5.0, f32::NAN, f32::INFINITY]
            .map(|x| [x; 128])
            .into();
        let mut step = [0.3; 128];
        step[127] = 0.31;
        blocks.push(step);
        let mut bump = [0.3; 128];
        bump[60] = 0.2;
        blocks.push(bump);
        blocks.push(std::array::from_fn(|i| i as f32 / 128.0));
        blocks
    }

    #[test]
    fn only_a_block_of_one_number_is_flat() {
        for block in blocks() {
            let one = block.iter().all(|x| x.to_bits() == block[0].to_bits());
            let want = (one && !block[0].is_nan()).then_some(block[0].to_bits());
            assert_eq!(flat(&block).map(f32::to_bits), want, "{:?}", &block[..3]);
        }
        assert_eq!(flat(&[]), None);
        assert_eq!(flat(&[2.0]), Some(2.0));
    }

    /// The short way of a control against the long one, over every kind of source, the block
    /// before having been of any kind too.
    #[test]
    fn a_control_that_holds_still_has_the_very_values_of_one_worked_out_in_full() {
        use ModulationTransformation as T;
        let ctx = Context {
            sample_rate: RATE,
            block_size: 128,
            seed: 1,
        };
        let bits = |x: &[f32]| x.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let steady = [0.6; 128];
        let mut curves = Vec::new();
        let of = |spec: &'static NodeSpec| (0..spec.params.len()).map(move |index| (spec, index));
        for (spec, index) in of(&RingMod::SPEC).chain(of(&ZdfFilter::SPEC)) {
            let Some(port) = spec.params[index].modulated_by else {
                continue;
            };
            curves.push(spec.params[index].curve);
            let mut short = Lane::of(spec, index, &ctx);
            let mut long = Lane::of(spec, index, &ctx);
            let kinds = [
                ModulationType::Additive,
                ModulationType::VCA,
                ModulationType::Bipolar,
            ];
            for (kind, transformation) in kinds
                .into_iter()
                .flat_map(|k| [T::None, T::Invert, T::Square, T::Cube].map(|t| (k, t)))
            {
                for block in blocks() {
                    let first = ModulationSource {
                        transformation,
                        ..source(&block, 0.8, kind)
                    };
                    let sources = [first, source(&steady, 0.4, ModulationType::Additive)];
                    for sources in [&sources[..1], &sources] {
                        let mut inputs = Inputs::new();
                        inputs.insert(port, sources);
                        let at = long.current;
                        long.move_along(&inputs, at, at, 128);
                        assert_eq!(bits(short.fill(&inputs, 128)), bits(&long.values));
                        assert_eq!(short.constant(), None);
                    }
                }
                // And with nothing wired in between.
                let setting = short.param.value_at(short.current);
                assert_eq!(short.fill(&Inputs::new(), 128), [setting; 128]);
                assert_eq!(short.constant(), Some(setting));
            }
        }
        assert!(curves.contains(&Curve::Log) && curves.contains(&Curve::Linear));
    }

    #[test]
    fn a_pitch_that_holds_still_has_the_very_values_of_one_worked_out_in_full() {
        let ctx = Context {
            sample_rate: RATE,
            block_size: 128,
            seed: 1,
        };
        let (mut short, mut long) = (Pitch::new(&ctx), Pitch::new(&ctx));
        for tuning in [0.0, 7.0, -0.13] {
            short.tune(tuning);
            long.tune(tuning);
            for block in blocks() {
                let hz = block.map(|x| x * 440.0);
                let sources = [source(&hz, 1.0, ModulationType::Additive)];
                let mut inputs = Inputs::new();
                inputs.insert(PortId::GlobalFrequency, &sources);
                long.move_along(&inputs, &hz, 128);
                let same = short.fill(&inputs, 128).iter().zip(&long.hz);
                assert!(same.into_iter().all(|(a, b)| a.to_bits() == b.to_bits()));
                assert_eq!(short.constant(), flat(&hz).map(|_| long.hz[0]));
                // A vibrato that rests is one all the same: the node must not take it for none.
                inputs.insert(PortId::DetuneMod, &sources);
                short.fill(&inputs, 128);
                assert_eq!(short.constant(), None);
            }
        }
    }

    #[test]
    fn the_gate_finds_the_same_edges_the_short_way() {
        let mut gate = Gate::default();
        let mut on = false;
        let blocks = blocks();
        for (n, block) in blocks.iter().chain(blocks.iter().rev()).enumerate() {
            let sources = [
                source(block, 0.5, ModulationType::Additive),
                source(&blocks[n * 7 % blocks.len()], 1.0, ModulationType::Additive),
            ];
            for sources in [&sources[..1], &sources, &[]] {
                // Added up frame by frame.
                let mut wanted = Vec::new();
                for i in 0..128 {
                    let level: f32 = sources.iter().map(|s| s.buffer[i] * s.amount).sum();
                    if (level > 0.0) != on {
                        wanted.push((i, if on { Edge::Off } else { Edge::On }));
                        on = !on;
                    }
                }
                let mut inputs = Inputs::new();
                inputs.insert(PortId::GlobalGate, sources);
                let (mut edges, mut at) = (Vec::new(), 0);
                while let Some((i, edge)) = gate.next(&inputs, PortId::GlobalGate, at, 128) {
                    edges.push((i, edge));
                    at = i + 1;
                }
                assert_eq!(edges, wanted);
                assert_eq!(gate.is_on(), on);
            }
        }
    }

    #[test]
    fn velocity_is_full_when_the_host_sends_none() {
        assert_eq!(velocity(&Inputs::new(), 3), 1.0);
        let mut level = [0.0; 8];
        level[4..].fill(0.4);
        let sources = [source(&level, 1.0, ModulationType::Additive)];
        let mut inputs = Inputs::new();
        inputs.insert(PortId::GlobalVelocity, &sources);
        assert_eq!(velocity(&inputs, 0), 1.0);
        assert_eq!(velocity(&inputs, 4), 0.4);
    }
}
