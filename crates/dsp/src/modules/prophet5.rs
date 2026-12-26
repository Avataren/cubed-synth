//! A voice of a polyphonic analog synthesizer with poly mod, modelled on the Sequential
//! Circuits Prophet-5 of 1978 (its third revision, and the filter of the first two as an
//! option).
//!
//! It is one node and not a patch of oscillators, filter and envelopes, because the parts act on
//! each other at every sample: oscillator B bends the pitch, the pulse width and the filter of
//! the same voice at the speed of sound, and starts oscillator A anew. The settings are the
//! instrument's panel, knobs from 0 to 10, and do what they do there: `circuit.rs` has what each
//! is worth and where that is from.
//!
//! It runs at twice the host's rate (88 to 96 kHz) with every corner of the waves drawn
//! band-limited, so sync and frequency modulation do not fold back.

mod circuit;
mod envelope;
mod filter;
mod oscillators;
mod rest;
#[cfg(test)]
mod tests;
mod voice;

use self::circuit::*;
use self::envelope::Stages;
use self::filter::Kind;
use self::oscillators::{Shape, INNER};
use self::voice::{Controls, Moving, Voice, SEGMENT};
use super::kit::{self, Edge, Gate, Glide, Lane, Oversample2, Pitch, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

/// As many voices as one key can sound: all that the instrument has.
const STACK: usize = 5;

const A_SAW: usize = 1;
const A_PULSE: usize = 2;
const A_SEMI: usize = 3;
const A_WIDTH: usize = 4;
const SYNC: usize = 5;
const B_SAW: usize = 6;
const B_TRIANGLE: usize = 7;
const B_PULSE: usize = 8;
const B_SEMI: usize = 9;
const B_FINE: usize = 10;
const B_WIDTH: usize = 11;
const B_LOW: usize = 12;
const B_KEYED: usize = 13;
const LEVEL_A: usize = 14;
const NOISE_LEVEL: usize = 16;
const CUTOFF: usize = 17;
const BRIGHT: usize = 18;
const RESONANCE: usize = 19;
const SWEEP: usize = 20;
const FILTER_KEYS: usize = 21;
const FILTER_KIND: usize = 22;
const FILTER_ENV: usize = 23;
const VOLUME_ENV: usize = 27;
const BUS_ENV: usize = 31;
const BUS_OSC: usize = 32;
const BUS_PITCH: usize = 33;
const BUS_WIDTH: usize = 34;
const BUS_FILTER: usize = 35;
const LFO_RATE: usize = 36;
const LFO_SAW_ON: usize = 37;
const LFO_TRIANGLE_ON: usize = 38;
const LFO_SQUARE_ON: usize = 39;
const WHEEL: usize = 40;
const HAND: usize = 41;
const WHEEL_MIX: usize = 42;
const WHEEL_A: usize = 43;
const WHEEL_B: usize = 44;
const WHEEL_WIDTH_A: usize = 45;
const WHEEL_WIDTH_B: usize = 46;
const WHEEL_FILTER: usize = 47;
const TOUCH_FILTER: usize = 48;
const TOUCH_VOLUME: usize = 49;
const SPREAD: usize = 50;
const UNISON: usize = 51;
const DETUNE: usize = 52;
const INTERVALS: usize = 53;
const GAIN: usize = 57;
const REACH: usize = 58;
const GLIDE: usize = 59;
const PARAMS: usize = 60;

/// A knob goes a little past 10: the stored settings have 127 steps, 12 to a mark.
const KNOB: f64 = 10.6;

const fn knob(key: &'static str, label: &'static str, default: f64) -> ParamSpec {
    ParamSpec::float(key, label, 0.0, KNOB, default)
}

/// Where a voice of a stack is above the first.
const fn interval(key: &'static str, label: &'static str) -> ParamSpec {
    ParamSpec::int(key, label, -24.0, 48.0, 0.0).unit("st")
}

/// The LFO, which is one for the whole instrument: every voice counts the same time.
#[derive(Clone, Copy, Debug, Default)]
struct Lfo {
    /// In cycles. (In `f64`, so that voices that rested differently stay together.)
    phase: f64,
}

impl Lfo {
    fn pass(&mut self, cycles: f64) {
        self.phase = (self.phase + cycles).fract();
    }

    /// Its waves at the input of the wheel's amplifier, `ahead` cycles from now. The saw and the
    /// square only go up from 0, so that a square is a trill.
    fn at(&self, ahead: f64, saw: bool, triangle: bool, square: bool) -> f32 {
        let phase = (self.phase + ahead).fract() as f32;
        let mut sum = 0.0;
        if saw {
            sum += LFO_SAW * phase;
        }
        if triangle {
            // From 0 upwards at the start.
            let turned = (phase + 0.25).fract();
            sum += LFO_TRIANGLE * (1.0 - 4.0 * (turned - 0.5).abs());
        }
        if square && phase < 0.5 {
            sum += LFO_SQUARE;
        }
        bent(sum)
    }
}

pub struct Polymod {
    rate: f32,
    over: usize,
    /// The settings as they are set, and the ones that something may move.
    set: [f32; PARAMS],
    a_width: Lane,
    cutoff: Lane,
    bright: Lane,
    resonance: Lane,
    sweep: Lane,
    bus_env: Lane,
    bus_osc: Lane,
    hand: Lane,
    gain: Lane,
    /// The mixer, once a segment.
    levels: [Glide; 3],
    pitch: Pitch,
    gate: Gate,
    velocity: f32,
    voices: [Voice; STACK],
    sounding: usize,
    lfo: Lfo,
    /// The noise of the wheel, how much of a new value it takes a segment, and what the new ones
    /// peak at for an effective value of 1.
    rumble: f32,
    rumble_part: f32,
    rumble_peak: f32,
    /// How far the voice is from the pitch of its key as it glides there, in octaves, and the
    /// pitch it plays.
    away: f32,
    played: f32,
    rng: Rng,
    down: Oversample2,
    /// Frames left in the segment.
    room: usize,
    /// Frames of silence so far.
    quiet: usize,
}

/// Frames until the filter of the half rate has run out.
const SETTLE: usize = 256;

impl Polymod {
    /// What the voices are told, from what the settings are at frame `at`.
    fn controls(&mut self, at: usize, hz: f32) -> Controls {
        let on = |index: usize| self.set[index] != 0.0;
        let switch = |index: usize, value: f32| if on(index) { value } else { 0.0 };
        let set = &self.set;
        // The square of the knob, and of the wheel the cube. In a straight line a wheel "up
        // slightly, 1/8 to 1/4", which is a vibrato on the maker's sheets, would be a third. One
        // that does not reach as far is a vibrato over all of its way, and so the straighter.
        let (hand, reach) = (self.hand.at(at), set[REACH]);
        let hand = hand * (1.0 + reach * (hand * hand - 1.0));
        let wheel = (set[WHEEL] * 0.1).powi(2) + hand * reach;
        let ahead = (lfo_hz(set[LFO_RATE]) * SEGMENT as f32 / self.rate) as f64;
        let waves = self.lfo.at(
            ahead,
            on(LFO_SAW_ON),
            on(LFO_TRIANGLE_ON),
            on(LFO_SQUARE_ON),
        );
        let to_noise = (set[WHEEL_MIX] * 0.1).min(1.0);
        self.rumble += self.rumble_part * (self.rng.bipolar() * self.rumble_peak - self.rumble);
        let wheel_volts = wheel
            * (WHEEL_LFO * (1.0 - to_noise) * waves
                + WHEEL_NOISE * amount(set[WHEEL_MIX]) * self.rumble);

        let a_semi = set[A_SEMI];
        let b_semi = set[B_SEMI] + set[B_FINE] * 0.01 + switch(B_LOW, LOW);
        let above = 12.0 * hz.max(1.0).log2() - 12.0 * LOWEST_HZ.log2();
        let touch = |index: usize| 1.0 - set[index] * (1.0 - self.velocity);
        let stages = |first: usize| Stages {
            attack: set[first],
            decay: set[first + 1],
            sustain: set[first + 2],
            release: set[first + 3],
        };
        let pitched = |index| switch(index, WHEEL_TO_PITCH * wheel_volts);
        let widened = |index| switch(index, WHEEL_TO_WIDTH * wheel_volts);
        let filter = switch(WHEEL_FILTER, WHEEL_TO_FILTER * wheel_volts);
        let moving = Moving {
            pitch_a: a_semi * (1.0 / 12.0) + pitched(WHEEL_A),
            pitch_b: b_semi * (1.0 / 12.0) + pitched(WHEEL_B),
            width_a: width(self.a_width.at(at)) + widened(WHEEL_WIDTH_A),
            width_b: width(set[B_WIDTH]) + widened(WHEEL_WIDTH_B),
            cutoff: self.cutoff.at(at)
                + (self.bright.at(at) - 0.5) * BRIGHT_OCTAVES
                + above * set[FILTER_KEYS] * (1.0 / 12.0)
                + filter,
        };
        let [level_a, level_b, noise] = &mut self.levels;
        Controls {
            moving,
            // The mixer turns the pulses over against the saws, and B's triangle.
            heard_a: Shape {
                saw: switch(A_SAW, SAW),
                pulse: -switch(A_PULSE, PULSE),
                triangle: 0.0,
            },
            heard_b: Shape {
                saw: switch(B_SAW, SAW),
                pulse: -switch(B_PULSE, PULSE),
                triangle: -switch(B_TRIANGLE, TRIANGLE),
            },
            bus_b: Shape {
                saw: switch(B_SAW, SAW),
                pulse: switch(B_PULSE, PULSE),
                triangle: switch(B_TRIANGLE, TRIANGLE),
            },
            sync: on(SYNC),
            keyed: on(B_KEYED),
            level_a: amount(level_a.next()),
            level_b: amount(level_b.next()),
            noise: amount(noise.next()),
            feedback: feedback(self.resonance.at(at)),
            kind: if on(FILTER_KIND) {
                Kind::Second
            } else {
                Kind::Third
            },
            sweep: ENVELOPE_OCTAVES * amount(self.sweep.at(at)) * touch(TOUCH_FILTER),
            bus_env: BUS_ENVELOPE * amount(self.bus_env.at(at)),
            bus_osc: BUS_B * amount(self.bus_osc.at(at)),
            to_pitch: switch(BUS_PITCH, BUS_TO_PITCH),
            to_width: switch(BUS_WIDTH, BUS_TO_WIDTH),
            to_filter: switch(BUS_FILTER, BUS_TO_FILTER),
            filter_env: stages(FILTER_ENV),
            volume_env: stages(VOLUME_ENV),
            volume: touch(TOUCH_VOLUME) * OUT,
            spread: set[SPREAD],
            detune: 0.0,
        }
    }
}

/// What the brightness does from one end to the other, in octaves of the filter. (The
/// instrument has no such control; a MIDI controller has to have something to turn that does
/// the same to every sound.)
const BRIGHT_OCTAVES: f32 = 8.0;

/// From the volts of the filter's output to a sample: a saw at full level peaks near 0.5.
const OUT: f32 = 1.0 / 3.0;

impl VoiceModule for Polymod {
    const SPEC: NodeSpec = NodeSpec::module(
        "polymod",
        "Poly-mod synth voice",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency mod"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::CutoffMod, "Cutoff"),
            modulated(PortId::ResonanceMod, "Resonance"),
            modulated(PortId::EnvelopeMod, "Filter envelope amount"),
            modulated(PortId::ParamMod1, "Modulation wheel"),
            modulated(PortId::ParamMod2, "Brightness"),
            modulated(PortId::ModIndex, "Poly mod: oscillator B"),
            modulated(PortId::ParamMod3, "Poly mod: filter envelope"),
            modulated(PortId::ParamMod4, "A pulse width"),
        ],
        &[audio_out(PortId::AudioOutput0, "Audio")],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::boolean("a_saw", "A saw", true),
            ParamSpec::boolean("a_pulse", "A pulse", false),
            ParamSpec::float("a_semi", "A semitones", -36.0, 36.0, 0.0)
                .unit("st")
                .step(1.0),
            knob("a_width", "A pulse width", 5.0).modulated_by(PortId::ParamMod4),
            ParamSpec::boolean("sync", "Sync A to B", false),
            ParamSpec::boolean("b_saw", "B saw", true),
            ParamSpec::boolean("b_triangle", "B triangle", false),
            ParamSpec::boolean("b_pulse", "B pulse", false),
            ParamSpec::float("b_semi", "B semitones", -48.0, 84.0, 0.0)
                .unit("st")
                .step(1.0),
            ParamSpec::float("b_fine", "B fine", 0.0, 100.0, 6.0).unit("cents"),
            knob("b_width", "B pulse width", 5.0),
            ParamSpec::boolean("b_low", "B low frequency", false),
            ParamSpec::boolean("b_keyed", "B follows the keys", true),
            knob("level_a", "Mix A", 7.0),
            knob("level_b", "Mix B", 7.0),
            knob("noise", "Mix noise", 0.0),
            knob("cutoff", "Cutoff", 3.0).modulated_by(PortId::CutoffMod),
            ParamSpec::float("bright", "Brightness", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod2),
            knob("resonance", "Resonance", 2.0).modulated_by(PortId::ResonanceMod),
            knob("sweep", "Filter envelope amount", 4.0).modulated_by(PortId::EnvelopeMod),
            ParamSpec::float("filter_keys", "Filter follows the keys", 0.0, 1.0, 1.0),
            ParamSpec::enumeration("filter_kind", "Filter", &["Rev 3", "Rev 1 and 2"], 0),
            knob("f_attack", "Filter attack", 3.0),
            knob("f_decay", "Filter decay", 6.0),
            knob("f_sustain", "Filter sustain", 5.0),
            knob("f_release", "Filter release", 5.0),
            knob("v_attack", "Volume attack", 2.5),
            knob("v_decay", "Volume decay", 6.0),
            knob("v_sustain", "Volume sustain", 8.0),
            knob("v_release", "Volume release", 5.0),
            knob("pm_env", "Poly mod: filter envelope", 0.0).modulated_by(PortId::ParamMod3),
            knob("pm_osc", "Poly mod: oscillator B", 0.0).modulated_by(PortId::ModIndex),
            ParamSpec::boolean("pm_pitch", "Poly mod to pitch A", false),
            ParamSpec::boolean("pm_width", "Poly mod to width A", false),
            ParamSpec::boolean("pm_filter", "Poly mod to filter", false),
            knob("lfo_rate", "LFO rate", 7.5),
            ParamSpec::boolean("lfo_saw", "LFO saw", false),
            ParamSpec::boolean("lfo_triangle", "LFO triangle", true),
            ParamSpec::boolean("lfo_square", "LFO square", false),
            knob("wheel", "Wheel mod, always there", 0.0),
            ParamSpec::float("hand", "Modulation wheel", 0.0, 1.0, 0.0)
                .modulated_by(PortId::ParamMod1),
            knob("wheel_mix", "Wheel: LFO to noise", 0.0),
            ParamSpec::boolean("wheel_a", "Wheel to pitch A", true),
            ParamSpec::boolean("wheel_b", "Wheel to pitch B", true),
            ParamSpec::boolean("wheel_width_a", "Wheel to width A", false),
            ParamSpec::boolean("wheel_width_b", "Wheel to width B", false),
            ParamSpec::boolean("wheel_filter", "Wheel to filter", false),
            ParamSpec::float("touch_filter", "Velocity to the sweep", 0.0, 1.0, 0.0),
            ParamSpec::float("touch_volume", "Velocity to the volume", 0.0, 1.0, 0.0),
            ParamSpec::float("spread", "Voices differ", 0.0, 1.0, 0.4),
            ParamSpec::int("unison", "Voices to a key", 1.0, STACK as f64, 1.0),
            ParamSpec::float("detune", "Unison detune", 0.0, 50.0, 0.0).unit("cents"),
            interval("interval_2", "Second voice of a key"),
            interval("interval_3", "Third voice of a key"),
            interval("interval_4", "Fourth voice of a key"),
            interval("interval_5", "Fifth voice of a key"),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
            // Not of the instrument, whose wheel at its end is a vibrato of an octave and a half.
            ParamSpec::float("reach", "Hand on the wheel reaches", 0.0, 1.0, 1.0),
            knob("glide", "Glide", 0.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let over = if ctx.sample_rate < 80_000.0 { 2 } else { 1 };
        let mut rng = Rng::new(ctx.seed);
        let level = || Glide::new(0.0, 0.005, ctx.sample_rate / SEGMENT as f32);
        let rumble_part = kit::one_pole(WHEEL_NOISE_TOP, ctx.sample_rate / SEGMENT as f32);
        let mut voice = || {
            let seed = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
            Voice::new(ctx.sample_rate, over, seed)
        };
        Polymod {
            rate: ctx.sample_rate,
            over,
            set: [0.0; PARAMS],
            a_width: lane(A_WIDTH),
            cutoff: lane(CUTOFF),
            bright: lane(BRIGHT),
            resonance: lane(RESONANCE),
            sweep: lane(SWEEP),
            bus_env: lane(BUS_ENV),
            bus_osc: lane(BUS_OSC),
            hand: lane(HAND),
            gain: lane(GAIN),
            levels: [level(), level(), level()],
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            velocity: 1.0,
            voices: std::array::from_fn(|_| voice()),
            sounding: 1,
            lfo: Lfo::default(),
            rumble: 0.0,
            rumble_part,
            // What the smoothing leaves of numbers that are even between -1 and 1.
            rumble_peak: (3.0 * (2.0 - rumble_part) / rumble_part).sqrt(),
            away: 0.0,
            played: 0.0,
            rng,
            down: Oversample2::new(),
            room: 0,
            quiet: usize::MAX,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if let Some(set) = self.set.get_mut(index) {
            *set = value;
        }
        match index {
            A_WIDTH => self.a_width.set(value),
            CUTOFF => self.cutoff.set(value),
            BRIGHT => self.bright.set(value),
            RESONANCE => self.resonance.set(value),
            SWEEP => self.sweep.set(value),
            BUS_ENV => self.bus_env.set(value),
            BUS_OSC => self.bus_osc.set(value),
            HAND => self.hand.set(value),
            GAIN => self.gain.set(value),
            LEVEL_A..=NOISE_LEVEL => self.levels[index - LEVEL_A].set(value),
            _ => {}
        }
    }

    fn runs_on(&self) -> bool {
        true
    }

    /// Oscillator B or the LFO, slow, can shut a voice for seconds and open it again.
    fn keeps_sounding(&self) -> bool {
        self.voices[..self.sounding].iter().any(Voice::is_open)
    }

    fn rest(&mut self, samples: usize) {
        let hz = lfo_hz(self.set[LFO_RATE]) as f64;
        self.lfo.pass(hz * samples as f64 / self.rate as f64);
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let Some(out) = outputs.get_mut(&PortId::AudioOutput0) else {
            return;
        };
        let frames = frames.min(out.len());
        let frames = self.pitch.fill(inputs, frames).len();
        for lane in [
            &mut self.a_width,
            &mut self.cutoff,
            &mut self.bright,
            &mut self.resonance,
            &mut self.sweep,
            &mut self.bus_env,
            &mut self.bus_osc,
            &mut self.hand,
            &mut self.gain,
        ] {
            lane.fill(inputs, frames);
        }
        let port = PortId::CombinedGate;
        let mut edge = self.gate.next(inputs, port, 0, frames);
        let mut at = 0;
        while at < frames {
            if let Some((_, turns)) = edge.filter(|(i, _)| *i == at) {
                match turns {
                    Edge::On => {
                        self.velocity = kit::velocity(inputs, at);
                        self.sounding = (self.set[UNISON] as usize).clamp(1, STACK);
                        self.quiet = 0;
                        let hz = self.pitch.at(at);
                        self.away = if self.set[GLIDE] > 0.0 && self.played > 0.0 {
                            (self.played / hz.max(1.0)).log2()
                        } else {
                            0.0
                        };
                        let (now, idle) = self.voices.split_at_mut(self.sounding);
                        now.iter_mut().for_each(Voice::note_on);
                        idle.iter_mut().for_each(Voice::reset);
                    }
                    Edge::Off => self.voices.iter_mut().for_each(Voice::note_off),
                }
                self.room = 0;
                edge = self.gate.next(inputs, port, at + 1, frames);
            }
            let end = edge.map_or(frames, |(i, _)| i);
            let asleep = self.quiet > 0;
            if asleep && self.quiet > SETTLE {
                out[at..end].fill(0.0);
                self.quiet = self.quiet.saturating_add(end - at);
                self.rest(end - at);
                at = end;
                continue;
            }
            if self.room == 0 {
                self.room = SEGMENT;
                let hz = self.pitch.at(at) * kit::exp2(self.away);
                if !asleep {
                    let controls = self.controls(at, hz);
                    self.begin(controls, hz);
                }
            }
            let n = self.room.min(end - at);
            self.room -= n;
            let mut sum = [0.0; INNER];
            if !asleep {
                let mut hz: [f32; SEGMENT] =
                    std::array::from_fn(|i| self.pitch.at(at + i.min(n.saturating_sub(1))));
                if self.away != 0.0 {
                    let step = glide_rate(self.set[GLIDE]) / self.rate;
                    for hz in &mut hz[..n] {
                        self.away -= self.away.clamp(-step, step);
                        *hz *= kit::exp2(self.away);
                    }
                }
                self.played = hz[n.max(1) - 1];
                for voice in &mut self.voices[..self.sounding] {
                    if !voice.is_asleep() {
                        voice.render(&hz[..n], &mut sum);
                    }
                }
            }
            for (i, out) in out[at..at + n].iter_mut().enumerate() {
                let x = if self.over == 2 {
                    self.down.down([sum[2 * i], sum[2 * i + 1]])
                } else {
                    sum[i]
                };
                *out = x * self.gain.at(at + i);
            }
            self.rest(n);
            at += n;
            if self.voices[..self.sounding].iter().all(Voice::is_asleep) {
                self.quiet = self.quiet.saturating_add(n);
            }
        }
        self.down.flush();
    }

    fn reset(&mut self) {
        self.voices.iter_mut().for_each(Voice::reset);
        self.gate.reset();
        self.down.reset();
        self.room = 0;
        self.quiet = usize::MAX;
    }
}

impl Polymod {
    /// A new segment for every voice of the stack, each at its place in the detuning and in the
    /// chord. They add up, as they do in the instrument.
    fn begin(&mut self, mut controls: Controls, hz: f32) {
        let stack = self.sounding;
        let apart = self.set[DETUNE] * (1.0 / 1200.0);
        for (i, voice) in self.voices[..stack].iter_mut().enumerate() {
            let place = if stack > 1 {
                i as f32 / (stack - 1) as f32 - 0.5
            } else {
                0.0
            };
            let above = match i {
                0 => 0.0,
                _ => self.set[INTERVALS + i - 1] * (1.0 / 12.0),
            };
            controls.detune = apart * place + above;
            voice.begin(&controls, hz);
        }
    }
}
