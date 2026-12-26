//! One voice of a Roland Juno-106: a crystal-steady oscillator with saw, pulse and sub from
//! one counter, noise, a four-pole low-pass that sings, a high-pass switch, one envelope and
//! one LFO. The parameters are the instrument's sliders, 0 to 127 as it stores and sends
//! them; its chorus is an effect of its own (`bbd_chorus`).
//!
//! [`laws`] says what the sliders mean and where that is known from. The voice runs in
//! segments of 16 frames, the sound of it at twice the rate. The LFO, the oscillator and the
//! noise run on while the voice is silent, so all voices of a synth have one LFO and one
//! noise, as the instrument does.
//!
//! What differs from the instrument: the LFO's delay starts with every note, not only with
//! the first after a rest, since a voice does not know of the others; and a key is heard at
//! once, not up to 4 ms later.

mod control;
mod filter;
mod laws;
#[cfg(test)]
mod tests;
mod wave;

use super::fm6::{halfband, Decimator, SEGMENT, TAPS};
use super::kit::{exp2, Edge, Gate, Lane, Pitch, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};
use control::{Control, Hands, Laws, Sliders};
use filter::{HighPass, Ladder};
use wave::{Mix, Wave};

/// Frames of a segment, and its samples at twice the rate.
const FRAMES: usize = SEGMENT;
const INNER: usize = 2 * FRAMES;

const LFO_RATE: usize = 1;
const LFO_DELAY: usize = 2;
const PITCH_LFO: usize = 3;
const WIDTH: usize = 4;
const PWM: usize = 5;
const RANGE: usize = 6;
const SAW: usize = 7;
const PULSE: usize = 8;
const SUB: usize = 9;
const NOISE: usize = 10;
const HIGH_PASS: usize = 11;
const CUTOFF: usize = 12;
const RESONANCE: usize = 13;
const ENV_SIGN: usize = 14;
const FILTER_ENV: usize = 15;
const FILTER_LFO: usize = 16;
const FILTER_KEY: usize = 17;
const AMPLIFIER: usize = 18;
const LEVEL: usize = 19;
const ATTACK: usize = 20;
const DECAY: usize = 21;
const SUSTAIN: usize = 22;
const RELEASE: usize = 23;
const OCT: usize = 24;
const CENTS: usize = 26;
const SPREAD: usize = 27;
const GAIN: usize = 28;

/// The level of the pulse alone, wide open at the middle of the level slider: as loud as a
/// square of `va_oscillator`.
const LOUDNESS: f32 = 0.3;
/// How far a voice's filter is from its neighbours' at full spread, in octaves either way: a
/// fourth. (A guess at an instrument that was not trimmed for long.)
const SPREAD_OCTAVES: f32 = 0.4;
/// Segments that a voice runs unheard before a note that wakes it, at most as many as the half-band
/// filter behind it remembers. In the instrument a filter that sings has done so all along; with
/// an empty half-band filter its song would begin in full 0.3 ms late, when the amplifier is open
/// by a third already: a click at every strike.
const UNHEARD: usize = 2;
/// Below this a filter that does not sing by itself has nothing more to say.
const SILENT: f32 = 1e-5;

pub struct DcoVoice {
    rate: f32,
    pitch: Pitch,
    detune: [f32; 3],
    /// Semitones of the node's tuning: the filter follows the key, not that.
    tuning: f32,
    /// Octaves the range switch moves the oscillator by.
    range: f32,
    gate: Gate,
    /// Keys pressed or let go since the last segment: the last one counts, and a press is a
    /// press even if the key is up again.
    pressed: bool,
    let_go: bool,

    sliders: Sliders,
    laws: Laws,
    changed: bool,
    pitch_lfo: Lane,
    width: Lane,
    cutoff: Lane,
    resonance: Lane,
    gain: Lane,
    mix: Mix,
    saw_on: bool,
    pulse_on: bool,
    level: f32,
    /// This voice's place between its neighbours, -1 to 1, and how much of it counts.
    place: f32,
    spread: f32,

    wave: Wave,
    ladder: Ladder,
    high_pass: HighPass,
    control: Control,
    half: Decimator,
    taps: [f32; TAPS],
    /// Frames since the instrument was switched on.
    clock: u64,
    /// Turns the LFO is ahead of having run at its present rate all that time.
    ahead: f64,
    lfo_hz: f32,
    /// The amplifier's and the patch's gain at the end of the last segment.
    amplified: f32,
    /// The segment, and how much of it is played.
    made: [f32; FRAMES],
    played: usize,
    /// Segments since the amplifier closed; asleep once the high-pass has run out.
    closed: usize,
    settle: usize,
}

impl DcoVoice {
    fn tune(&mut self) {
        let [oct, semi, cents] = self.detune;
        self.tuning = 12.0 * oct + semi + 0.01 * cents;
        self.pitch.tune(self.tuning);
    }

    fn is_asleep(&self) -> bool {
        self.closed > self.settle
    }

    /// Where the LFO is in its turn. It has run since the clock started.
    fn lfo_phase(&self) -> f32 {
        let turns = self.clock as f64 / self.rate as f64 * self.lfo_hz as f64 + self.ahead;
        (turns - turns.floor()) as f32
    }

    /// Another rate for the LFO, which goes on from where it is. All voices are told at the same
    /// time, the silent ones too, and so keep one LFO.
    fn turn_lfo(&mut self, slider: f32) {
        let hz = laws::lfo_rate(slider);
        // The clock may be ahead by the part of a segment that is still to be played.
        let now = self.clock - (FRAMES - self.played) as u64;
        self.ahead += now as f64 / self.rate as f64 * (self.lfo_hz - hz) as f64;
        self.ahead -= self.ahead.floor();
        self.lfo_hz = hz;
    }

    /// The filter's frequency for the voltage, at this voice's trim.
    fn hz(&self, steps: f32) -> f32 {
        let trim = exp2(self.place * self.spread * SPREAD_OCTAVES);
        laws::cutoff(steps) * trim
    }

    /// Everything stands as if the voice had run behind a closed amplifier up to here.
    fn wake(&mut self, hz: f32, hands: &Hands, phase: f32, feedback: f32) {
        let inner = 2.0 * self.rate;
        self.control.settle(hands, &self.laws, phase);
        let now = self.control.now;
        let step = hz * exp2(self.range) / inner;
        // The oscillator goes back by the time that is run again.
        self.wave.skip(-(step as f64) * (UNHEARD * INNER) as f64);
        self.wave.start(now.width, self.mix);
        let cutoff = self.hz(now.filter);
        self.ladder
            .start(cutoff, feedback, inner, self.wave.phase());
        self.high_pass.clear();
        self.half = Decimator::new();
        let mut unheard = [0.0; FRAMES];
        for i in (1..=UNHEARD).rev() {
            let clock = self.clock.wrapping_sub((i * FRAMES) as u64);
            let mut sound = self.wave.render(step, now.width, self.mix, clock);
            self.ladder.run(&mut sound, cutoff, feedback, inner);
            self.half.run(&self.taps, &sound, &mut unheard);
        }
    }

    fn segment(&mut self, hz: f32, hands: &Hands) {
        if self.changed {
            self.laws = Laws::of(&self.sliders);
            self.changed = false;
        }
        let inner = 2.0 * self.rate;
        let feedback = laws::feedback(hands.resonance);
        let phase = self.lfo_phase();
        if self.pressed {
            if self.is_asleep() {
                self.wake(hz, hands, phase, feedback);
            }
            self.closed = 0;
            self.control.press();
        }
        if self.let_go {
            self.control.let_go();
        }
        (self.pressed, self.let_go) = (false, false);
        self.control.advance(hands, &self.laws, phase);
        let bend = self.range + self.control.cents * (1.0 / 1200.0);
        let step = hz * exp2(bend) / inner;
        if self.is_asleep() {
            self.wave.skip(step as f64 * INNER as f64);
            self.made = [0.0; FRAMES];
            self.clock += FRAMES as u64;
            return;
        }
        let now = self.control.now;
        let cutoff = self.hz(now.filter);
        let mut sound = self.wave.render(step, now.width, self.mix, self.clock);
        self.ladder.run(&mut sound, cutoff, feedback, inner);
        self.half.run(&self.taps, &sound, &mut self.made);
        self.clock += FRAMES as u64;

        let from = self.amplified;
        let to = laws::amplifier(now.amplifier);
        self.amplified = to;
        let each = (to - from) * (1.0 / FRAMES as f32);
        for (i, x) in self.made.iter_mut().enumerate() {
            *x *= from + each * i as f32;
        }
        self.high_pass.run(&mut self.made);
        // The high-pass may ring on for a moment.
        if self.control.is_over() && self.made.iter().all(|x| x.abs() < SILENT) {
            self.closed += 1;
        } else {
            self.closed = 0;
        }
        if self.is_asleep() {
            self.control.reset();
            self.amplified = 0.0;
        }
    }
}

const fn slider(key: &'static str, label: &'static str, default: f64) -> ParamSpec {
    ParamSpec::int(key, label, 0.0, 127.0, default)
}

impl VoiceModule for DcoVoice {
    const SPEC: NodeSpec = NodeSpec::module(
        "dco_voice",
        "DCO voice (Juno-106)",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            modulated(PortId::FrequencyMod, "Frequency mod"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::CutoffMod, "Cutoff"),
            modulated(PortId::ResonanceMod, "Resonance"),
            modulated(PortId::ParamMod1, "LFO to pitch"),
            modulated(PortId::ParamMod2, "Pulse width"),
        ],
        &[audio_out(PortId::AudioOutput0, "Out")],
        &[
            ParamSpec::boolean("active", "Active", true),
            slider("lfo_rate", "LFO rate", 64.0),
            slider("lfo_delay", "LFO delay", 0.0),
            slider("pitch_lfo", "LFO to pitch", 0.0).modulated_by(PortId::ParamMod1),
            slider("width", "Pulse width", 0.0).modulated_by(PortId::ParamMod2),
            ParamSpec::enumeration("pwm", "Pulse width moved by", &["Hand", "LFO"], 0),
            ParamSpec::enumeration("range", "Range", &["16'", "8'", "4'"], 1),
            ParamSpec::boolean("saw", "Saw", true),
            ParamSpec::boolean("pulse", "Pulse", false),
            slider("sub", "Sub", 0.0),
            slider("noise", "Noise", 0.0),
            ParamSpec::enumeration(
                "high_pass",
                "High-pass",
                &["Bass boost", "Off", "226 Hz", "720 Hz"],
                1,
            ),
            slider("cutoff", "Cutoff", 80.0).modulated_by(PortId::CutoffMod),
            slider("resonance", "Resonance", 0.0).modulated_by(PortId::ResonanceMod),
            ParamSpec::enumeration("env_sign", "Envelope turns filter", &["Up", "Down"], 0),
            slider("filter_env", "Envelope to filter", 0.0),
            slider("filter_lfo", "LFO to filter", 0.0),
            slider("filter_key", "Key to filter", 64.0),
            ParamSpec::enumeration("amplifier", "Amplifier by", &["Envelope", "Gate"], 0),
            slider("level", "Level", 64.0),
            slider("attack", "Attack", 0.0),
            slider("decay", "Decay", 64.0),
            slider("sustain", "Sustain", 127.0),
            slider("release", "Release", 20.0),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Cents", -100.0, 100.0, 0.0)
                .unit("cents")
                .step(1.0),
            ParamSpec::float("spread", "Voices differ", 0.0, 1.0, 0.0),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let rate = ctx.sample_rate;
        let mut rng = Rng::new(ctx.seed);
        DcoVoice {
            rate,
            pitch: Pitch::new(ctx),
            detune: [0.0; 3],
            tuning: 0.0,
            range: 0.0,
            gate: Gate::default(),
            pressed: false,
            let_go: false,
            sliders: Sliders::default(),
            laws: Laws::default(),
            changed: true,
            pitch_lfo: lane(PITCH_LFO),
            width: lane(WIDTH),
            cutoff: lane(CUTOFF),
            resonance: lane(RESONANCE),
            gain: lane(GAIN),
            mix: Mix::default(),
            saw_on: true,
            pulse_on: false,
            level: 1.0,
            place: rng.bipolar(),
            spread: 0.0,
            wave: Wave::new(rate, rng.unit()),
            ladder: Ladder::default(),
            high_pass: HighPass::new(rate),
            control: Control::new(rate),
            half: Decimator::new(),
            taps: halfband(),
            clock: 0,
            ahead: 0.0,
            lfo_hz: 0.0,
            amplified: 0.0,
            made: [0.0; FRAMES],
            played: FRAMES,
            closed: usize::MAX / 2,
            // 60 ms: the high-pass's slowest pole is at 59 Hz.
            settle: (0.06 * rate) as usize / FRAMES,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let on = value != 0.0;
        let s = &mut self.sliders;
        match index {
            LFO_RATE => self.turn_lfo(value),
            LFO_DELAY => s.lfo_delay = value,
            PITCH_LFO => self.pitch_lfo.set(value),
            WIDTH => self.width.set(value),
            PWM => s.pwm_by_lfo = on,
            RANGE => self.range = value - 1.0,
            SAW => self.saw_on = on,
            PULSE => self.pulse_on = on,
            SUB => self.mix.sub = laws::SUB * laws::sub_level(value),
            NOISE => self.mix.noise = laws::NOISE * laws::noise_level(value),
            HIGH_PASS => self.high_pass.set(value as usize),
            CUTOFF => self.cutoff.set(value),
            RESONANCE => self.resonance.set(value),
            ENV_SIGN => s.env_down = on,
            FILTER_ENV => s.filter_env = value,
            FILTER_LFO => s.filter_lfo = value,
            FILTER_KEY => s.filter_key = value,
            AMPLIFIER => s.gated = on,
            LEVEL => self.level = laws::patch_level(value),
            ATTACK => s.attack = value,
            DECAY => s.decay = value,
            SUSTAIN => s.sustain = value,
            RELEASE => s.release = value,
            OCT..=CENTS => {
                self.detune[index - OCT] = value;
                self.tune();
            }
            SPREAD => self.spread = value,
            GAIN => self.gain.set(value),
            _ => {}
        }
        self.mix.saw = laws::SAW * self.saw_on as u32 as f32;
        self.mix.pulse = laws::PULSE * self.pulse_on as u32 as f32;
        self.changed = true;
    }

    fn runs_on(&self) -> bool {
        true
    }

    fn rest(&mut self, samples: usize) {
        self.clock += samples as u64;
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let Some(out) = outputs.get_mut(&PortId::AudioOutput0) else {
            return;
        };
        self.pitch.fill(inputs, frames);
        self.pitch_lfo.fill(inputs, frames);
        self.width.fill(inputs, frames);
        self.cutoff.fill(inputs, frames);
        self.resonance.fill(inputs, frames);
        let frames = self.gain.fill(inputs, frames).len().min(out.len());
        let port = PortId::CombinedGate;
        let mut edge = self.gate.next(inputs, port, 0, frames);
        let mut at = 0;
        while at < frames {
            if self.played == FRAMES {
                // What the keys did up to here; a segment is a third of a millisecond.
                while let Some((i, turns)) = edge.filter(|(i, _)| *i <= at) {
                    self.key(turns);
                    edge = self.gate.next(inputs, port, i + 1, frames);
                }
                let hz = self.pitch.at(at);
                let note = 12.0 * (hz * (1.0 / 261.625_55)).max(1e-3).log2();
                let hands = Hands {
                    key: note - self.tuning,
                    cutoff: self.cutoff.at(at),
                    resonance: self.resonance.at(at),
                    pitch_lfo: self.pitch_lfo.at(at),
                    width: self.width.at(at),
                };
                self.segment(hz, &hands);
                self.played = 0;
            }
            let n = (FRAMES - self.played).min(frames - at);
            let made = &self.made[self.played..self.played + n];
            for (i, (out, x)) in out[at..at + n].iter_mut().zip(made).enumerate() {
                *out = LOUDNESS * self.level * self.gain.at(at + i) * x;
            }
            self.played += n;
            at += n;
        }
        while let Some((i, turns)) = edge {
            self.key(turns);
            edge = self.gate.next(inputs, port, i + 1, frames);
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.control.reset();
        self.high_pass.clear();
        (self.pressed, self.let_go) = (false, false);
        self.amplified = 0.0;
        self.closed = usize::MAX / 2;
        // The clock was ahead by what is not played now.
        self.clock -= (FRAMES - self.played) as u64;
        self.made = [0.0; FRAMES];
        self.played = FRAMES;
    }
}

impl DcoVoice {
    fn key(&mut self, turns: Edge) {
        match turns {
            Edge::On => (self.pressed, self.let_go) = (true, false),
            Edge::Off => self.let_go = true,
        }
    }
}
