//! The sixteen sounds of the Roland TR-808, a drum machine of 1980, each as the circuit that
//! made it.
//!
//! The machine has no recordings in it: a trigger pulse of a millisecond strikes resonators,
//! opens transistors for noise or for six square waves, and what the ear knows as its sound
//! is what these few parts do to each other. So the parts are what is worked out here, in
//! volts, ohms and farads, from the values in Roland's service notes (1st edition, 15 June
//! 1981): [`net`] turns a piece of the schematic into a filter, [`parts`] has the pulse, the
//! transistors and the noise. The accent is what it is there, the height of the pulse (4 to
//! 14 volts): it makes a hit louder, and also longer, brighter or higher where the circuit
//! does so. The upper half of the velocities is that range.
//!
//! The knobs of the machine are `tone`, `decay`, `snappy` and `tune`. In the middle they do what
//! the machine's do there, and where the machine has no such knob the middle is what it is
//! wired to.

mod bass;
mod claps;
mod cymbal;
mod metal;
mod net;
mod parts;
mod rim;
mod snare;
mod tee;
#[cfg(test)]
mod tests;
mod toms;

use self::bass::Bass;
use self::claps::{Clap, Maracas};
use self::cymbal::Cymbal;
use self::metal::{Cowbell, Hat};
use self::rim::Rim;
use self::snare::Snare;
use self::toms::Tom;
use super::kit::{self, exp2, tanh, Edge, Gate, Lane, Oversample2, Pitch, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const INSTRUMENT: usize = 1;
const TUNE: usize = 2;
const TONE: usize = 3;
const DECAY: usize = 4;
const SNAPPY: usize = 5;
const BEND: usize = 6;
const VALUES: usize = 7;
const MACHINE: usize = 8;
const PLAY: usize = 9;
const DAMP_TIME: usize = 10;
const DRIVE: usize = 11;
const VELOCITY: usize = 12;
const KEYTRACK: usize = 13;
const DETUNE_OCT: usize = 14;
const DETUNE_SEMI: usize = 15;
const DETUNE_CENTS: usize = 16;
const GAIN: usize = 17;
const PARAMS: usize = 18;

/// The parameters with a control input, in the order of the lanes.
const LANES: [usize; 5] = [TUNE, TONE, DECAY, SNAPPY, GAIN];
/// The circuits' envelopes are looked after this often, in samples of their own rate.
const TICK: usize = 16;
/// Turned knobs reach the circuits this often, in ticks: each time a few matrices are solved.
const TURN: usize = 4;
/// The trigger's height in volts, the most and the least the machine has.
const ACCENT: f32 = 14.0;
const PLAIN: f32 = 4.0;
/// How hard a stroke is, of 1, that the machine has without an accent. Softer ones it does not
/// have: they are that one, turned down by this power of how much softer they are.
const MIDDLE: f32 = 64.0 / 127.0;
const SOFTER: f32 = 1.5;
/// The hardest bass drum has a peak near 0.8 at the usual gain.
const SCALE: f32 = 0.25;

/// A peak this high the drive leaves where it was.
const LOUD: f32 = 0.7;

/// What the sixteen are called, in the order of the setting, and the resistor in kilohms by which
/// each reaches the machine's mixer (multi-out board).
const INSTRUMENTS: [&str; 16] = [
    "Bass drum",
    "Snare drum",
    "Low tom",
    "Mid tom",
    "High tom",
    "Low conga",
    "Mid conga",
    "High conga",
    "Rim shot",
    "Claves",
    "Hand clap",
    "Maracas",
    "Cowbell",
    "Cymbal",
    "Open hat",
    "Closed hat",
];
const MIXED: [f32; 16] = [
    22.0, 33.0, 33.0, 33.0, 33.0, 33.0, 33.0, 33.0, 33.0, 33.0, 33.0, 33.0, 47.0, 47.0, 56.0, 47.0,
];

/// Where the tone knob of an instrument that has none on the machine divides it in two, what lies
/// below and what lies above, in hertz, and where its loudest part is, which the knob leaves as
/// loud as it is. (0: it has a knob of its own.)
const SPLIT: [(f32, f32); 16] = [
    (0.0, 0.0),
    (0.0, 0.0),
    (350.0, 90.0),
    (500.0, 135.0),
    (700.0, 185.0),
    (700.0, 185.0),
    (900.0, 280.0),
    (1_300.0, 400.0),
    (1_700.0, 1_700.0),
    (2_500.0, 2_500.0),
    (1_500.0, 1_700.0),
    (8_000.0, 6_500.0),
    (1_500.0, 1_000.0),
    (0.0, 0.0),
    (8_000.0, 6_500.0),
    (8_000.0, 6_500.0),
];

/// What the knobs make of a circuit.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Settings {
    /// The pitch, times what it is in the machine.
    tune: f32,
    tone: f32,
    /// The decay knob, 0 to 1, for the circuits that have one, and for the others what
    /// becomes of their times.
    knob: f32,
    decay: f32,
    noise: f32,
    bend: f32,
    early: bool,
    machine: u32,
}

impl Settings {
    /// What part number `n` of this machine is, times what is printed on it. The first
    /// machine is the schematic's; in the others the capacitors are up to a tenth off, as
    /// those of the time are, and always the same ones.
    fn part(&self, n: u32) -> f64 {
        if self.machine == 0 {
            return 1.0;
        }
        let mut rng = Rng::new((u64::from(self.machine) << 32) | u64::from(n));
        1.0 + 0.05 * f64::from(rng.bipolar() + rng.bipolar())
    }
}

/// One of the sixteen circuits.
#[allow(clippy::large_enum_variant)] // It is made anew in the audio thread, where a box may not be.
enum Circuit {
    Bass(Bass),
    Snare(Snare),
    Tom(Tom),
    Rim(Rim),
    Clap(Clap),
    Maracas(Maracas),
    Cowbell(Cowbell),
    Cymbal(Cymbal),
    Hat(Hat),
}

/// Does the same with whichever circuit it is.
macro_rules! each {
    ($circuit:expr, $x:ident => $what:expr) => {
        match $circuit {
            Circuit::Bass($x) => $what,
            Circuit::Snare($x) => $what,
            Circuit::Tom($x) => $what,
            Circuit::Rim($x) => $what,
            Circuit::Clap($x) => $what,
            Circuit::Maracas($x) => $what,
            Circuit::Cowbell($x) => $what,
            Circuit::Cymbal($x) => $what,
            Circuit::Hat($x) => $what,
        }
    };
}

impl Circuit {
    /// Whether it is one of those made of the square waves: they run at twice the rate.
    fn is_metal(which: usize) -> bool {
        which >= 12
    }

    fn new(which: usize, rate: f32, seed: u64) -> Circuit {
        match which {
            0 => Circuit::Bass(Bass::new(rate)),
            1 => Circuit::Snare(Snare::new(rate, seed)),
            2..=7 => Circuit::Tom(Tom::new(rate, seed, which - 2)),
            8 => Circuit::Rim(Rim::new(rate, false)),
            9 => Circuit::Rim(Rim::new(rate, true)),
            10 => Circuit::Clap(Clap::new(rate, seed)),
            11 => Circuit::Maracas(Maracas::new(rate, seed)),
            12 => Circuit::Cowbell(Cowbell::new(rate, seed)),
            13 => Circuit::Cymbal(Cymbal::new(rate, seed)),
            14 => Circuit::Hat(Hat::new(rate, seed, true)),
            _ => Circuit::Hat(Hat::new(rate, seed, false)),
        }
    }

    /// Strikes it: `volts` high is the trigger. A stroke `soft`er than the machine's softest fills
    /// the metal's envelopes only so far. (The others are turned down outside.)
    fn hit(&mut self, volts: f32, soft: f32) {
        match self {
            Circuit::Bass(x) => x.hit(volts),
            Circuit::Snare(x) => x.hit(volts),
            Circuit::Tom(x) => x.hit(volts),
            Circuit::Rim(x) => x.hit(volts),
            Circuit::Clap(x) => x.hit(volts),
            Circuit::Maracas(x) => x.hit(volts),
            Circuit::Cowbell(x) => x.hit(volts, soft),
            Circuit::Cymbal(x) => x.hit(volts, soft),
            Circuit::Hat(x) => x.hit(volts, soft),
        }
    }

    /// How much of the last stroke is left in the envelope of one that is all noise, of 1: the
    /// next one does not turn that down.
    fn left(&self) -> f32 {
        match self {
            Circuit::Clap(x) => x.left(),
            Circuit::Maracas(x) => x.left(),
            _ => 0.0,
        }
    }

    /// Makes what still rings in a resonator `by` times as loud.
    fn turn_down(&mut self, by: f32) {
        match self {
            Circuit::Bass(x) => x.turn_down(by),
            Circuit::Snare(x) => x.turn_down(by),
            Circuit::Tom(x) => x.turn_down(by),
            Circuit::Rim(x) => x.turn_down(by),
            _ => {}
        }
    }

    /// Whether the decay setting is a knob of the machine.
    fn has_decay(which: usize) -> bool {
        matches!(which, 0 | 13 | 14)
    }

    fn has_tone(which: usize) -> bool {
        matches!(which, 0 | 1 | 13)
    }
}

pub struct Tr808 {
    lanes: [Lane; LANES.len()],
    pitch: Pitch,
    gate: Gate,
    core: Core,
    out: Vec<f32>,
}

impl VoiceModule for Tr808 {
    const SPEC: NodeSpec = NodeSpec::module(
        "tr808",
        "TR-808 Drum",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::ParamMod1, "Tuning"),
            modulated(PortId::ParamMod2, "Tone"),
            modulated(PortId::ParamMod3, "Decay"),
            modulated(PortId::ParamMod4, "Snappy"),
        ],
        &[audio_out(PortId::AudioOutput0, "Audio")],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("instrument", "Instrument", &INSTRUMENTS, 0),
            ParamSpec::float("tune", "Tuning", -24.0, 24.0, 0.0)
                .unit("st")
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("tone", "Tone", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod2),
            ParamSpec::float("decay", "Decay", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod3),
            ParamSpec::float("snappy", "Snappy", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod4),
            ParamSpec::float("bend", "Pitch fall", 0.0, 2.0, 1.0).unit("x"),
            ParamSpec::enumeration("values", "Built", &["Later", "First lots"], 0),
            ParamSpec::int("machine", "Machine", 0.0, 99.0, 0.0),
            ParamSpec::enumeration("play", "Play", &["One shot", "Damped"], 0),
            ParamSpec::float("damp_time", "Damping time", 0.005, 5.0, 0.05)
                .unit("s")
                .log(),
            ParamSpec::float("drive", "Drive", 0.0, 1.0, 0.0),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 1.0),
            ParamSpec::float("keytrack", "Key tracking", 0.0, 1.0, 0.0),
            ParamSpec::int("detune_oct", "Octave", -5.0, 5.0, 0.0),
            ParamSpec::int("detune_semi", "Semitones", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("detune_cents", "Fine tune", -100.0, 100.0, 0.0).unit("ct"),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        Tr808 {
            lanes: LANES.map(|index| Lane::of(&Self::SPEC, index, ctx)),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            core: Core::new(ctx),
            out: vec![0.0; ctx.block_size],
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
        let frames = frames.min(self.out.len());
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
        let out = &mut self.out[..frames];
        let mut at = 0;
        loop {
            let to = edge.map_or(frames, |(i, _)| i);
            core.run(&knobs, out, at, to);
            at = to;
            let Some((i, what)) = edge else { break };
            match what {
                Edge::On => core.hit(&knobs, i, kit::velocity(inputs, i)),
                Edge::Off => core.damped = core.set[PLAY] >= 0.5,
            }
            edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
        }
        core.halves.flush();
        core.driver.flush();
        if let Some(to) = outputs.get_mut(&PortId::AudioOutput0) {
            for ((to, x), gain) in to.iter_mut().zip(out.iter()).zip(knobs.lane[4]) {
                *to = x * gain;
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

struct Core {
    /// The rate outside.
    rate: f32,
    set: [f32; PARAMS],
    rng: Rng,
    circuit: Circuit,
    which: usize,
    /// The circuit runs at twice the rate, and this brings it down.
    doubled: bool,
    halves: Oversample2,
    driver: Oversample2,
    /// What the circuit was last built for.
    built: Option<Settings>,
    sounding: bool,
    /// A hand lies on it, and what it has left of the sound.
    damped: bool,
    fade: f32,
    fading: f32,
    /// Frames until the next tick, and ticks until the knobs are looked at.
    left: usize,
    turn: usize,
    /// The note, and its octaves over the A below middle C.
    note: f32,
    octaves: f32,
    /// Volts to the outside, for this instrument and this hit.
    level: f32,
    /// The colour of an instrument without a tone knob: what lies below its [`SPLIT`], and how
    /// much there is of that and of what lies above.
    dark: f32,
    darken: f32,
    shades: [f32; 2],
}

impl Core {
    fn new(ctx: &Context) -> Core {
        let mut rng = Rng::new(ctx.seed);
        let seed = u64::from(rng.next_u32());
        Core {
            rate: ctx.sample_rate,
            set: std::array::from_fn(|i| Tr808::SPEC.params[i].default as f32),
            circuit: Circuit::new(0, ctx.sample_rate, seed),
            rng,
            which: 0,
            doubled: false,
            halves: Oversample2::new(),
            driver: Oversample2::new(),
            built: None,
            sounding: false,
            damped: false,
            fade: 1.0,
            fading: 1.0,
            left: 0,
            turn: 0,
            note: 220.0,
            octaves: 0.0,
            level: 0.0,
            dark: 0.0,
            darken: 0.0,
            shades: [1.0; 2],
        }
    }

    /// The circuit as it is before the first hit.
    fn fresh(&mut self) {
        let which = (self.set[INSTRUMENT] as usize).min(INSTRUMENTS.len() - 1);
        self.which = which;
        (self.darken, self.shades) = (0.0, [1.0; 2]);
        self.doubled = Circuit::is_metal(which) && self.rate < 80_000.0;
        let rate = self.rate * if self.doubled { 2.0 } else { 1.0 };
        let seed = u64::from(self.rng.next_u32());
        self.circuit = Circuit::new(which, rate, seed);
        self.built = None;
    }

    fn silence(&mut self) {
        self.sounding = false;
        self.damped = false;
        self.left = 0;
        self.dark = 0.0;
        self.halves.reset();
        self.driver.reset();
        self.fresh();
    }

    /// Turns the knobs of the circuit to where they are at frame `i`.
    fn turn(&mut self, knobs: &Knobs, i: usize) {
        let note = knobs.note[i.min(knobs.note.len() - 1)];
        let note = note.max(1.0).min(20_000.0);
        if note != self.note {
            self.note = note;
            self.octaves = (note / 220.0).log2();
        }
        let tune = knobs.lane[0][i] / 12.0 + self.set[KEYTRACK] * self.octaves;
        let [tone, knob, noise] = [1, 2, 3].map(|lane| knobs.lane[lane][i]);
        let own = Circuit::has_decay(self.which);
        let settings = Settings {
            // (The bass drum is the one that may have to play a tune in any octave.)
            tune: (knobs.hz[i] / note * exp2(tune))
                .max(0.1)
                .min(if self.which == 0 { 64.0 } else { 16.0 }),
            tone: if Circuit::has_tone(self.which) {
                tone
            } else {
                0.5
            },
            knob,
            decay: if own { 1.0 } else { exp2(4.0 * knob - 2.0) },
            noise,
            bend: self.set[BEND],
            early: self.set[VALUES] >= 0.5,
            machine: self.set[MACHINE] as u32,
        };
        if self.built != Some(settings) {
            self.built = Some(settings);
            each!(&mut self.circuit, x => x.set(&settings));
        }
        let (split, loudest) = SPLIT[self.which];
        if split > 0.0 {
            self.darken = kit::one_pole((split * settings.tune).min(0.3 * self.rate), self.rate);
            // 9 dB up on the one side and down on the other, and the two together as loud as before
            // where it is loudest.
            let up = exp2(3.0 * tone - 1.5);
            let (high, low) = (up * up, 1.0 / (up * up));
            let at = (loudest / split) * (loudest / split);
            let loud = ((low + high * at) / (1.0 + at)).sqrt();
            self.shades = [1.0 / (up * loud), up / loud];
        }
    }

    /// The hit, at frame `i`. What still rings goes on ringing.
    fn hit(&mut self, knobs: &Knobs, i: usize, velocity: f32) {
        let which = (self.set[INSTRUMENT] as usize).min(INSTRUMENTS.len() - 1);
        if which != self.which || self.damped {
            self.fresh();
        }
        self.turn(knobs, i);
        let force = 1.0 - self.set[VELOCITY] * (1.0 - velocity.max(0.0).min(1.0));
        let accent = ((force - MIDDLE) / (1.0 - MIDDLE)).max(0.0);
        let soft = (force / MIDDLE).min(1.0).powf(SOFTER).max(1e-3);
        let level = SCALE * MIXED[0] / MIXED[which];
        let level = level * if Circuit::is_metal(which) { 1.0 } else { soft };
        self.level = if self.sounding {
            // What still rings stays as loud as it is.
            let level = level.max(self.level * self.circuit.left());
            self.circuit.turn_down((self.level / level).min(8.0));
            level
        } else {
            level
        };
        self.circuit.hit(PLAIN + (ACCENT - PLAIN) * accent, soft);
        self.sounding = true;
        self.damped = false;
        self.fade = 1.0;
        (self.left, self.turn) = (0, TURN);
    }

    /// Renders frames `at..to`.
    fn run(&mut self, knobs: &Knobs, out: &mut [f32], mut at: usize, to: usize) {
        let tick = if self.doubled { TICK / 2 } else { TICK };
        while at < to {
            if self.left == 0 && self.sounding {
                self.tick(knobs, at);
                self.left = tick;
            }
            if !self.sounding {
                out[at..to].fill(0.0);
                return;
            }
            let n = self.left.min(to - at);
            self.segment(&mut out[at..at + n]);
            self.left -= n;
            at += n;
        }
    }

    fn tick(&mut self, knobs: &Knobs, i: usize) {
        if self.turn == 0 {
            self.turn(knobs, i);
            self.turn = TURN;
        }
        self.turn -= 1;
        self.fading = if self.damped {
            exp2(-9.965_784 / (self.set[DAMP_TIME] * self.rate))
        } else {
            1.0
        };
        kit::flush(std::slice::from_mut(&mut self.dark));
        if !each!(&mut self.circuit, x => x.tick()) || self.fade < 1e-4 {
            self.silence();
        }
    }

    fn segment(&mut self, out: &mut [f32]) {
        if self.doubled {
            let halves = &mut self.halves;
            each!(&mut self.circuit, x => for out in out.iter_mut() {
                let pair = [x.next(), x.next()];
                *out = halves.down(pair);
            });
        } else {
            each!(&mut self.circuit, x => for out in out.iter_mut() {
                *out = x.next();
            });
        }
        let drive = self.set[DRIVE];
        let hard = 32.0 * drive * drive;
        let soft = LOUD / tanh(LOUD * hard).max(1e-9);
        for out in out.iter_mut() {
            let mut x = *out * self.level;
            self.dark += (x - self.dark) * self.darken;
            x = self.dark * self.shades[0] + (x - self.dark) * self.shades[1];
            if drive > 0.01 {
                x = self.driver.run(x, |x| tanh(x * hard) * soft);
            }
            self.fade *= self.fading;
            *out = x * self.fade;
        }
    }
}
