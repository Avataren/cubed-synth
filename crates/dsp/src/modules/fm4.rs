//! Four operators with eight waves: the synthesis of the Yamaha TX81Z (and, with sines only, of
//! the DX21, DX27 and DX100), in the instrument's own numbers.
//!
//! It is the six-operator node's smaller sister, and yet another instrument. An operator has a
//! choice of eight waves, so a few of them make a full sound. A modulator at level 99 swings
//! its target by four cycles where a DX7's has two. An envelope has an attack, two decays with a
//! level between them and a release; it can be shifted up, so that its operator is never silent,
//! and it can be held up in its fall by the "reverb rate", which rings on like a room.
//!
//! The operators run at the chip's own rate of 55,930 Hz ([`laws::CHIP_RATE`]) and
//! [`resample`] takes them to the host's. Two things need that to be right: the feedback, which
//! looks at the last two samples and breaks into noise the way it does because of when they
//! were, and what folds back at the top, which belongs to the instrument's sound. `clean` runs
//! them twice as fast instead (with the feedback looking at the same moments), for high notes
//! with less of that.
//!
//! What the numbers mean is in [`laws`], with where it is known from.

mod converter;
mod envelope;
mod laws;
mod line;
mod resample;
#[cfg(test)]
mod tests;
mod voice;
mod wobble;

use self::converter::Darken;
use self::line::Grain;
use self::resample::Resampler;
use self::voice::{Controls, Voice, INNER, LOUD, OPS, SEGMENT};
use super::combine::log2;
use super::fm6::{halfband, Decimator, TAPS};
use super::kit::{self, DcBlocker, Edge, Gate, Lane, Pitch};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Note, Outputs, PortId};

const ALGORITHM: usize = 1;
const FEEDBACK: usize = 2;
const MOD_DEPTH: usize = 3;
const MOD_SHIFT: usize = 4;
const EG_TIME: usize = 5;
const WIDTH: usize = 6;
const OCT: usize = 7;
const CENTS: usize = 9;
const GAIN: usize = 10;
const TRANSPOSE: usize = 11;
const REVERB: usize = 12;
const CLEAN: usize = 13;
const LFO_WAVE: usize = 14;
const LFO_SPEED: usize = 15;
const LFO_DELAY: usize = 16;
const LFO_SYNC: usize = 17;
const LFO_PITCH: usize = 18;
const LFO_LEVEL: usize = 19;
const LFO_PITCH_SENSE: usize = 20;
const LFO_LEVEL_SENSE: usize = 21;
const WHEEL: usize = 22;
const WHEEL_PITCH: usize = 23;
const WHEEL_LEVEL: usize = 24;
/// The first operator's first parameter.
const FIRST_OP: usize = 25;
const PER_OP: usize = 16;
/// The node's own again, after the last operator's.
const CONVERTER: usize = FIRST_OP + OPS * PER_OP;
const PAN: usize = CONVERTER + 1;
const KEY_LOW: usize = CONVERTER + 2;
const KEY_HIGH: usize = CONVERTER + 3;
const TURNS: usize = CONVERTER + 4;
const TURN: usize = CONVERTER + 5;

/// The names of the waves say how they look: the manual only numbers them.
const WAVES: &[&str] = &[
    "Sine",
    "Sine squared",
    "Half sine",
    "Half sine squared",
    "Double sine, then rest",
    "Double sine squared, then rest",
    "Two humps, then rest",
    "Two humps squared, then rest",
];
const SHIFTS: &[&str] = &["Off (96 dB)", "48 dB", "24 dB", "12 dB"];

/// The node's own parameters, then the same sixteen for each operator (its number and the
/// level it starts with), and what came later.
#[rustfmt::skip]
macro_rules! params {
    ([$($own:expr,)*] $(($n:literal, $level:literal))* [$($late:expr,)*]) => {
        &[
            $($own,)*
            $(
                ParamSpec::enumeration(
                    concat!("op", $n, "_wave"), concat!("Op ", $n, " wave"), WAVES, 0,
                ),
                ParamSpec::float(
                    concat!("op", $n, "_ratio"), concat!("Op ", $n, " ratio"), 0.5, 28.0, 1.0,
                ).log(),
                ParamSpec::float(
                    concat!("op", $n, "_detune"), concat!("Op ", $n, " detune"), -3.0, 3.0, 0.0,
                ),
                ParamSpec::boolean(
                    concat!("op", $n, "_fixed"), concat!("Op ", $n, " fixed pitch"), false,
                ),
                ParamSpec::float(
                    concat!("op", $n, "_hz"), concat!("Op ", $n, " fixed at"), 1.0, 33_000.0, 440.0,
                ).unit("Hz").log(),
                ParamSpec::float(
                    concat!("op", $n, "_level"), concat!("Op ", $n, " level"), 0.0, 99.0, $level,
                ).step(1.0),
                ParamSpec::float(
                    concat!("op", $n, "_vel"), concat!("Op ", $n, " velocity"), 0.0, 7.0, 0.0,
                ).step(1.0),
                ParamSpec::float(
                    concat!("op", $n, "_key_level"), concat!("Op ", $n, " level scaling"), 0.0, 99.0, 0.0,
                ).step(1.0),
                ParamSpec::int(
                    concat!("op", $n, "_key_rate"), concat!("Op ", $n, " rate scaling"), 0.0, 3.0, 1.0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_attack"), concat!("Op ", $n, " attack rate"), 0.0, 31.0, 31.0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_decay"), concat!("Op ", $n, " decay 1 rate"), 0.0, 31.0, 9.0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_decay_level"), concat!("Op ", $n, " decay 1 level"), 0.0, 15.0, 9.0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_sustain"), concat!("Op ", $n, " decay 2 rate"), 0.0, 31.0, 6.0,
                ),
                ParamSpec::int(
                    concat!("op", $n, "_release"), concat!("Op ", $n, " release rate"), 1.0, 15.0, 8.0,
                ),
                ParamSpec::enumeration(
                    concat!("op", $n, "_shift"), concat!("Op ", $n, " envelope shift"), SHIFTS, 0,
                ),
                ParamSpec::boolean(
                    concat!("op", $n, "_tremolo"), concat!("Op ", $n, " feels the LFO"), false,
                ),
            )*
            $($late,)*
        ]
    };
}

pub struct Fm4 {
    voice: Voice,
    pitch: Pitch,
    /// The node's tuning in semitones, and its three settings.
    tuning: f32,
    detune: [f32; 3],
    /// Semitones by which another key is meant than the one that is played.
    transpose: f32,
    /// The key the host says was struck, and how many it struck before.
    key: Option<f32>,
    count: u32,
    /// Which keys it plays (all but those between them if the lowest is above the highest), and
    /// which of how many notes on them.
    keys: [f32; 2],
    turns: [u32; 2],
    pan: Lane,
    gate: Gate,
    feedback: Lane,
    depth: Lane,
    wheel: Lane,
    time: Lane,
    width: Lane,
    gain: Lane,
    /// From twice the chip's rate to the chip's, if it is to be clean, and from there on.
    taps: [f32; TAPS],
    halves: [Decimator; 2],
    resampler: Resampler,
    /// It counts as coarsely as the chip and is heard through the instrument's converter.
    coarse: bool,
    darken: [Darken; 2],
    /// The two sides run apart (and not one copied to the other).
    wide: bool,
    /// Half the waves have a constant part.
    blockers: [DcBlocker; 2],
    /// Seconds a frame.
    frame: f32,
    /// Frames since the operators fell silent, up to when nothing is left.
    quiet: usize,
    /// Frames after which the filters have run out.
    settle: usize,
}

impl Fm4 {
    fn tune(&mut self) {
        let [oct, semi, cents] = self.detune;
        self.tuning = 12.0 * oct + semi + 0.01 * cents;
        self.pitch.tune(self.tuning + self.transpose);
    }

    /// Whether a note on this key is for this node.
    fn plays(&self, key: f32) -> bool {
        let [low, high] = self.keys;
        let within = if low <= high {
            (low..=high).contains(&key)
        } else {
            key >= low || key <= high
        };
        let [turns, turn] = self.turns;
        within && self.count % turns.max(1) == (turn - 1) % turns.max(1)
    }

    /// Makes the next segment of the chip's samples.
    fn segment(&mut self, controls: &Controls) {
        let voice = &mut self.voice;
        voice.begin_segment(controls);
        if controls.width > 0.0 && !self.wide {
            self.halves[1] = self.halves[0].clone();
            self.blockers[1] = self.blockers[0];
            self.darken[1] = self.darken[0];
            self.resampler.split();
        }
        self.wide = controls.width > 0.0 || voice.is_spread();
        let [left, right] = self.resampler.segment();
        if self.quiet > self.settle {
            // Without a carrier the filters have run out and there is nothing.
            voice.pass();
            left.fill(0.0);
            right.fill(0.0);
            return;
        }
        if voice.inner() == 1 {
            voice.render(left, self.wide.then_some(&mut *right));
        } else {
            let (mut a, mut b) = ([0.0; INNER], [0.0; INNER]);
            voice.render(&mut a, self.wide.then_some(&mut b));
            self.halves[0].run(&self.taps, &a, left);
            if self.wide {
                self.halves[1].run(&self.taps, &b, right);
            }
        }
        if self.coarse {
            let sides = 1 + self.wide as usize;
            for (side, darken) in [left, right].into_iter().zip(&mut self.darken).take(sides) {
                converter::convert(side, LOUD);
                darken.run(side);
            }
        }
    }

    fn set_lfo(&mut self, index: usize, value: f32) {
        let set = &mut self.voice.wobble.set;
        match index {
            LFO_WAVE => set.wave = value as usize,
            LFO_SPEED => set.speed = value,
            LFO_DELAY => set.delay = value,
            LFO_SYNC => set.sync = value != 0.0,
            LFO_PITCH => set.to_pitch = value,
            LFO_LEVEL => set.to_level = value,
            LFO_PITCH_SENSE => set.pitch_sense = value,
            LFO_LEVEL_SENSE => set.level_sense = value,
            WHEEL_PITCH => set.wheel_to_pitch = value,
            WHEEL_LEVEL => set.wheel_to_level = value,
            _ => {}
        }
        self.voice.wobble.tune();
    }

    fn clear(&mut self) {
        self.halves = [Decimator::new(), Decimator::new()];
        self.resampler.clear();
        self.blockers.iter_mut().for_each(DcBlocker::reset);
        self.darken.iter_mut().for_each(Darken::clear);
    }
}

impl VoiceModule for Fm4 {
    const SPEC: NodeSpec = NodeSpec::module(
        "fm4",
        "FM, four operators",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency mod"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Mod depth"),
            modulated(PortId::ParamMod2, "Feedback"),
            modulated(PortId::ParamMod3, "Envelope time"),
            modulated(PortId::ParamMod4, "LFO wheel"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        params!([
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::int("algorithm", "Algorithm", 1.0, 8.0, 5.0),
            ParamSpec::float("feedback", "Feedback", 0.0, 7.0, 0.0).modulated_by(PortId::ParamMod2),
            ParamSpec::float("mod_depth", "Mod depth", 0.0, 2.0, 1.0)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("mod_shift", "Modulator shift", -24.0, 24.0, 0.0).unit("st"),
            ParamSpec::float("eg_time", "Envelope time", 0.25, 4.0, 1.0)
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.0),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Cents", -100.0, 100.0, 0.0)
                .unit("cents")
                .step(1.0),
            ParamSpec::float("gain", "Gain", 0.0, 1.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::int("transpose", "Transpose", -24.0, 24.0, 0.0).unit("st"),
            ParamSpec::int("reverb", "Reverb rate", 0.0, 7.0, 0.0),
            ParamSpec::boolean("clean", "Clean (twice the chip's rate)", false),
            ParamSpec::enumeration("lfo_wave", "LFO wave", wobble::WAVES, 2),
            ParamSpec::int("lfo_speed", "LFO speed", 0.0, 99.0, 35.0),
            ParamSpec::int("lfo_delay", "LFO delay", 0.0, 99.0, 0.0),
            ParamSpec::boolean("lfo_sync", "LFO starts with the key", false),
            ParamSpec::int("lfo_pitch", "LFO to pitch", 0.0, 99.0, 0.0),
            ParamSpec::int("lfo_level", "LFO to level", 0.0, 99.0, 0.0),
            ParamSpec::int("lfo_pitch_sense", "Pitch sensitivity", 0.0, 7.0, 5.0),
            ParamSpec::int("lfo_level_sense", "Level sensitivity", 0.0, 3.0, 2.0),
            ParamSpec::float("lfo_wheel", "LFO wheel", 0.0, 1.0, 0.0)
                .modulated_by(PortId::ParamMod4),
            ParamSpec::int("wheel_pitch", "Wheel to pitch", 0.0, 99.0, 50.0),
            ParamSpec::int("wheel_level", "Wheel to level", 0.0, 99.0, 0.0),
        ](1, 99.0)(2, 70.0)(3, 0.0)(4, 0.0)[
            ParamSpec::boolean("converter", "Coarse like the chip and its converter", false),
            ParamSpec::float("pan", "Pan", -1.0, 1.0, 0.0),
            ParamSpec::int("key_low", "Lowest key", 0.0, 127.0, 0.0),
            ParamSpec::int("key_high", "Highest key", 0.0, 127.0, 127.0),
            ParamSpec::int("turns", "Takes turns with", 1.0, 8.0, 1.0),
            ParamSpec::int("turn", "Its turn", 1.0, 8.0, 1.0),
        ]),
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Fm4 {
            voice: Voice::new(),
            pitch: Pitch::new(ctx),
            tuning: 0.0,
            detune: [0.0; 3],
            transpose: 0.0,
            key: None,
            count: 0,
            keys: [0.0, 127.0],
            turns: [1, 1],
            pan: lane(PAN),
            gate: Gate::default(),
            feedback: lane(FEEDBACK),
            depth: lane(MOD_DEPTH),
            wheel: lane(WHEEL),
            time: lane(EG_TIME),
            width: lane(WIDTH),
            gain: lane(GAIN),
            taps: halfband(),
            halves: [Decimator::new(), Decimator::new()],
            resampler: Resampler::new(ctx.sample_rate),
            coarse: false,
            darken: [Darken::new(); 2],
            wide: false,
            blockers: [DcBlocker::new(6.0, ctx.sample_rate); 2],
            frame: 1.0 / ctx.sample_rate,
            quiet: usize::MAX,
            settle: (0.4 * ctx.sample_rate) as usize,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            ALGORITHM => self.voice.set_algorithm((value as usize).max(1) - 1),
            FEEDBACK => self.feedback.set(value),
            MOD_DEPTH => self.depth.set(value),
            MOD_SHIFT => self.voice.shift = value,
            EG_TIME => self.time.set(value),
            WIDTH => self.width.set(value),
            OCT..=CENTS => {
                self.detune[index - OCT] = value;
                self.tune();
            }
            TRANSPOSE => {
                self.transpose = value;
                self.tune();
            }
            GAIN => self.gain.set(value),
            REVERB => self.voice.set_reverb(value),
            CLEAN => {
                self.voice.set_inner(1 + (value != 0.0) as usize);
                self.halves = [Decimator::new(), Decimator::new()];
            }
            WHEEL => self.wheel.set(value),
            LFO_WAVE..=WHEEL_LEVEL => self.set_lfo(index, value),
            CONVERTER => {
                self.coarse = value != 0.0;
                self.voice.grain = if self.coarse {
                    Grain::CHIP
                } else {
                    Grain::FINE
                };
            }
            PAN => self.pan.set(value),
            KEY_LOW..=KEY_HIGH => self.keys[index - KEY_LOW] = value,
            TURNS..=TURN => self.turns[index - TURNS] = value as u32,
            _ if index >= FIRST_OP => {
                let (op, field) = ((index - FIRST_OP) / PER_OP, (index - FIRST_OP) % PER_OP);
                self.voice.set_op(op, field, value);
            }
            _ => {}
        }
    }

    fn runs_on(&self) -> bool {
        true
    }

    fn rest(&mut self, samples: usize) {
        self.voice.wobble.pass(samples as f32 * self.frame);
    }

    fn note(&mut self, note: &Note<'_>) {
        if let (Some(before), Some(key)) = (self.key, note.key) {
            // The note goes on with another key, whose levels it takes.
            if key != before && note.count == self.count {
                self.voice.carry(key.round() + self.transpose);
            }
        }
        (self.key, self.count) = (note.key, note.count);
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let [Some(left), Some(right)] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1])
        else {
            return;
        };
        let frames = frames.min(left.len()).min(right.len());
        let frames = self.pitch.fill(inputs, frames).len();
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        self.feedback.fill(inputs, frames);
        self.depth.fill(inputs, frames);
        self.wheel.fill(inputs, frames);
        self.time.fill(inputs, frames);
        self.width.fill(inputs, frames);
        let port = PortId::CombinedGate;

        let mut edge = self.gate.next(inputs, port, 0, frames);
        let mut at = 0;
        while at < frames {
            let hz = self.pitch.at(at);
            let note = 69.0 + 12.0 * log2(hz * (1.0 / 440.0)) - self.tuning;
            if let Some((_, turns)) = edge.filter(|(i, _)| *i == at) {
                match turns {
                    Edge::On => {
                        let key = self.key.unwrap_or(note - self.transpose).round();
                        if self.plays(key) {
                            let struck = key + self.transpose;
                            self.voice.note_on(kit::velocity(inputs, at), struck, note);
                            self.quiet = 0;
                        } else {
                            // The voice has another note now.
                            self.voice.note_off();
                        }
                    }
                    Edge::Off => self.voice.note_off(),
                }
                edge = self.gate.next(inputs, port, at + 1, frames);
            }
            if self.resampler.ready() == 0 {
                self.segment(&Controls {
                    hz,
                    note,
                    depth: self.depth.at(at),
                    feedback: self.feedback.at(at),
                    wheel: self.wheel.at(at),
                    time: self.time.at(at),
                    width: self.width.at(at),
                });
                // Of a host as slow as that a segment may not make a frame.
                if self.resampler.ready() == 0 {
                    continue;
                }
            }
            let end = edge.map_or(frames, |(i, _)| i);
            let n = self.resampler.ready().min(end - at);
            let (l, r) = (&mut left[at..at + n], &mut right[at..at + n]);
            at += n;

            let was = self.quiet;
            self.quiet = if self.voice.is_silent() {
                self.quiet.saturating_add(n)
            } else {
                0
            };
            if was > self.settle {
                self.resampler.skip(n);
                l.fill(0.0);
                r.fill(0.0);
                continue;
            }
            self.resampler.run(l, self.wide.then_some(&mut *r));
            for x in l.iter_mut() {
                *x = self.blockers[0].next(*x);
            }
            if self.wide {
                for x in r {
                    *x = self.blockers[1].next(*x);
                }
            } else {
                r.copy_from_slice(l);
            }
            if self.quiet > self.settle {
                self.clear();
            }
        }
        let (gain, pan) = (
            self.gain.fill(inputs, frames),
            self.pan.fill(inputs, frames),
        );
        for (((l, r), g), pan) in left.iter_mut().zip(right).zip(gain).zip(pan) {
            *l *= g * (1.0 - pan).min(1.0);
            *r *= g * (1.0 + pan).min(1.0);
        }
    }

    fn reset(&mut self) {
        self.voice.reset();
        self.gate.reset();
        self.clear();
        self.quiet = usize::MAX;
    }
}

const _: () = assert!(Fm4::SPEC.params.len() == TURN + 1 && INNER == 2 * SEGMENT);
