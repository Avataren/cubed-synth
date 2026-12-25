use super::sample_head::{kernels, Head, Kernels, Loop};
use crate::graph::ModulationType;
use crate::traits::{AudioNode, PortId};
use crate::traits::{Inputs, Outputs};
use rustc_hash::FxHashMap;
use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
#[cfg(feature = "wasm")]
use wasm_bindgen::prelude::*;

/// Sample loop mode
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SamplerLoopMode {
    Off = 0,      // One-shot playback, no looping
    Loop = 1,     // Loop between loop_start and loop_end
    PingPong = 2, // Bounce back and forth between loop_start and loop_end
    /// The start of the sample up to loop_end once, then as `Loop`, which plays
    /// nothing but the loop
    AttackLoop = 3,
}

/// Sample trigger mode
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SamplerTriggerMode {
    FreeRunning = 0, // Always plays
    Gate = 1,        // Retriggers on rising gate edge, ignores gate off
    OneShot = 2,     // Plays once per gate trigger, ignores gate until complete
}

/// Shared sample data structure
#[derive(Clone)]
pub struct SampleData {
    /// Sample buffer (interleaved if stereo: [L, R, L, R, ...])
    pub samples: Vec<f32>,
    /// Number of channels (1 = mono, 2 = stereo)
    pub channels: usize,
    /// Sample rate of the loaded sample
    pub sample_rate: f32,
    /// Original root note (MIDI note number, default 60 = C4)
    pub root_note: f32,
}

impl SampleData {
    pub fn new() -> Self {
        Self {
            samples: Vec::new(),
            channels: 1,
            sample_rate: 44100.0,
            root_note: 60.0, // Middle C
        }
    }

    pub fn load_from_wav(&mut self, samples: Vec<f32>, channels: usize, sample_rate: f32) {
        self.samples = samples;
        self.channels = channels;
        self.sample_rate = sample_rate;
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.samples.len().checked_div(self.channels).unwrap_or(0)
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// Get interpolated sample at a given position (in frames, not samples)
    /// Returns (left, right) tuple. For mono, both channels return the same value.
    #[inline]
    fn get_sample_interpolated(&self, position: f32) -> (f32, f32) {
        if self.samples.is_empty() {
            return (0.0, 0.0);
        }

        let frame_count = self.len();
        let position = position.clamp(0.0, (frame_count - 1) as f32);

        let index = position.floor() as usize;
        let frac = position - index as f32;
        let next_index = (index + 1).min(frame_count - 1);

        if self.channels == 1 {
            // Mono - linear interpolation
            let sample1 = self.samples[index];
            let sample2 = self.samples[next_index];
            let value = sample1 + (sample2 - sample1) * frac;
            (value, value)
        } else {
            // Stereo - linear interpolation per channel
            let left1 = self.samples[index * 2];
            let right1 = self.samples[index * 2 + 1];
            let left2 = self.samples[next_index * 2];
            let right2 = self.samples[next_index * 2 + 1];

            let left = left1 + (left2 - left1) * frac;
            let right = right1 + (right2 - right1) * frac;
            (left, right)
        }
    }
}

impl Default for SampleData {
    fn default() -> Self {
        Self::new()
    }
}

const SAMPLER_OVERSAMPLE_FACTOR: usize = 2;

/// The sinc quality's fades, in seconds: a sample at its end, the start of one that
/// is not played from its beginning, and a sound that a new note cuts off.
const END_FADE: f64 = 0.001;
const START_FADE: f64 = 0.0005;
const CUT_FADE: f64 = 0.002;
/// The most frames the sinc quality moves on in an output sample.
const FASTEST: f64 = 64.0;

/// Sampler node - plays back audio samples with pitch control and looping
pub struct Sampler {
    // Shared sample data
    sample_data: Rc<RefCell<SampleData>>,

    // Parameters
    sample_rate: f32,    // Engine sample rate
    base_frequency: f32, // Base frequency (440 Hz = A4)
    base_gain: f32,      // Output gain
    trigger_mode: SamplerTriggerMode,
    loop_mode: SamplerLoopMode,
    /// Loop points as fractions of the sample's length (0 to 1), as a patch
    /// stores them (`loopStart`, `loopEnd`).
    loop_start: f32,
    loop_end: f32,
    active: bool,

    // State
    playhead: f32,          // Current playback position (in frames)
    direction: f32,         // 1.0 = forward, -1.0 = reverse (for ping-pong)
    last_gate: f32,         // Previous gate value
    is_playing: bool,       // Whether currently playing
    oneshot_complete: bool, // For OneShot mode

    // The sinc quality
    /// Whether it is the one that plays, rather than the classic one.
    is_sinc: bool,
    kernels: &'static Kernels,
    head: Option<Head>,
    /// How much of the start's fade is done, 1 for all of it.
    risen: f32,
    /// The sound a new note cut off, and how much of it is left.
    cut: Option<(Head, f32)>,
    /// The kernel each of the two was last read with.
    bands: [usize; 2],
    /// The gain at the end of the last block, if there was one.
    last_gain: Option<f32>,

    // Scratch buffers for modulation
    mod_scratch_add: Vec<f32>,
    mod_scratch_mult: Vec<f32>,
    gate_buffer: Vec<f32>,
    scratch_freq_add: Vec<f32>,
    scratch_freq_mult: Vec<f32>,
    scratch_gain_add: Vec<f32>,
    scratch_gain_mult: Vec<f32>,
    /// This block's modulation, kept between blocks so it never allocates.
    mods: SamplerMods,
}

impl Sampler {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_data: Rc::new(RefCell::new(SampleData::new())),
            sample_rate,
            base_frequency: 440.0, // A4
            base_gain: 1.0,
            trigger_mode: SamplerTriggerMode::Gate,
            loop_mode: SamplerLoopMode::Off,
            loop_start: 0.0,
            loop_end: 1.0,
            active: true,
            playhead: 0.0,
            direction: 1.0,
            last_gate: 0.0,
            is_playing: false,
            oneshot_complete: false,
            is_sinc: false,
            kernels: kernels(),
            head: None,
            risen: 1.0,
            cut: None,
            bands: [0; 2],
            last_gain: None,
            mod_scratch_add: vec![0.0; 128],
            mod_scratch_mult: vec![1.0; 128],
            gate_buffer: vec![0.0; 128],
            scratch_freq_add: vec![0.0; 128],
            scratch_freq_mult: vec![1.0; 128],
            scratch_gain_add: vec![0.0; 128],
            scratch_gain_mult: vec![1.0; 128],
            mods: SamplerMods::with_size(128),
        }
    }

    /// Quality 0 is the classic sound, any other the sinc one: in tune however long
    /// the sample, without the images and the folding of a straight line between
    /// frames, and with loops that join.
    pub fn set_quality(&mut self, quality: u8) {
        let is_sinc = quality != 0;
        if is_sinc == self.is_sinc {
            return;
        }
        self.is_sinc = is_sinc;
        // A note that sounds goes on where it is.
        self.cut = None;
        self.risen = 1.0;
        if is_sinc {
            let frames = self.sample_data.borrow().len().max(1);
            let region = Loop::new(self.loop_mode, self.loop_start, self.loop_end, frames);
            let head = Head::start(self.playhead as f64, &region);
            self.head = self.is_playing.then_some(head);
        } else {
            self.is_playing = self.head.is_some_and(|head| !head.is_done());
            self.playhead = self.head.map_or(0.0, |head| head.position() as f32);
            self.direction = 1.0;
        }
    }

    /// Get a shared reference to the sample data
    pub fn get_sample_data(&self) -> Rc<RefCell<SampleData>> {
        self.sample_data.clone()
    }

    /// Set the sample data
    pub fn set_sample_data(&mut self, data: Rc<RefCell<SampleData>>) {
        self.sample_data = data;
        // Reset playback state
        self.playhead = 0.0;
        self.direction = 1.0;
        self.is_playing = false;
        self.oneshot_complete = false;
        self.head = None;
        self.cut = None;

        // A loop end that was never set is the end of the sample.
        if self.loop_end <= 0.0 {
            self.loop_end = 1.0;
        }
    }

    pub fn set_base_frequency(&mut self, frequency: f32) {
        self.base_frequency = frequency.max(0.001);
    }

    pub fn set_base_gain(&mut self, gain: f32) {
        if gain.is_finite() {
            self.base_gain = gain.clamp(0.0, 10.0);
        }
    }

    pub fn set_loop_mode(&mut self, mode: SamplerLoopMode) {
        self.loop_mode = mode;
    }

    /// Where the loop starts, as a fraction (0 to 1) of the sample's length.
    pub fn set_loop_start(&mut self, start: f32) {
        // A NaN is the start.
        self.loop_start = start.max(0.0).min(1.0);
    }

    /// Where the loop ends, as a fraction (0 to 1) of the sample's length; 0
    /// (or less) is the end of the sample.
    pub fn set_loop_end(&mut self, end: f32) {
        self.loop_end = if end > 0.0 { end.min(1.0) } else { 1.0 };
    }

    pub fn set_trigger_mode(&mut self, mode: SamplerTriggerMode) {
        self.trigger_mode = mode;
    }

    pub fn set_root_note(&mut self, note: f32) {
        self.sample_data.borrow_mut().root_note = note;
    }

    /// Renders a block of the sinc quality into the frequency's scratch buffers.
    /// `pitch` is the note's, in Hz, if anything brings one.
    fn render_sinc(
        &mut self,
        mods: &SamplerMods,
        pitch: Option<&[f32]>,
        has_offset: bool,
        size: usize,
    ) {
        let data = self.sample_data.borrow();
        let frames = data.len();
        let region = Loop::new(self.loop_mode, self.loop_start, self.loop_end, frames);
        // Frames per output sample and Hz.
        let root = 440.0 * ((data.root_note as f64 - 69.0) / 12.0).exp2();
        let tuning = self.base_frequency as f64 / 440.0;
        let per_hz = tuning / root * (data.sample_rate as f64 / self.sample_rate as f64);
        let per_hz = if per_hz.is_finite() { per_hz } else { 0.0 };
        let samples = |seconds: f64| (seconds * self.sample_rate as f64).max(1.0);
        let rise = (1.0 / samples(START_FADE)) as f32;
        let fall = (1.0 / samples(CUT_FADE)) as f32;
        let (end_fade, quarter) = (samples(END_FADE), 0.25 * frames as f64);
        let gain_before = self.last_gain.replace(self.base_gain);
        let gain_before = gain_before.unwrap_or(self.base_gain);

        for i in 0..size {
            let gate = self.gate_buffer[i];
            let opens = gate > 0.5 && self.last_gate <= 0.5;
            self.last_gate = gate;
            let sounds = self.head.is_some_and(|head| !head.is_done());
            let starts = match self.trigger_mode {
                SamplerTriggerMode::FreeRunning => self.head.is_none(),
                SamplerTriggerMode::Gate => opens,
                SamplerTriggerMode::OneShot => opens && !sounds,
            };
            if starts {
                if let Some(head) = self.head.filter(|_| sounds) {
                    self.cut = Some((head, 1.0));
                    self.bands[1] = self.bands[0];
                }
                let gated = self.trigger_mode != SamplerTriggerMode::FreeRunning;
                let offset = if has_offset && gated {
                    mods.offset_add[i].clamp(0.0, 1.0) as f64
                } else {
                    0.0
                };
                // A NaN is the start.
                let from = (offset * (frames - 1) as f64).max(0.0);
                let head = Head::start(from, &region);
                self.risen = if head.position() > 0.0 { 0.0 } else { 1.0 };
                self.head = Some(head);
            }

            let pitch = pitch.map_or(440.0, |p| p.get(i).copied().unwrap_or(440.0));
            let hz = ((pitch + mods.freq_add[i]) * mods.freq_mult[i]) as f64;
            let rate = hz * per_hz;
            let rate = if rate.is_finite() {
                rate.clamp(-FASTEST, FASTEST)
            } else {
                0.0
            };

            // In frames, and not much of a sample that is hardly longer.
            let end_fade = (end_fade * rate.abs()).min(quarter).max(1.0);
            let mut sum = (0.0, 0.0);
            let mut play = |head: &mut Head, level: f32, band: &mut usize| {
                let left = (head.left(&region) / end_fade).min(1.0) as f32;
                let level = level * left;
                let (l, r) = head.read(&data, &region, self.kernels, rate.abs(), band);
                sum.0 += l * level;
                sum.1 += r * level;
                head.advance(rate, &region);
            };
            if let Some(head) = self.head.as_mut().filter(|head| !head.is_done()) {
                self.risen = (self.risen + rise).min(1.0);
                play(head, self.risen, &mut self.bands[0]);
            }
            if let Some((head, level)) = &mut self.cut {
                play(head, *level, &mut self.bands[1]);
                *level -= fall;
                if *level <= 0.0 || head.is_done() {
                    self.cut = None;
                }
            }

            let t = (i + 1) as f32 / size as f32;
            let gain = gain_before + (self.base_gain - gain_before) * t;
            let gain = (gain + mods.gain_add[i]) * mods.gain_mult[i];
            self.scratch_freq_add[i] = sum.0 * gain;
            self.scratch_freq_mult[i] = sum.1 * gain;
        }
    }

    fn step_playhead(&mut self, step: f32, loop_start: f32, loop_end: f32, sample_len: f32) {
        match self.loop_mode {
            SamplerLoopMode::Off => {
                // One-shot playback - play once and stop at the end
                self.playhead += step;
                if self.playhead >= sample_len {
                    self.playhead = sample_len - 1.0;
                    self.is_playing = false;
                    if self.trigger_mode == SamplerTriggerMode::OneShot {
                        self.oneshot_complete = true;
                    }
                } else if self.playhead < 0.0 {
                    self.playhead = 0.0;
                }
            }
            SamplerLoopMode::Loop => {
                self.playhead += step;
                if self.playhead >= loop_end {
                    let overflow = self.playhead - loop_end;
                    let loop_width = loop_end - loop_start;
                    self.playhead = loop_start + (overflow % loop_width);
                } else if self.playhead < loop_start {
                    let underflow = loop_start - self.playhead;
                    let loop_width = loop_end - loop_start;
                    self.playhead = loop_end - (underflow % loop_width);
                }
            }
            SamplerLoopMode::AttackLoop => {
                self.playhead = (self.playhead + step).max(0.0);
                if self.playhead >= loop_end {
                    let overflow = self.playhead - loop_end;
                    self.playhead = loop_start + overflow % (loop_end - loop_start);
                }
            }
            SamplerLoopMode::PingPong => {
                self.playhead += step;
                if self.direction > 0.0 && self.playhead >= loop_end {
                    self.playhead = loop_end - (self.playhead - loop_end);
                    self.direction = -1.0;
                } else if self.direction < 0.0 && self.playhead <= loop_start {
                    self.playhead = loop_start + (loop_start - self.playhead);
                    self.direction = 1.0;
                }
            }
        }
    }

    fn ensure_scratch_buffers(&mut self, size: usize) {
        let resize_if_needed = |buf: &mut Vec<f32>, default_val: f32| {
            if buf.len() < size {
                buf.resize(size, default_val);
            }
        };
        resize_if_needed(&mut self.mod_scratch_add, 0.0);
        resize_if_needed(&mut self.mod_scratch_mult, 1.0);
        resize_if_needed(&mut self.gate_buffer, 0.0);
        resize_if_needed(&mut self.scratch_freq_add, 0.0);
        resize_if_needed(&mut self.scratch_freq_mult, 1.0);
        resize_if_needed(&mut self.scratch_gain_add, 0.0);
        resize_if_needed(&mut self.scratch_gain_mult, 1.0);
    }
}

/// The modulation reaching a sampler in one block: an added and a multiplied
/// part per port (the pan and the offset only use the added one).
#[derive(Default)]
struct SamplerMods {
    freq_add: Vec<f32>,
    freq_mult: Vec<f32>,
    gain_add: Vec<f32>,
    gain_mult: Vec<f32>,
    pan_add: Vec<f32>,
    offset_add: Vec<f32>,
    unused_mult: Vec<f32>,
}

impl SamplerMods {
    fn with_size(size: usize) -> SamplerMods {
        let mut mods = SamplerMods::default();
        mods.ensure(size);
        mods
    }

    fn ensure(&mut self, size: usize) {
        for buf in [
            &mut self.freq_add,
            &mut self.freq_mult,
            &mut self.gain_add,
            &mut self.gain_mult,
            &mut self.pan_add,
            &mut self.offset_add,
            &mut self.unused_mult,
        ] {
            if buf.len() < size {
                buf.resize(size, 0.0);
            }
        }
    }
}

/// Sums the sources reaching `port` into `add` (additive ones) and `mult`
/// (the others, as factors of 1 + value x amount).
fn collect_modulation(
    port: PortId,
    sources: &Inputs<'_>,
    size: usize,
    add: &mut [f32],
    mult: &mut [f32],
) {
    let add_buf = &mut add[..size];
    let mult_buf = &mut mult[..size];
    add_buf.fill(0.0);
    mult_buf.fill(1.0);

    if let Some(mods) = sources.get(&port) {
        for modulation_source in mods {
            let amount = modulation_source.amount;
            let mod_type = modulation_source.mod_type;
            for i in 0..size {
                let value = modulation_source.buffer.get(i).copied().unwrap_or(0.0);
                match mod_type {
                    ModulationType::Additive => {
                        add_buf[i] += value * amount;
                    }
                    ModulationType::VCA | ModulationType::Bipolar => {
                        mult_buf[i] *= 1.0 + value * amount;
                    }
                }
            }
        }
    }
}

/// The gains of the two sides for a pan of 0 (left) over 0.5 (centre) to 1 (right),
/// which is how the pan macro has it.
#[inline]
fn pan_gains(pan: f32) -> (f32, f32) {
    let pan_norm = pan.clamp(0.0, 1.0);
    let pan = pan_norm * 2.0 - 1.0; // -1 (L) .. +1 (R)
    let normalized_pan = (pan + 1.0) * 0.5;
    ((1.0 - normalized_pan).sqrt(), normalized_pan.sqrt())
}

impl AudioNode for Sampler {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        let mut ports = FxHashMap::default();
        ports.insert(PortId::AudioOutput0, true); // Left output
        ports.insert(PortId::AudioOutput1, true); // Right output
        ports.insert(PortId::GlobalGate, false); // Gate input
        ports.insert(PortId::GlobalFrequency, false); // Note pitch from voice
        ports.insert(PortId::FrequencyMod, false); // Frequency modulation
        ports.insert(PortId::GainMod, false); // Gain modulation
        ports.insert(PortId::StereoPan, false); // Stereo pan modulation (0..1 via macros)
        ports.insert(PortId::SampleOffset, false); // Per-voice sample offset (0..1, normalized over sample length)
        ports
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        if !self.active {
            return;
        }

        self.ensure_scratch_buffers(buffer_size);

        // Get gate buffer
        {
            let gate_buf = &mut self.gate_buffer[..buffer_size];
            gate_buf.fill(1.0);
            if let Some(gate_sources) = inputs.get(&PortId::GlobalGate) {
                if !gate_sources.is_empty() {
                    let first_gate = &gate_sources[0];
                    for i in 0..buffer_size {
                        gate_buf[i] = first_gate.buffer.get(i).copied().unwrap_or(0.0);
                    }
                }
            }
        }

        let mut mods = std::mem::take(&mut self.mods);
        mods.ensure(buffer_size);
        let n = buffer_size;

        // Collect frequency modulation
        collect_modulation(
            PortId::FrequencyMod,
            inputs,
            n,
            &mut mods.freq_add,
            &mut mods.freq_mult,
        );

        // Collect gain modulation
        collect_modulation(
            PortId::GainMod,
            inputs,
            n,
            &mut mods.gain_add,
            &mut mods.gain_mult,
        );

        // Collect stereo pan modulation (driven by macros for MOD imports).
        // Expected domain: 0..1 where 0 = left, 0.5 = center, 1 = right.
        let has_pan_mod = inputs
            .get(&PortId::StereoPan)
            .is_some_and(|sources| !sources.is_empty());
        collect_modulation(
            PortId::StereoPan,
            inputs,
            n,
            &mut mods.pan_add,
            &mut mods.unused_mult,
        );

        // Collect sample offset modulation (driven by macros for MOD imports).
        // Expected domain: 0..1 where 0 = start, 1 = end of sample.
        let has_offset_mod = inputs
            .get(&PortId::SampleOffset)
            .is_some_and(|sources| !sources.is_empty());
        collect_modulation(
            PortId::SampleOffset,
            inputs,
            n,
            &mut mods.offset_add,
            &mut mods.unused_mult,
        );
        let SamplerMods {
            freq_add,
            freq_mult,
            gain_add,
            gain_mult,
            pan_add,
            offset_add,
            ..
        } = &mods;

        // Calculate playback rate based on frequency
        // Frequency is in Hz, need to convert to playback rate
        let sample_len = {
            let sample_data = self.sample_data.borrow();
            sample_data.len() as f32
        };

        // Get output buffers - must split to get two mutable references
        let has_left = outputs.contains_key(&PortId::AudioOutput0);
        let has_right = outputs.contains_key(&PortId::AudioOutput1);

        if sample_len <= 0.0 {
            // No sample loaded, output silence
            if has_left {
                if let Some(buf) = outputs.get_mut(&PortId::AudioOutput0) {
                    for s in buf[..buffer_size].iter_mut() {
                        *s = 0.0;
                    }
                }
            }
            if has_right {
                if let Some(buf) = outputs.get_mut(&PortId::AudioOutput1) {
                    for s in buf[..buffer_size].iter_mut() {
                        *s = 0.0;
                    }
                }
            }
            self.mods = mods;
            return;
        }

        // Calculate the base playback rate
        // Convert MIDI note to frequency: freq = 440 * 2^((note - 69) / 12)
        let (root_freq, sample_rate_ratio) = {
            let sample_data = self.sample_data.borrow();
            let rf = 440.0 * 2.0_f32.powf((sample_data.root_note - 69.0) / 12.0);
            let srr = sample_data.sample_rate / self.sample_rate;
            (rf, srr)
        };

        let global_freq_source = inputs
            .get(&PortId::GlobalFrequency)
            .and_then(|sources| sources.first());

        // Process samples directly to output
        let tuning_ratio = if self.base_frequency <= 0.0 {
            1.0
        } else {
            self.base_frequency / 440.0
        };

        if self.is_sinc {
            let pitch = global_freq_source.map(|source| source.buffer);
            self.render_sinc(&mods, pitch, has_offset_mod, buffer_size);
        } else {
            let sample_data = self.sample_data.clone();
            let sample_data = sample_data.borrow();
            // A new gain is gone to over the block.
            let gain_before = self.last_gain.replace(self.base_gain);
            let gain_before = gain_before.unwrap_or(self.base_gain);
            for i in 0..buffer_size {
                let gate = self.gate_buffer[i];

                // Handle gate triggers
                let gate_rising = gate > 0.5 && self.last_gate <= 0.5;
                match self.trigger_mode {
                    SamplerTriggerMode::FreeRunning => {
                        self.is_playing = true;
                    }
                    SamplerTriggerMode::Gate => {
                        if gate_rising {
                            // Start at requested sample offset (if provided), otherwise at 0.
                            if has_offset_mod {
                                let offset_norm = offset_add[i].clamp(0.0, 1.0);
                                self.playhead = offset_norm * (sample_len - 1.0);
                            } else {
                                self.playhead = 0.0;
                            }
                            self.direction = 1.0;
                            self.is_playing = true;
                        }
                    }
                    SamplerTriggerMode::OneShot => {
                        if gate_rising && !self.is_playing {
                            if has_offset_mod {
                                let offset_norm = offset_add[i].clamp(0.0, 1.0);
                                self.playhead = offset_norm * (sample_len - 1.0);
                            } else {
                                self.playhead = 0.0;
                            }
                            self.direction = 1.0;
                            self.is_playing = true;
                            self.oneshot_complete = false;
                        }
                    }
                }
                self.last_gate = gate;

                // Calculate frequency for this sample
                let base_pitch = global_freq_source
                    .and_then(|src| src.buffer.get(i).copied())
                    .unwrap_or(440.0);
                let freq = ((base_pitch + freq_add[i]) * freq_mult[i]) * tuning_ratio;
                let playback_rate = (freq / root_freq) * sample_rate_ratio;

                // Calculate gain for this sample
                let t = (i + 1) as f32 / buffer_size as f32;
                let base_gain = gain_before + (self.base_gain - gain_before) * t;
                let gain = (base_gain + gain_add[i]) * gain_mult[i];

                // Get sample value at current playhead with simple 2x oversampling
                let (mut left, mut right) = if self.is_playing {
                    let loop_start = (self.loop_start * sample_len).clamp(0.0, sample_len - 1.0);
                    let loop_end = (self.loop_end * sample_len).clamp(loop_start + 1.0, sample_len);
                    let step = (playback_rate * self.direction) / SAMPLER_OVERSAMPLE_FACTOR as f32;

                    let mut acc_left = 0.0;
                    let mut acc_right = 0.0;

                    for _ in 0..SAMPLER_OVERSAMPLE_FACTOR {
                        let (l, r) = sample_data.get_sample_interpolated(self.playhead);
                        acc_left += l * gain;
                        acc_right += r * gain;
                        self.step_playhead(step, loop_start, loop_end, sample_len);
                        if !self.is_playing {
                            break;
                        }
                    }

                    let factor = 1.0 / SAMPLER_OVERSAMPLE_FACTOR as f32;
                    (acc_left * factor, acc_right * factor)
                } else {
                    (0.0, 0.0)
                };

                // Apply stereo panning if modulation is present.
                if has_pan_mod {
                    let (gain_l, gain_r) = pan_gains(pan_add[i]);
                    left *= gain_l;
                    right *= gain_r;
                }

                // Store to scratch buffers
                self.scratch_freq_add[i] = left;
                self.scratch_freq_mult[i] = right;
            }
        }
        if self.is_sinc && has_pan_mod {
            let out = self.scratch_freq_add.iter_mut();
            let out = out.zip(&mut self.scratch_freq_mult);
            for ((left, right), pan) in out.zip(&pan_add[..buffer_size]) {
                let (gain_l, gain_r) = pan_gains(*pan);
                *left *= gain_l;
                *right *= gain_r;
            }
        }
        if !self.playhead.is_finite() {
            // A pitch that was no number; the note starts over.
            self.playhead = 0.0;
        }

        // Copy from scratch buffers to outputs
        if has_left {
            if let Some(buf) = outputs.get_mut(&PortId::AudioOutput0) {
                buf[..buffer_size].copy_from_slice(&self.scratch_freq_add[..buffer_size]);
            }
        }
        if has_right {
            if let Some(buf) = outputs.get_mut(&PortId::AudioOutput1) {
                buf[..buffer_size].copy_from_slice(&self.scratch_freq_mult[..buffer_size]);
            }
        }
        self.mods = mods;
    }

    fn reset(&mut self) {
        self.playhead = 0.0;
        self.direction = 1.0;
        self.last_gate = 0.0;
        self.is_playing = false;
        self.oneshot_complete = false;
        self.head = None;
        self.cut = None;
        self.last_gain = None;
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
        self.active = active;
    }

    fn name(&self) -> &'static str {
        "Sampler"
    }

    fn node_type(&self) -> &str {
        "Sampler"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::ModulationSource;
    use crate::PortMap;

    #[test]
    fn sampler_with_default_sample_produces_output() {
        let sample_rate = 48_000.0;
        let mut sampler = Sampler::new(sample_rate);

        // Provide a simple non-zero mono sample buffer.
        let sample_data = Rc::new(RefCell::new(SampleData::new()));
        {
            let mut data = sample_data.borrow_mut();
            // 128 frames of constant 1.0
            data.load_from_wav(vec![1.0; 128], 1, sample_rate);
            data.root_note = 69.0;
        }
        sampler.set_sample_data(sample_data);

        // Prepare empty modulation/gate inputs.
        let inputs: PortMap<Vec<ModulationSource<'static>>> = PortMap::default();

        // Prepare output buffers.
        let mut left = vec![0.0_f32; 64];
        let mut right = vec![0.0_f32; 64];
        let mut outputs: Outputs<'_> = Outputs::default();
        outputs.insert(PortId::AudioOutput0, &mut left[..]);
        outputs.insert(PortId::AudioOutput1, &mut right[..]);

        sampler.process(&inputs.as_inputs(), &mut outputs, 64);

        // With a constant non-zero sample and gate defaulting to 1.0,
        // the oversampled sampler should produce non-zero output.
        assert!(
            left.iter().any(|&v| v.abs() > 1e-6),
            "Left channel is entirely silent"
        );
        assert!(
            right.iter().any(|&v| v.abs() > 1e-6),
            "Right channel is entirely silent"
        );
    }

    /// A ramp sample (frame n holds n / len) played at its own rate, free
    /// running, for `blocks` blocks of 64 frames.
    fn play_ramp(
        len: usize,
        mode: SamplerLoopMode,
        start: f32,
        end: f32,
        blocks: usize,
    ) -> Vec<f32> {
        let rate = 48_000.0;
        let mut sampler = Sampler::new(rate);
        let data = Rc::new(RefCell::new(SampleData::new()));
        {
            let mut d = data.borrow_mut();
            d.load_from_wav((0..len).map(|n| n as f32 / len as f32).collect(), 1, rate);
            d.root_note = 69.0;
        }
        sampler.set_sample_data(data);
        sampler.set_trigger_mode(SamplerTriggerMode::FreeRunning);
        sampler.set_loop_mode(mode);
        sampler.set_loop_start(start);
        sampler.set_loop_end(end);
        let inputs: PortMap<Vec<ModulationSource<'static>>> = PortMap::default();
        let mut played = Vec::new();
        for _ in 0..blocks {
            let mut left = vec![0.0_f32; 64];
            let mut right = vec![0.0_f32; 64];
            let mut outputs: Outputs<'_> = Outputs::default();
            outputs.insert(PortId::AudioOutput0, &mut left[..]);
            outputs.insert(PortId::AudioOutput1, &mut right[..]);
            sampler.process(&inputs.as_inputs(), &mut outputs, 64);
            played.extend_from_slice(&left);
        }
        played
    }

    #[test]
    fn loop_points_are_fractions_of_the_sample_as_a_patch_stores_them() {
        // 1,000 frames looping from 0.25 to 0.5: after the run up to the loop end the
        // sound stays between frames 250 and 500 for as long as it plays.
        let played = play_ramp(1000, SamplerLoopMode::Loop, 0.25, 0.5, 40);
        let tail = &played[600..];
        let low = tail.iter().cloned().fold(f32::MAX, f32::min);
        let high = tail.iter().cloned().fold(f32::MIN, f32::max);
        assert!(
            (0.24..=0.26).contains(&low),
            "the loop starts at 0.25, not {low}"
        );
        assert!(
            (0.49..=0.51).contains(&high),
            "the loop ends at 0.5, not {high}"
        );
        // And it did loop: 2,560 frames played of a 1,000 frame sample.
        assert!(tail.iter().all(|v| *v > 0.2), "it kept on playing the loop");
    }

    #[test]
    fn a_loop_end_of_one_loops_the_whole_sample_and_no_loop_plays_it_once() {
        let looped = play_ramp(500, SamplerLoopMode::Loop, 0.0, 1.0, 20);
        let after_one_pass = &looped[600..];
        assert!(
            after_one_pass.iter().any(|v| *v > 0.5) && after_one_pass.iter().any(|v| *v < 0.5),
            "the ramp restarts over and over"
        );
        let once = play_ramp(500, SamplerLoopMode::Off, 0.0, 1.0, 20);
        let end = &once[600..];
        assert!(
            end.iter().all(|v| *v > 0.9),
            "it holds the last frame: {:?}",
            &end[..4]
        );
    }

    #[test]
    fn a_loop_end_that_was_never_set_is_the_end_of_the_sample() {
        let mut sampler = Sampler::new(48_000.0);
        sampler.set_loop_end(0.0);
        assert_eq!(sampler.loop_end, 1.0);
        sampler.set_loop_end(7.0);
        assert_eq!(sampler.loop_end, 1.0);
        sampler.set_loop_start(-3.0);
        assert_eq!(sampler.loop_start, 0.0);
    }
}
