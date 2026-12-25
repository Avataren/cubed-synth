//! A drum with skins: a kick, a snare, a tom, a taiko.
//!
//! What one hears of it, all started by one blow:
//!
//! - The *heads* ([`heads::Heads`]): the lowest 24 modes of two skins with air between
//!   them. The stick or beater touches the skin for a while (`hardness`), and a soft or
//!   slow one for too long to wake the higher ones; where it hits says which modes move.
//!   A hard blow stretches the skin, so that it starts sharp (`bend`).
//! - The *slap*: the hundreds of modes above those, too many and too short to be tones: a
//!   broad band of noise.
//! - The *click* of the stick or beater on it, a few thousandths of a second long.
//! - The *wires* of a snare. They lie on the other head, are thrown off by the blow and
//!   come back when it swings to them: so they are loudest some 30 ms after it, buzz in
//!   step with the skin and go on when its tone is over. A soft blow wakes them nearly as
//!   well as a hard one.
//!
//! Velocity is force: harder is louder, touches for a shorter time and is brighter. Every
//! blow lands somewhere else by a little (`variation`), so no two sound the same.

mod heads;
#[cfg(test)]
mod tests;

use cubed_simd::f32x4;

use self::heads::{both, four, Blow, Build, Heads};
use super::kit::{self, exp2, sin_cycle, tanh, Edge, Gate, Lane, Pitch, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const BODY: usize = 1;
const PITCH: usize = 2;
const OTHER: usize = 3;
const AIR: usize = 4;
const UNEVEN: usize = 5;
const OVERTONES: usize = 6;
const POSITION: usize = 7;
const DECAY: usize = 8;
const DAMPING: usize = 9;
const PUNCH: usize = 10;
const BEND: usize = 11;
const BEND_TIME: usize = 12;
const HARDNESS: usize = 13;
const BRUSH: usize = 14;
const HEADS: usize = 15;
const SLAP: usize = 16;
const SLAP_COLOR: usize = 17;
const SLAP_DECAY: usize = 18;
const CLICK: usize = 19;
const CLICK_COLOR: usize = 20;
const CLICK_DECAY: usize = 21;
const WIRES: usize = 22;
const WIRES_COLOR: usize = 23;
const WIRES_DECAY: usize = 24;
const LOOSE: usize = 25;
const PLAY: usize = 26;
const DAMP_TIME: usize = 27;
const DRIVE: usize = 28;
const VELOCITY: usize = 29;
const VEL_TONE: usize = 30;
const VARIATION: usize = 31;
const KEYTRACK: usize = 32;
const WIDTH: usize = 33;
const DETUNE_OCT: usize = 34;
const DETUNE_SEMI: usize = 35;
const DETUNE_CENTS: usize = 36;
const GAIN: usize = 37;
const PARAMS: usize = 38;

/// Envelopes and coefficients are worked out this often, counted from the blow.
const TICK: usize = 16;
/// The parameters with a control input, in the order of [`Knobs`].
const LANES: [usize; 7] = [
    PITCH,
    DECAY,
    SLAP_COLOR,
    CLICK_COLOR,
    WIRES_COLOR,
    HARDNESS,
    GAIN,
];
/// An envelope is over here: -100 dB.
const SILENT: f32 = 1e-5;
/// The RMS of a layer at level 1 over its loudest 100 ms.
const LOUD: f32 = 0.3;
/// The most a noise may have: its peaks are three to four times that.
const LOUDEST_NOISE: f32 = 0.6;
/// What the drive leaves as loud as it was.
const AIM: f32 = 0.8;

pub struct Drum {
    lanes: [Lane; LANES.len()],
    pitch: Pitch,
    gate: Gate,
    core: Core,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl VoiceModule for Drum {
    const SPEC: NodeSpec = NodeSpec::module(
        "drum",
        "Drum",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Drum pitch"),
            modulated(PortId::ParamMod2, "Colour"),
            modulated(PortId::ParamMod3, "Decay"),
            modulated(PortId::ParamMod4, "Hardness"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("body", "Body", &["Two heads", "Kettle"], 0),
            ParamSpec::float("pitch", "Drum pitch", 20.0, 2_000.0, 180.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("other_head", "Other head", 0.5, 2.0, 1.25).unit("x"),
            ParamSpec::float("air", "Air between", 0.0, 1.0, 0.6),
            ParamSpec::float("uneven", "Uneven tuning", 0.0, 1.0, 0.4),
            ParamSpec::float("overtones", "Overtones", 0.0, 1.0, 0.7),
            ParamSpec::float("position", "Position", 0.0, 1.0, 0.3),
            ParamSpec::float("decay", "Decay", 0.02, 10.0, 0.6)
                .unit("s")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("damping", "Damping", 0.0, 1.0, 0.4),
            ParamSpec::float("punch", "Punch", 0.0, 1.0, 0.5),
            ParamSpec::float("bend", "Pitch fall", 0.0, 48.0, 1.5).unit("st"),
            ParamSpec::float("bend_time", "Fall time", 0.001, 1.0, 0.03)
                .unit("s")
                .log(),
            ParamSpec::float("hardness", "Hardness", 0.0, 1.0, 0.7).modulated_by(PortId::ParamMod4),
            ParamSpec::float("brush", "Brush", 0.0, 1.0, 0.0),
            ParamSpec::float("heads", "Heads", 0.0, 1.0, 1.0),
            ParamSpec::float("slap", "Slap", 0.0, 1.0, 0.3),
            ParamSpec::float("slap_color", "Slap colour", 100.0, 12_000.0, 1_500.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("slap_decay", "Slap decay", 0.002, 2.0, 0.08)
                .unit("s")
                .log(),
            ParamSpec::float("click", "Click", 0.0, 1.0, 0.3),
            ParamSpec::float("click_color", "Click colour", 300.0, 12_000.0, 3_500.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("click_decay", "Click decay", 0.001, 0.2, 0.02)
                .unit("s")
                .log(),
            ParamSpec::float("wires", "Wires", 0.0, 1.0, 0.5),
            ParamSpec::float("wires_color", "Wire colour", 300.0, 16_000.0, 4_000.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("wires_decay", "Wire decay", 0.01, 5.0, 0.3)
                .unit("s")
                .log(),
            ParamSpec::float("loose", "Loose wires", 0.0, 1.0, 0.4),
            ParamSpec::enumeration("play", "Play", &["One shot", "Damped"], 0),
            ParamSpec::float("damp_time", "Damping time", 0.01, 5.0, 0.3)
                .unit("s")
                .log(),
            ParamSpec::float("drive", "Drive", 0.0, 1.0, 0.1),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 1.0),
            ParamSpec::float("vel_tone", "Velocity to tone", 0.0, 1.0, 0.5),
            ParamSpec::float("variation", "Variation", 0.0, 1.0, 0.3),
            ParamSpec::float("keytrack", "Key tracking", 0.0, 1.0, 0.0),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.3),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Fine tune", -100.0, 100.0, 0.0).unit("ct"),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        Drum {
            lanes: LANES.map(|index| Lane::of(&Self::SPEC, index, ctx)),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            core: Core::new(ctx),
            left: vec![0.0; ctx.block_size],
            right: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        self.core.set[index] = value;
        if let Some(lane) = LANES.iter().position(|l| *l == index) {
            self.lanes[lane].set(value);
        }
        if matches!(index, DETUNE_OCT | DETUNE_SEMI | DETUNE_CENTS) {
            let set = &self.core.set;
            let semitones = 12.0 * set[DETUNE_OCT] + set[DETUNE_SEMI] + 0.01 * set[DETUNE_CENTS];
            self.pitch.tune(semitones);
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.left.len());
        let core = &mut self.core;
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        if !core.sounding {
            // Nobody hears a key come up, but it may go down again in this block.
            while let Some((i, Edge::Off)) = edge {
                edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
            }
            if edge.is_none() {
                super::silence(outputs, frames);
                return;
            }
            // What was set while it was silent is there at once.
            self.lanes.iter_mut().for_each(Lane::snap);
        }
        let hz = self.pitch.fill(inputs, frames);
        let note = match inputs.get(&PortId::GlobalFrequency) {
            Some([source, ..]) if !source.buffer.is_empty() => source.buffer,
            _ => &[440.0],
        };
        let knobs = Knobs {
            lane: self.lanes.each_mut().map(|lane| lane.fill(inputs, frames)),
            hz,
            note,
        };
        let left = &mut self.left[..frames];
        let right = &mut self.right[..frames];
        let mut at = 0;
        loop {
            let to = edge.map_or(frames, |(i, _)| i);
            core.run(&knobs, left, right, at, to);
            at = to;
            let Some((i, what)) = edge else { break };
            match what {
                Edge::On => core.hit(&knobs, i, kit::velocity(inputs, i)),
                Edge::Off => core.damped = core.set[PLAY] >= 0.5,
            }
            edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
        }
        core.flush();
        let gain = knobs.lane[6];
        for (port, side) in [
            (PortId::AudioOutput0, &left),
            (PortId::AudioOutput1, &right),
        ] {
            if let Some(out) = outputs.get_mut(&port) {
                for ((out, x), gain) in out.iter_mut().zip(side.iter()).zip(gain) {
                    *out = x * gain;
                }
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.silence();
    }
}

/// The block's control signals: the [`LANES`], the pitch with and without the node's
/// tuning and modulation.
struct Knobs<'a> {
    lane: [&'a [f32]; LANES.len()],
    hz: &'a [f32],
    note: &'a [f32],
}

/// The noise of the slap, of the click and of the wires (two bands): four band-passes, each
/// with noise and an envelope of its own, steeper above than below.
#[derive(Clone)]
struct Hiss {
    white: [u32; 4],
    s1: f32x4,
    s2: f32x4,
    /// A one-pole before them takes the highs, half an octave above the middle.
    dark: f32x4,
    darken: f32x4,
    /// The filters' coefficients (the trapezoidal state-variable filter).
    g: f32x4,
    d: f32x4,
    damping: f32x4,
    gain: f32x4,
    slope: f32x4,
    /// What the filters were last worked out for, and what brings each band to an RMS of 1.
    tuned: [f32; 4],
    level: [f32; 4],
}

/// How wide the bands are (1/Q): they overlap to one broad hump.
const BROAD: [f32; 4] = [1.5, 1.5, 1.7, 1.5];

impl Hiss {
    fn new(rng: &mut Rng) -> Hiss {
        let nothing = f32x4::splat(0.0);
        Hiss {
            white: std::array::from_fn(|_| rng.next_u32() | 1),
            s1: nothing,
            s2: nothing,
            dark: nothing,
            darken: nothing,
            g: nothing,
            d: nothing,
            damping: f32x4::from_array(BROAD),
            gain: nothing,
            slope: nothing,
            tuned: [0.0; 4],
            level: [0.0; 4],
        }
    }

    /// Tunes the four bands, and gives what brings each to an RMS of 1.
    fn aim(&mut self, hz: [f32; 4], rate: f32) -> [f32; 4] {
        if hz == self.tuned {
            return self.level;
        }
        self.tuned = hz;
        let mut level = [0.0; 4];
        let (mut g, mut d, mut darken) = ([0.0; 4], [0.0; 4], [0.0; 4]);
        for k in 0..4 {
            let hz = hz[k].max(20.0).min(0.42 * rate).min(18_000.0);
            let f = hz / rate;
            g[k] = sin_cycle(0.5 * f) / sin_cycle(0.5 * f + 0.25);
            d[k] = 1.0 / (1.0 + g[k] * (g[k] + BROAD[k]));
            // Uniform noise has a third of its square; the band passes what is under a
            // resonance this wide, up to the end.
            let part = std::f32::consts::PI * hz * BROAD[k] / rate;
            level[k] = (3.0 * (1.0 + part) / (0.41 * part)).sqrt();
            let w = std::f32::consts::TAU * 1.5 * f;
            darken[k] = w / (1.0 + w);
        }
        self.darken = f32x4::from_array(darken);
        (self.g, self.d) = (f32x4::from_array(g), f32x4::from_array(d));
        self.level = level;
        level
    }

    /// Whether there is any noise, now or in what comes next.
    fn sounds(&self) -> bool {
        four(self.gain * self.gain) + four(self.slope * self.slope) > 1e-14
    }

    /// Adds `n` frames: `press` is a gain for the wires.
    #[inline(always)]
    fn run(&mut self, mid: &mut [f32], side: &mut [f32], press: &[f32]) {
        let (g, d, damping) = (self.g, self.d, self.damping);
        let gd = g * d;
        let (mut s1, mut s2, mut gain) = (self.s1, self.s2, self.gain);
        let (mut white, mut dark, darken) = (self.white, self.dark, self.darken);
        // One band leans to the left, its neighbour to the right.
        let far = f32x4::from_array([0.5, -0.5, 0.8, -0.8]);
        for ((mid, side), press) in mid.iter_mut().zip(side).zip(press) {
            let mut x = [0.0f32; 4];
            for k in 0..4 {
                white[k] ^= white[k] << 13;
            }
            for k in 0..4 {
                white[k] ^= white[k] >> 17;
            }
            for k in 0..4 {
                white[k] ^= white[k] << 5;
            }
            for k in 0..4 {
                x[k] = white[k] as i32 as f32;
            }
            gain += self.slope;
            let on = gain * f32x4::from_array([1.0, 1.0, *press, *press]);
            let x = f32x4::from_array(x) * f32x4::splat(1.0 / 2_147_483_648.0) * on;
            dark += darken * (x - dark);
            let band = (dark - s2) * gd + s1 * d;
            let low = s2 + g * band;
            s1 = band + band - s1;
            s2 = low + low - s2;
            let y = band * damping;
            let (m, s) = both(y, y * far);
            *mid += m;
            *side += s;
        }
        (self.s1, self.s2, self.gain) = (s1, s2, gain);
        (self.white, self.dark) = (white, dark);
    }

    fn silence(&mut self) {
        let nothing = f32x4::splat(0.0);
        (self.s1, self.s2, self.dark) = (nothing, nothing, nothing);
        (self.gain, self.slope) = (nothing, nothing);
    }

    fn flush(&mut self) {
        kit::flush(self.s1.as_mut_array());
        kit::flush(self.s2.as_mut_array());
        kit::flush(self.dark.as_mut_array());
    }
}

struct Core {
    rate: f32,
    rng: Rng,
    set: [f32; PARAMS],
    sounding: bool,
    /// A hand lies on it.
    damped: bool,
    /// Frames until the next tick.
    left: usize,

    note: f32,
    octaves: f32,
    /// What chance does to the pitch, and the pitch fall in octaves.
    tune: f32,
    fall: f32,
    /// What the velocity and chance do to the colours.
    tint: f32,

    heads: Heads,
    /// The motion of the heads for a blow of force 1.
    full: f32,
    hiss: Hiss,
    /// The envelopes of the slap and the click.
    slap: [f32; 2],
    /// Seconds a brush takes, and since the blow.
    sweep: f32,
    age: f32,
    /// The wires' motion, and what the velocity leaves of their noise.
    wires: f32,
    shy: f32,
    /// How hard the whole is driven, by the setting.
    driven: f32,
}

/// What an envelope that falls 60 dB in `seconds` keeps after a tick.
fn keep(seconds: f32, rate: f32) -> f32 {
    exp2(-9.965_784 * TICK as f32 / (seconds * rate))
}

/// The share of its first power a sound that falls 60 dB in `seconds` has over 100 ms.
fn first_tenth(seconds: f32) -> f32 {
    let x = seconds.max(1e-3) * (10.0 / 13.815_51);
    x * (1.0 - exp2(-std::f32::consts::LOG2_E / x))
}

impl Core {
    fn new(ctx: &Context) -> Core {
        let mut rng = Rng::new(ctx.seed);
        Core {
            rate: ctx.sample_rate,
            set: std::array::from_fn(|i| Drum::SPEC.params[i].default as f32),
            sounding: false,
            damped: false,
            left: 0,
            note: 220.0,
            octaves: 0.0,
            tune: 1.0,
            fall: 0.0,
            tint: 1.0,
            heads: Heads::new(ctx.sample_rate),
            full: 1.0,
            hiss: Hiss::new(&mut rng),
            slap: [0.0; 2],
            sweep: 0.0,
            age: 0.0,
            wires: 0.0,
            shy: 1.0,
            driven: 1.0,
            rng,
        }
    }

    fn silence(&mut self) {
        self.sounding = false;
        self.left = 0;
        self.heads.silence();
        self.hiss.silence();
        self.slap = [0.0; 2];
        self.wires = 0.0;
        self.fall = 0.0;
    }

    fn flush(&mut self) {
        self.heads.flush();
        self.hiss.flush();
    }

    /// The drum's pitch by the one its settings give, at frame `i`.
    fn pitch(&mut self, knobs: &Knobs, i: usize) -> f32 {
        let note = knobs.note[i.min(knobs.note.len() - 1)];
        let note = note.max(1.0).min(20_000.0);
        if note != self.note {
            self.note = note;
            self.octaves = (note / 220.0).log2();
        }
        knobs.hz[i] / note * exp2(self.set[KEYTRACK] * self.octaves) * self.tune
    }

    /// The blow, at frame `i`. What still rings goes on ringing.
    fn hit(&mut self, knobs: &Knobs, i: usize, velocity: f32) {
        let set = self.set;
        let soft = set[VEL_TONE] * (1.0 - velocity);
        let vary = set[VARIATION];
        let mut chance = |amount: f32| amount * vary * self.rng.bipolar();
        // Half the velocity is 10 dB less.
        let mut force = exp2(1.7 * set[VELOCITY] * velocity.max(1e-3).log2());
        force *= 1.0 + chance(0.25);
        self.tune = exp2(chance(0.012));
        self.tint = exp2(chance(0.25) - 1.3 * soft);
        let place = (set[POSITION] + chance(0.4)).abs();
        // (A timpanist hits the same spot: the high modes have many lines to miss.)
        let kettle = set[BODY] >= 0.5;
        let angle = (0.06 + chance(0.12)) * if kettle { 0.35 } else { 1.0 };
        // From a felt mallet's 9 ms to the tip of a stick's quarter of one.
        let touch = |hardness: f32| 0.009 * exp2(-5.2 * hardness);
        let usual = touch(set[HARDNESS]);
        let contact = touch(knobs.lane[5][i]) * exp2(1.4 * soft + chance(0.5));
        let rubbed = 0.02 * set[BRUSH] * exp2(chance(1.0));
        let slap = exp2(-soft + chance(0.3));
        let click = exp2(-2.2 * soft + chance(0.3));
        let turned = exp2(chance(0.3));
        let seed = self.rng.next_u32();
        let pitch = self.pitch(knobs, i);
        let hz = knobs.lane[0][i] * pitch;
        // (No mallet lies on so long that it stops the note itself.)
        let longest = 1.5 / hz.max(1.0);
        let contact = contact.min(longest) + rubbed;
        let usual = usual.min(longest) + 0.02 * set[BRUSH];

        let build = Build {
            kettle,
            other: set[OTHER],
            air: set[AIR],
            uneven: set[UNEVEN],
            overtones: set[OVERTONES],
            damping: set[DAMPING],
            punch: set[PUNCH],
        };
        let blow = Blow {
            place,
            angle: angle * turned,
            contact,
            rough: set[BRUSH],
            force,
            seed,
        };
        let level = LOUD * set[HEADS];
        let usual = (set[POSITION], usual);
        self.heads
            .strike(build, hz, knobs.lane[1][i], level, usual, &blow);
        self.full = 1.6 * level.max(0.05);
        self.fall = set[BEND] / 12.0 * exp2(-1.5 * soft) * force.min(1.0).sqrt();
        self.sweep = 0.02 * set[BRUSH];
        self.age = 0.0;
        self.slap = [force * slap, force * click];
        self.shy = exp2(-0.6 * soft);
        self.driven = 1.0 - 0.8 * soft;
        self.left = 0;
        self.damped = false;
        self.sounding = true;
    }

    /// Renders frames `at..to`.
    fn run(
        &mut self,
        knobs: &Knobs,
        left: &mut [f32],
        right: &mut [f32],
        mut at: usize,
        to: usize,
    ) {
        while at < to {
            if !self.sounding {
                left[at..to].fill(0.0);
                right[at..to].fill(0.0);
                return;
            }
            if self.left == 0 {
                self.tick(knobs, at);
                self.left = TICK;
            }
            let n = self.left.min(to - at);
            self.segment(&mut left[at..at + n], &mut right[at..at + n]);
            self.left -= n;
            at += n;
        }
    }

    /// Works out the next [`TICK`] frames' gains and coefficients.
    fn tick(&mut self, knobs: &Knobs, i: usize) {
        let set = self.set;
        let rate = self.rate;
        let tick = TICK as f32 / rate;
        let pitch = self.pitch(knobs, i);
        let knob = |lane: usize| knobs.lane[lane][i];

        let mut hz = knob(0) * pitch;
        if self.fall > 1e-4 {
            hz *= exp2(self.fall);
            self.fall *= exp2(-std::f32::consts::LOG2_E * tick / set[BEND_TIME]);
        }
        let mute = if self.damped { set[DAMP_TIME] } else { 1e3 };
        if self.heads.sounds() {
            self.heads.tune(hz, knob(1).min(mute));
        }

        // The wires are thrown off by the heads' motion and fall back; loose ones take
        // their time.
        let motion = (self.heads.motion / self.full).min(4.0);
        let drive = if motion > SILENT {
            exp2(0.85 * motion.log2())
        } else {
            0.0
        };
        let back = 0.001 + 0.02 * set[LOOSE] * set[LOOSE];
        self.wires *= keep(set[WIRES_DECAY].min(mute), rate);
        if drive > self.wires {
            self.wires += (drive - self.wires) * (tick / back).min(1.0);
        }

        let falling = [set[SLAP_DECAY].min(mute), set[CLICK_DECAY]];
        self.age += tick;
        let risen = if self.sweep > 0.0 {
            (self.age / self.sweep).min(1.0)
        } else {
            1.0
        };
        let falls = risen >= 1.0;
        for (env, seconds) in self.slap.iter_mut().zip(falling) {
            if falls {
                *env *= keep(seconds, rate);
            }
        }
        let [slap, click, wires] = [knob(2), knob(3), knob(4)].map(|hz| hz * self.tint);
        let bands = [slap, click, 0.55 * wires, 1.7 * wires];
        let level = self.hiss.aim(bands, rate);
        let norm = |seconds: f32| (LOUD / first_tenth(seconds).sqrt()).min(LOUDEST_NOISE);
        let wired = set[WIRES] * norm(set[WIRES_DECAY]) * self.wires * self.shy;
        let mut gain = [
            set[SLAP] * norm(falling[0]) * risen * self.slap[0] * level[0],
            set[CLICK] * norm(falling[1]) * risen * self.slap[1] * level[1],
            0.75 * wired * level[2],
            0.65 * wired * level[3],
        ];
        for gain in &mut gain {
            if *gain < SILENT {
                *gain = 0.0;
            }
        }
        self.hiss.slope =
            (f32x4::from_array(gain) - self.hiss.gain) * f32x4::splat(1.0 / TICK as f32);

        self.sounding = self.heads.sounds()
            || (set[WIRES] > 0.0 && self.wires > SILENT)
            || (set[SLAP] > 0.0 && self.slap[0] > SILENT)
            || (set[CLICK] > 0.0 && self.slap[1] > SILENT);
    }

    fn segment(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len();
        let (mut mid, mut side, mut wave) = ([0.0f32; TICK], [0.0f32; TICK], [0.0f32; TICK]);
        let (mid, side, wave) = (&mut mid[..n], &mut side[..n], &mut wave[..n]);
        // The skin meets the wires once a swing.
        let per = 1.0 / self.heads.motion.max(0.02 * self.full);
        self.heads.run(mid, side, wave);
        if self.hiss.sounds() {
            let buzz = 0.15 + 0.5 * self.set[LOOSE];
            for w in wave.iter_mut() {
                let out = (*w * per).max(0.0).min(1.5);
                *w = 1.0 + buzz * (2.6 * out - 0.8);
            }
            self.hiss.run(mid, side, wave);
        }

        let width = self.set[WIDTH];
        for i in 0..n {
            left[i] = mid[i] + width * side[i];
            right[i] = mid[i] - width * side[i];
        }
        let drive = self.set[DRIVE] * self.driven;
        if drive > 1e-4 {
            // How hard it is pushed, and the level after that.
            let push = 9.0 * drive * drive + 1e-3;
            let after = AIM / (tanh(push * AIM) * (1.0 + 0.8 * drive));
            for side in [&mut *left, &mut *right] {
                for x in side.iter_mut() {
                    *x = tanh(*x * push) * after;
                }
            }
        }
        for side in [left, right] {
            for x in side {
                *x = hold_peaks(*x);
            }
        }
    }
}

/// Up to 1 as it is, then bending over to 1.5: layers that peak together do not get
/// louder than that.
#[inline(always)]
fn hold_peaks(x: f32) -> f32 {
    let size = x.abs();
    let over = (size - 1.0).max(0.0);
    let held = size.min(1.0) + 0.5 * over / (0.5 + over);
    held.copysign(x)
}
