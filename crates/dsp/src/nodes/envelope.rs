#![allow(clippy::manual_clamp)] // `clamp` keeps a NaN

use crate::traits::{Inputs, Outputs};
use rustc_hash::FxHashMap;
use std::any::Any;
// Keep for potential output writing optimization
#[cfg(feature = "wasm")]
use wasm_bindgen::prelude::wasm_bindgen;
// use web_sys::console; // Uncomment for debugging

// Import necessary types
use crate::graph::ModulationProcessor;
use crate::modules::kit;
use crate::nodes::gate_mixer::read_gate;
use crate::traits::{AudioNode, PortId};
use crate::utils::curves::get_curved_value;
use serde::{Deserialize, Serialize};

// Resolution of our lookup tables.
const CURVE_TABLE_SIZE: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EnvelopePhase {
    Idle,
    /// Waiting for the attack.
    Delay,
    Attack,
    /// At the top, before the decay.
    Hold,
    Decay,
    Sustain,
    Release,
}

/// `shape`: the curves patches have always had. Their three curve settings bend
/// the segments by a logarithm or an exponential of their own.
pub const SHAPE_CLASSIC: u8 = 0;
/// `shape`: segments that fall and rise as a capacitor does. A curve of `c` runs
/// through `(1 - e^(c p)) / (1 - e^c)`: negative is fast first, 0 a straight line,
/// and -6.9 falls 60 dB in a straight line of decibels over the time that is set.
/// Times are exact however long they are, and no fall is too short to be clean.
pub const SHAPE_EXPONENTIAL: u8 = 1;
/// `retrigger`: a note starts its attack from zero, whatever still sounds.
pub const RETRIGGER_ZERO: u8 = 0;
/// `retrigger`: a note starts its attack from the level the last one is at.
pub const RETRIGGER_LEVEL: u8 = 1;

/// The curves' range: beyond it a table holds nothing but its ends.
const MAX_CURVE: f32 = 10.0;
/// The steepest a [`SHAPE_EXPONENTIAL`] decay or release falls: as steep as a straight
/// fade of this many seconds. Steeper is a click.
const FASTEST_FADE: f32 = 0.003;
/// How long what is left of the last note takes to go when a note starts below it.
const HANDOVER_SECONDS: f32 = 0.002;
/// The most the rate input speeds the times up or slows them down, in octaves.
const MAX_RATE: f32 = 8.0;

#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvelopeConfig {
    pub attack: f32,  // Time in seconds
    pub decay: f32,   // Time in seconds
    pub sustain: f32, // Level (0.0 to 1.0)
    pub release: f32, // Time in seconds
    #[serde(rename = "attackCurve")]
    pub attack_curve: f32,
    #[serde(rename = "decayCurve")]
    pub decay_curve: f32,
    #[serde(rename = "releaseCurve")]
    pub release_curve: f32,
    #[serde(default)]
    pub attack_smoothing_samples: usize, // Number of samples for smoothing start of attack
    pub active: bool, // Whether the node is active (used by graph)
    /// [`SHAPE_CLASSIC`] or [`SHAPE_EXPONENTIAL`].
    #[serde(default)]
    pub shape: u8,
    /// Seconds from the gate to the attack.
    #[serde(default)]
    pub delay: f32,
    /// Seconds at the top between the attack and the decay.
    #[serde(default)]
    pub hold: f32,
    /// [`RETRIGGER_ZERO`] or [`RETRIGGER_LEVEL`].
    #[serde(default)]
    pub retrigger: u8,
}

// Sensible defaults
impl Default for EnvelopeConfig {
    fn default() -> Self {
        Self {
            attack: 0.001, // Slightly more than 0 to avoid clicks/pops
            decay: 0.1,
            sustain: 0.8,
            release: 0.2,
            attack_curve: 0.0,  // Linear
            decay_curve: 0.0,   // Linear
            release_curve: 0.0, // Linear
            attack_smoothing_samples: 0,
            active: true,
            shape: SHAPE_CLASSIC,
            delay: 0.0,
            hold: 0.0,
            retrigger: RETRIGGER_ZERO,
        }
    }
}

impl EnvelopeConfig {
    /// The settings within what the envelope can run with: a patch from elsewhere
    /// may hold anything.
    fn checked(self) -> Self {
        let classic = self.shape == SHAPE_CLASSIC;
        let within = |x: f32, low: f32, high: f32| {
            if classic && x.is_finite() {
                x // An old patch sounds as it did, whatever it holds.
            } else {
                x.max(low).min(high) // `max` first: a NaN becomes the low end.
            }
        };
        let seconds = |t: f32| within(t, 0.0, 3600.0);
        let curve = |c: f32| within(c, -MAX_CURVE, MAX_CURVE);
        Self {
            // Enforce minimum attack time
            attack: seconds(self.attack).max(0.001),
            decay: seconds(self.decay),
            sustain: within(self.sustain, 0.0, 1.0),
            release: seconds(self.release),
            attack_curve: curve(self.attack_curve),
            decay_curve: curve(self.decay_curve),
            release_curve: curve(self.release_curve),
            delay: self.delay.max(0.0).min(3600.0),
            hold: self.hold.max(0.0).min(3600.0),
            ..self
        }
    }
}

#[cfg(feature = "wasm")]
#[cfg_attr(feature = "wasm", wasm_bindgen)]
impl EnvelopeConfig {
    #[cfg_attr(feature = "wasm", wasm_bindgen(constructor))]
    pub fn new(
        attack: f32,
        decay: f32,
        sustain: f32,
        release: f32,
        attack_curve: f32,
        decay_curve: f32,
        release_curve: f32,
        attack_smoothing_samples: usize,
        active: bool,
    ) -> Self {
        EnvelopeConfig {
            // Ensure minimum attack time to prevent discontinuities
            attack: attack.max(0.0001),
            decay,
            sustain,
            release,
            attack_curve,
            decay_curve,
            release_curve,
            attack_smoothing_samples,
            active,
            ..Default::default()
        }
    }
}

/// How far a phase is, counted the way the shape wants it: in an `f32`, as patches
/// have always been timed (a step rounds, so long times are off by up to two
/// percent), or exactly.
trait Position: Copy {
    fn load(at: f64) -> Self;
    fn store(self) -> f64;
    fn advance(self, step: Self) -> Self;
    fn as_f32(self) -> f32;
}

impl Position for f32 {
    #[inline(always)]
    fn load(at: f64) -> f32 {
        at as f32
    }
    #[inline(always)]
    fn store(self) -> f64 {
        self as f64
    }
    #[inline(always)]
    fn advance(self, step: f32) -> f32 {
        self + step
    }
    #[inline(always)]
    fn as_f32(self) -> f32 {
        self
    }
}

impl Position for f64 {
    #[inline(always)]
    fn load(at: f64) -> f64 {
        at
    }
    #[inline(always)]
    fn store(self) -> f64 {
        self
    }
    #[inline(always)]
    fn advance(self, step: f64) -> f64 {
        self + step
    }
    #[inline(always)]
    fn as_f32(self) -> f32 {
        self as f32
    }
}

pub struct Envelope {
    // State
    phase: EnvelopePhase,
    value: f32,               // Current output value
    release_level: f32,       // Value when release phase started
    position: f64,            // Position within the current phase (0.0 to 1.0)
    last_gate_value: f32,     // Previous gate value to detect changes
    smoothing_counter: usize, // Remaining samples for attack smoothing
    pre_attack_value: f32,    // Value before attack started (for smoothing)
    /// The sustain level in use: it glides to the setting, which moves in steps
    /// while a knob is turned.
    sustain: f32,
    /// Times are divided by this (the rate input; 1 when nothing is connected).
    rate: f32,
    /// The level input is connected: it scales the output, so the output is not
    /// `value`.
    level_connected: bool,
    /// The last sample written.
    output: f32,
    /// What the last note left behind when this one started below it, and how much
    /// of the fade is to come (1 to 0).
    handover: f32,
    handover_left: f32,

    // Configuration & Timing
    sample_rate: f32,
    sample_rate_recip: f32, // Store 1.0 / sample_rate
    config: EnvelopeConfig, // Holds A, D, S, R times/levels and curves

    // Lookup tables for curves
    attack_table: Vec<f32>,
    decay_table: Vec<f32>,
    release_table: Vec<f32>,
    /// The longest steps the decay and the release take: see [`FASTEST_FADE`].
    decay_limit: f64,
    release_limit: f64,

    // === Scratch Buffers ===
    // For intermediate modulation results
    mod_scratch_add: Vec<f32>,
    mod_scratch_mult: Vec<f32>,
    // For final processed inputs
    gate_buffer: Vec<f32>,        // Final gate signal after modulation (if any)
    scratch_attack_add: Vec<f32>, // Additive component of attack modulation
    scratch_attack_mult: Vec<f32>, // Multiplicative component of attack modulation
    level_buffer: Vec<f32>,       // What the level input multiplies the output by
    rate_buffer: Vec<f32>,        // What the rate input divides the times by
}

/// The value at `position` (0 to 1) of a curve's table.
#[inline(always)]
fn look(table: &[f32], position: f32) -> f32 {
    let last = CURVE_TABLE_SIZE - 1;
    let scaled = position * last as f32;
    // Never negative: the truncation is the floor.
    let index = scaled as usize;
    if index >= last {
        return table[last];
    }
    let (a, b) = (table[index], table[index + 1]);
    a + (b - a) * (scaled - index as f32)
}

/// Where a table reaches `value`: the inverse of [`look`].
fn position_of(table: &[f32], value: f32) -> f64 {
    let above = table.partition_point(|v| *v <= value);
    if above == 0 {
        return 0.0;
    }
    if above >= table.len() {
        return 1.0;
    }
    let (a, b) = (table[above - 1], table[above]);
    ((above - 1) as f64 + ((value - a) / (b - a)) as f64) / (table.len() - 1) as f64
}

/// Runs a phase to its end or the block's, writing `level` of each position;
/// how many samples that is, short of the one that ends the phase.
#[inline(always)]
fn sweep<P: Position>(
    position: &mut f64,
    step: f64,
    out: &mut [f32],
    level: impl Fn(f32) -> f32,
) -> usize {
    let step = P::load(step);
    let mut at = P::load(*position);
    for (i, o) in out.iter_mut().enumerate() {
        let next = at.advance(step);
        if next.as_f32() >= 1.0 {
            *position = at.store();
            return i;
        }
        at = next;
        *o = level(at.as_f32());
    }
    *position = at.store();
    out.len()
}

fn fill_table(table: &mut Vec<f32>, shape: u8, curve: f32) {
    let size_minus_1 = (CURVE_TABLE_SIZE - 1) as f32;
    table.clear();
    if shape == SHAPE_CLASSIC {
        table.extend(
            (0..CURVE_TABLE_SIZE).map(|i| get_curved_value(i as f32 / size_minus_1, curve)),
        );
    } else if curve.abs() < 1e-3 {
        table.extend((0..CURVE_TABLE_SIZE).map(|i| i as f32 / size_minus_1));
    } else {
        // e^(c p) by one multiplication a step: in f64 a thousand of them stay exact.
        let ratio = (curve as f64 / size_minus_1 as f64).exp();
        let scale = 1.0 / (1.0 - (curve as f64).exp());
        let mut power = 1.0f64;
        table.extend((0..CURVE_TABLE_SIZE).map(|_| {
            let value = ((1.0 - power) * scale) as f32;
            power *= ratio;
            value.min(1.0)
        }));
        table[CURVE_TABLE_SIZE - 1] = 1.0;
    }
}

impl Envelope {
    pub fn new(sample_rate: f32, config: EnvelopeConfig) -> Self {
        let initial_capacity = 128; // Default buffer size
        let config = config.checked();
        let mut env = Self {
            phase: EnvelopePhase::Idle,
            value: 0.0,
            release_level: 0.0,
            position: 0.0,
            last_gate_value: 0.0,
            smoothing_counter: 0,
            pre_attack_value: 0.0,
            sustain: config.sustain,
            rate: 1.0,
            level_connected: false,
            output: 0.0,
            handover: 0.0,
            handover_left: 0.0,
            sample_rate,
            sample_rate_recip: 1.0 / sample_rate,
            config,
            attack_table: Vec::with_capacity(CURVE_TABLE_SIZE),
            decay_table: Vec::with_capacity(CURVE_TABLE_SIZE),
            release_table: Vec::with_capacity(CURVE_TABLE_SIZE),
            decay_limit: 1.0,
            release_limit: 1.0,
            // Initialize scratch buffers
            mod_scratch_add: vec![0.0; initial_capacity],
            mod_scratch_mult: vec![1.0; initial_capacity],
            gate_buffer: vec![0.0; initial_capacity],
            scratch_attack_add: vec![0.0; initial_capacity],
            scratch_attack_mult: vec![1.0; initial_capacity],
            level_buffer: vec![1.0; initial_capacity],
            rate_buffer: vec![1.0; initial_capacity],
        };
        env.update_lookup_tables();
        env
    }

    /// Ensure all scratch buffers have at least `size` capacity.
    fn ensure_scratch_buffers(&mut self, size: usize) {
        let resize_if_needed = |buf: &mut Vec<f32>, default_val: f32| {
            if buf.len() < size {
                buf.resize(size, default_val);
            }
        };
        resize_if_needed(&mut self.mod_scratch_add, 0.0);
        resize_if_needed(&mut self.mod_scratch_mult, 1.0);
        resize_if_needed(&mut self.gate_buffer, 0.0); // Reset later
        resize_if_needed(&mut self.scratch_attack_add, 0.0);
        resize_if_needed(&mut self.scratch_attack_mult, 1.0);
        resize_if_needed(&mut self.level_buffer, 1.0);
        resize_if_needed(&mut self.rate_buffer, 1.0);
    }

    /// Precompute lookup tables for the attack, decay, and release curves: each
    /// maps the position in its phase to the part of the way that is done.
    pub fn update_lookup_tables(&mut self) {
        let config = &self.config;
        fill_table(&mut self.attack_table, config.shape, config.attack_curve);
        fill_table(&mut self.decay_table, config.shape, config.decay_curve);
        fill_table(&mut self.release_table, config.shape, config.release_curve);
        self.update_limits();
    }

    fn update_limits(&mut self) {
        self.decay_limit = self.fall_limit(self.config.decay_curve);
        self.release_limit = self.fall_limit(self.config.release_curve);
    }

    /// The longest step along a falling curve that is not a click.
    fn fall_limit(&self, curve: f32) -> f64 {
        if !self.exact() {
            return f64::INFINITY; // As steep as old patches have it.
        }
        // The curve is this much steeper than a straight line where it is steepest.
        let c = curve.abs();
        let steepest = if c < 1e-3 {
            1.0
        } else {
            c / (1.0 - (-c).exp())
        };
        1.0 / (FASTEST_FADE * steepest * self.sample_rate) as f64
    }

    pub fn config(&self) -> &EnvelopeConfig {
        &self.config
    }

    /// Update the envelope's configuration.
    pub fn update_config(&mut self, config: EnvelopeConfig) {
        self.update_config_with(config, None);
    }

    /// [`update_config`](Self::update_config), with the same envelope of another
    /// voice that has the configuration already: a table is copied from it, not
    /// computed again.
    pub(crate) fn update_config_with(&mut self, config: EnvelopeConfig, twin: Option<&Envelope>) {
        let config = config.checked();
        let same = self.has_curves_of(&config);
        let old = std::mem::replace(&mut self.config, config);
        if same {
            return;
        }
        let new = &self.config;
        let shape = new.shape;
        // The tables depend on the curves alone: a time or a level that changes
        // (a knob being turned) leaves them as they are. The phase that runs goes on
        // from the level it is at.
        let mut update = |table: &mut Vec<f32>,
                          (from, to): (f32, f32),
                          phase: EnvelopePhase,
                          same: Option<(&EnvelopeConfig, f32, &[f32])>| {
            if from == to && old.shape == shape {
                return;
            }
            let playing = (self.phase == phase).then(|| look(table, self.position as f32));
            match same {
                Some((config, curve, twin)) if config.shape == shape && curve == to => {
                    table.copy_from_slice(twin);
                }
                _ => fill_table(table, shape, to),
            }
            if let Some(value) = playing {
                self.position = position_of(table, value);
            }
        };
        update(
            &mut self.attack_table,
            (old.attack_curve, new.attack_curve),
            EnvelopePhase::Attack,
            twin.map(|t| (&t.config, t.config.attack_curve, &t.attack_table[..])),
        );
        update(
            &mut self.decay_table,
            (old.decay_curve, new.decay_curve),
            EnvelopePhase::Decay,
            twin.map(|t| (&t.config, t.config.decay_curve, &t.decay_table[..])),
        );
        update(
            &mut self.release_table,
            (old.release_curve, new.release_curve),
            EnvelopePhase::Release,
            twin.map(|t| (&t.config, t.config.release_curve, &t.release_table[..])),
        );
        self.update_limits();
    }

    /// Whether the tables and the limits, which depend on the curves alone, are those of this
    /// configuration too.
    pub(crate) fn has_curves_of(&self, config: &EnvelopeConfig) -> bool {
        let curves = |c: &EnvelopeConfig| (c.shape, c.attack_curve, c.decay_curve, c.release_curve);
        curves(&self.config) == curves(config)
    }

    pub fn get_phase(&self) -> EnvelopePhase {
        self.phase
    }

    // Renamed from is_active to avoid conflict with AudioNode trait method
    pub fn is_processing_active(&self) -> bool {
        !matches!(self.phase, EnvelopePhase::Idle) || self.value > 1e-6 // Consider active if value is non-zero
    }

    /// Whether positions are counted in f64 (see [`Position`]).
    #[inline(always)]
    fn exact(&self) -> bool {
        self.config.shape != SHAPE_CLASSIC
    }

    /// How far one sample takes a phase of `seconds`.
    #[inline(always)]
    fn step(&self, seconds: f32) -> f64 {
        let seconds = seconds.max(0.0001); // Ensure > 0
        if self.exact() {
            self.rate as f64 / (seconds as f64 * self.sample_rate as f64)
        } else {
            (self.sample_rate_recip / seconds * self.rate) as f64
        }
    }

    /// The attack's, with what modulates its time.
    #[inline(always)]
    fn attack_step(&self, add: f32, mul: f32) -> f64 {
        let seconds = (self.config.attack + add).max(0.0001) * mul.max(0.0);
        if seconds <= 1e-9 {
            return 1.0; // Effectively instant attack if time is ~0
        }
        let step = if self.exact() {
            self.rate as f64 / (seconds as f64 * self.sample_rate as f64)
        } else {
            (self.sample_rate_recip / seconds * self.rate) as f64
        };
        if self.rate > 1.0 {
            // A high key does not turn a millisecond into a click.
            step.min(1000.0 * self.sample_rate_recip as f64)
        } else {
            step
        }
    }

    #[inline(always)]
    fn decay_step(&self) -> f64 {
        self.step(self.config.decay).min(self.decay_limit)
    }

    #[inline(always)]
    fn release_step(&self) -> f64 {
        self.step(self.config.release).min(self.release_limit)
    }

    /// Moves on in the phase; true when it is over.
    #[inline(always)]
    fn advance(&mut self, step: f64) -> bool {
        self.position = if self.exact() {
            self.position + step
        } else {
            (self.position as f32 + step as f32) as f64
        };
        let over = self.position >= 1.0;
        if over {
            self.position = 0.0;
        }
        over
    }

    /// Process one sample by stepping the envelope state machine.
    /// Takes modulated attack components as input for the current sample.
    #[inline(always)]
    fn process_sample(&mut self, attack_mod_add: f32, attack_mod_mul: f32) -> f32 {
        match self.phase {
            EnvelopePhase::Delay => {
                self.value = 0.0;
                if self.advance(self.step(self.config.delay)) {
                    self.phase = EnvelopePhase::Attack;
                }
                0.0
            }
            EnvelopePhase::Attack => {
                if self.advance(self.attack_step(attack_mod_add, attack_mod_mul)) {
                    self.value = 1.0; // Ensure exactly 1.0 at end of attack
                    self.phase = if self.config.hold > 0.0 {
                        EnvelopePhase::Hold
                    } else {
                        EnvelopePhase::Decay
                    };
                    return 1.0;
                }
                // Lookup curved value based on position
                self.value = look(&self.attack_table, self.position as f32);

                // Apply smoothing if active
                let samples = self.config.attack_smoothing_samples;
                if self.smoothing_counter > 0 && samples > 0 {
                    let smoothing_factor =
                        samples.saturating_sub(self.smoothing_counter) as f32 / samples as f32;
                    // Interpolate between value before attack and current curved value
                    self.value = self.pre_attack_value * (1.0 - smoothing_factor)
                        + self.value * smoothing_factor;
                    self.smoothing_counter -= 1;
                }
                self.value
            }
            EnvelopePhase::Hold => {
                self.value = 1.0;
                if self.advance(self.step(self.config.hold)) {
                    self.phase = EnvelopePhase::Decay;
                }
                1.0
            }
            EnvelopePhase::Decay => {
                if self.advance(self.decay_step()) {
                    self.value = self.sustain; // Ensure exactly sustain level
                    self.phase = EnvelopePhase::Sustain;
                } else {
                    // Lookup curved decay amount (0 to 1)
                    let decay_amount = look(&self.decay_table, self.position as f32);
                    // Interpolate from 1.0 down to sustain level
                    self.value = 1.0 - (decay_amount * (1.0 - self.sustain));
                }
                self.value
            }
            EnvelopePhase::Sustain => {
                // Value remains constant at sustain level
                self.value = self.sustain;
                self.value
            }
            EnvelopePhase::Release => {
                if self.advance(self.release_step()) {
                    self.value = 0.0; // Ensure exactly 0.0 at end of release
                    self.phase = EnvelopePhase::Idle;
                    return 0.0;
                }
                // Lookup curved release amount (0 to 1)
                let release_amount = look(&self.release_table, self.position as f32);
                // Interpolate from release_level down to 0.0
                self.value = self.release_level * (1.0 - release_amount);
                self.value.max(0.0) // Ensure value doesn't go below 0
            }
            EnvelopePhase::Idle => {
                // Value remains 0.0
                self.value = 0.0;
                0.0
            }
        }
    }

    /// Runs as far as the current phase goes while nothing changes in it, with the
    /// operations of [`process_sample`](Self::process_sample); the number of samples
    /// written. It leaves to that function the sample that ends a phase, an attack
    /// that is smoothed or modulated, and a sustain level on the move.
    fn run_steady<P: Position>(&mut self, out: &mut [f32], attack_modulated: bool) -> usize {
        let n = out.len();
        let gliding = self.sustain != self.config.sustain;
        match self.phase {
            EnvelopePhase::Idle => {
                self.value = 0.0;
                out.fill(0.0);
                n
            }
            EnvelopePhase::Sustain if !gliding => {
                self.value = self.sustain;
                out.fill(self.value);
                n
            }
            EnvelopePhase::Delay => {
                self.value = 0.0;
                let step = self.step(self.config.delay);
                sweep::<P>(&mut self.position, step, out, |_| 0.0)
            }
            EnvelopePhase::Hold => {
                let step = self.step(self.config.hold);
                sweep::<P>(&mut self.position, step, out, |_| 1.0)
            }
            EnvelopePhase::Attack if self.smoothing_counter == 0 && !attack_modulated => {
                let step = self.attack_step(0.0, 1.0);
                let table = &self.attack_table[..CURVE_TABLE_SIZE];
                let done = sweep::<P>(&mut self.position, step, out, |at| look(table, at));
                if done > 0 {
                    self.value = out[done - 1];
                }
                done
            }
            EnvelopePhase::Decay if !gliding => {
                let step = self.decay_step();
                let table = &self.decay_table[..CURVE_TABLE_SIZE];
                let depth = 1.0 - self.sustain;
                let done = sweep::<P>(&mut self.position, step, out, |at| {
                    1.0 - (look(table, at) * depth)
                });
                if done > 0 {
                    self.value = out[done - 1];
                }
                done
            }
            EnvelopePhase::Release => {
                let step = self.release_step();
                let table = &self.release_table[..CURVE_TABLE_SIZE];
                let level = self.release_level;
                let done = sweep::<P>(&mut self.position, step, out, |at| {
                    (level * (1.0 - look(table, at))).max(0.0)
                });
                if done > 0 {
                    self.value = level * (1.0 - look(table, self.position as f32));
                }
                done
            }
            _ => 0,
        }
    }

    /// Respond to gate changes.
    #[inline(always)]
    fn trigger(&mut self, gate_on: bool) {
        self.trigger_from(gate_on, self.value);
    }

    /// [`trigger`](Self::trigger), with the level the attack goes on from if it is to
    /// start where the last note is.
    fn trigger_from(&mut self, gate_on: bool, level: f32) {
        if gate_on && self.last_gate_value <= 0.0 {
            // Rising edge
            self.pre_attack_value = self.value; // Store value for smoothing
            self.phase = EnvelopePhase::Attack;
            self.position = 0.0; // Reset position for attack phase
                                 // Start smoothing counter if enabled
            self.smoothing_counter = if self.value < 1.0 && !self.hands_over() {
                // Only smooth if not already at peak
                self.config.attack_smoothing_samples
            } else {
                0
            };
            if self.config.delay > 0.0 {
                self.phase = EnvelopePhase::Delay;
            } else if self.config.retrigger == RETRIGGER_LEVEL {
                self.position = position_of(&self.attack_table, level);
            }
        } else if !gate_on && self.last_gate_value > 0.0 {
            // Falling edge
            match self.phase {
                // Only start release if not already idle (e.g., from very short note)
                EnvelopePhase::Idle => {}
                // Let go before it began.
                EnvelopePhase::Delay => self.phase = EnvelopePhase::Idle,
                _ => {
                    self.phase = EnvelopePhase::Release;
                    self.release_level = self.value; // Store current value to release from
                    self.position = 0.0; // Reset position for release phase
                }
            }
        }
        // Update last_gate_value (store > 0.0 as 1.0 for consistent check)
        self.last_gate_value = if gate_on { 1.0 } else { 0.0 };
    }

    /// Whether a new note fades out what it starts below: everywhere but in the
    /// envelopes of old patches, which drop to the new attack within 16 samples.
    fn hands_over(&self) -> bool {
        self.config.shape != SHAPE_CLASSIC
            || self.config.retrigger != RETRIGGER_ZERO
            || self.config.delay > 0.0
            || self.level_connected
    }

    /// Reads the level input, which multiplies the output: `(1 + added) * scaled`.
    /// False if nothing is connected.
    fn read_level(&mut self, inputs: &Inputs<'_>, n: usize) -> bool {
        let level = &mut self.level_buffer[..n];
        let scale = &mut self.mod_scratch_mult[..n];
        if !kit::modulation(inputs, PortId::ParamMod1, level, scale) {
            return false;
        }
        for (level, scale) in level.iter_mut().zip(scale) {
            // `max` first: a NaN becomes 0.
            *level = ((1.0 + *level) * *scale).max(0.0).min(1000.0);
        }
        true
    }

    /// Reads the rate input, in octaves. True if it changes within the block, sample
    /// by sample in `rate_buffer`; else `rate` is the block's.
    fn read_rate(&mut self, inputs: &Inputs<'_>, n: usize) -> bool {
        self.rate = 1.0;
        let rate = &mut self.rate_buffer[..n];
        let scale = &mut self.mod_scratch_mult[..n];
        if !kit::modulation(inputs, PortId::ParamMod2, rate, scale) {
            return false;
        }
        let first = rate[0] * scale[0];
        let mut moves = false;
        for (rate, scale) in rate.iter_mut().zip(scale) {
            let octaves = *rate * *scale;
            moves |= octaves != first;
            // False for a NaN: that is the plain rate.
            let known = octaves.abs() < 1e6;
            let octaves = if known { octaves } else { 0.0 };
            *rate = kit::exp2(octaves.max(-MAX_RATE).min(MAX_RATE));
        }
        self.rate = rate[0];
        moves
    }

    /// The end of the run of samples from `start` on in which the gate stays as it is.
    fn gate_run(&self, start: usize, n: usize, on: bool) -> usize {
        let gate = &self.gate_buffer[start..n];
        // Mostly the whole block: a look without an early exit, which vectorizes.
        if gate.iter().fold(true, |same, g| same & ((*g > 0.0) == on)) {
            return n;
        }
        let run = gate.iter().take_while(|g| (**g > 0.0) == on).count();
        start + run
    }

    /// Fades out the last note's rest on top of `out`.
    fn add_handover(&mut self, out: &mut [f32]) {
        let step = 1.0 / (HANDOVER_SECONDS * self.sample_rate);
        for o in out {
            self.handover_left -= step;
            let left = self.handover_left;
            if left <= 0.0 {
                self.handover_left = 0.0;
                break;
            }
            *o += self.handover * left * left * (3.0 - 2.0 * left);
        }
    }

    /// Generate a preview buffer of envelope values for visualization.
    /// NOTE: This still uses a separate simulation and doesn't use the new modulation infra.
    /// It's intended for offline preview, not real-time processing.
    pub fn preview(&self, preview_duration: f32) -> Vec<f32> {
        let total_samples = (self.sample_rate * preview_duration).ceil() as usize;
        let mut preview_values = Vec::with_capacity(total_samples);

        // Use a temporary envelope instance for simulation
        let mut sim_env = Envelope::new(self.sample_rate, self.config.clone());
        sim_env.trigger(true); // Start with gate on

        // Duration before gate off
        let hold_duration =
            self.config.delay + self.config.attack + self.config.hold + self.config.decay + 0.5;

        for i in 0..total_samples {
            let t = i as f32 * sim_env.sample_rate_recip;

            // Simulate gate-off after hold duration
            if t >= hold_duration && sim_env.last_gate_value > 0.0 {
                sim_env.trigger(false);
            }

            // Process sample with no modulation for preview
            let value = sim_env.process_sample(0.0, 1.0);
            preview_values.push(value);
        }
        preview_values
    }
}

// Implement the trait for the struct
impl ModulationProcessor for Envelope {}

impl AudioNode for Envelope {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        [
            (PortId::CombinedGate, false), // Input for gate signal
            (PortId::AttackMod, false),    // Input for attack time modulation
            (PortId::ParamMod1, false),    // Level: scales the output (velocity)
            (PortId::ParamMod2, false),    // Rate: octaves the times are shorter by (key)
            (PortId::AudioOutput0, true),  // Output envelope value
        ]
        .iter()
        .cloned()
        .collect()
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        // --- 0) Early exit and Buffer Preparation ---
        if !self.config.active {
            // Use config active flag now
            if let Some(output_buffer) = outputs.get_mut(&PortId::AudioOutput0) {
                output_buffer[..buffer_size].fill(0.0);
            }
            return;
        }

        self.ensure_scratch_buffers(buffer_size);

        let output_buffer = match outputs.get_mut(&PortId::AudioOutput0) {
            Some(buffer) => &mut buffer[..buffer_size],
            None => return,
        };

        // --- 1) Process Gate Input ---
        read_gate::<Self>(inputs, &mut self.gate_buffer[..buffer_size]);

        // --- 2) Process the modulation inputs ---
        let attack_mod_sources = inputs.get(&PortId::AttackMod);
        let attack_modulated = attack_mod_sources.is_some_and(|s| !s.is_empty());
        if attack_modulated {
            Self::accumulate_modulations_inplace(
                buffer_size,
                attack_mod_sources,
                &mut self.scratch_attack_add,
                &mut self.scratch_attack_mult,
            );
        }
        self.level_connected = self.read_level(inputs, buffer_size);
        let rate_moves = self.read_rate(inputs, buffer_size);

        // --- 3) Run the phases between the gate's edges ---
        // The sustain level follows its setting over the block when somebody turns
        // it; nobody hears it before the decay.
        if !matches!(self.phase, EnvelopePhase::Decay | EnvelopePhase::Sustain) {
            self.sustain = self.config.sustain;
        }
        let sustain_step = (self.config.sustain - self.sustain) / buffer_size.max(1) as f32;

        let mut start = 0;
        while start < buffer_size {
            let gate_on = self.gate_buffer[start] > 0.0; // Or use a small threshold like 0.01?
            let end = self.gate_run(start, buffer_size, gate_on);
            let rising = gate_on && self.last_gate_value <= 0.0;
            let before = self.output;
            let mut from = self.value;
            if self.level_connected {
                // The level the output is at, in the new note's terms: a louder one
                // starts lower.
                from = from.min(before / self.level_buffer[start].max(1e-6));
            }
            self.trigger_from(gate_on, from);

            let mut i = start;
            while i < end {
                if !rate_moves {
                    let out = &mut output_buffer[i..end];
                    i += if self.exact() {
                        self.run_steady::<f64>(out, attack_modulated)
                    } else {
                        self.run_steady::<f32>(out, attack_modulated)
                    };
                    if i >= end {
                        break;
                    }
                } else {
                    self.rate = self.rate_buffer[i];
                }
                let (add, mult) = if attack_modulated {
                    (self.scratch_attack_add[i], self.scratch_attack_mult[i])
                } else {
                    (0.0, 1.0)
                };
                self.sustain += sustain_step;
                output_buffer[i] = self.process_sample(add, mult);
                i += 1;
            }

            // --- 4) Level, and what is left of the last note ---
            let out = &mut output_buffer[start..end];
            if self.level_connected {
                for (o, level) in out.iter_mut().zip(&self.level_buffer[start..end]) {
                    *o *= level;
                }
            }
            if rising && self.hands_over() {
                self.handover = before - out[0];
                self.handover_left = if self.handover > 0.0 { 1.0 } else { 0.0 };
            }
            if self.handover_left > 0.0 {
                self.add_handover(out);
            }
            self.output = out[out.len() - 1];
            start = end;
        }
        self.sustain = self.config.sustain;
    }

    fn reset(&mut self) {
        self.phase = EnvelopePhase::Idle;
        self.value = 0.0;
        self.release_level = 0.0;
        self.position = 0.0;
        self.last_gate_value = 0.0;
        self.smoothing_counter = 0;
        self.pre_attack_value = 0.0;
        self.output = 0.0;
        self.handover_left = 0.0;
        // Scratch buffers get reset/overwritten at the start of process
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    // Use the config field for the node's active state
    fn is_active(&self) -> bool {
        self.config.active
    }

    fn set_active(&mut self, active: bool) {
        self.config.active = active;
        if !active {
            self.reset(); // Reset state when deactivated
        }
    }

    fn name(&self) -> &'static str {
        "Envelope"
    }

    fn node_type(&self) -> &str {
        "envelope"
    }

    fn keeps_sounding(&self) -> bool {
        AudioNode::is_active(self)
            && (self.phase == EnvelopePhase::Release || self.handover_left > 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SAMPLE_RATE: f32 = 48000.0;
    const EPSILON: f32 = 1e-6;

    fn create_test_envelope() -> Envelope {
        let config = EnvelopeConfig {
            attack: 0.1,
            decay: 0.1,
            sustain: 0.7,
            release: 0.2,
            attack_curve: 0.0,
            decay_curve: 0.0,
            release_curve: 0.0,
            attack_smoothing_samples: 0,
            active: true,
            ..Default::default()
        };
        Envelope::new(TEST_SAMPLE_RATE, config)
    }

    #[test]
    fn test_envelope_creation() {
        let env = create_test_envelope();
        assert_eq!(env.phase, EnvelopePhase::Idle);
        assert_eq!(env.value, 0.0);
        assert!(env.config.active);
    }

    #[test]
    fn test_envelope_gate_on_triggers_attack() {
        let mut env = create_test_envelope();

        // Trigger gate on
        env.trigger(true);

        assert_eq!(env.phase, EnvelopePhase::Attack);
        assert_eq!(env.position, 0.0);
    }

    #[test]
    fn test_envelope_attack_phase() {
        let mut env = create_test_envelope();
        env.trigger(true);

        let mut reached_peak = false;
        let max_samples = (TEST_SAMPLE_RATE * env.config.attack * 2.0) as usize;

        for _ in 0..max_samples {
            let value = env.process_sample(0.0, 1.0);
            if (value - 1.0).abs() < 0.01 {
                reached_peak = true;
                // Phase should be Attack or Decay (may transition on reaching peak)
                assert!(matches!(
                    env.phase,
                    EnvelopePhase::Attack | EnvelopePhase::Decay
                ));
                break;
            }
        }

        assert!(
            reached_peak,
            "Envelope should reach peak (1.0) during attack"
        );
    }

    #[test]
    fn test_envelope_decay_phase() {
        let mut env = create_test_envelope();
        env.trigger(true);

        // Process through attack
        let attack_samples = (TEST_SAMPLE_RATE * env.config.attack * 1.5) as usize;
        for _ in 0..attack_samples {
            env.process_sample(0.0, 1.0);
        }

        // Should now be in decay
        assert_eq!(env.phase, EnvelopePhase::Decay);

        // Process through decay
        let decay_samples = (TEST_SAMPLE_RATE * env.config.decay * 1.5) as usize;
        for _ in 0..decay_samples {
            env.process_sample(0.0, 1.0);
        }

        // Should reach sustain phase
        assert_eq!(env.phase, EnvelopePhase::Sustain);
        assert!(
            (env.value - env.config.sustain).abs() < 0.01,
            "Should reach sustain level"
        );
    }

    #[test]
    fn test_envelope_sustain_phase() {
        let mut env = create_test_envelope();
        env.trigger(true);

        // Process to sustain
        let total_samples =
            (TEST_SAMPLE_RATE * (env.config.attack + env.config.decay) * 1.5) as usize;
        for _ in 0..total_samples {
            env.process_sample(0.0, 1.0);
        }

        assert_eq!(env.phase, EnvelopePhase::Sustain);

        // Sustain should hold constant value
        let sustain_value = env.value;
        for _ in 0..1000 {
            let value = env.process_sample(0.0, 1.0);
            assert!(
                (value - sustain_value).abs() < EPSILON,
                "Sustain phase should hold constant value"
            );
        }
    }

    #[test]
    fn test_envelope_release_phase() {
        let mut env = create_test_envelope();
        env.trigger(true);

        // Process to sustain
        let total_samples =
            (TEST_SAMPLE_RATE * (env.config.attack + env.config.decay) * 1.5) as usize;
        for _ in 0..total_samples {
            env.process_sample(0.0, 1.0);
        }

        // Trigger release
        env.trigger(false);
        assert_eq!(env.phase, EnvelopePhase::Release);

        // Value should decrease towards zero
        let mut reached_zero = false;
        let max_release_samples = (TEST_SAMPLE_RATE * env.config.release * 2.0) as usize;

        for _ in 0..max_release_samples {
            let value = env.process_sample(0.0, 1.0);
            if value < 0.001 {
                reached_zero = true;
                break;
            }
        }

        assert!(
            reached_zero,
            "Envelope should reach near zero during release"
        );
        // Phase should be Release or Idle (may transition on reaching zero)
        assert!(matches!(
            env.phase,
            EnvelopePhase::Release | EnvelopePhase::Idle
        ));
    }

    #[test]
    fn test_envelope_full_cycle() {
        let mut env = create_test_envelope();

        // Gate on
        env.trigger(true);
        assert_eq!(env.phase, EnvelopePhase::Attack);

        // Process through attack and decay
        let ad_samples = (TEST_SAMPLE_RATE * (env.config.attack + env.config.decay) * 1.5) as usize;
        for _ in 0..ad_samples {
            env.process_sample(0.0, 1.0);
        }
        assert_eq!(env.phase, EnvelopePhase::Sustain);

        // Hold sustain
        for _ in 0..1000 {
            env.process_sample(0.0, 1.0);
        }
        assert_eq!(env.phase, EnvelopePhase::Sustain);

        // Gate off
        env.trigger(false);
        assert_eq!(env.phase, EnvelopePhase::Release);

        // Process through release
        let release_samples = (TEST_SAMPLE_RATE * env.config.release * 2.0) as usize;
        for _ in 0..release_samples {
            env.process_sample(0.0, 1.0);
        }
        assert_eq!(env.phase, EnvelopePhase::Idle);
        assert!(env.value < 0.001);
    }

    #[test]
    fn test_envelope_retrigger() {
        let mut env = create_test_envelope();

        // First trigger
        env.trigger(true);
        let ad_samples = (TEST_SAMPLE_RATE * env.config.attack * 0.5) as usize;
        for _ in 0..ad_samples {
            env.process_sample(0.0, 1.0);
        }

        let mid_attack_value = env.value;
        assert!(mid_attack_value > 0.0 && mid_attack_value < 1.0);

        // Retrigger while in attack
        env.trigger(false);
        env.trigger(true);

        assert_eq!(env.phase, EnvelopePhase::Attack);
        assert_eq!(env.position, 0.0);
    }

    #[test]
    fn test_envelope_attack_modulation() {
        let mut env = create_test_envelope();
        env.trigger(true);

        // Process with faster attack (multiplicative modulation)
        let faster_mult = 0.5; // Makes attack 2x faster
        let samples = (TEST_SAMPLE_RATE * env.config.attack * faster_mult * 1.2) as usize;

        for _ in 0..samples {
            env.process_sample(0.0, faster_mult);
        }

        // Should reach decay faster
        assert_eq!(env.phase, EnvelopePhase::Decay);
    }

    #[test]
    fn test_envelope_minimum_attack_time() {
        let config = EnvelopeConfig {
            attack: 0.0, // Zero attack
            decay: 0.1,
            sustain: 0.7,
            release: 0.1,
            attack_curve: 0.0,
            decay_curve: 0.0,
            release_curve: 0.0,
            attack_smoothing_samples: 0,
            active: true,
            ..Default::default()
        };

        let env = Envelope::new(TEST_SAMPLE_RATE, config);
        // Should be clamped to minimum
        assert!(env.config.attack >= 0.001);
    }

    #[test]
    fn test_envelope_curves() {
        // Test exponential attack curve
        let config_exp = EnvelopeConfig {
            attack: 0.1,
            decay: 0.1,
            sustain: 0.7,
            release: 0.1,
            attack_curve: 1.0, // Exponential
            decay_curve: 0.0,
            release_curve: 0.0,
            attack_smoothing_samples: 0,
            active: true,
            ..Default::default()
        };

        let mut env_exp = Envelope::new(TEST_SAMPLE_RATE, config_exp);
        env_exp.trigger(true);

        // Sample at 50% through attack
        let half_attack = (TEST_SAMPLE_RATE * 0.05) as usize;
        for _ in 0..half_attack {
            env_exp.process_sample(0.0, 1.0);
        }

        let exp_value = env_exp.value;

        // Test linear attack curve
        let config_lin = EnvelopeConfig {
            attack: 0.1,
            decay: 0.1,
            sustain: 0.7,
            release: 0.1,
            attack_curve: 0.0, // Linear
            decay_curve: 0.0,
            release_curve: 0.0,
            attack_smoothing_samples: 0,
            active: true,
            ..Default::default()
        };

        let mut env_lin = Envelope::new(TEST_SAMPLE_RATE, config_lin);
        env_lin.trigger(true);

        for _ in 0..half_attack {
            env_lin.process_sample(0.0, 1.0);
        }

        let lin_value = env_lin.value;

        // Exponential should be lower at midpoint
        assert!(
            exp_value < lin_value,
            "Exponential curve should be slower at midpoint. Exp: {}, Lin: {}",
            exp_value,
            lin_value
        );
    }

    #[test]
    fn test_envelope_reset() {
        let mut env = create_test_envelope();
        env.trigger(true);

        // Process to build state
        for _ in 0..100 {
            env.process_sample(0.0, 1.0);
        }

        env.reset();

        assert_eq!(env.phase, EnvelopePhase::Idle);
        assert_eq!(env.value, 0.0);
        assert_eq!(env.position, 0.0);
        assert_eq!(env.last_gate_value, 0.0);
    }

    #[test]
    fn test_envelope_is_processing_active() {
        let mut env = create_test_envelope();

        // Should not be active when idle
        assert!(!env.is_processing_active());

        // Should be active when triggered
        env.trigger(true);
        assert!(env.is_processing_active());

        // Should remain active during all phases
        let samples = (TEST_SAMPLE_RATE * (env.config.attack + env.config.decay) * 1.5) as usize;
        for _ in 0..samples {
            env.process_sample(0.0, 1.0);
        }
        assert!(env.is_processing_active());

        // Should be active during release
        env.trigger(false);
        assert!(env.is_processing_active());

        // Should become inactive after release completes
        let release_samples = (TEST_SAMPLE_RATE * env.config.release * 2.0) as usize;
        for _ in 0..release_samples {
            env.process_sample(0.0, 1.0);
        }
        assert!(!env.is_processing_active());
    }

    #[test]
    fn test_envelope_phase_transitions_are_smooth() {
        let mut env = create_test_envelope();
        env.trigger(true);

        let mut prev_value = 0.0;
        let total_samples =
            (TEST_SAMPLE_RATE * (env.config.attack + env.config.decay + 0.1) * 1.5) as usize;

        for _ in 0..total_samples {
            let value = env.process_sample(0.0, 1.0);
            // Check for discontinuities (jumps larger than expected)
            let diff = (value - prev_value).abs();
            assert!(
                diff < 0.1,
                "Envelope transition should be smooth, found jump of {}",
                diff
            );
            prev_value = value;
        }
    }

    #[test]
    fn test_envelope_output_range() {
        let mut env = create_test_envelope();
        env.trigger(true);

        // Process through full envelope
        let total_samples = (TEST_SAMPLE_RATE
            * (env.config.attack + env.config.decay + env.config.release + 0.5)
            * 2.0) as usize;

        for i in 0..total_samples {
            // Trigger release partway through
            if i == total_samples / 2 {
                env.trigger(false);
            }

            let value = env.process_sample(0.0, 1.0);

            // Value should always be in valid range
            assert!(
                (0.0..=1.0).contains(&value),
                "Envelope value out of range: {}",
                value
            );
            assert!(value.is_finite(), "Envelope produced non-finite value");
        }
    }

    #[test]
    fn test_envelope_config_update() {
        let mut env = create_test_envelope();

        let new_config = EnvelopeConfig {
            attack: 0.2,
            decay: 0.3,
            sustain: 0.5,
            release: 0.4,
            attack_curve: 1.0,
            decay_curve: -1.0,
            release_curve: 0.5,
            attack_smoothing_samples: 10,
            active: true,
            ..Default::default()
        };

        env.update_config(new_config.clone());

        assert_eq!(env.config.decay, 0.3);
        assert_eq!(env.config.sustain, 0.5);
        assert_eq!(env.config.release, 0.4);
        // Attack should be enforced to minimum
        assert!(env.config.attack >= 0.001);
    }
}
