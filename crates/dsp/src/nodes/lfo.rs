#![allow(clippy::manual_clamp)] // `clamp` keeps a NaN

// --- IMPORTS and other parts remain the same ---
use crate::traits::{Inputs, Outputs};
use std::any::Any;
use std::sync::OnceLock;

use rustc_hash::FxHashMap;
#[cfg(feature = "wasm")]
use wasm_bindgen::prelude::wasm_bindgen;

use self::in_time::InTime;
use super::analog_oscillator::wrap01;
use crate::graph::ModulationProcessor;
use crate::nodes::gate_mixer::read_gate;
use crate::traits::{AudioNode, Note, PortId};
use serde::{Deserialize, Serialize};

mod in_time;
#[cfg(test)]
mod in_time_tests;

// --- Enums, LfoTables, Constants remain the same ---
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LfoWaveform {
    Sine,
    Triangle,
    Square,
    Saw,
    InverseSaw,
    /// A new random value every cycle, held.
    SampleHold,
    /// A random value every cycle, gone to in a smooth line.
    SmoothRandom,
}
impl LfoWaveform {
    /// The waveform a patch stores as `value`.
    pub fn from_u8(value: u8) -> Self {
        match value {
            1 => LfoWaveform::Triangle,
            2 => LfoWaveform::Square,
            3 => LfoWaveform::Saw,
            4 => LfoWaveform::InverseSaw,
            5 => LfoWaveform::SampleHold,
            6 => LfoWaveform::SmoothRandom,
            _ => LfoWaveform::Sine,
        }
    }
    #[inline(always)]
    fn is_random(self) -> bool {
        matches!(self, LfoWaveform::SampleHold | LfoWaveform::SmoothRandom)
    }
    #[inline(always)]
    fn normalized_phase_offset(self) -> f32 {
        match self {
            LfoWaveform::Sine | LfoWaveform::Triangle => -0.25,
            _ => 0.0,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LfoRetriggerMode {
    FreeRunning,
    StartOnGate,
    Retrigger,
    OneShot,
}
impl LfoRetriggerMode {
    pub fn from_u8(value: u8) -> Self {
        match value {
            0 => LfoRetriggerMode::FreeRunning,
            1 => LfoRetriggerMode::StartOnGate,
            2 => LfoRetriggerMode::Retrigger,
            3 => LfoRetriggerMode::OneShot,
            _ => LfoRetriggerMode::FreeRunning,
        }
    }
}
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum LfoLoopMode {
    Off = 0,      // Repeats full 0..1 waveform (unless OneShot)
    Loop = 1,     // Starts at 0.0, runs to loop_end, then loops between loop_start and loop_end
    PingPong = 2, // Starts at 0.0, runs to loop_end, then bounces between loop_start and loop_end
}
struct LfoTables {
    sine: Vec<f32>,
    triangle: Vec<f32>,
    square: Vec<f32>,
    saw: Vec<f32>,
    inverse_saw: Vec<f32>,
}
const TABLE_SIZE: usize = 1024;
const TABLE_MASK: usize = TABLE_SIZE - 1;
const TABLE_SIZE_F32: f32 = TABLE_SIZE as f32;
static LFO_TABLES: OnceLock<LfoTables> = OnceLock::new();
impl LfoTables {
    fn new() -> Self {
        let mut sine = vec![0.0; TABLE_SIZE];
        let mut triangle = vec![0.0; TABLE_SIZE];
        let mut square = vec![0.0; TABLE_SIZE];
        let mut saw = vec![0.0; TABLE_SIZE];
        let mut inverse_saw = vec![0.0; TABLE_SIZE];

        for i in 0..TABLE_SIZE {
            let phase_rad = 2.0 * std::f32::consts::PI * (i as f32) / TABLE_SIZE_F32;
            let phase_norm = i as f32 / TABLE_SIZE_F32;

            sine[i] = phase_rad.sin();
            triangle[i] = 2.0 * (2.0 * (phase_norm + 0.25).fract() - 1.0).abs() - 1.0;
            square[i] = if phase_norm < 0.5 { 1.0 } else { -1.0 };
            saw[i] = 2.0 * phase_norm - 1.0;
            inverse_saw[i] = 1.0 - 2.0 * phase_norm;
        }

        Self {
            sine,
            triangle,
            square,
            saw,
            inverse_saw,
        }
    }
    #[inline(always)]
    fn get_table(&self, waveform: LfoWaveform) -> &[f32] {
        match waveform {
            // The random ones have no table: nothing asks for theirs.
            LfoWaveform::Sine | LfoWaveform::SampleHold | LfoWaveform::SmoothRandom => &self.sine,
            LfoWaveform::Triangle => &self.triangle,
            LfoWaveform::Square => &self.square,
            LfoWaveform::Saw => &self.saw,
            LfoWaveform::InverseSaw => &self.inverse_saw,
        }
    }
}

/// Below this many cycles per sample (0.1 Hz at 48 kHz) an `f32` phase loses a
/// noticeable part of each step to rounding (14 % at 0.01 Hz), so what is lost is
/// carried over.
const SLOW_STEP: f32 = 2e-6;
/// Longer ago than any onset takes, in samples.
const LONG_AGO: u32 = u32::MAX / 2;
/// The golden ratio's fraction: its multiples fall evenly over a cycle however
/// many voices there are.
const GOLDEN: f32 = 0.618_034;
/// How long a sample-and-hold step takes: long enough not to click.
const HOLD_EDGE_SECONDS: f32 = 0.002;
/// The fastest the delay and the fade-in move the LFO's depth: also how fast it
/// goes when a new note starts it over.
const DEPTH_SECONDS: f32 = 0.003;

/// How far a sample takes the phase of an LFO at `hz`: forward, at most a cycle.
#[inline(always)]
fn step_of(hz: f32, sample_rate: f32) -> f32 {
    // `max` first: a NaN becomes 0.
    (hz / sample_rate).max(0.0).min(1.0)
}

/// From `from` to `to` in `frames` even steps; `to` itself, exactly, if they are one.
#[inline(always)]
fn glide(from: f32, to: f32, frames: usize) -> impl Iterator<Item = f32> {
    let step = 1.0 / frames.max(1) as f32;
    (1..=frames).map(move |i| from + (to - from) * (i as f32 * step))
}

/// The `n`th value of a random sequence, -1 to 1.
#[inline(always)]
fn noise(seed: u32, n: u32) -> f32 {
    let mut x = seed ^ n.wrapping_mul(0x9E37_79B9);
    x = (x ^ (x >> 16)).wrapping_mul(0x85EB_CA6B);
    x = (x ^ (x >> 13)).wrapping_mul(0xC2B2_AE35);
    (x ^ (x >> 16)) as i32 as f32 * (1.0 / 2_147_483_648.0)
}

/// The way from one random value to the next, which is over `edge` of a cycle after
/// the cycle began.
#[inline(always)]
fn random_wave((from, to): (f32, f32), phase: f32, edge: f32) -> f32 {
    let t = (phase / edge.max(1e-6)).min(1.0);
    from + (to - from) * (t * t * (3.0 - 2.0 * t))
}

// --- LFO Node Struct ---
pub struct Lfo {
    // Parameters
    sample_rate: f32,
    base_frequency: f32,
    base_gain: f32,
    /// The gain at the end of the last block, if there was one: a gain that is set
    /// anew is gone to over a block.
    last_gain: Option<f32>,
    waveform: LfoWaveform,
    phase_offset: f32, // Applied *before* table lookup
    /// How far apart the voices are, 0 for together to 1 for all over the cycle, and
    /// where this voice then is.
    phase_spread: f32,
    voice_phase: f32,
    /// `phase_offset` and the voice's part of the spread.
    offset: f32,
    /// Seconds from the gate until the LFO begins to be heard, and until it is
    /// all there.
    delay: f32,
    fade: f32,
    use_absolute: bool,
    use_normalized: bool,
    pub retrigger_mode: LfoRetriggerMode,
    loop_mode: LfoLoopMode,
    loop_start: f32, // Normalized phase [0.0, 1.0) - Target after first loop_end hit
    loop_end: f32,   // Normalized phase (0.0, 1.0] - Point where looping begins
    active: bool,

    // State
    phase: f32,              // Current phase [0.0, 1.0)
    direction: f32,          // 1.0 or -1.0 (only for PingPong *after* initial run)
    last_gate: f32,          // Stores the gate value from the *previous sample* processed
    is_running: bool, // Tracks if phase should advance (esp. for OneShot completion/Retrigger gating)
    oneshot_held_value: f32, // Value held after OneShot completes
    /// What rounding took from the last phase step (see [`SLOW_STEP`]).
    lost: f32,
    /// The cycle a random waveform is in, the values it goes from and to in it, and
    /// the sequences of the LFO and of this voice.
    cycle: u32,
    values: (f32, f32),
    /// The frequency this cycle was first heard at (0: not yet). The edge of a sample and
    /// hold is measured by it, so that a frequency that moves does not jump about in it.
    edge_hz: f32,
    seed: u32,
    voice_seed: u32,
    /// Samples since the gate opened (`u32::MAX`: it has not yet), and how much of the
    /// LFO is heard.
    since_gate: u32,
    depth: f32,
    // NEW state: Tracks if the initial run from 0.0 up to loop_end has completed
    has_reached_loop_end_once: bool,
    /// Where it is while it keeps time with the song.
    time: InTime,

    // === Scratch Buffers ===
    gate_buffer: Vec<f32>,
    scratch_freq_add: Vec<f32>,
    scratch_freq_mult: Vec<f32>,
    scratch_gain_add: Vec<f32>,
    scratch_gain_mult: Vec<f32>,
}

impl Lfo {
    pub fn new(sample_rate: f32) -> Self {
        LFO_TABLES.get_or_init(LfoTables::new);
        let initial_capacity = 128; // Default buffer size

        Self {
            sample_rate,
            base_frequency: 1.0,
            base_gain: 1.0,
            last_gain: None,
            waveform: LfoWaveform::Sine,
            phase_offset: 0.0,
            phase_spread: 0.0,
            voice_phase: 0.0,
            offset: 0.0,
            delay: 0.0,
            fade: 0.0,
            use_absolute: false,
            use_normalized: false,
            retrigger_mode: LfoRetriggerMode::FreeRunning,
            loop_mode: LfoLoopMode::Off, // Default to Off
            loop_start: 0.0,
            loop_end: 1.0,
            active: true,
            phase: 0.0,     // Always start at 0.0 initially
            direction: 1.0, // Always start going forwards
            last_gate: 0.0,
            is_running: true, // Start running in FreeRunning mode
            oneshot_held_value: 0.0,
            lost: 0.0,
            cycle: 0,
            values: (0.0, 0.0),
            edge_hz: 0.0,
            seed: 0,
            voice_seed: 0,
            since_gate: u32::MAX,
            depth: 1.0,
            has_reached_loop_end_once: false, // Start before the loop point is hit
            time: InTime::new(sample_rate),
            // Initialize scratch buffers
            gate_buffer: vec![0.0; initial_capacity],
            scratch_freq_add: vec![0.0; initial_capacity],
            scratch_freq_mult: vec![1.0; initial_capacity],
            scratch_gain_add: vec![0.0; initial_capacity],
            scratch_gain_mult: vec![1.0; initial_capacity],
        }
    }

    fn ensure_scratch_buffers(&mut self, size: usize) {
        let resize_if_needed = |buf: &mut Vec<f32>, default_val: f32| {
            if buf.len() < size {
                buf.resize(size, default_val);
            }
        };
        resize_if_needed(&mut self.gate_buffer, 0.0);
        resize_if_needed(&mut self.scratch_freq_add, 0.0);
        resize_if_needed(&mut self.scratch_freq_mult, 1.0);
        resize_if_needed(&mut self.scratch_gain_add, 0.0);
        resize_if_needed(&mut self.scratch_gain_mult, 1.0);
    }

    // --- Parameter Setters ---
    /// A negative gain turns the waveform upside down.
    pub fn set_gain(&mut self, gain: f32) {
        self.base_gain = if gain.is_finite() { gain } else { 0.0 };
    }
    pub fn set_frequency(&mut self, freq: f32) {
        self.base_frequency = freq.max(0.0);
    }
    pub fn set_waveform(&mut self, waveform: LfoWaveform) {
        self.waveform = waveform;
    }
    pub fn set_phase_offset(&mut self, offset: f32) {
        self.phase_offset = if offset.is_finite() { offset } else { 0.0 };
        self.offset = self.phase_offset + self.voice_phase * self.phase_spread;
    }
    /// How far apart the voices are (0 to 1): the phases of a waveform, the values of a
    /// random one. See [`set_voice`](Self::set_voice).
    pub fn set_phase_spread(&mut self, spread: f32) {
        // `max` first: a NaN becomes 0.
        self.phase_spread = spread.max(0.0).min(1.0);
        self.offset = self.phase_offset + self.voice_phase * self.phase_spread;
        self.pick_values();
    }
    /// Tells the LFO which voice it is in: every voice has its own place in the spread,
    /// the same one each time the patch is built. `node` tells the patch's LFOs apart.
    pub fn set_voice(&mut self, voice: usize, node: u128) {
        self.voice_phase = (voice as f32 * GOLDEN).fract();
        self.offset = self.phase_offset + self.voice_phase * self.phase_spread;
        self.seed = node as u32 ^ (node >> 32) as u32 ^ (node >> 64) as u32 ^ (node >> 96) as u32;
        self.voice_seed = self.seed ^ (voice as u32 + 1).wrapping_mul(0x2545_F491);
        self.pick_values();
    }
    /// The random values this cycle goes between: the ones all voices share, and the
    /// further the spread, the more of this voice's own.
    fn pick_values(&mut self) {
        let value = |n: u32| {
            let shared = noise(self.seed, n);
            shared + (noise(self.voice_seed, n) - shared) * self.phase_spread
        };
        self.values = (value(self.cycle.wrapping_sub(1)), value(self.cycle));
    }
    fn next_cycle(&mut self) {
        self.cycle = self.cycle.wrapping_add(1);
        self.edge_hz = 0.0;
        self.pick_values();
    }
    /// Seconds from the gate until the LFO begins, and how many more until it has
    /// its full depth.
    pub fn set_onset(&mut self, delay: f32, fade: f32) {
        self.delay = delay.max(0.0).min(3600.0);
        self.fade = fade.max(0.0).min(3600.0);
    }
    pub fn set_use_absolute(&mut self, use_absolute: bool) {
        self.use_absolute = use_absolute;
    }
    pub fn set_use_normalized(&mut self, use_normalized: bool) {
        self.use_normalized = use_normalized;
    }

    pub fn set_retrigger_mode(&mut self, mode: LfoRetriggerMode) {
        if mode != self.retrigger_mode {
            self.retrigger_mode = mode;
            // Reset state based on new mode and current gate, always starting at phase 0
            self.reset_state_for_mode(self.last_gate > 0.0);
        }
    }

    pub fn set_loop_mode(&mut self, loop_mode: LfoLoopMode) {
        if loop_mode != self.loop_mode {
            self.loop_mode = loop_mode;
            // Changing loop mode forces a restart from phase 0.0 and resets the loop flag
            // Determine initial running state based on current gate and new mode.
            self.reset_state_for_mode(self.last_gate > 0.0);
        }
    }

    pub fn set_loop_start(&mut self, start: f32) {
        let clamped_start = start.clamp(0.0, 1.0);
        // Ensure start <= end, cannot be exactly equal if loop_end is 0.0
        self.loop_start = clamped_start.min(self.loop_end);
        // Clamp current phase ONLY if we are *already* in the looping segment (past the initial run)
        if self.has_reached_loop_end_once && self.loop_mode != LfoLoopMode::Off {
            self.phase = self.phase.clamp(self.loop_start, self.loop_end);
        }
    }

    pub fn set_loop_end(&mut self, end: f32) {
        let clamped_end = end.clamp(0.0, 1.0);
        // Ensure end >= start
        self.loop_end = clamped_end.max(self.loop_start);
        // If loop_start == loop_end, looping behavior might be static or jumpy, ensure loop_end > 0 if loop_start is 0?
        // Current logic handles loop_start == loop_end (results in static phase or immediate jump/reflection).

        // Clamp current phase ONLY if we are *already* in the looping segment
        if self.has_reached_loop_end_once && self.loop_mode != LfoLoopMode::Off {
            self.phase = self.phase.clamp(self.loop_start, self.loop_end);
        }
        // If we haven't reached loop end yet, changing loop_end could affect when the transition happens.
        // If the new loop_end is now *below* the current phase during the initial run, we should arguably
        // trigger the loop transition immediately.
        else if !self.has_reached_loop_end_once
            && self.loop_mode != LfoLoopMode::Off
            && self.phase >= self.loop_end
        {
            // Trigger the first loop transition manually
            self.trigger_first_loop_transition(0.0); // Assume zero overflow/overshoot for simplicity
        }
    }

    /// Internal helper to handle the transition logic when phase first reaches loop_end.
    /// `overflow_or_overshoot` is the amount phase went past loop_end.
    #[inline(always)]
    fn trigger_first_loop_transition(&mut self, overflow_or_overshoot: f32) {
        if self.has_reached_loop_end_once {
            return;
        } // Should not happen, but safety check

        let loop_width = (self.loop_end - self.loop_start).max(f32::EPSILON);
        self.has_reached_loop_end_once = true; // Engage looping behavior

        match self.loop_mode {
            LfoLoopMode::Loop => {
                // Jump to loop_start + overflow within the loop segment
                self.phase = self.loop_start + overflow_or_overshoot.rem_euclid(loop_width);
                // Ensure phase is clamped within loop bounds after the jump
                self.phase = self.phase.clamp(self.loop_start, self.loop_end);
            }
            LfoLoopMode::PingPong => {
                // Reflect back from loop_end
                self.phase = self.loop_end - overflow_or_overshoot.rem_euclid(loop_width); // Use rem_euclid for safety
                self.direction = -1.0; // Start moving backwards
                                       // Clamp in case of large overshoot or loop_width issues
                self.phase = self.phase.max(self.loop_start);
            }
            LfoLoopMode::Off => {
                // This function shouldn't be called for Off mode, but handle defensively
                self.has_reached_loop_end_once = false; // Reset flag for Off mode
            }
        }
    }

    /// Internal state reset logic. Sets phase to 0, resets flags, and sets initial running state.
    /// `should_run_now` indicates if the LFO should start in a running state immediately.
    fn reset_state_for_mode(&mut self, should_run_now: bool) {
        if self.waveform.is_random() {
            // A new note takes the next value, from the one it is at.
            self.next_cycle();
        }
        self.phase = 0.0; // ALWAYS reset phase to 0.0
        self.lost = 0.0;
        self.direction = 1.0; // Always start going forwards
        self.has_reached_loop_end_once = false; // Reset the loop detection flag
        self.time.start(self.cycle);
        self.is_running = match self.retrigger_mode {
            LfoRetriggerMode::FreeRunning => true, // Always running
            LfoRetriggerMode::Retrigger | LfoRetriggerMode::OneShot => should_run_now, // Run only if triggered now
            LfoRetriggerMode::StartOnGate => should_run_now, // Start running if triggered now (and will stay running)
        };
        // For OneShot, calculate initial value in case it finishes immediately (e.g., freq=0)
        if self.retrigger_mode == LfoRetriggerMode::OneShot && !self.is_running {
            self.oneshot_held_value = self.lookup_sample_at_phase(0.0); // Or calculate based on phase=1.0? Let's stick to 0.0 for consistency.
        } else if self.retrigger_mode == LfoRetriggerMode::OneShot && self.is_running {
            // Reset held value when triggered
            self.oneshot_held_value = 0.0; // Or maybe lookup_sample_at_phase(1.0)? Holding 0 seems safer until it finishes.
        }

        // NOTE: For OneShot, the held value is calculated *when it stops* inside internal_advance_phase.
        // This setup ensures `is_running` is correct initially.
    }

    /// The gate opens.
    #[inline(always)]
    fn strike(&mut self) {
        match self.retrigger_mode {
            // Modes that reset on rising edge:
            LfoRetriggerMode::Retrigger | LfoRetriggerMode::StartOnGate
                if self.waveform == LfoWaveform::SmoothRandom =>
            {
                // It has no start to go back to: it goes on from where it is.
                self.is_running = true;
            }
            LfoRetriggerMode::Retrigger
            | LfoRetriggerMode::OneShot
            | LfoRetriggerMode::StartOnGate => {
                // Reset state: phase 0.0, clear loop flag, set running=true
                self.reset_state_for_mode(true);
            }
            LfoRetriggerMode::FreeRunning => {} // No action on gate
        }
    }

    /// Whether it moves on at a sample.
    #[inline(always)]
    fn goes_on(&self, is_gate_high: bool) -> bool {
        match self.retrigger_mode {
            LfoRetriggerMode::FreeRunning => true, // Always advances if active
            LfoRetriggerMode::Retrigger => is_gate_high, // Advances only when gate is high
            LfoRetriggerMode::OneShot => self.is_running, // Advances only if the one-shot cycle hasn't completed
            LfoRetriggerMode::StartOnGate => self.is_running, // Advances if it has been triggered at least once
        }
    }

    #[inline(always)]
    fn lookup_sample_at_phase(&self, phase_value: f32) -> f32 {
        if self.waveform.is_random() {
            return self.random_at(phase_value, self.base_frequency);
        }
        // ... (lookup remains the same) ...
        let tables = LFO_TABLES.get().expect("LFO tables not initialized");
        let table = tables.get_table(self.waveform);

        let extra_phase = if self.use_normalized {
            self.waveform.normalized_phase_offset()
        } else {
            0.0
        };

        // Apply phase offset and wrap phase to [0.0, 1.0) for table lookup
        let effective_phase = wrap01(phase_value + self.offset + extra_phase);

        let table_index_f = effective_phase * TABLE_SIZE_F32;
        // Never negative: the truncation is the floor.
        let whole = table_index_f as i32;
        let index1 = (whole as usize) & TABLE_MASK;
        let index2 = (index1 + 1) & TABLE_MASK;
        let fraction = table_index_f - whole as f32;

        // Linear interpolation
        let sample1 = table[index1];
        let sample2 = table[index2];
        self.shape_sample(sample1 + (sample2 - sample1) * fraction)
    }

    /// The options that change what a waveform puts out.
    #[inline(always)]
    fn shape_sample(&self, mut sample: f32) -> f32 {
        if self.use_absolute {
            sample = sample.abs();
        }
        if self.use_normalized {
            // Assuming bipolar input [-1, 1] -> unipolar [0, 1]
            sample = (sample + 1.0) * 0.5;
        }
        sample
    }

    /// A random waveform at `phase` of the current cycle, for an LFO at `hz`.
    #[inline(always)]
    fn random_at(&self, phase: f32, hz: f32) -> f32 {
        let edge = if self.waveform == LfoWaveform::SampleHold {
            HOLD_EDGE_SECONDS * hz
        } else {
            1.0
        };
        self.shape_sample(random_wave(self.values, phase, edge))
    }

    /// A one-shot's waveform, 0 to 1: at its end it is where the cycle has gotten to,
    /// not back at the start (a saw ends at the top).
    #[inline(always)]
    fn one_shot_at(&self, phase: f32) -> f32 {
        let last = TABLE_SIZE_F32 - 1.0;
        let at = phase * TABLE_SIZE_F32;
        let shifted = self.use_normalized && self.waveform.normalized_phase_offset() != 0.0;
        if at <= last || shifted || self.offset != 0.0 || self.waveform.is_random() {
            return self.lookup_sample_at_phase(phase);
        }
        let tables = LFO_TABLES.get().expect("LFO tables not initialized");
        let table = tables.get_table(self.waveform);
        // The table's last step is the one back to its start: go on as before it.
        let (a, b) = (table[TABLE_SIZE - 2], table[TABLE_SIZE - 1]);
        self.shape_sample(b + (b - a) * (at - last))
    }

    /// Advances phase for one sample based on mode. Manages loop transitions and OneShot.
    #[inline(always)]
    fn internal_advance_phase(&mut self, phase_increment: f32) {
        if !self.is_running {
            return;
        }
        let phase_increment = self.whole_step(phase_increment);
        // A random waveform has no part to loop.
        let loop_mode = if self.waveform.is_random() {
            LfoLoopMode::Off
        } else {
            self.loop_mode
        };

        let loop_width = (self.loop_end - self.loop_start).max(f32::EPSILON);

        // --- Check for initial transition ---
        if !self.has_reached_loop_end_once && loop_mode != LfoLoopMode::Off {
            let next_phase = self.phase + phase_increment; // Calculate potential next phase
            if next_phase >= self.loop_end {
                // Reached or exceeded loop_end on this step
                let overflow_or_overshoot = next_phase - self.loop_end;
                self.trigger_first_loop_transition(overflow_or_overshoot);
                // Phase is now set correctly for the start of the loop/pingpong segment, exit advance logic for this sample
                return;
            } else {
                // Still in the initial run phase, just update phase
                self.phase = next_phase;
                // Phase might need clamping to 1.0 if loop_end is 1.0? No, rem_euclid handles it later if needed.
                return; // Finished advancing for this sample
            }
        }

        // --- Apply standard phase advancement based on current state ---
        // (Either LoopMode::Off, or already past the initial run for Loop/PingPong)
        match loop_mode {
            LfoLoopMode::Off => {
                // Standard 0..1 behavior (wrap or stop)
                if self.retrigger_mode == LfoRetriggerMode::OneShot {
                    self.phase += phase_increment;
                    if self.phase >= 1.0 {
                        self.phase = 1.0; // Clamp at end
                        self.is_running = false; // Stop
                        self.oneshot_held_value = self.one_shot_at(self.phase);
                        // Hold final value
                    }
                } else {
                    // Continuous wrap 0..1
                    let next = self.phase + phase_increment;
                    self.phase = wrap01(next);
                    if next >= 1.0 && self.waveform.is_random() {
                        self.next_cycle();
                    }
                }
            }

            LfoLoopMode::Loop => {
                // Assumes has_reached_loop_end_once is true here
                self.phase += phase_increment; // Direction is always 1.0 for Loop
                if self.phase >= self.loop_end {
                    let overflow = self.phase - self.loop_end;
                    self.phase = self.loop_start + overflow % loop_width;
                } else if self.phase < self.loop_start {
                    // Handle negative freq mod during loop
                    let underflow = self.loop_start - self.phase;
                    self.phase = self.loop_end - underflow % loop_width;
                    // Clamp just in case
                    self.phase = self.phase.clamp(self.loop_start, self.loop_end);
                }
                // Final clamp might be redundant but safe
                // self.phase = self.phase.clamp(self.loop_start, self.loop_end);
            }

            LfoLoopMode::PingPong => {
                // Assumes has_reached_loop_end_once is true here
                self.phase += phase_increment * self.direction;
                if self.direction > 0.0 && self.phase >= self.loop_end {
                    let overshoot = self.phase - self.loop_end;
                    self.phase = self.loop_end - overshoot; // Reflect
                    self.direction = -1.0;
                    self.phase = self.phase.max(self.loop_start); // Clamp after reflection
                } else if self.direction < 0.0 && self.phase <= self.loop_start {
                    let undershoot = self.loop_start - self.phase;
                    self.phase = self.loop_start + undershoot; // Reflect
                    self.direction = 1.0;
                    self.phase = self.phase.min(self.loop_end); // Clamp after reflection
                }
                // Final clamp just to be safe
                // self.phase = self.phase.clamp(self.loop_start, self.loop_end);
            }
        }
    }

    /// The step to take for `step`: a slow LFO's with what rounding took from the
    /// last one, or it would run slow.
    #[inline(always)]
    fn whole_step(&mut self, step: f32) -> f32 {
        if !self.is_slow() {
            return step;
        }
        let step = step + self.lost;
        let taken = if self.direction < 0.0 {
            self.phase - (self.phase - step)
        } else {
            (self.phase + step) - self.phase
        };
        self.lost = step - taken;
        step
    }

    #[inline(always)]
    fn is_slow(&self) -> bool {
        self.base_frequency < SLOW_STEP * self.sample_rate
    }

    /// What the output is multiplied by: a gain set above 0 (`set`) is not modulated
    /// below it, one set below (the waveform upside down) is what it is.
    #[inline(always)]
    fn gain(set: f32, gain: f32) -> f32 {
        if set >= 0.0 {
            gain.max(0.0)
        } else if gain.is_finite() {
            gain
        } else {
            0.0
        }
    }

    /// Writes the phase from sample to sample as long as it goes straight on, short of
    /// where it wraps, loops or turns; how many samples that is.
    fn run_straight(&mut self, step: f32, out: &mut [f32]) -> usize {
        let looping = self.has_reached_loop_end_once;
        let back = looping && self.direction < 0.0;
        let (step, low, high) = match self.loop_mode {
            LfoLoopMode::Off => (step, -1.0, 1.0),
            LfoLoopMode::PingPong if back => (-step, self.loop_start, 2.0),
            _ if looping => (step, self.loop_start, self.loop_end),
            _ => (step, -1.0, self.loop_end),
        };
        let mut phase = self.phase;
        for (i, o) in out.iter_mut().enumerate() {
            let next = phase + step;
            if next >= high || next <= low {
                self.phase = phase;
                return i;
            }
            *o = phase;
            phase = next;
        }
        self.phase = phase;
        out.len()
    }

    /// A block of a table's waveform from the phase on, with nothing to look out
    /// for: the operations of `lookup_sample_at_phase` and
    /// `internal_advance_phase`.
    fn run_plain(
        &mut self,
        out: &mut [f32],
        freq_modulated: bool,
        gain_modulated: bool,
        gain_before: f32,
    ) {
        let table = LFO_TABLES
            .get_or_init(LfoTables::new)
            .get_table(self.waveform);
        let table: &[f32; TABLE_SIZE] = table.try_into().expect("the table has its size");
        let extra = if self.use_normalized {
            self.waveform.normalized_phase_offset()
        } else {
            0.0
        };
        let (offset, base, rate) = (self.offset, self.base_frequency, self.sample_rate);
        // Where the phase is at each sample first, then the waveform there.
        if freq_modulated {
            for (i, o) in out.iter_mut().enumerate() {
                let hz = (base + self.scratch_freq_add[i]) * self.scratch_freq_mult[i];
                *o = self.phase;
                self.internal_advance_phase(step_of(hz, rate));
            }
        } else {
            let step = step_of(base, rate);
            let mut i = 0;
            while i < out.len() {
                i += self.run_straight(step, &mut out[i..]);
                if let Some(o) = out.get_mut(i) {
                    // The sample at which the phase turns.
                    *o = self.phase;
                    self.internal_advance_phase(step);
                    i += 1;
                }
            }
        }
        for o in out.iter_mut() {
            let at = wrap01(*o + offset + extra) * TABLE_SIZE_F32;
            let whole = at as i32;
            let k = whole as usize & TABLE_MASK;
            let (a, b) = (table[k], table[(k + 1) & TABLE_MASK]);
            *o = a + (b - a) * (at - whole as f32);
        }
        if self.use_absolute || self.use_normalized {
            for o in out.iter_mut() {
                *o = self.shape_sample(*o);
            }
        }
        if gain_modulated || gain_before != self.base_gain {
            let set = glide(gain_before, self.base_gain, out.len());
            let mods = self.scratch_gain_add.iter().zip(&self.scratch_gain_mult);
            for ((o, set), (add, mult)) in out.iter_mut().zip(set).zip(mods) {
                let (add, mult) = if gain_modulated {
                    (*add, *mult)
                } else {
                    (0.0, 1.0)
                };
                *o *= Self::gain(set, (set + add) * mult);
            }
        } else {
            let gain = Self::gain(self.base_gain, self.base_gain);
            for o in out.iter_mut() {
                *o *= gain;
            }
        }
    }

    /// Holds the LFO back after the gate opens: nothing for the delay, then up to its
    /// full depth over the fade. `gate_was_high` is the gate before the block.
    fn apply_onset(&mut self, out: &mut [f32], gate_was_high: bool) {
        if self.delay + self.fade <= 0.0 && self.depth == 1.0 {
            // All there, also when one of them is turned up while a note plays.
            self.since_gate = LONG_AGO;
            return;
        }
        let seconds = 1.0 / self.sample_rate;
        let most = seconds / DEPTH_SECONDS;
        let per_second = 1.0 / self.fade.max(1e-6);
        let mut was_high = gate_was_high;
        for (o, gate) in out.iter_mut().zip(&self.gate_buffer) {
            let high = *gate > 0.0;
            if high && !was_high {
                if self.since_gate == u32::MAX {
                    self.depth = 0.0; // The first note: nothing to fade from.
                }
                self.since_gate = 0;
            }
            was_high = high;
            let at = (self.since_gate as f32 * seconds - self.delay) * per_second;
            let at = at.max(0.0).min(1.0);
            let target = at * at * (3.0 - 2.0 * at);
            self.depth += (target - self.depth).max(-most).min(most);
            *o *= self.depth;
            if self.since_gate < LONG_AGO {
                self.since_gate += 1;
            }
        }
    }

    /// Public method to advance phase for a buffer when inactive (FreeRunning only).
    /// NOTE: Approximation accuracy for the new "start at 0" logic is limited.
    pub fn advance_phase_for_buffer(&mut self, buffer_size: usize) {
        if self.time.cycle.is_some() {
            return self.rest_in_time();
        }
        if self.retrigger_mode != LfoRetriggerMode::FreeRunning || !self.is_running {
            return;
        }
        let total_phase_increment = (self.base_frequency * buffer_size as f32) / self.sample_rate;

        let loop_mode = if self.waveform.is_random() {
            LfoLoopMode::Off
        } else {
            self.loop_mode
        };
        match loop_mode {
            LfoLoopMode::Off => {
                // Simple wrap for Off mode
                let next = self.phase + total_phase_increment;
                self.phase = next.rem_euclid(1.0);
                if next >= 1.0 && self.waveform.is_random() {
                    self.cycle = self.cycle.wrapping_add(next as u32);
                    self.pick_values();
                }
            }
            LfoLoopMode::Loop | LfoLoopMode::PingPong => {
                if !self.has_reached_loop_end_once {
                    // --- Approximating initial run ---
                    let phase_after_inc = self.phase + total_phase_increment;
                    if phase_after_inc >= self.loop_end {
                        // We likely crossed the loop_end threshold during this buffer
                        // Trigger the transition based on estimated overflow
                        let overflow = phase_after_inc - self.loop_end;
                        self.trigger_first_loop_transition(overflow);
                        // Note: This assumes the buffer didn't also cross loop_start going backwards in PingPong mode,
                        // which is unlikely but possible with large increments. The approximation is limited here.
                    } else {
                        // Didn't reach loop_end yet
                        self.phase = phase_after_inc;
                    }
                } else {
                    // --- Approximating behavior *within* the loop segment ---
                    let loop_width = (self.loop_end - self.loop_start).max(f32::EPSILON);
                    if self.loop_mode == LfoLoopMode::Loop {
                        // Standard loop approximation
                        self.phase = self.loop_start
                            + (self.phase - self.loop_start + total_phase_increment)
                                .rem_euclid(loop_width);
                    } else {
                        // PingPong approximation
                        if loop_width <= f32::EPSILON {
                            return;
                        } // Avoid div by zero

                        // Whole bounces end where they began.
                        let mut remaining_increment = total_phase_increment;
                        if remaining_increment > 2.0 * loop_width {
                            remaining_increment %= 2.0 * loop_width;
                        }
                        let mut current_phase = self.phase;
                        let mut current_direction = self.direction;

                        // Estimate traversals - this is complex to get perfect
                        while remaining_increment > 0.0 {
                            let distance_to_boundary = if current_direction > 0.0 {
                                (self.loop_end - current_phase).max(0.0)
                            } else {
                                (current_phase - self.loop_start).max(0.0)
                            };

                            let increment_this_step = remaining_increment.min(distance_to_boundary);
                            current_phase += increment_this_step * current_direction;
                            remaining_increment -= increment_this_step;

                            if remaining_increment > f32::EPSILON {
                                // Hit a boundary, reverse direction
                                current_direction *= -1.0;
                                // Consume tiny amount to avoid infinite loops at boundary
                                remaining_increment -= f32::EPSILON;
                            } else if increment_this_step == 0.0 {
                                // Too little left to turn around for, and no
                                // way on: this would never end.
                                break;
                            }
                        }
                        self.phase = current_phase.clamp(self.loop_start, self.loop_end);
                        self.direction = current_direction;
                    }
                }
            }
        }
        // Final safety clamp? Might hide bugs in approximation.
        // self.phase = self.phase.clamp(0.0, 1.0);
    }

    // --- get_waveform_data remains the same ---
    pub fn get_waveform_data(
        waveform: LfoWaveform,
        phase_offset: f32,
        cycles_per_buffer: f32, // Frequency interpretation for visualization
        buffer_size: usize,
        use_absolute: bool,
        use_normalized: bool,
    ) -> Vec<f32> {
        // Ensure tables are initialized
        let tables = LFO_TABLES.get_or_init(LfoTables::new);
        let table = tables.get_table(waveform);
        let mut buffer = vec![0.0; buffer_size];
        if buffer_size == 0 {
            return buffer;
        } // Handle zero size

        // Calculate phase increment per sample for visualization
        let phase_increment = cycles_per_buffer / (buffer_size as f32);
        let mut current_phase = 0.0;

        let extra_phase_offset = if use_normalized {
            waveform.normalized_phase_offset()
        } else {
            0.0
        } + phase_offset;

        if waveform.is_random() {
            // One of the ways it can go.
            let edge = if waveform == LfoWaveform::SampleHold {
                0.0
            } else {
                1.0
            };
            for (i, out) in buffer.iter_mut().enumerate() {
                let at = i as f32 * phase_increment;
                let cycle = at as u32;
                let values = (noise(1, cycle), noise(1, cycle + 1));
                let sample = random_wave(values, at - cycle as f32, edge);
                let sample = if use_absolute { sample.abs() } else { sample };
                *out = if use_normalized {
                    (sample + 1.0) * 0.5
                } else {
                    sample
                };
            }
            return buffer;
        }

        for i in 0..buffer_size {
            // Use the standard lookup function which handles phase offset and wrapping
            let effective_phase = (current_phase + extra_phase_offset).rem_euclid(1.0);
            let table_index_f = effective_phase * TABLE_SIZE_F32;
            let index1 = (table_index_f as usize) & TABLE_MASK;
            let index2 = (index1 + 1) & TABLE_MASK;
            let fraction = table_index_f - table_index_f.floor();

            let sample1 = table[index1];
            let sample2 = table[index2];
            let mut sample = sample1 + (sample2 - sample1) * fraction;

            if use_absolute {
                sample = sample.abs();
            }
            if use_normalized {
                sample = (sample + 1.0) * 0.5;
            }

            buffer[i] = sample;

            current_phase += phase_increment;
            // No need to wrap current_phase here, rem_euclid handles it
        }
        buffer
    }
} // End impl Lfo

// --- ModulationProcessor Implementation remains the same ---
impl ModulationProcessor for Lfo {}

// --- AudioNode Implementation ---
impl AudioNode for Lfo {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        [
            (PortId::FrequencyMod, false), // Modulation for frequency
            (PortId::GainMod, false),      // Modulation for output gain/amplitude
            (PortId::CombinedGate, false), // Gate input for retriggering/one-shot
            (PortId::AudioOutput0, true),  // LFO output signal
        ]
        .iter()
        .cloned()
        .collect()
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        // --- 0) Early exit and Buffer Preparation ---
        if !self.active {
            if let Some(output_buffer) = outputs.get_mut(&PortId::AudioOutput0) {
                // Fill with value at phase 0 when inactive? Or just 0.0? Let's use 0.0 for simplicity.
                output_buffer[..buffer_size].fill(0.0);
                // Alternative: Fill with lookup_sample_at_phase(0.0) * base_gain
                // let inactive_val = self.lookup_sample_at_phase(0.0) * self.base_gain.max(0.0);
                // output_buffer[..buffer_size].fill(inactive_val);
            }
            self.advance_phase_for_buffer(buffer_size); // Still advance FreeRunning LFOs
            return;
        }
        self.ensure_scratch_buffers(buffer_size);
        let output_buffer = match outputs.get_mut(&PortId::AudioOutput0) {
            Some(buffer) => buffer,
            None => return, // No output connected
        };

        // --- 1) Process Modulation Inputs (gate, freq, gain) ---
        read_gate::<Self>(inputs, &mut self.gate_buffer[..buffer_size]);
        let process_mod_input =
            |port_id: PortId, target_add: &mut [f32], target_mult: &mut [f32]| {
                let sources = inputs.get(&port_id);
                if !sources.is_some_and(|s| !s.is_empty()) {
                    return false;
                }
                Self::accumulate_modulations_inplace(buffer_size, sources, target_add, target_mult);
                true
            };
        let freq_modulated = process_mod_input(
            PortId::FrequencyMod,
            &mut self.scratch_freq_add,
            &mut self.scratch_freq_mult,
        );
        let gain_modulated = process_mod_input(
            PortId::GainMod,
            &mut self.scratch_gain_add,
            &mut self.scratch_gain_mult,
        );
        // --- End Modulation Input Processing ---

        let gate_was_high = self.last_gate > 0.0;
        let gate_moves = !self.gate_buffer[..buffer_size]
            .iter()
            .fold(true, |same, g| same & ((*g > 0.0) == gate_was_high));
        let out = &mut output_buffer[..buffer_size];

        let gain_before = self.last_gain.replace(self.base_gain);
        let gain_before = gain_before.unwrap_or(self.base_gain);

        if let Some(cycle) = self.time.cycle {
            self.run_in_time(cycle, out, gain_modulated, gain_before);
            self.apply_onset(out, gate_was_high);
            return;
        }

        // --- 2) Nothing starts or stops in the block: just the waveform ---
        let runs_on = match self.retrigger_mode {
            LfoRetriggerMode::FreeRunning => true,
            LfoRetriggerMode::StartOnGate => self.is_running,
            LfoRetriggerMode::Retrigger => self.is_running && gate_was_high,
            LfoRetriggerMode::OneShot => false,
        };
        if runs_on && !gate_moves && !self.waveform.is_random() && !self.is_slow() {
            self.run_plain(out, freq_modulated, gain_modulated, gain_before);
            self.last_gate = self.gate_buffer[buffer_size - 1];
            self.apply_onset(out, gate_was_high);
            return;
        }

        // --- 3) Main Processing Loop (Sample by Sample) ---
        let mut set_gain = glide(gain_before, self.base_gain, buffer_size);
        for i in 0..buffer_size {
            // --- Handle Gate Input & Retriggering ---
            let current_gate = self.gate_buffer[i];
            let is_gate_high = current_gate > 0.0;
            let rising_edge = is_gate_high && self.last_gate <= 0.0;

            if rising_edge {
                self.strike();
            }

            // --- Determine if LFO should run *this sample* ---
            let should_advance_phase = self.goes_on(is_gate_high);

            // --- Update internal `is_running` state specifically for modes that can stop ---
            // Retrigger stops when gate goes low.
            if self.retrigger_mode == LfoRetriggerMode::Retrigger && !is_gate_high {
                self.is_running = false;
            }
            // OneShot stops itself via internal_advance_phase when phase >= 1.0 (or loop_end?). Let's assume 1.0 for now.
            // StartOnGate never stops itself based on the gate signal after the initial trigger.
            // FreeRunning never stops itself.

            // Store the gate value for the next sample's rising edge detection
            self.last_gate = current_gate;

            // --- Calculate Per-Sample Parameters ---
            let (freq_add, freq_mult) = if freq_modulated {
                (self.scratch_freq_add[i], self.scratch_freq_mult[i])
            } else {
                (0.0, 1.0)
            };
            let (gain_add, gain_mult) = if gain_modulated {
                (self.scratch_gain_add[i], self.scratch_gain_mult[i])
            } else {
                (0.0, 1.0)
            };
            let phase_increment = step_of(
                (self.base_frequency + freq_add) * freq_mult,
                self.sample_rate,
            );

            // --- Calculate Output Sample AND Advance Phase ---
            let output_sample = if self.retrigger_mode == LfoRetriggerMode::OneShot {
                if should_advance_phase {
                    if self.loop_mode == LfoLoopMode::Off {
                        self.one_shot_at(self.phase)
                    } else {
                        self.lookup_sample_at_phase(self.phase)
                    }
                } else {
                    // OneShot has finished and is holding its final value.
                    self.oneshot_held_value
                }
            } else {
                // Running, or paused where it is (Retrigger with the gate low,
                // StartOnGate before the first note).
                if self.waveform.is_random() {
                    if self.edge_hz == 0.0 {
                        self.edge_hz = phase_increment * self.sample_rate;
                    }
                    self.random_at(self.phase, self.edge_hz)
                } else {
                    self.lookup_sample_at_phase(self.phase)
                }
            };
            if should_advance_phase {
                // Advance the phase state for the *next* sample.
                // This also handles OneShot stopping by setting self.is_running = false internally.
                self.internal_advance_phase(phase_increment);
            }

            // Apply final gain and write to output
            let set = set_gain.next().unwrap_or(self.base_gain);
            out[i] = output_sample * Self::gain(set, (set + gain_add) * gain_mult);
        }
        self.apply_onset(out, gate_was_high);
    }

    fn is_endless(&self) -> bool {
        true
    }

    fn note(&mut self, note: &Note<'_>) {
        self.time.hear(note.beat);
    }

    /// A cycle of some bars may shut a sound for seconds: while the key is down it comes back.
    fn keeps_sounding(&self) -> bool {
        self.active && self.last_gate > 0.0 && self.time.is_slow()
    }

    fn reset(&mut self) {
        // Reset state based on mode, assume gate is low initially
        self.reset_state_for_mode(false); // Pass false, requires trigger if not FreeRunning
        self.last_gate = 0.0;
        self.since_gate = u32::MAX;
        self.depth = 1.0;
        self.last_gain = None;
        self.rest_in_time();
    }

    fn runs_on(&self) -> bool {
        true
    }

    fn rest(&mut self, samples: usize) {
        self.advance_phase_for_buffer(samples);
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn is_active(&self) -> bool {
        self.active
    }

    fn set_active(&mut self, active: bool) {
        if active == self.active {
            return;
        }
        self.active = active;

        if active {
            // --- LFO is becoming ACTIVE ---
            // Reset state based on mode and *last known* gate state.
            // reset_state_for_mode now correctly sets phase=0.0 and resets the flag.
            self.reset_state_for_mode(self.last_gate > 0.0);
        } else {
            // --- LFO is becoming INACTIVE ---
            // No state change needed other than setting self.active.
            // Phase advancement for FreeRunning is handled in process().
            // Optionally reset state completely when deactivated?
            // self.reset(); // Uncomment to fully reset LFO when deactivated
        }
    }

    fn name(&self) -> &'static str {
        "LFO"
    }

    fn node_type(&self) -> &str {
        "lfo"
    }
} // End impl AudioNode for Lfo
