use crate::traits::{Inputs, Outputs};
use std::any::Any;

use rustc_hash::FxHashMap;

use super::copy_input;
use super::effect_kit::{held, ramp_frames, smooth, Ramp};
use crate::beat::{echo_seconds, Beat, DEFAULT_BPM, DOTTED_EIGHTH};
use crate::traits::{AudioNode, PortId, StereoEffect};

/// The most samples handled in one go.
const RUN: usize = 128;
/// Below this mix the output does not show what the line still holds.
const HIDDEN: f32 = 1e-3;

pub struct Delay {
    enabled: bool,
    delay_buffer_left: Vec<f32>,
    delay_buffer_right: Vec<f32>,
    write_index: usize,
    max_delay_samples: usize,
    /// The delay that is wanted, in samples.
    delay_samples: usize,
    /// The delay that is heard. A new one fades in under the old: moving the read
    /// position would click, or bend the pitch of what is in the line.
    tap: usize,
    /// The delay `tap` takes over from, and how many samples that still takes.
    old_tap: usize,
    fade_left: u32,
    feedback: Ramp,
    mix: Ramp, // mix amount: 0.0 = fully dry, 1.0 = fully wet
    sample_rate: f32,
    /// It has sounded since it was reset: a new setting may not jump.
    running: bool,
    /// The time that was set, and whether it is a note value in its place, and which.
    delay_ms: f32,
    tempo_sync: bool,
    division: usize,
    /// The song's beat from the next frame on, and the tempo the note value is taken at.
    beat: Beat,
    bpm: f64,
}

impl Delay {
    /// Creates a new Delay node.
    ///
    /// * `sample_rate` - The sample rate in Hz.
    /// * `max_delay_ms` - The maximum delay time in milliseconds.
    /// * `delay_ms` - The initial delay time in milliseconds (clamped to max_delay_ms).
    /// * `feedback` - The feedback coefficient (usually between 0.0 and 1.0).
    /// * `mix` - The mix amount (0.0 = fully dry, 1.0 = fully wet).
    pub fn new(
        sample_rate: f32,
        max_delay_ms: f32,
        delay_ms: f32,
        feedback: f32,
        mix: f32,
    ) -> Self {
        let max_delay_samples = (((max_delay_ms / 1000.0) * sample_rate).ceil() as usize).max(1);
        let mut delay = Self {
            enabled: true,
            delay_buffer_left: vec![0.0; max_delay_samples],
            delay_buffer_right: vec![0.0; max_delay_samples],
            write_index: 0,
            max_delay_samples,
            delay_samples: 0,
            tap: 0,
            old_tap: 0,
            fade_left: 0,
            feedback: Ramp::new(0.0),
            mix: Ramp::new(0.0),
            sample_rate,
            running: false,
            delay_ms,
            tempo_sync: false,
            division: DOTTED_EIGHTH,
            beat: Beat::untold(sample_rate),
            bpm: DEFAULT_BPM,
        };
        delay.set_delay_ms(delay_ms);
        delay.set_feedback(feedback);
        delay.set_mix(mix);
        delay
    }

    fn ramp(&self) -> u32 {
        if self.running {
            ramp_frames(self.sample_rate)
        } else {
            0
        }
    }

    /// Sets the delay time in milliseconds. A sounding delay crossfades to it.
    pub fn set_delay_ms(&mut self, delay_ms: f32) {
        self.delay_ms = delay_ms;
        self.set_time();
    }

    /// Whether the time is a note value at the song's tempo in the place of milliseconds.
    pub fn set_tempo_sync(&mut self, on: bool) {
        self.tempo_sync = on;
        self.set_time();
    }

    /// The note value ([`NOTE_VALUES`](crate::beat::NOTE_VALUES)). One that is longer than the
    /// line is halved until it fits.
    pub fn set_division(&mut self, division: usize) {
        self.division = division;
        self.set_time();
    }

    fn set_time(&mut self) {
        let samples = if self.tempo_sync {
            let rate = f64::from(self.sample_rate);
            let longest = self.max_delay_samples as f64 / rate;
            (echo_seconds(self.division, self.bpm, longest) * rate).round() as f32
        } else {
            ((self.delay_ms / 1000.0) * self.sample_rate).ceil()
        };
        self.delay_samples = (samples as usize).min(self.max_delay_samples);
        if !self.running {
            self.settle();
        }
    }

    /// The delay time in samples.
    pub fn delay_samples(&self) -> usize {
        self.delay_samples
    }

    /// Sets the feedback amount, -1 to 1: more would only grow.
    pub fn set_feedback(&mut self, feedback: f32) {
        self.feedback.set(feedback.clamp(-1.0, 1.0), self.ramp());
    }

    /// Sets the mix amount (0.0 = fully dry, 1.0 = fully wet).
    pub fn set_mix(&mut self, mix: f32) {
        self.mix.set(mix.clamp(0.0, 1.0), self.ramp());
    }

    /// Everything at its setting, now.
    fn settle(&mut self) {
        self.tap = self.delay_samples;
        self.fade_left = 0;
        self.feedback.snap();
        self.mix.snap();
    }

    /// Whether a setting is on its way.
    fn moving(&self) -> bool {
        self.fade_left > 0
            || self.tap != self.delay_samples
            || self.mix.moving()
            || self.feedback.moving()
    }

    /// One sample while a setting moves.
    fn step(&mut self, x: [f32; 2]) -> [f32; 2] {
        if self.fade_left == 0 && self.tap != self.delay_samples {
            self.old_tap = self.tap;
            self.tap = self.delay_samples;
            self.fade_left = ramp_frames(self.sample_rate);
        }
        let (write, max) = (self.write_index, self.max_delay_samples);
        let (feedback, mix) = (self.feedback.next(), self.mix.next());
        let (left, right) = (&mut self.delay_buffer_left, &mut self.delay_buffer_right);
        let read = |delay: usize| {
            if delay == 0 {
                return x;
            }
            let at = (write + max - delay) % max;
            [left[at], right[at]]
        };
        let mut wet = read(self.tap);
        if self.fade_left > 0 {
            self.fade_left -= 1;
            let old = smooth(self.fade_left as f32 / ramp_frames(self.sample_rate) as f32);
            let from = read(self.old_tap);
            for (wet, from) in wet.iter_mut().zip(from) {
                *wet += (from - *wet) * old;
            }
        }
        left[write] = held(x[0] + wet[0] * feedback);
        right[write] = held(x[1] + wet[1] * feedback);
        self.write_index = (write + 1) % max;
        [
            x[0] * (1.0 - mix) + wet[0] * mix,
            x[1] * (1.0 - mix) + wet[1] * mix,
        ]
    }
}

/// One side of a run that neither wraps nor reads what it writes: the echo out of
/// the line, the input with its feedback into it, and the two mixed.
#[inline(always)]
fn run_side(
    line: &mut [f32],
    read: usize,
    write: usize,
    io: &mut [f32],
    feedback: f32,
    mix: f32,
    delay: usize,
) {
    let n = io.len();
    let mut echo = [0.0f32; RUN];
    let echo = &mut echo[..n];
    // No delay at all: the echo is the sound itself.
    echo.copy_from_slice(if delay == 0 {
        io
    } else {
        &line[read..read + n]
    });
    let (dry, wet) = (1.0 - mix, mix);
    for ((slot, x), echo) in line[write..write + n].iter_mut().zip(io).zip(echo) {
        *slot = held(*x + *echo * feedback);
        *x = *x * dry + *echo * wet;
    }
}

impl StereoEffect for Delay {
    fn memory_samples(&self) -> Option<usize> {
        let feedback = self.feedback.value().abs();
        let hidden = self.mix.value() < HIDDEN;
        if self.moving() || (hidden && feedback > 0.999) {
            return Some(usize::MAX);
        }
        if !hidden {
            return Some(self.max_delay_samples);
        }
        // The echoes go on although they are not heard, until they have died away.
        let rounds = (HIDDEN * 1e-6).ln() / feedback.max(1e-9).ln();
        Some(self.max_delay_samples + (rounds.ceil() as usize + 1) * self.tap)
    }

    fn beat(&mut self, beat: &Beat) {
        self.beat = *beat;
    }

    fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        if !self.tempo_sync {
            return self.run(left, right);
        }
        let n = left.len().min(right.len());
        let mut at = 0;
        while at < n {
            let bpm = self.beat.bpm(at);
            if bpm != self.bpm {
                self.bpm = bpm;
                self.set_time();
            }
            let to = self.beat.next_turn(at).map_or(n, |turn| turn.min(n));
            self.run(&mut left[at..to], &mut right[at..to]);
            at = to;
        }
        self.beat = self.beat.after(n);
    }
}

impl Delay {
    /// A stretch of one tempo.
    fn run(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        self.running = true;
        let mut at = 0;
        while at < n && self.moving() {
            [left[at], right[at]] = self.step([left[at], right[at]]);
            at += 1;
        }
        let (feedback, mix) = (self.feedback.value(), self.mix.value());
        let (max, delay) = (self.max_delay_samples, self.tap);
        while at < n {
            let write = self.write_index;
            let read = (write + max - delay) % max;
            // Never further than the delay, which would read what it is about to write.
            let run = (n - at)
                .min(RUN)
                .min(if delay == 0 { max } else { delay })
                .min(max - read)
                .min(max - write);
            let sides = [
                (&mut self.delay_buffer_left, &mut *left),
                (&mut self.delay_buffer_right, &mut *right),
            ];
            for (line, io) in sides {
                let io = &mut io[at..at + run];
                run_side(line, read, write, io, feedback, mix, delay);
            }
            self.write_index = (write + run) % max;
            at += run;
        }
    }
}

impl AudioNode for Delay {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        let mut ports = FxHashMap::default();
        // Stereo inputs:
        ports.insert(PortId::AudioInput0, false); // Left input
        ports.insert(PortId::AudioInput1, false); // Right input

        // Stereo outputs:
        ports.insert(PortId::AudioOutput0, true); // Left output
        ports.insert(PortId::AudioOutput1, true); // Right output

        ports
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        // Instead of calling process_modulations we directly take the audio input from the
        // first modulation source for each port.
        // (It is assumed that each input port always provides at least one source.)
        let left_in = inputs
            .get(&PortId::AudioInput0)
            .and_then(|sources| sources.first())
            .map(|src| &src.buffer[..buffer_size])
            .unwrap_or_else(|| {
                // In a real-time context, try to avoid heap allocation on every call.
                // Here we create a temporary zero-buffer if needed.
                static ZERO_BUFFER: [f32; 1024] = [0.0; 1024];
                &ZERO_BUFFER[..buffer_size.min(ZERO_BUFFER.len())]
            });

        let right_in = inputs
            .get(&PortId::AudioInput1)
            .and_then(|sources| sources.first())
            .map(|src| &src.buffer[..buffer_size])
            .unwrap_or_else(|| {
                static ZERO_BUFFER: [f32; 1024] = [0.0; 1024];
                &ZERO_BUFFER[..buffer_size.min(ZERO_BUFFER.len())]
            });

        // Use get_disjoint_mut to retrieve both outputs at once.
        let outs = outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let [Some(out_left), Some(out_right)] = outs else {
            panic!("Missing stereo output buffers");
        };

        let out_left = &mut out_left[..buffer_size];
        let out_right = &mut out_right[..buffer_size];
        copy_input(out_left, left_in);
        copy_input(out_right, right_in);
        self.process_stereo(out_left, out_right);
    }

    fn as_stereo_effect(&mut self) -> Option<&mut dyn StereoEffect> {
        Some(self)
    }

    fn reset(&mut self) {
        // Untouched buffers are clean, and most delays of a synth never sound.
        if self.running {
            self.delay_buffer_left.fill(0.0);
            self.delay_buffer_right.fill(0.0);
        }
        self.write_index = 0;
        self.running = false;
        self.settle();
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn is_active(&self) -> bool {
        self.enabled
    }

    fn set_active(&mut self, active: bool) {
        // Not a reset: this comes with every edit, and would cut what still sounds.
        self.enabled = active;
    }

    fn name(&self) -> &'static str {
        "Delay"
    }

    fn node_type(&self) -> &str {
        "delay"
    }
}
