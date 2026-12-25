//! Things of metal that are struck: hi-hats, rides, crashes, cowbells, triangles, jingles.
//!
//! What tells a cymbal from filtered noise is that its spectrum stands still: hundreds of
//! fine lines, no two of them in tune, that are the same at every stroke and die one by
//! one, the high ones first. [`plate`] has them, all of them, at a price a drum can pay;
//! [`models`] says for each kind where they lie, how strong they are and how long they
//! ring. A bell is the same with few of them.
//!
//! A stroke is a blow of a millisecond. A hard one bends the plate, and what it bends
//! spills energy into the highs, which are therefore a little late (`bloom`). Two plates
//! that touch, as in a hi-hat, go on hitting each other for as long as the stroke has them
//! moving (`sizzle`, `hold`). A ride answers the tip of a stick with a `ping`: half of its
//! modes give away at once what the others keep. The stick is heard by itself, too
//! (`stick`). `strike` is where it lands, from the bell to the edge.
//!
//! What a hard stroke gives a plate, the plate cannot keep: much of it is gone within a
//! twentieth of a second, and only then the ringing begins that one takes for the sound of
//! the cymbal. That outburst is the `punch`. Without it a crash is brushed, not hit.
//!
//! With a `swell` what rings grows instead, for so long, and then dies: a stroke played
//! backwards, or, over in 30 ms, a foot that brings two plates together.
//!
//! Velocity is force: a soft stroke is darker and shorter. No two are alike: each moves
//! every mode by another amount, as a stick that lands an inch away does.

mod models;
mod plate;
#[cfg(test)]
mod tests;

use std::f32::consts::LOG2_E;

use self::models::{Modes, Octaves, Piece, KINDS};
use self::plate::{Drive, Plate, BANDS, MODES, SLOWEST, TICK};
use super::kit::{self, exp2, sin_cycle, Edge, Gate, Lane, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const KIND: usize = 1;
const SIZE: usize = 2;
const KEYTRACK: usize = 3;
const STRIKE: usize = 4;
const DECAY: usize = 5;
const DAMPING: usize = 6;
const BRIGHTNESS: usize = 7;
const PING: usize = 8;
const BLOOM: usize = 9;
const PUNCH: usize = 10;
const SWELL: usize = 11;
const SIZZLE: usize = 12;
const HOLD: usize = 13;
const GRAIN: usize = 14;
const STICK: usize = 15;
const STICK_COLOR: usize = 16;
const PLAY: usize = 17;
const DAMP_TIME: usize = 18;
const VELOCITY: usize = 19;
const VEL_TONE: usize = 20;
const VARIATION: usize = 21;
const WIDTH: usize = 22;
const GAIN: usize = 23;
const PARAMS: usize = 24;

const DAMPED: f32 = 1.0;
/// The RMS of a full stroke at its loudest.
const LOUD: f32 = 0.3;
/// The stick's own sound is over after this, in seconds to -60 dB.
const STICK_RING: f32 = 0.012;

/// How much more than what will ring a full `punch` gives at once, in octaves, by the octave
/// from 250 Hz to 16 kHz, and after how many seconds a third of it is left.
const OUTBURST: Octaves = [2.0, 2.4, 2.1, 1.7, 1.5, 1.4, 1.3];
const OUTBURST_TIME: f32 = 0.05;

/// How much is left of a power once an outburst of `above` octaves has died, if it came in
/// little by little, over `time` seconds, `stages` times delayed. (The mean of
/// `exp(-a exp(-t / OUTBURST_TIME))` over the time of its coming, as a series.)
fn outlives(above: f32, time: f32, stages: i32) -> f32 {
    let a = (2.0 * std::f32::consts::LN_2 * above) as f64;
    let slow = (time / OUTBURST_TIME) as f64;
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..40 {
        term *= -a / k as f64;
        sum += term / (1.0 + k as f64 * slow).powi(stages);
    }
    sum.max(0.0).min(1.0) as f32
}

/// What rings from before a swell is stopped in so many seconds.
const CLEAR: f32 = 0.006;

pub struct Metal {
    decay: Lane,
    brightness: Lane,
    sizzle: Lane,
    gain: Lane,
    gate: Gate,
    core: Core,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl VoiceModule for Metal {
    const SPEC: NodeSpec = NodeSpec::module(
        "metal",
        "Metal",
        Category::Generator,
        &[
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::ParamMod2, "Brightness"),
            modulated(PortId::ParamMod3, "Decay"),
            modulated(PortId::ParamMod4, "Sizzle"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration(
                "kind",
                "Kind",
                &[
                    "Hi-hat",
                    "Ride",
                    "Crash",
                    "Splash",
                    "China",
                    "Cowbell",
                    "Agogo",
                    "Triangle",
                    "Jingles",
                    "Sleigh bells",
                    "Small bell",
                    "Hand cymbals",
                ],
                2,
            ),
            ParamSpec::float("size", "Size", 0.4, 2.5, 1.0)
                .unit("x")
                .log(),
            ParamSpec::float("keytrack", "Key tracking", 0.0, 1.0, 0.0),
            ParamSpec::float("strike", "Struck at", 0.0, 1.0, 1.0),
            ParamSpec::float("decay", "Decay", 0.03, 20.0, 3.0)
                .unit("s")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("damping", "Darkening", 0.0, 1.0, 0.5),
            ParamSpec::float("brightness", "Brightness", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("ping", "Ping", 0.0, 1.0, 0.0),
            ParamSpec::float("bloom", "Bloom", 0.0, 1.0, 0.5),
            ParamSpec::float("punch", "Punch", 0.0, 1.0, 0.0),
            ParamSpec::float("swell", "Swell", 0.0, 8.0, 0.0).unit("s"),
            ParamSpec::float("sizzle", "Sizzle", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod4),
            ParamSpec::float("hold", "Sizzle time", 0.005, 4.0, 0.1)
                .unit("s")
                .log(),
            ParamSpec::float("grain", "Sizzle grain", 0.0, 1.0, 0.3),
            ParamSpec::float("stick", "Stick", 0.0, 1.0, 0.3),
            ParamSpec::float("stick_color", "Stick colour", 500.0, 16_000.0, 6_000.0)
                .unit("Hz")
                .log(),
            ParamSpec::enumeration("play", "Play", &["One shot", "Damped"], 0),
            ParamSpec::float("damp_time", "Damping time", 0.01, 2.0, 0.12)
                .unit("s")
                .log(),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 1.0),
            ParamSpec::float("vel_tone", "Velocity to tone", 0.0, 1.0, 0.5),
            ParamSpec::float("variation", "Variation", 0.0, 1.0, 0.4),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.6),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Metal {
            decay: lane(DECAY),
            brightness: lane(BRIGHTNESS),
            sizzle: lane(SIZZLE),
            gain: lane(GAIN),
            gate: Gate::default(),
            core: Core::new(ctx),
            left: vec![0.0; ctx.block_size],
            right: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        self.core.set[index] = value;
        match index {
            DECAY => self.decay.set(value),
            BRIGHTNESS => self.brightness.set(value),
            SIZZLE => self.sizzle.set(value),
            GAIN => self.gain.set(value),
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.left.len());
        let core = &mut self.core;
        let knobs = Knobs {
            decay: self.decay.fill(inputs, frames),
            brightness: self.brightness.fill(inputs, frames),
            sizzle: self.sizzle.fill(inputs, frames),
        };
        let gain = self.gain.fill(inputs, frames);
        let note = match inputs.get(&PortId::GlobalFrequency) {
            Some([source, ..]) if !source.buffer.is_empty() => source.buffer,
            _ => &[440.0],
        };
        let mut from = 0;
        while from < frames {
            let edge = self.gate.next(inputs, PortId::CombinedGate, from, frames);
            let to = edge.map_or(frames, |(i, _)| i);
            core.run(&knobs, &mut self.left, &mut self.right, from, to);
            from = to;
            if let Some((i, edge)) = edge {
                match edge {
                    Edge::On => {
                        let note = note[i.min(note.len() - 1)];
                        core.strike(&knobs, i, note, kit::velocity(inputs, i));
                    }
                    Edge::Off => core.held = false,
                }
                // The edge's own frame, so that the search goes on after it.
                core.run(&knobs, &mut self.left, &mut self.right, i, i + 1);
                from = i + 1;
            }
        }
        core.plate.flush();
        for (port, side) in [
            (PortId::AudioOutput0, &self.left),
            (PortId::AudioOutput1, &self.right),
        ] {
            if let Some(out) = outputs.get_mut(&port) {
                for ((out, x), gain) in out.iter_mut().zip(side).zip(gain) {
                    *out = kit::ceiling(*x, 2.0) * gain;
                }
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        for lane in [
            &mut self.decay,
            &mut self.brightness,
            &mut self.sizzle,
            &mut self.gain,
        ] {
            lane.snap();
        }
        self.core.silence();
    }

    /// (A swell begins under what counts as silence.)
    fn keeps_sounding(&self) -> bool {
        self.core.swelling > 0
    }
}

/// The block's control signals.
struct Knobs<'a> {
    decay: &'a [f32],
    brightness: &'a [f32],
    sizzle: &'a [f32],
}

/// What a plate was worked out for.
#[derive(Clone, Copy, PartialEq)]
struct Made {
    kind: f32,
    size: f32,
    decay: f32,
    damping: f32,
    ping: f32,
}

struct Core {
    set: [f32; PARAMS],
    rate: f32,
    rng: Rng,
    plate: Plate,
    kind: f32,
    piece: Piece,
    modes: Box<Modes>,
    made: Option<Made>,
    /// For each band: its middle in octaves above 1 kHz, and how much sooner than the
    /// setting says it dies.
    octave: [f32; BANDS],
    sooner: [f32; BANDS],
    /// The same of the mode in it that rings the longest.
    latest: [f32; BANDS],
    /// The decay the ringing modes have by themselves.
    ringing: f32,
    held: bool,
    /// Ticks since the stroke, and slow samples since the tick.
    age: u32,
    step: usize,
    /// The slow sample being let out, and how much of it is out.
    mid: [f32; SLOWEST],
    side: [f32; SLOWEST],
    out: usize,
    /// The power the blow and the bending still have to give to each band.
    blow: [f32; BANDS],
    bend: [[f32; 2]; BANDS],
    blow_keep: f32,
    bend_keep: [f32; BANDS],
    /// The octaves by which each band is still above what is to ring.
    above: [f32; BANDS],
    /// The octaves a swell lets each band grow by in a tick, on average, and what makes up
    /// for its own decay meanwhile; the swell's ticks to come, and one over all of them.
    growth: [f32; BANDS],
    lost: [f32; BANDS],
    swelling: u32,
    swell_step: f32,
    /// The octaves each band loses in a tick before a swell begins, and those ticks.
    clear: [f32; BANDS],
    clearing: u32,
    /// How long the plates touch, in ticks, and how unsteadily just now.
    hold: f32,
    rattle: f32,
    force_squared: f32,
    drive: Drive,
    stick: Stick,
}

impl Core {
    fn new(ctx: &Context) -> Core {
        let mut rng = Rng::new(ctx.seed);
        let plate = Plate::new(ctx.sample_rate, &mut rng);
        Core {
            set: [0.0; PARAMS],
            rate: ctx.sample_rate,
            rng,
            out: plate.slow(),
            plate,
            kind: 2.0,
            piece: models::piece(2),
            modes: Box::new(Modes::new()),
            made: None,
            octave: [0.0; BANDS],
            sooner: [1.0; BANDS],
            latest: [1.0; BANDS],
            ringing: 1.0,
            held: false,
            age: 0,
            step: 0,
            mid: [0.0; SLOWEST],
            side: [0.0; SLOWEST],
            blow: [0.0; BANDS],
            bend: [[0.0; 2]; BANDS],
            blow_keep: 0.0,
            bend_keep: [0.0; BANDS],
            above: [0.0; BANDS],
            growth: [0.0; BANDS],
            lost: [0.0; BANDS],
            swelling: 0,
            swell_step: 0.0,
            clear: [0.0; BANDS],
            clearing: 0,
            hold: 0.0,
            rattle: 1.0,
            force_squared: 0.0,
            drive: Drive {
                noise: [0.0; BANDS],
                keep: [1.0; BANDS],
                dense: 1.0,
                harder: 1.0,
            },
            stick: Stick::default(),
        }
    }

    fn silence(&mut self) {
        self.plate.silence();
        self.stick = Stick::default();
        self.blow = [0.0; BANDS];
        self.bend = [[0.0; 2]; BANDS];
        self.above = [0.0; BANDS];
        self.swelling = 0;
        self.clearing = 0;
        self.hold = 0.0;
        self.held = false;
        self.out = self.plate.slow();
        self.step = 0;
    }

    fn strike(&mut self, knobs: &Knobs, i: usize, note: f32, velocity: f32) {
        let set = self.set;
        let vary = set[VARIATION];
        let soft = 1.0 - velocity;
        // Half the velocity is 10 dB less.
        let force = exp2(1.7 * set[VELOCITY] * velocity.max(1e-3).log2());
        let force = force * (1.0 + 0.12 * vary * self.rng.bipolar());

        if self.kind != set[KIND] {
            self.kind = set[KIND];
            self.piece = models::piece((set[KIND] as usize).min(KINDS - 1));
        }
        // Tracking all the way, the lowest mode is the note. (A plate that is larger yet has
        // more modes than fit.)
        let size = if set[KEYTRACK] > 0.0 {
            let follow = set[KEYTRACK] * (self.piece.lowest / note.max(1.0)).log2();
            let most = if self.piece.bell_like { 32.0 } else { 4.0 };
            (set[SIZE] * exp2(follow.max(-5.0).min(5.0))).min(most)
        } else {
            set[SIZE]
        };
        // (What it takes to play a stroke backwards goes with the size, as on a tape.)
        let swell = set[SWELL] * if set[KEYTRACK] > 0.0 { size } else { 1.0 };
        let swell = swell.min(12.0);
        // (What swells for longer than it rings must not die of itself meanwhile: it is
        // damped when the swell is over.)
        let decay = knobs.decay[i].max(4.0 * swell);
        let made = Made {
            kind: set[KIND],
            size,
            decay,
            damping: set[DAMPING],
            ping: set[PING],
        };
        if self.made != Some(made) {
            self.made = Some(made);
            let highest = self.plate.highest();
            self.modes
                .make(&self.piece, size, decay, [set[DAMPING], set[PING]], highest);
            self.plate.tune(&self.modes.mode[..self.modes.count]);
            for b in 0..BANDS {
                let octave = (self.plate.middle(b) * 0.001).log2();
                let ring = models::read(&self.piece.ring, octave).max(1e-3);
                self.octave[b] = octave;
                self.sooner[b] = exp2(-2.0 * set[DAMPING] * ring.log2());
                self.latest[b] = self.sooner[b];
            }
            for mode in &self.modes.mode[..self.modes.count] {
                let latest = &mut self.latest[self.plate.band(mode.hz)];
                *latest = latest.min(decay / mode.ring.max(1e-3));
            }
        }
        self.ringing = decay;

        // How much each mode takes: by where it is struck, by how hard, by chance.
        let tilt = 1.5 * (knobs.brightness[i] - 0.5) - 1.0 * set[VEL_TONE] * soft;
        let tilt = tilt + 0.06 * vary * self.rng.bipolar();
        let place = (set[STRIKE] + 0.2 * vary * self.rng.bipolar())
            .max(0.0)
            .min(1.0);
        let count = self.modes.count;
        let mut take = [0.0f32; MODES];
        let mut power = 0.0;
        let [bell, edge] = &self.modes.level;
        for k in 0..count {
            let chance = 0.9 * vary * self.rng.bipolar();
            let octave = self.modes.octave[k].max(-1.5);
            let level = bell[k] + place * (edge[k] - bell[k]) + tilt * octave + chance;
            take[k] = exp2(level);
            power += take[k] * take[k];
        }
        // (A mode is a turning arrow, of which one side is seen: half its power.)
        let norm = LOUD * (2.0 / power.max(1e-12)).sqrt();
        take[..count].iter_mut().for_each(|t| *t *= norm);
        self.plate.take(&take[..count]);
        let ringing = !self.plate.is_silent();
        self.plate.wake();

        // The blow, and what comes after it in the highs.
        let per_second = self.plate.rate / TICK as f32;
        let ticks = |seconds: f32| seconds * per_second;
        // (The more is given at once, the longer it takes to give: else all of it is a click.)
        let contact = 0.0009 + 0.0014 * soft + 0.0035 * set[PUNCH];
        self.blow_keep = exp2(-LOG2_E / ticks(contact));
        let swell = ticks(swell * (1.0 + 0.1 * vary * self.rng.bipolar()));
        self.swelling = if swell > 1.0 { swell as u32 } else { 0 };
        self.swell_step = 1.0 / swell.max(1.0);
        let clearing = ticks(CLEAR).max(1.0).ceil();
        self.clearing = if self.swelling > 0 && ringing {
            clearing as u32
        } else {
            0
        };
        for b in 0..self.plate.bands() {
            let up = (0.3 + 0.3 * self.octave[b]).max(0.0).min(1.0);
            if self.swelling > 0 {
                // A stroke backwards: the blow is a small one, and what rings grows by
                // 30 dB, more where the metal dies faster.
                let grown = 5.0 * self.sooner[b].max(0.7).min(2.0);
                let lost = 9.966 * self.sooner[b] / decay.max(1e-3) / ticks(1.0);
                self.above[b] = 0.0;
                self.growth[b] = grown / swell;
                self.lost[b] = lost;
                self.blow[b] = force * force * exp2(-2.0 * grown);
                self.bend[b] = [0.0; 2];
                // What still rings must not grow with it, and dies first.
                self.clear[b] = -(grown + 5.0) / clearing;
                continue;
            }
            if self.piece.bell_like {
                continue;
            }
            let late = set[BLOOM] * up;
            // More than it will keep, the harder the more. What it loses again is what makes
            // of all there is now, the ringing of the stroke before too, what there would be
            // without: a soft stroke does not hush a loud one.
            let punch = set[PUNCH] * (0.3 + 0.7 * velocity);
            let more = exp2(2.0 * punch * models::read(&OUTBURST, self.octave[b]));
            let before = self.plate.power(b);
            let mut blow = force * force * (1.0 - late) * more;
            let mut bend = force * force * late;
            let time = self.piece.bloom * (0.5 + 0.5 * up) * (0.6 + 0.8 * soft);
            let taken = self.plate.taken(b);
            let later = before + taken * force * force;
            if punch > 0.0 && later > 1e-12 {
                let now = before + taken * (blow + bend);
                self.above[b] += 0.5 * (now / later).log2().max(0.0).min(6.0);
                // What comes in later loses less, and would ring on louder.
                let above = self.above[b];
                let stays = blow * outlives(above, contact, 1) + bend * outlives(above, time, 2);
                let wanted = later - before * exp2(-2.0 * above);
                let fair = (wanted / (taken * stays).max(1e-12)).max(0.0).min(1.0);
                blow *= fair;
                bend *= fair;
            }
            self.blow[b] += blow;
            self.bend[b][0] += bend;
            self.bend_keep[b] = exp2(-LOG2_E / ticks(time).max(0.3));
        }
        if self.piece.bell_like && self.swelling == 0 {
            self.plate.kick(force);
        }
        self.hold = ticks(set[HOLD] * (1.0 - 0.6 * soft) * (1.0 + 0.2 * vary * self.rng.bipolar()));
        self.age = 0;
        self.force_squared = force * force;
        self.held = true;

        let color =
            set[STICK_COLOR] * exp2(-1.2 * set[VEL_TONE] * soft + 0.2 * vary * self.rng.bipolar());
        let loud = force * set[STICK] * exp2(-1.5 * set[VEL_TONE] * soft);
        self.stick
            .start(color, loud, self.rate, self.rng.next_u32());
    }

    /// Frames `from..to`.
    fn run(&mut self, knobs: &Knobs, left: &mut [f32], right: &mut [f32], from: usize, to: usize) {
        let slow = self.plate.slow();
        let width = self.set[WIDTH];
        let mut at = from;
        while at < to {
            if self.out >= slow {
                if self.plate.is_silent() && !self.stick.sounds() {
                    left[at..to].fill(0.0);
                    right[at..to].fill(0.0);
                    return;
                }
                let first = self.step == 0;
                if first {
                    self.tick(knobs, at);
                }
                self.step = (self.step + 1) % TICK;
                self.plate
                    .step(&self.drive, first, &mut self.mid, &mut self.side);
                self.out = 0;
            }
            let n = (slow - self.out).min(to - at);
            for k in 0..n {
                let (m, s) = (self.mid[self.out + k], self.side[self.out + k] * width);
                (left[at + k], right[at + k]) = (m + s, m - s);
            }
            if self.stick.sounds() {
                self.stick
                    .add(&mut left[at..at + n], &mut right[at..at + n]);
            }
            self.out += n;
            at += n;
        }
    }

    /// What goes into each band during the next few slow samples, and what is taken out.
    fn tick(&mut self, knobs: &Knobs, i: usize) {
        let set = &self.set;
        let tick = TICK as f32 / self.plate.rate;
        // A hand on it, or a decay that has been turned: decays per second.
        let stopped = set[PLAY] == DAMPED && !self.held;
        let more = if stopped { 1.0 / set[DAMP_TIME] } else { 0.0 };
        if stopped {
            self.swelling = 0;
        }
        if self.clearing > 0 {
            self.clearing -= 1;
            for b in 0..self.plate.bands() {
                self.drive.keep[b] = exp2(self.clear[b]);
            }
            self.drive.noise = [0.0; BANDS];
            self.plate.stay();
            self.plate.lose(&self.drive.keep);
            return;
        }
        let mut turned = 1.0 / knobs.decay[i].max(1e-3) - 1.0 / self.ringing.max(1e-3);
        if self.swelling > 0 {
            turned = 0.0;
        }
        let settle = tick / OUTBURST_TIME;
        let through = self.age as f32 / self.hold.max(1.0);
        let touching = if stopped || self.swelling > 0 {
            0.0
        } else {
            (1.0 - through * through).max(0.0)
        };
        let sizzle = knobs.sizzle[i];
        // Two plates do not hit each other evenly.
        self.rattle += 0.25 * (exp2(1.6 * set[GRAIN] * self.rng.bipolar()) - self.rattle);
        self.drive.dense = exp2(-6.0 * set[GRAIN]);
        for b in 0..self.plate.bands() {
            let ring = self.sooner[b];
            // (A longer decay takes some of the loss away, and no mode may grow by it.)
            let turned = turned * if turned < 0.0 { self.latest[b] } else { ring };
            let lost = more + turned;
            let mut octaves = -9.965_784 * lost * tick;
            if self.swelling > 0 {
                // Quickly at first and slower towards the end, so that it is heard half way.
                let to_come = 2.0 * self.swelling as f32 * self.swell_step;
                octaves += self.growth[b] * to_come + self.lost[b];
            }
            if self.above[b] > 0.0 {
                let less = self.above[b].min((self.above[b] * settle).max(2e-4));
                self.above[b] -= less;
                octaves -= less;
            }
            self.drive.keep[b] = if octaves == 0.0 { 1.0 } else { exp2(octaves) };

            let blow = self.blow[b] * (1.0 - self.blow_keep);
            self.blow[b] *= self.blow_keep;
            let keep = self.bend_keep[b];
            let [first, then] = &mut self.bend[b];
            *then += *first * (1.0 - keep);
            *first *= keep;
            let bend = *then * (1.0 - keep);
            *then *= keep;
            // What the touching plates give is what the modes lose meanwhile.
            let loss = 13.816 * ((1.0 / knobs.decay[i].max(1e-3)) * ring + more) * tick;
            let touch = self.force_squared
                * sizzle
                * sizzle
                * touching
                * touching
                * loss.min(1.0)
                * self.rattle
                * self.rattle;
            let power = blow + bend + touch;
            self.drive.noise[b] = if power > 1e-9 * self.force_squared {
                (power / TICK as f32).sqrt()
            } else {
                0.0
            };
        }
        if self.swelling > 0 {
            self.swelling -= 1;
            self.plate.stay();
        }
        // (Sparse hits only once the blow itself is over.)
        if self.blow[0] > 1e-4 * self.force_squared {
            self.drive.dense = 1.0;
        }
        self.drive.harder = 1.0 / self.drive.dense.max(1e-3).sqrt();
        self.age = self.age.saturating_add(1);
        self.plate.lose(&self.drive.keep);
    }
}

/// The stick itself: a click of noise around its colour.
#[derive(Clone, Copy, Default)]
struct Stick {
    env: f32,
    keep: f32,
    noise: u32,
    state: [f32; 2],
    g: f32,
    d: f32,
}

impl Stick {
    fn start(&mut self, hz: f32, loud: f32, rate: f32, seed: u32) {
        let f = (hz / rate).min(0.45);
        self.g = sin_cycle(0.5 * f) / sin_cycle(0.5 * f + 0.25);
        self.d = 1.0 / (1.0 + self.g * (self.g + 1.2));
        self.keep = exp2(-9.965_784 / (STICK_RING * rate));
        self.env = loud;
        self.noise = seed | 1;
    }

    fn sounds(&self) -> bool {
        self.env > 1e-5
    }

    fn add(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (left, right) in left.iter_mut().zip(right) {
            let s = &mut self.noise;
            *s ^= *s << 13;
            *s ^= *s >> 17;
            *s ^= *s << 5;
            let x = *s as i32 as f32 * (1.0 / 2_147_483_648.0) * self.env;
            self.env *= self.keep;
            let band = (x - self.state[1] - (self.g + 1.2) * self.state[0]) * self.d;
            let v = self.g * band;
            let y = v + self.state[0];
            self.state[0] = y + v;
            let low = self.g * y + self.state[1];
            self.state[1] = low + self.g * y;
            let y = y * 1.2;
            *left += y;
            *right += y;
        }
    }
}
