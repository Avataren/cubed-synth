//! The effects a chain is made of: the names, the numbers and the parameters of all of them, once
//! and for everybody. A song's file and its operations (`cubed-tracker`) read them here, the
//! mixer's `EffectKind` is made from them, and so is what a page shows.
//!
//! All of it is for good. A file keeps a kind and a parameter by its name and leaves out what is
//! at its default, the byte protocol numbers both: so a name, a number, an order or a default
//! that changed would change songs that are already saved. New kinds go last, and so does a new
//! parameter in its list, with a default at which the effect sounds as before; a new behaviour is
//! a new value of `mode`.
//!
//! A kind that is an effect module of this crate ([`ChainKind::is_module`]) has its parameters
//! from the module's own description, all but the first, which switches a module on.
//!
//! A parameter with `options` holds the index of one of them, not the number it may say: the
//! slope `24` of a filter is 1. An amount from 0 to 1 has no unit.

use crate::beat::{DOTTED_EIGHTH, NOTE_VALUES};
use crate::catalog::{Curve, NodeSpec, ParamKind};
use crate::modules::{self, Module, CHAIN_MODULES, EFFECT_MODULES};
use crate::nodes::Limiter;

/// The longest echo of the kind `delay`.
pub const MAX_DELAY_MS: f32 = 2000.0;
/// The longest base delay of the kind `chorus`.
pub const MAX_CHORUS_MS: f32 = 40.0;
/// How far the kind `limiter` looks ahead, and so how late it is: the most that anything on a
/// track may be.
pub const LOOK_AHEAD_MS: f32 = 1.5;

/// How many bands the kind `eq` has.
pub const EQ_BANDS: usize = 10;
/// What the kind `eq` has for each band: `freq_hz`, `gain_db`, `q`, `enabled`, `type`.
pub const EQ_FIELDS: usize = 5;

/// An effect of a chain. Its number is its place here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ChainKind {
    Reverb,
    Delay,
    LowPass,
    HighPass,
    Compressor,
    Limiter,
    Chorus,
    Saturation,
    Bitcrusher,
    /// Ten bands in series.
    Eq,
    /// Rooms, halls and plates.
    Space,
    /// Chorus, string ensemble, dimension, flanger and phaser.
    Motion,
    /// An echo that behaves like a tape machine, or a clean one.
    TapeDelay,
    /// The rotating horn and drum of an organ's speaker.
    Rotary,
    /// A guitar amplifier with its cabinet.
    Amp,
    /// Cuts, shelves and bells, for a track and for a whole song.
    Equalizer,
    StereoWidth,
    /// One filter with a resonance, to sweep.
    Filter,
    Gate,
    DeEsser,
    Transients,
    /// Tape, tube and clipping at twice the rate.
    Drive,
    Tremolo,
    /// A compressor for the lows, one for the middle and one for the highs.
    Bands,
    /// The gain and the limiter at a song's end.
    Loudness,
}

/// Where an effect may stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainPlace {
    Track,
    Song,
    Both,
}

impl ChainPlace {
    pub fn name(self) -> &'static str {
        match self {
            ChainPlace::Track => "track",
            ChainPlace::Song => "song",
            ChainPlace::Both => "both",
        }
    }

    /// Whether the effect may stand in the song's chain (`true`) or in a track's.
    pub fn allows(self, song: bool) -> bool {
        match self {
            ChainPlace::Track => !song,
            ChainPlace::Song => song,
            ChainPlace::Both => true,
        }
    }
}

/// How a knob maps its travel to the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainCurve {
    Linear,
    /// Equal travel is an equal ratio.
    Log,
    /// Whole numbers only: a switch, a choice, a count.
    Step,
}

impl ChainCurve {
    pub fn name(self) -> &'static str {
        match self {
            ChainCurve::Linear => "linear",
            ChainCurve::Log => "log",
            ChainCurve::Step => "step",
        }
    }
}

/// One parameter of an effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChainParam {
    /// As a file has it.
    pub key: &'static str,
    /// As a screen shows it.
    pub name: &'static str,
    /// "dB", "ms", "Hz", "%", ... or "" (a plain amount).
    pub unit: &'static str,
    pub min: f32,
    pub max: f32,
    pub curve: ChainCurve,
    /// What a file without the key means.
    pub default: f32,
    /// What the values from 0 on are called; a switch has `Off` and `On`. Empty for a number.
    pub options: &'static [&'static str],
}

impl ChainParam {
    /// The value as the effect takes it: inside the range, whole where only whole ones count, the
    /// default for what is no number.
    pub fn sane(&self, value: f32) -> f32 {
        if !value.is_finite() {
            return self.default;
        }
        let value = value.clamp(self.min, self.max);
        match self.curve {
            ChainCurve::Step => value.round(),
            ChainCurve::Linear | ChainCurve::Log => value,
        }
    }

    const fn unit(mut self, unit: &'static str) -> ChainParam {
        self.unit = unit;
        self
    }

    const fn log(mut self) -> ChainParam {
        self.curve = ChainCurve::Log;
        self
    }

    /// Whole numbers only.
    const fn whole(mut self) -> ChainParam {
        self.curve = ChainCurve::Step;
        self
    }
}

const fn number(
    key: &'static str,
    name: &'static str,
    min: f32,
    max: f32,
    default: f32,
) -> ChainParam {
    ChainParam {
        key,
        name,
        unit: "",
        min,
        max,
        curve: ChainCurve::Linear,
        default,
        options: &[],
    }
}

const fn choice(
    key: &'static str,
    name: &'static str,
    options: &'static [&'static str],
    default: usize,
) -> ChainParam {
    let mut param = number(key, name, 0.0, options.len() as f32 - 1.0, default as f32).whole();
    param.options = options;
    param
}

const SWITCH: &[&str] = &["Off", "On"];

const REVERB: &[ChainParam] = &[
    number("room_size", "Room", 0.0, 1.0, 0.8),
    number("damping", "Damping", 0.0, 1.0, 0.5),
    number("wet", "Reverb", 0.0, 1.0, 0.3),
    number("dry", "Dry", 0.0, 1.0, 1.0),
    number("width", "Width", 0.0, 1.0, 1.0),
    // 1: the decay is that of 48 kHz whatever the sample rate.
    choice("mode", "Mode", &["Classic", "Any rate"], 0),
];
const DELAY: &[ChainParam] = &[
    number("time_ms", "Time", 1.0, MAX_DELAY_MS, 350.0)
        .unit("ms")
        .log(),
    number("feedback", "Feedback", 0.0, 0.95, 0.35),
    number("mix", "Mix", 0.0, 1.0, 0.3),
    // On: the time is a note value at the song's tempo.
    choice("tempo_sync", "Sync to the tempo", SWITCH, 0),
    choice("division", "Note", NOTE_VALUES, DOTTED_EIGHTH),
];
const LOW_PASS: &[ChainParam] = &[
    number("cutoff_hz", "Cutoff", 20.0, 20_000.0, 1_000.0)
        .unit("Hz")
        .log(),
    number("q", "Q", 0.1, 10.0, 0.707).log(),
];
const HIGH_PASS: &[ChainParam] = &[
    number("cutoff_hz", "Cutoff", 20.0, 20_000.0, 200.0)
        .unit("Hz")
        .log(),
    number("q", "Q", 0.1, 10.0, 0.707).log(),
];
const COMPRESSOR: &[ChainParam] = &[
    number("threshold_db", "Threshold", -60.0, 0.0, -18.0).unit("dB"),
    number("ratio", "Ratio", 1.0, 20.0, 4.0).log(),
    number("attack_ms", "Attack", 0.1, 200.0, 10.0)
        .unit("ms")
        .log(),
    number("release_ms", "Release", 5.0, 2000.0, 120.0)
        .unit("ms")
        .log(),
    number("makeup_db", "Make up", 0.0, 24.0, 0.0).unit("dB"),
    number("mix", "Mix", 0.0, 1.0, 1.0),
    choice("mode", "Mode", &["Classic", "Smooth"], 0),
    // What follows is the smooth one's.
    number("knee_db", "Knee", 0.0, 24.0, 6.0).unit("dB"),
    choice("auto_gain", "Auto make up", SWITCH, 0),
    // What it hears: everything, or only what is between these two (off at the ends).
    number("key_low_hz", "Hears above", 20.0, 1_000.0, 20.0)
        .unit("Hz")
        .log(),
    number("key_high_hz", "Hears below", 60.0, 20_000.0, 20_000.0)
        .unit("Hz")
        .log(),
];
const LIMITER: &[ChainParam] = &[
    number("threshold_db", "Ceiling", -24.0, 0.0, -1.0).unit("dB"),
    number("release_ms", "Release", 5.0, 1000.0, 50.0)
        .unit("ms")
        .log(),
    // Hard: no sample over the ceiling. True peak: nor anything between them.
    choice("mode", "Mode", &["Classic", "Hard", "True peak"], 0),
];
const CHORUS: &[ChainParam] = &[
    number("delay_ms", "Delay", 1.0, MAX_CHORUS_MS, 15.0)
        .unit("ms")
        .log(),
    number("depth_ms", "Depth", 0.0, 20.0, 5.0).unit("ms"),
    number("rate_hz", "Rate", 0.01, 10.0, 0.5).unit("Hz").log(),
    number("feedback", "Feedback", 0.0, 0.9, 0.2),
    number("mix", "Mix", 0.0, 1.0, 0.4),
    choice("mode", "Mode", &["Classic", "Clean"], 0),
];
const SATURATION: &[ChainParam] = &[
    number("drive", "Drive", 0.1, 10.0, 2.0).log(),
    number("mix", "Mix", 0.0, 1.0, 0.5),
    // Clean: at twice the rate, so that bright sounds do not fold back harshly.
    choice("mode", "Mode", &["Classic", "Clean"], 0),
];
const BITCRUSHER: &[ChainParam] = &[
    number("bits", "Bits", 1.0, 16.0, 8.0).whole(),
    number("downsample", "Rate divided by", 1.0, 32.0, 4.0).whole(),
    number("mix", "Mix", 0.0, 1.0, 1.0),
    // Centred: a step at zero, so that silence stays silent.
    choice("mode", "Mode", &["Classic", "Centred"], 0),
];

/// Q of the peaking bands of `eq`, and that of its shelves, which have Web Audio's slope with it.
const PEAKING_Q: f32 = 0.7;
const SHELF_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;
const BAND_TYPES: &[&str] = &["Low shelf", "Bell", "High shelf"];

macro_rules! eq_params {
    ($(($n:literal, $freq:expr, $q:expr, $type:expr)),* $(,)?) => {
        &[
            choice("bypass", "Bypass", SWITCH, 0),
            // On: the gains are the curve one sees, not those of the overlapping bands.
            choice("graphic", "Graphic", SWITCH, 0),
            $(
                number(concat!("band", $n, "_freq_hz"), concat!("Band ", $n), 20.0, 20_000.0, $freq)
                    .unit("Hz")
                    .log(),
                number(concat!("band", $n, "_gain_db"), concat!("Band ", $n, " gain"), -24.0, 24.0, 0.0)
                    .unit("dB"),
                number(concat!("band", $n, "_q"), concat!("Band ", $n, " Q"), 0.1, 10.0, $q).log(),
                choice(concat!("band", $n, "_enabled"), concat!("Band ", $n, " on"), SWITCH, 1),
                choice(concat!("band", $n, "_type"), concat!("Band ", $n, " type"), BAND_TYPES, $type),
            )*
        ]
    };
}

const EQ: &[ChainParam] = eq_params![
    (1, 31.0, SHELF_Q, 0),
    (2, 62.0, PEAKING_Q, 1),
    (3, 125.0, PEAKING_Q, 1),
    (4, 250.0, PEAKING_Q, 1),
    (5, 500.0, PEAKING_Q, 1),
    (6, 1_000.0, PEAKING_Q, 1),
    (7, 2_000.0, PEAKING_Q, 1),
    (8, 4_000.0, PEAKING_Q, 1),
    (9, 8_000.0, PEAKING_Q, 1),
    (10, 16_000.0, SHELF_Q, 2),
];

/// The parameters of an effect module, from its own description.
const fn of_module<const N: usize>(spec: &NodeSpec) -> [ChainParam; N] {
    assert!(spec.params.len() == N + 1);
    let mut params = [number("", "", 0.0, 0.0, 0.0); N];
    let mut i = 0;
    while i < N {
        let from = &spec.params[i + 1];
        let default = from.default as f32;
        params[i] = match from.kind {
            ParamKind::Bool => choice(from.key, from.label, SWITCH, default as usize),
            ParamKind::Enum => choice(from.key, from.label, from.options, default as usize),
            ParamKind::Int | ParamKind::Float => {
                let (min, max) = (from.min as f32, from.max as f32);
                number(from.key, from.label, min, max, default)
            }
        };
        params[i].unit = from.unit;
        params[i].curve = match (from.kind, from.curve) {
            (ParamKind::Float, Curve::Linear) => ChainCurve::Linear,
            (ParamKind::Float, Curve::Log) => ChainCurve::Log,
            _ => ChainCurve::Step,
        };
        i += 1;
    }
    params
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    while i < a.len() && i < b.len() && a[i] == b[i] {
        i += 1;
    }
    i == a.len() && i == b.len()
}

const fn module_spec(name: &str) -> &'static NodeSpec {
    const fn find(list: &'static [Module], name: &str) -> Option<&'static NodeSpec> {
        let mut i = 0;
        while i < list.len() {
            if same(list[i].spec.type_name, name) {
                return Some(&list[i].spec);
            }
            i += 1;
        }
        None
    }
    match find(CHAIN_MODULES, name) {
        Some(spec) => spec,
        None => match find(EFFECT_MODULES, name) {
            Some(spec) => spec,
            None => panic!("no effect module has that name"),
        },
    }
}

/// The parameters of the kind that is the module of its name.
macro_rules! module_params {
    ($kind:ident) => {{
        const SPEC: &NodeSpec = module_spec(ChainKind::$kind.name());
        const PARAMS: [ChainParam; SPEC.params.len() - 1] = of_module(SPEC);
        &PARAMS
    }};
}

impl ChainKind {
    /// All kinds, in the order of their numbers.
    pub const ALL: [ChainKind; 25] = [
        ChainKind::Reverb,
        ChainKind::Delay,
        ChainKind::LowPass,
        ChainKind::HighPass,
        ChainKind::Compressor,
        ChainKind::Limiter,
        ChainKind::Chorus,
        ChainKind::Saturation,
        ChainKind::Bitcrusher,
        ChainKind::Eq,
        ChainKind::Space,
        ChainKind::Motion,
        ChainKind::TapeDelay,
        ChainKind::Rotary,
        ChainKind::Amp,
        ChainKind::Equalizer,
        ChainKind::StereoWidth,
        ChainKind::Filter,
        ChainKind::Gate,
        ChainKind::DeEsser,
        ChainKind::Transients,
        ChainKind::Drive,
        ChainKind::Tremolo,
        ChainKind::Bands,
        ChainKind::Loudness,
    ];

    /// As files have it. A kind that is a module is named after it.
    pub const fn name(self) -> &'static str {
        match self {
            ChainKind::Reverb => "reverb",
            ChainKind::Delay => "delay",
            ChainKind::LowPass => "low_pass",
            ChainKind::HighPass => "high_pass",
            ChainKind::Compressor => "compressor",
            ChainKind::Limiter => "limiter",
            ChainKind::Chorus => "chorus",
            ChainKind::Saturation => "saturation",
            ChainKind::Bitcrusher => "bitcrusher",
            ChainKind::Eq => "eq",
            ChainKind::Space => "space",
            ChainKind::Motion => "motion",
            ChainKind::TapeDelay => "tape_delay",
            ChainKind::Rotary => "rotary",
            ChainKind::Amp => "amp",
            ChainKind::Equalizer => "equalizer",
            ChainKind::StereoWidth => "stereo_width",
            ChainKind::Filter => "filter",
            ChainKind::Gate => "gate",
            ChainKind::DeEsser => "de_esser",
            ChainKind::Transients => "transients",
            ChainKind::Drive => "drive",
            ChainKind::Tremolo => "tremolo",
            ChainKind::Bands => "bands",
            ChainKind::Loudness => "loudness",
        }
    }

    pub fn from_name(name: &str) -> Option<ChainKind> {
        ChainKind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// The kind's number in the byte protocol.
    pub const fn number(self) -> u8 {
        self as u8
    }

    pub fn from_number(number: u8) -> Option<ChainKind> {
        ChainKind::ALL.get(number as usize).copied()
    }

    pub const fn params(self) -> &'static [ChainParam] {
        match self {
            ChainKind::Reverb => REVERB,
            ChainKind::Delay => DELAY,
            ChainKind::LowPass => LOW_PASS,
            ChainKind::HighPass => HIGH_PASS,
            ChainKind::Compressor => COMPRESSOR,
            ChainKind::Limiter => LIMITER,
            ChainKind::Chorus => CHORUS,
            ChainKind::Saturation => SATURATION,
            ChainKind::Bitcrusher => BITCRUSHER,
            ChainKind::Eq => EQ,
            ChainKind::Space => module_params!(Space),
            ChainKind::Motion => module_params!(Motion),
            ChainKind::TapeDelay => module_params!(TapeDelay),
            ChainKind::Rotary => module_params!(Rotary),
            ChainKind::Amp => module_params!(Amp),
            ChainKind::Equalizer => module_params!(Equalizer),
            ChainKind::StereoWidth => module_params!(StereoWidth),
            ChainKind::Filter => module_params!(Filter),
            ChainKind::Gate => module_params!(Gate),
            ChainKind::DeEsser => module_params!(DeEsser),
            ChainKind::Transients => module_params!(Transients),
            ChainKind::Drive => module_params!(Drive),
            ChainKind::Tremolo => module_params!(Tremolo),
            ChainKind::Bands => module_params!(Bands),
            ChainKind::Loudness => module_params!(Loudness),
        }
    }

    /// The index of the parameter `key`.
    pub fn param(self, key: &str) -> Option<usize> {
        self.params().iter().position(|p| p.key == key)
    }

    /// Whether the kind is an effect module ([`modules::build_insert`] makes it): all from
    /// `space` on.
    pub const fn is_module(self) -> bool {
        self as u8 >= ChainKind::Space as u8
    }

    /// Whether it can listen to another track instead of to what goes through it.
    pub const fn takes_key(self) -> bool {
        matches!(self, ChainKind::Compressor | ChainKind::Gate)
    }

    pub const fn place(self) -> ChainPlace {
        match self {
            ChainKind::Bands | ChainKind::Loudness => ChainPlace::Song,
            _ => ChainPlace::Both,
        }
    }

    /// Whether a page offers it. The others are the older sounds of what is offered: files and
    /// layouts may name them, and they are played.
    pub const fn offered(self) -> bool {
        !matches!(
            self,
            ChainKind::Reverb
                | ChainKind::Delay
                | ChainKind::LowPass
                | ChainKind::HighPass
                | ChainKind::Chorus
                | ChainKind::Saturation
                | ChainKind::Eq
        )
    }

    /// How many frames late the sound comes out, whatever the settings are.
    pub fn latency(self, sample_rate: f32) -> usize {
        match self {
            ChainKind::Limiter | ChainKind::Loudness => {
                Limiter::look_ahead_frames(LOOK_AHEAD_MS, sample_rate)
            }
            ChainKind::Drive => modules::DRIVE_LATENCY,
            ChainKind::Amp => modules::AMP_LATENCY,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every kind with every parameter: `key min..max default`. Songs, layouts and messages
    /// depend on all of it. If this test fails, the code is wrong and not the list, unless
    /// something was added at an end.
    const FOR_GOOD: &str = include_str!("../tests/fixtures/chain_effects.txt");

    fn table() -> String {
        let mut text = String::new();
        for kind in ChainKind::ALL {
            let key = if kind.takes_key() { " key" } else { "" };
            text += &format!(
                "{} {} {}{key}\n",
                kind.number(),
                kind.name(),
                kind.place().name()
            );
            for p in kind.params() {
                text += &format!(
                    "  {} {}..{} {} {} {}\n",
                    p.key,
                    p.min,
                    p.max,
                    p.default,
                    p.curve.name(),
                    if p.unit.is_empty() { "-" } else { p.unit }
                );
            }
        }
        text
    }

    #[test]
    fn names_numbers_ranges_and_defaults_are_for_good() {
        let (table, kept) = (table(), FOR_GOOD);
        for (line, (now, then)) in table.lines().zip(kept.lines()).enumerate() {
            assert_eq!(now, then, "line {}", line + 1);
        }
        assert_eq!(table.lines().count(), kept.lines().count(), "\n{table}");
    }

    #[test]
    fn the_lists_make_sense() {
        for (number, kind) in ChainKind::ALL.into_iter().enumerate() {
            assert_eq!(kind.number() as usize, number);
            assert_eq!(ChainKind::from_number(number as u8), Some(kind));
            assert_eq!(ChainKind::from_name(kind.name()), Some(kind));
            for (i, p) in kind.params().iter().enumerate() {
                let what = format!("{} {}", kind.name(), p.key);
                assert_eq!(kind.param(p.key), Some(i), "{what}: twice");
                assert!(!p.name.is_empty(), "{what}");
                assert!(p.min < p.max, "{what}");
                assert_eq!(p.sane(p.default), p.default, "{what}");
                assert_eq!(p.sane(f32::NAN), p.default, "{what}");
                assert_eq!(p.sane(1e9), p.max, "{what}");
                assert!(p.curve != ChainCurve::Log || p.min > 0.0, "{what}");
                if !p.options.is_empty() {
                    assert_eq!(p.curve, ChainCurve::Step, "{what}");
                    assert_eq!((p.min, p.max), (0.0, p.options.len() as f32 - 1.0));
                }
            }
        }
        assert_eq!(ChainKind::from_number(ChainKind::ALL.len() as u8), None);
        assert_eq!(ChainKind::from_name("active"), None);
    }

    #[test]
    fn a_kind_that_is_a_module_can_be_built() {
        for kind in ChainKind::ALL {
            let built = modules::build_insert(kind.name(), 48_000.0, 128).is_some();
            assert_eq!(built, kind.is_module(), "{}", kind.name());
        }
        // A patch cannot have those that are for a chain only.
        for module in CHAIN_MODULES {
            assert!(modules::build(module.spec.type_name, 48_000.0, 128).is_none());
        }
    }

    #[test]
    fn nothing_on_a_track_is_later_than_the_limiter() {
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for kind in ChainKind::ALL {
                let most = (LOOK_AHEAD_MS * 0.001 * rate).ceil() as usize;
                assert!(kind.latency(rate) <= most + 1, "{}", kind.name());
            }
        }
        assert_eq!(ChainKind::Limiter.latency(48_000.0), 72);
        assert_eq!(ChainKind::Amp.latency(48_000.0), 29);
        assert_eq!(ChainKind::Drive.latency(48_000.0), 17);
    }
}
