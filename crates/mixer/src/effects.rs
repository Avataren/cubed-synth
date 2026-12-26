//! The mixer's built-in effects, described as plain data (a kind and its
//! parameter values) so a host can save them in a layout, send them across
//! a message port, and change their parameters while they run
//! (`Command::SetInsertParam`).

use cubed_dsp::beat::{DOTTED_EIGHTH, NOTE_VALUES};
use cubed_dsp::biquad::{Biquad, Filter, FilterType};
use cubed_dsp::catalog::{NodeSpec, ParamKind};
use cubed_dsp::nodes::{
    Bitcrusher, Chorus, Compressor, Delay, Freeverb, Limiter, LimiterMode, Saturation,
};
use cubed_dsp::{modules, AudioNode, Beat, StereoEffect};

use crate::eq::EqInsert;
use crate::insert::Insert;

/// The most parameters an effect has (the equaliser's: two switches and five
/// for each of its bands).
pub const MAX_PARAMS: usize = crate::eq::PARAM_COUNT;

/// The longest delay the delay effect is built for.
const MAX_DELAY_MS: f32 = 2000.0;
/// The longest base delay the chorus is built for.
const MAX_CHORUS_MS: f32 = 40.0;
/// How fast a filter's cutoff glides to a new value.
const FILTER_GLIDE_SECONDS: f32 = 0.03;

/// A built-in effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EffectKind {
    Reverb,
    Delay,
    LowPass,
    HighPass,
    Compressor,
    Limiter,
    Chorus,
    Saturation,
    Bitcrusher,
    /// A ten-band parametric equaliser (see [`crate::eq`]); added after the
    /// others so that their numbers in the byte protocol stay as they were.
    Eq,
    /// The effect modules of `cubed-dsp`, from here on: rooms, halls and plates.
    Space,
    /// Chorus, string ensemble, dimension, flanger and phaser.
    Motion,
    /// An echo that behaves like a tape machine, or a clean one.
    TapeDelay,
    /// The rotating horn and drum of an organ's speaker.
    Rotary,
    /// A guitar amplifier with its cabinet.
    Amp,
}

/// One of an effect's parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParamInfo {
    /// snake_case, as saved in layouts.
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    /// "dB", "ms", "Hz" or "" (a plain amount).
    pub unit: &'static str,
}

pub(crate) const fn param(
    name: &'static str,
    min: f32,
    max: f32,
    default: f32,
    unit: &'static str,
) -> ParamInfo {
    ParamInfo {
        name,
        min,
        max,
        default,
        unit,
    }
}

const REVERB: [ParamInfo; 6] = [
    param("room_size", 0.0, 1.0, 0.8, ""),
    param("damping", 0.0, 1.0, 0.5, ""),
    param("wet", 0.0, 1.0, 0.3, ""),
    param("dry", 0.0, 1.0, 1.0, ""),
    param("width", 0.0, 1.0, 1.0, ""),
    // 1: the decay is that of 48 kHz whatever the sample rate.
    param("mode", 0.0, 1.0, 0.0, ""),
];
/// The parameters of an effect module, from its own description. All but the first,
/// which switches it on: an insert has its bypass for that. A switch goes from 0 to 1,
/// a choice from 0 to the last.
const fn of_module<const N: usize>(spec: &NodeSpec) -> [ParamInfo; N] {
    assert!(spec.params.len() == N + 1);
    let mut params = [param("", 0.0, 0.0, 0.0, ""); N];
    let mut i = 0;
    while i < N {
        let from = &spec.params[i + 1];
        let (min, max) = match from.kind {
            ParamKind::Bool => (0.0, 1.0),
            ParamKind::Enum => (0.0, from.options.len() as f32 - 1.0),
            ParamKind::Int | ParamKind::Float => (from.min as f32, from.max as f32),
        };
        params[i] = param(from.key, min, max, from.default as f32, from.unit);
        i += 1;
    }
    params
}

const fn module_spec(name: &str) -> &'static NodeSpec {
    const fn same(a: &[u8], b: &[u8]) -> bool {
        let mut i = 0;
        while i < a.len() && i < b.len() && a[i] == b[i] {
            i += 1;
        }
        i == a.len() && i == b.len()
    }
    let mut i = 0;
    while !same(
        modules::EFFECT_MODULES[i].spec.type_name.as_bytes(),
        name.as_bytes(),
    ) {
        i += 1;
    }
    &modules::EFFECT_MODULES[i].spec
}

const SPACE: [ParamInfo; 15] = of_module(module_spec("space"));
const MOTION: [ParamInfo; 10] = of_module(module_spec("motion"));
const TAPE_DELAY: [ParamInfo; 12] = of_module(module_spec("tape_delay"));
const ROTARY: [ParamInfo; 11] = of_module(module_spec("rotary"));
const AMP: [ParamInfo; 10] = of_module(module_spec("amp"));

const DELAY: [ParamInfo; 5] = [
    param("time_ms", 1.0, MAX_DELAY_MS, 350.0, "ms"),
    param("feedback", 0.0, 0.95, 0.35, ""),
    param("mix", 0.0, 1.0, 0.3, ""),
    // 1: the time is a note value at the song's tempo, one of `cubed_dsp::NOTE_VALUES`.
    param("tempo_sync", 0.0, 1.0, 0.0, ""),
    param(
        "division",
        0.0,
        NOTE_VALUES.len() as f32 - 1.0,
        DOTTED_EIGHTH as f32,
        "",
    ),
];
const LOW_PASS: [ParamInfo; 2] = [
    param("cutoff_hz", 20.0, 20_000.0, 1_000.0, "Hz"),
    param("q", 0.1, 10.0, 0.707, ""),
];
const HIGH_PASS: [ParamInfo; 2] = [
    param("cutoff_hz", 20.0, 20_000.0, 200.0, "Hz"),
    param("q", 0.1, 10.0, 0.707, ""),
];
const COMPRESSOR: [ParamInfo; 7] = [
    param("threshold_db", -60.0, 0.0, -18.0, "dB"),
    param("ratio", 1.0, 20.0, 4.0, ""),
    param("attack_ms", 0.1, 200.0, 10.0, "ms"),
    param("release_ms", 5.0, 2000.0, 120.0, "ms"),
    param("makeup_db", 0.0, 24.0, 0.0, "dB"),
    param("mix", 0.0, 1.0, 1.0, ""),
    // 0: classic, 1: smooth.
    param("mode", 0.0, 1.0, 0.0, ""),
];
const LIMITER: [ParamInfo; 3] = [
    param("threshold_db", -24.0, 0.0, -1.0, "dB"),
    param("release_ms", 5.0, 1000.0, 50.0, "ms"),
    // 0: classic, 1: no sample over the threshold, 2: nor anything between them.
    param("mode", 0.0, 2.0, 0.0, ""),
];
const CHORUS: [ParamInfo; 6] = [
    param("delay_ms", 1.0, MAX_CHORUS_MS, 15.0, "ms"),
    param("depth_ms", 0.0, 20.0, 5.0, "ms"),
    param("rate_hz", 0.01, 10.0, 0.5, "Hz"),
    param("feedback", 0.0, 0.9, 0.2, ""),
    param("mix", 0.0, 1.0, 0.4, ""),
    // 0: classic, 1: clean.
    param("mode", 0.0, 1.0, 0.0, ""),
];
const SATURATION: [ParamInfo; 3] = [
    param("drive", 0.1, 10.0, 2.0, ""),
    param("mix", 0.0, 1.0, 0.5, ""),
    // 1: at twice the rate, so that bright sounds do not fold back harshly.
    param("mode", 0.0, 1.0, 0.0, ""),
];
const BITCRUSHER: [ParamInfo; 4] = [
    param("bits", 1.0, 16.0, 8.0, ""),
    param("downsample", 1.0, 32.0, 4.0, ""),
    param("mix", 0.0, 1.0, 1.0, ""),
    // 1: a step at zero, so that silence stays silent.
    param("mode", 0.0, 1.0, 0.0, ""),
];

impl EffectKind {
    pub const ALL: [EffectKind; 15] = [
        EffectKind::Reverb,
        EffectKind::Delay,
        EffectKind::LowPass,
        EffectKind::HighPass,
        EffectKind::Compressor,
        EffectKind::Limiter,
        EffectKind::Chorus,
        EffectKind::Saturation,
        EffectKind::Bitcrusher,
        EffectKind::Eq,
        EffectKind::Space,
        EffectKind::Motion,
        EffectKind::TapeDelay,
        EffectKind::Rotary,
        EffectKind::Amp,
    ];

    /// snake_case, as saved in layouts.
    pub fn name(self) -> &'static str {
        match self {
            EffectKind::Reverb => "reverb",
            EffectKind::Delay => "delay",
            EffectKind::LowPass => "low_pass",
            EffectKind::HighPass => "high_pass",
            EffectKind::Compressor => "compressor",
            EffectKind::Limiter => "limiter",
            EffectKind::Chorus => "chorus",
            EffectKind::Saturation => "saturation",
            EffectKind::Bitcrusher => "bitcrusher",
            EffectKind::Eq => "eq",
            EffectKind::Space => "space",
            EffectKind::Motion => "motion",
            EffectKind::TapeDelay => "tape_delay",
            EffectKind::Rotary => "rotary",
            EffectKind::Amp => "amp",
        }
    }

    pub fn from_name(name: &str) -> Option<EffectKind> {
        EffectKind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// The kind's number in the byte protocol.
    pub fn index(self) -> u8 {
        EffectKind::ALL
            .iter()
            .position(|&k| k == self)
            .expect("listed") as u8
    }

    pub fn from_index(index: u8) -> Option<EffectKind> {
        EffectKind::ALL.get(index as usize).copied()
    }

    pub fn params(self) -> &'static [ParamInfo] {
        match self {
            EffectKind::Reverb => &REVERB,
            EffectKind::Delay => &DELAY,
            EffectKind::LowPass => &LOW_PASS,
            EffectKind::HighPass => &HIGH_PASS,
            EffectKind::Compressor => &COMPRESSOR,
            EffectKind::Limiter => &LIMITER,
            EffectKind::Chorus => &CHORUS,
            EffectKind::Saturation => &SATURATION,
            EffectKind::Bitcrusher => &BITCRUSHER,
            EffectKind::Eq => &crate::eq::PARAMS,
            EffectKind::Space => &SPACE,
            EffectKind::Motion => &MOTION,
            EffectKind::TapeDelay => &TAPE_DELAY,
            EffectKind::Rotary => &ROTARY,
            EffectKind::Amp => &AMP,
        }
    }

    /// The index of the named parameter.
    pub fn param(self, name: &str) -> Option<usize> {
        self.params().iter().position(|p| p.name == name)
    }
}

/// An effect and its parameter values (in the order of `kind.params()`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effect {
    pub kind: EffectKind,
    pub params: [f32; MAX_PARAMS],
}

impl Effect {
    /// The effect with its default parameters.
    pub fn new(kind: EffectKind) -> Effect {
        let mut params = [0.0; MAX_PARAMS];
        for (value, info) in params.iter_mut().zip(kind.params()) {
            *value = info.default;
        }
        Effect { kind, params }
    }

    /// Sets the named parameter (clamped to its range); false if the effect
    /// has no such parameter.
    pub fn set(&mut self, name: &str, value: f32) -> bool {
        match self.kind.param(name) {
            Some(i) => {
                self.params[i] = clamp_param(self.kind, i, value);
                true
            }
            None => false,
        }
    }

    pub fn get(&self, name: &str) -> Option<f32> {
        self.kind.param(name).map(|i| self.params[i])
    }

    /// Builds the effect as an insert, for blocks up to `max_block` frames.
    /// Build it off the audio thread.
    pub fn build(&self, sample_rate: f32, max_block: usize) -> Box<dyn Insert> {
        let p = |i: usize| clamp_param(self.kind, i, self.params[i]);
        let sr = sample_rate.max(1.0);
        let mut insert: Box<dyn Insert> = match self.kind {
            EffectKind::Reverb => node(
                self.kind,
                {
                    let mut reverb = Freeverb::new(sr, p(0), p(1), p(2), p(3), p(4));
                    reverb.set_rate_free(p(5) >= 0.5);
                    reverb
                },
                |n, i, v| match i {
                    0 => n.set_room_size(v),
                    1 => n.set_damp(v),
                    2 => n.set_wet(v),
                    3 => n.set_dry(v),
                    4 => n.set_width(v),
                    _ => n.set_rate_free(v >= 0.5),
                },
            ),
            EffectKind::Delay => node(
                self.kind,
                {
                    let mut delay = Delay::new(sr, MAX_DELAY_MS, p(0), p(1), p(2));
                    delay.set_tempo_sync(p(3) >= 0.5);
                    delay.set_division(p(4).round() as usize);
                    delay
                },
                |n, i, v| match i {
                    0 => n.set_delay_ms(v),
                    1 => n.set_feedback(v),
                    2 => n.set_mix(v),
                    3 => n.set_tempo_sync(v >= 0.5),
                    _ => n.set_division(v.round() as usize),
                },
            ),
            EffectKind::LowPass | EffectKind::HighPass => {
                Box::new(FilterInsert::new(self.kind, sr, p(0), p(1)))
            }
            EffectKind::Compressor => node(
                self.kind,
                {
                    let mut comp = Compressor::new(sr, p(0), p(1), p(2), p(3), p(4), p(5));
                    comp.set_smooth(p(6) >= 0.5);
                    comp
                },
                |n, i, v| match i {
                    0 => n.set_threshold_db(v),
                    1 => n.set_ratio(v),
                    2 => n.set_attack_ms(v),
                    3 => n.set_release_ms(v),
                    4 => n.set_makeup_gain_db(v),
                    5 => n.set_mix(v),
                    _ => n.set_smooth(v >= 0.5),
                },
            ),
            EffectKind::Limiter => node(
                self.kind,
                {
                    let mut limiter = Limiter::new(sr, p(0), 0.1, p(1), 1.5, true);
                    limiter.set_mode(LimiterMode::from_index(p(2).round() as i32));
                    limiter
                },
                |n, i, v| match i {
                    0 => n.set_threshold_db(v),
                    1 => n.set_release_ms(v),
                    _ => n.set_mode(LimiterMode::from_index(v.round() as i32)),
                },
            ),
            EffectKind::Chorus => node(
                self.kind,
                {
                    let mut chorus =
                        Chorus::new(sr, MAX_CHORUS_MS, p(0), p(1), p(2), p(3), p(4), 90.0);
                    chorus.set_clean(p(5) >= 0.5);
                    chorus
                },
                |n, i, v| match i {
                    0 => n.set_base_delay_ms(v),
                    1 => n.set_depth_ms(v),
                    2 => n.set_rate_hz(v),
                    3 => n.set_feedback(v),
                    4 => n.set_mix(v),
                    _ => n.set_clean(v >= 0.5),
                },
            ),
            EffectKind::Saturation => {
                let mut saturation = Saturation::new(p(0), p(1));
                saturation.set_oversampling(p(2).round() as u32 + 1);
                node(self.kind, saturation, |n, i, v| match i {
                    0 => n.set_drive(v),
                    1 => n.set_mix(v),
                    _ => n.set_oversampling(v.round() as u32 + 1),
                })
            }
            EffectKind::Bitcrusher => node(
                self.kind,
                {
                    let mut crusher =
                        Bitcrusher::new(p(0).round() as u8, p(1).round() as usize, p(2));
                    crusher.set_centered(p(3) >= 0.5);
                    crusher
                },
                |n, i, v| match i {
                    0 => n.set_bits(v.round() as u8),
                    1 => n.set_downsample_factor(v.round() as usize),
                    2 => n.set_mix(v),
                    _ => n.set_centered(v >= 0.5),
                },
            ),
            EffectKind::Eq => Box::new(EqInsert::new(sr, &self.params)),
            EffectKind::Space
            | EffectKind::Motion
            | EffectKind::TapeDelay
            | EffectKind::Rotary
            | EffectKind::Amp => {
                let mut module = ModuleInsert::new(self.kind.name(), sr, max_block)
                    .expect("the kind is named after its module");
                for i in 0..self.kind.params().len() {
                    module.set_param(i, p(i));
                }
                Box::new(module)
            }
        };
        // One block of silence sizes any buffers the effect grows on first use.
        let (mut left, mut right) = (vec![0.0; max_block.max(1)], vec![0.0; max_block.max(1)]);
        insert.process(&mut left, &mut right);
        insert.reset();
        insert
    }
}

pub(crate) fn clamp_param(kind: EffectKind, index: usize, value: f32) -> f32 {
    match kind.params().get(index) {
        Some(info) if value.is_finite() => value.clamp(info.min, info.max),
        Some(info) => info.default,
        None => 0.0,
    }
}

/// A `cubed-dsp` node as an insert, with its parameter setters.
struct NodeInsert<N> {
    kind: EffectKind,
    node: N,
    set: fn(&mut N, usize, f32),
}

fn node<N: AudioNode + StereoEffect + Send + 'static>(
    kind: EffectKind,
    node: N,
    set: fn(&mut N, usize, f32),
) -> Box<dyn Insert> {
    Box::new(NodeInsert { kind, node, set })
}

impl<N: AudioNode + StereoEffect + Send> Insert for NodeInsert<N> {
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.node.process_stereo(left, right);
    }

    fn reset(&mut self) {
        AudioNode::reset(&mut self.node);
    }

    fn beat(&mut self, beat: &Beat) {
        self.node.beat(beat);
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if index < self.kind.params().len() {
            (self.set)(&mut self.node, index, clamp_param(self.kind, index, value));
        }
    }
}

/// An effect module of `cubed-dsp`. Parameter `i` is the module's `i + 1`: its
/// first switches it on, and it stays on here.
pub(crate) struct ModuleInsert(Box<dyn AudioNode>);

// SAFETY: what is boxed is always an effect module, and those are `Send`
// (`cubed_dsp::modules::EffectModule` asks for it); the registry's type forgets.
unsafe impl Send for ModuleInsert {}

impl ModuleInsert {
    /// `None` if there is no effect module of that name.
    pub(crate) fn new(name: &str, sample_rate: f32, max_block: usize) -> Option<ModuleInsert> {
        modules::spec_of(name).filter(|spec| spec.is_effect())?;
        modules::build(name, sample_rate, max_block).map(ModuleInsert)
    }
}

impl Insert for ModuleInsert {
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        if let Some(effect) = self.0.as_stereo_effect() {
            effect.process_stereo(left, right);
        }
    }

    fn reset(&mut self) {
        self.0.reset();
    }

    fn beat(&mut self, beat: &Beat) {
        if let Some(effect) = self.0.as_stereo_effect() {
            effect.beat(beat);
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if let Some(module) = self.0.as_module() {
            if let Some(spec) = module.spec().params.get(index + 1) {
                module.set_param(index + 1, spec.sanitize(value));
            }
        }
    }
}

/// A 12 dB/octave low- or high-pass whose cutoff glides, so sweeping it
/// (a door closing, going under water) does not zip.
struct FilterInsert {
    kind: EffectKind,
    filters: [Biquad; 2],
    sample_rate: f32,
    cutoff: f32,
    target_cutoff: f32,
}

impl FilterInsert {
    fn new(kind: EffectKind, sample_rate: f32, cutoff: f32, q: f32) -> FilterInsert {
        let filter_type = if kind == EffectKind::LowPass {
            FilterType::LowPass
        } else {
            FilterType::HighPass
        };
        let filter = Biquad::new(filter_type, sample_rate, cutoff, q, 0.0);
        FilterInsert {
            kind,
            filters: [filter, filter],
            sample_rate,
            cutoff,
            target_cutoff: cutoff,
        }
    }

    fn retune(&mut self, cutoff: f32, q: f32) {
        for f in &mut self.filters {
            f.frequency = cutoff.min(self.sample_rate * 0.49);
            f.q = q;
            f.update_coefficients();
        }
    }
}

impl Insert for FilterInsert {
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.cutoff != self.target_cutoff {
            // Glide on a log scale, once per block.
            let keep = (-(left.len() as f32) / (FILTER_GLIDE_SECONDS * self.sample_rate)).exp();
            let next = (self.target_cutoff.ln()
                + (self.cutoff.ln() - self.target_cutoff.ln()) * keep)
                .exp();
            self.cutoff = if (next / self.target_cutoff - 1.0).abs() < 1e-3 {
                self.target_cutoff
            } else {
                next
            };
            let q = self.filters[0].q;
            self.retune(self.cutoff, q);
        }
        let [l, r] = &mut self.filters;
        for s in left.iter_mut() {
            *s = l.process(*s);
        }
        for s in right.iter_mut() {
            *s = r.process(*s);
        }
    }

    fn reset(&mut self) {
        for f in &mut self.filters {
            Filter::reset(f);
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let value = clamp_param(self.kind, index, value);
        match index {
            0 => self.target_cutoff = value,
            1 => self.retune(self.cutoff, value),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_indices_and_defaults_round_trip() {
        for kind in EffectKind::ALL {
            assert_eq!(EffectKind::from_name(kind.name()), Some(kind));
            assert_eq!(EffectKind::from_index(kind.index()), Some(kind));
            assert!(kind.params().len() <= MAX_PARAMS);
            let effect = Effect::new(kind);
            for (i, info) in kind.params().iter().enumerate() {
                assert!(info.min <= info.default && info.default <= info.max);
                assert_eq!(effect.params[i], info.default);
            }
        }
        let mut reverb = Effect::new(EffectKind::Reverb);
        assert!(reverb.set("wet", 5.0));
        assert_eq!(reverb.get("wet"), Some(1.0), "clamped");
        assert!(!reverb.set("cutoff_hz", 100.0));
    }

    /// Layouts name a kind and its parameters, the byte protocol numbers them: both
    /// are for good. New ones go last.
    #[test]
    fn names_and_numbers_stay() {
        let names: Vec<&str> = EffectKind::ALL.iter().map(|k| k.name()).collect();
        assert_eq!(
            names.join(" "),
            "reverb delay low_pass high_pass compressor limiter chorus saturation bitcrusher \
             eq space motion tape_delay rotary amp"
        );
        let params = |kind: EffectKind| {
            let names: Vec<&str> = kind.params().iter().map(|p| p.name).collect();
            names.join(" ")
        };
        assert_eq!(
            params(EffectKind::Reverb),
            "room_size damping wet dry width mode"
        );
        assert_eq!(params(EffectKind::Saturation), "drive mix mode");
        assert_eq!(
            params(EffectKind::Delay),
            "time_ms feedback mix tempo_sync division"
        );
        assert_eq!(params(EffectKind::Bitcrusher), "bits downsample mix mode");
        assert_eq!(
            params(EffectKind::Space),
            "style size decay predelay low_decay high_decay low_cut high_cut early mod_depth \
             mod_rate width shimmer freeze mix"
        );
        assert_eq!(
            params(EffectKind::Motion),
            "mode rate depth delay feedback stages centre spread tone mix"
        );
        assert_eq!(
            params(EffectKind::TapeDelay),
            "mode time right_time feedback ping_pong low_cut high_cut wow drive mix tempo_sync \
             division"
        );
        assert_eq!(
            params(EffectKind::Rotary),
            "speed horn_slow horn_fast drum_ratio inertia drive depth mic_angle balance tone mix"
        );
        assert_eq!(
            params(EffectKind::Amp),
            "character drive tight bass middle treble cabinet mono level mix"
        );
    }

    /// The parameters reach the module they are named after.
    #[test]
    fn a_module_does_what_its_parameters_say() {
        let mut space = Effect::new(EffectKind::Space);
        assert!(space.set("mix", 1.0) && space.set("decay", 0.3) && space.set("predelay", 0.0));
        let tail = |effect: &Effect| {
            let mut insert = effect.build(48_000.0, 128);
            let mut late = 0.0f32;
            for block in 0..375 {
                let (mut left, mut right) = ([0.0; 128], [0.0; 128]);
                if block == 0 {
                    (left[0], right[0]) = (1.0, 1.0);
                }
                insert.process(&mut left, &mut right);
                if block > 280 {
                    late += left.iter().map(|x| x * x).sum::<f32>();
                }
            }
            late
        };
        let short = tail(&space);
        space.set("decay", 8.0);
        assert!(tail(&space) > 1e4 * short.max(1e-12));
        // All dry.
        space.set("mix", 0.0);
        assert_eq!(tail(&space), 0.0);
    }

    #[test]
    fn every_effect_builds_and_processes() {
        for kind in EffectKind::ALL {
            let mut insert = Effect::new(kind).build(48_000.0, 128);
            let mut left: Vec<f32> = (0..128).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
            let mut right = left.clone();
            for _ in 0..50 {
                insert.process(&mut left, &mut right);
            }
            assert!(left.iter().chain(&right).all(|s| s.is_finite()), "{kind:?}");
            for i in 0..MAX_PARAMS {
                insert.set_param(i, f32::NAN);
                insert.set_param(i, 1e9);
            }
            insert.process(&mut left, &mut right);
        }
    }

    /// A game moves every setting while a low note plays: no step, whatever it is.
    #[test]
    fn a_setting_moves_without_a_click() {
        let step = std::f32::consts::TAU * 100.0 / 48_000.0;
        let kinds = [
            EffectKind::Reverb,
            EffectKind::Delay,
            EffectKind::Compressor,
            EffectKind::Limiter,
            EffectKind::Chorus,
            EffectKind::Space,
            EffectKind::Motion,
            EffectKind::TapeDelay,
            EffectKind::Rotary,
            EffectKind::Amp,
        ];
        let mut clicks = Vec::new();
        for kind in kinds {
            for (index, info) in kind.params().iter().enumerate() {
                for value in [info.min, info.max] {
                    let mut insert = Effect::new(kind).build(48_000.0, 128);
                    // A whole number of periods, so that it goes on without a seam.
                    let mut out = vec![];
                    for turn in 0..60 {
                        if turn == 40 {
                            insert.set_param(index, value);
                        }
                        let mut left: Vec<f32> =
                            (0..1920).map(|i| 0.3 * (step * i as f32).sin()).collect();
                        let mut right = left.clone();
                        for (l, r) in left.chunks_mut(128).zip(right.chunks_mut(128)) {
                            insert.process(l, r);
                        }
                        out.extend(left);
                    }
                    let kink = |x: &[f32]| {
                        x.windows(3)
                            .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
                            .fold(0.0, f32::max)
                    };
                    let edit = 40 * 1920 - 2;
                    let worst = kink(&out[edit..edit + 1920]);
                    let rest = kink(&out[30 * 1920..edit]).max(kink(&out[55 * 1920..]));
                    if worst >= 2.0 * rest + 1e-3 {
                        clicks.push(format!(
                            "{kind:?} {} to {value}: {worst} against {rest}",
                            info.name
                        ));
                    }
                }
            }
        }
        assert!(clicks.is_empty(), "{clicks:#?}");
    }

    #[test]
    fn a_low_pass_glides_and_cuts_highs() {
        let mut lp = Effect::new(EffectKind::LowPass).build(48_000.0, 128);
        lp.set_param(0, 200.0);
        let tone = |hz: f32, lp: &mut Box<dyn Insert>| {
            let mut energy = 0.0;
            for block in 0..200 {
                let mut l: Vec<f32> = (0..128)
                    .map(|i| {
                        let t = (block * 128 + i) as f32 / 48_000.0;
                        (std::f32::consts::TAU * hz * t).sin()
                    })
                    .collect();
                let mut r = l.clone();
                lp.process(&mut l, &mut r);
                if block >= 100 {
                    energy += l.iter().map(|s| s * s).sum::<f32>();
                }
            }
            (energy / (100.0 * 128.0)).sqrt()
        };
        let low = tone(50.0, &mut lp);
        let high = tone(5_000.0, &mut lp);
        assert!(low > 0.6, "{low}");
        assert!(high < 0.01, "{high}");
    }
}
