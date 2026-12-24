//! One note is one explosion: a gunshot, a grenade, a bomb a valley away, a
//! clap of thunder, a building coming down. What such a thing is made of:
//!
//! - the blast wave: Friedlander's pulse, `(1 - t/d) e^(-t/d)`, a sudden rise
//!   and a longer, shallower dip after it that together move no air on;
//! - cracks: N-shaped shocks, one ahead of the blast (a supersonic bullet), or
//!   dozens torn along a lightning bolt (`tear`);
//! - the fireball: turbulent noise whose spectrum falls as it grows and which
//!   boils, never a smooth hiss;
//! - the rumble under it, which rolls: swells at random as the sound comes back
//!   from further and further away;
//! - echoes off the ground and whatever stands around.
//!
//! `size` scales all of it as physics does, by the cube root of the energy:
//! everything longer, and lower, together. `distance` is what the air does on the
//! way: the highs go first, the front of the wave softens, the cracks and the
//! blast shrink into the rumble. Both may move while it sounds. At the end all
//! goes through a soft limit (`drive`), at twice the rate: near explosions
//! overload whatever hears them, and nothing gets past full scale.
//!
//! Every note draws its own proportions (`variation`), noise and echoes. It
//! plays to its end however short the note is.

use super::kit::{self, exp2, Edge, Gate, Lane, Oversample2, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const SIZE: usize = 1;
const DISTANCE: usize = 2;
const BLAST: usize = 3;
const BLAST_MS: usize = 4;
const CRACK: usize = 5;
const TEAR: usize = 6;
const BODY: usize = 7;
const BRIGHT: usize = 8;
const FALL: usize = 9;
const DECAY: usize = 10;
const BOIL: usize = 11;
const RUMBLE: usize = 12;
const RUMBLE_HZ: usize = 13;
const ROLL: usize = 14;
const ECHOES: usize = 15;
const DRIVE: usize = 16;
const VARIATION: usize = 17;
const WIDTH: usize = 18;
const GAIN: usize = 19;
const PARAMS: usize = 20;

/// Coefficients are worked out this often, counted from the note's start.
const TICK: usize = 16;
const SHOCKS: usize = 4;
const ECHO_TAPS: usize = 4;
/// The furthest echo, in seconds.
const ECHO_SECONDS: f32 = 0.7;

pub struct Blast {
    size: Lane,
    distance: Lane,
    drive: Lane,
    gain: Lane,
    gate: Gate,
    core: Core,
    out: Vec<f32>,
    side: Vec<f32>,
}

impl VoiceModule for Blast {
    const SPEC: NodeSpec = NodeSpec::module(
        "blast",
        "Explosion",
        Category::Generator,
        &[
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::ParamMod1, "Size"),
            modulated(PortId::ParamMod2, "Distance"),
            modulated(PortId::ParamMod3, "Drive"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::float("size", "Size", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod1),
            ParamSpec::float("distance", "Distance", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod2),
            ParamSpec::float("blast", "Blast wave", 0.0, 1.0, 0.8),
            ParamSpec::float("blast_ms", "Blast length", 0.1, 60.0, 2.5)
                .unit("ms")
                .log(),
            ParamSpec::float("crack", "Crack", 0.0, 1.0, 0.0),
            ParamSpec::float("tear", "Tear", 0.0, 1.0, 0.0),
            ParamSpec::float("body", "Fireball", 0.0, 1.0, 0.8),
            ParamSpec::float("bright", "Brightness", 100.0, 18_000.0, 6_000.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("fall", "Darkening", 0.0, 1.0, 0.5),
            ParamSpec::float("decay", "Decay", 0.02, 12.0, 1.6)
                .unit("s")
                .log(),
            ParamSpec::float("boil", "Turbulence", 0.0, 1.0, 0.5),
            ParamSpec::float("rumble", "Rumble", 0.0, 1.0, 0.6),
            ParamSpec::float("rumble_hz", "Rumble pitch", 20.0, 200.0, 48.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("roll", "Roll", 0.0, 1.0, 0.25),
            ParamSpec::float("echoes", "Echoes", 0.0, 1.0, 0.25),
            ParamSpec::float("drive", "Drive", 0.0, 1.0, 0.4).modulated_by(PortId::ParamMod3),
            ParamSpec::float("variation", "Variation", 0.0, 1.0, 0.5),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.5),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Blast {
            size: lane(SIZE),
            distance: lane(DISTANCE),
            drive: lane(DRIVE),
            gain: lane(GAIN),
            gate: Gate::default(),
            core: Core::new(ctx),
            out: vec![0.0; ctx.block_size],
            side: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            SIZE => self.size.set(value),
            DISTANCE => self.distance.set(value),
            DRIVE => self.drive.set(value),
            GAIN => self.gain.set(value),
            _ => self.core.set[index] = value,
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let core = &mut self.core;
        let size = self.size.fill(inputs, frames);
        let distance = self.distance.fill(inputs, frames);
        let drive = self.drive.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        let out = &mut self.out[..frames];
        let side = &mut self.side[..frames];
        let mut at = 0;
        while at < frames {
            let edge = self.gate.next(inputs, PortId::CombinedGate, at, frames);
            let to = edge.map_or(frames, |(i, _)| i);
            core.run(size, distance, drive, (out, side), at, to);
            at = to;
            if let Some((i, edge)) = edge {
                if edge == Edge::On {
                    core.trigger(kit::velocity(inputs, i));
                }
                core.run(size, distance, drive, (out, side), i, i + 1);
                at = i + 1;
            }
        }
        core.flush();
        if let Some(target) = outputs.get_mut(&PortId::AudioOutput0) {
            for i in 0..frames {
                target[i] = (out[i] + side[i]) * gain[i];
            }
        }
        if let Some(target) = outputs.get_mut(&PortId::AudioOutput1) {
            for i in 0..frames {
                target[i] = (out[i] - side[i]) * gain[i];
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.stop();
    }

    fn keeps_sounding(&self) -> bool {
        self.core.playing
    }
}

/// An N-wave on its way: from 1 down to -1 in `left` more samples.
#[derive(Clone, Copy, Default)]
struct Shock {
    value: f32,
    step: f32,
    left: u32,
}

/// The proportions one note drew.
#[derive(Clone, Copy)]
struct Draw {
    time: f32,
    pitch: f32,
    blast: f32,
    body: f32,
    rumble: f32,
}

struct Core {
    rate: f32,
    rng: Rng,
    set: [f32; PARAMS],
    draw: Draw,
    /// The velocity.
    force: f32,

    // Coefficients, per tick.
    tick: usize,
    age: f32,
    blast_step: f32,
    blast_decay: f32,
    lead: f32,
    crack: f32,
    crack_len: f32,
    crack_rate: f32,
    fog: f32,
    low: [f32; 3],
    body: f32,
    body_attack: f32,
    body_decay: [f32; 2],
    boil: f32,
    boil_coef: f32,
    boil_scale: f32,
    rumble: f32,
    rumble_attack: f32,
    rumble_decay: f32,
    band: [f32; 3],
    roll: f32,
    roll_rate: f32,
    roll_rise: f32,
    roll_fall: f32,
    echo: f32,
    push: f32,
    level: f32,
    wide: f32,

    // The sound.
    playing: bool,
    wait: f32,
    wave: [f32; 2],
    shocks: [Shock; SHOCKS],
    shock_next: usize,
    cracks: f32,
    due: f32,
    softened: [f32; 2],
    foggy: f32,
    env: [f32; 2],
    carry: f32,
    carry_decay: f32,
    front: f32,
    noise: [f32; 2],
    apart: [f32; 2],
    deep: f32,
    deep_coef: f32,
    deep_gain: f32,
    swirl: [f32; 2],
    rumbling: f32,
    risen: f32,
    band_state: [f32; 2],
    swell_due: f32,
    swell: [f32; 2],
    line: kit::DelayLine,
    taps: [(usize, f32); ECHO_TAPS],
    far: f32,
    wall: f32,
    over: Oversample2,
    dc: kit::DcBlocker,
    /// What came out last, the middle and the side, and what a new note's level
    /// took from it, on its way out.
    last: [f32; 2],
    rest: [f32; 2],
    quiet: u32,
}

/// `e^-x`.
#[inline(always)]
fn neg_exp(x: f32) -> f32 {
    exp2(x * -std::f32::consts::LOG2_E)
}

/// The state variable low-pass's three gains at `hz` with damping `k`.
fn low_pass(hz: f32, k: f32, rate: f32) -> [f32; 3] {
    let w = 0.5 * (hz / rate).min(0.45);
    // tan(pi f): sine over cosine.
    let g = kit::sin_cycle(w) / kit::sin_cycle(w + 0.25);
    let a1 = 1.0 / (1.0 + g * (g + k));
    [a1, g * a1, g * g * a1]
}

impl Core {
    fn new(ctx: &Context) -> Core {
        let deep = kit::one_pole(260.0, ctx.sample_rate);
        let line = kit::DelayLine::new((ECHO_SECONDS * ctx.sample_rate) as usize + 4);
        Core {
            rate: ctx.sample_rate,
            rng: Rng::new(ctx.seed),
            set: [0.0; PARAMS],
            draw: Draw {
                time: 1.0,
                pitch: 1.0,
                blast: 1.0,
                body: 1.0,
                rumble: 1.0,
            },
            force: 1.0,
            tick: 0,
            age: 0.0,
            blast_step: 0.0,
            blast_decay: 0.0,
            lead: 0.0,
            crack: 0.0,
            crack_len: 1.0,
            crack_rate: 0.0,
            fog: 1.0,
            low: [0.0; 3],
            body: 0.0,
            body_attack: 1.0,
            body_decay: [0.0; 2],
            boil: 0.0,
            boil_coef: 0.0,
            boil_scale: 0.0,
            rumble: 0.0,
            rumble_attack: 1.0,
            rumble_decay: 0.0,
            band: [0.0; 3],
            roll: 0.0,
            roll_rate: 0.0,
            roll_rise: 0.0,
            roll_fall: 0.0,
            echo: 0.0,
            push: 1.0,
            level: 1.0,
            wide: 0.0,
            playing: false,
            wait: 0.0,
            wave: [0.0; 2],
            shocks: [Shock::default(); SHOCKS],
            shock_next: 0,
            cracks: 0.0,
            due: 0.0,
            softened: [0.0; 2],
            foggy: 0.0,
            env: [0.0; 2],
            carry: 0.0,
            carry_decay: neg_exp(1.0 / (0.006 * ctx.sample_rate)),
            front: 0.0,
            noise: [0.0; 2],
            apart: [0.0; 2],
            deep: 0.0,
            deep_coef: deep,
            deep_gain: 0.17 / (0.5 * deep).sqrt(),
            swirl: [0.0; 2],
            rumbling: 0.0,
            risen: 0.0,
            band_state: [0.0; 2],
            swell_due: 0.0,
            swell: [0.0; 2],
            line,
            taps: [(1, 0.0); ECHO_TAPS],
            far: 0.0,
            wall: kit::one_pole(2_200.0, ctx.sample_rate),
            over: Oversample2::new(),
            dc: kit::DcBlocker::new(12.0, ctx.sample_rate),
            last: [0.0; 2],
            rest: [0.0; 2],
            quiet: 0,
        }
    }

    /// Starts an explosion, over the tail of the one before.
    fn trigger(&mut self, velocity: f32) {
        // The velocity is the level of all that sounds: the last one's tail fades
        // to it, or the step would be a click.
        let kept = velocity / self.force.max(1e-6);
        for (rest, last) in self.rest.iter_mut().zip(self.last) {
            *rest = (last - (last - *rest) * kept).max(-1.0).min(1.0);
        }
        self.force = velocity;
        let wild = self.set[VARIATION];
        let rng = &mut self.rng;
        let mut vary = |octaves: f32| exp2(octaves * wild * rng.bipolar());
        self.draw = Draw {
            time: vary(0.5),
            pitch: vary(0.45),
            blast: vary(0.4),
            body: vary(0.3),
            rumble: vary(0.5),
        };
        // What the last one's fireball had left fades in a few milliseconds.
        self.carry = self.level_of_body();
        self.env = [0.75, 0.25];
        self.front = 0.0;
        self.wave = [0.0; 2];
        self.rumbling = 1.0;
        self.risen = 0.0;
        self.cracks = 1.0;
        self.due = 0.0;
        self.wait = f32::INFINITY;
        self.swell_due = 0.0;
        self.age = 0.0;
        self.tick = 0;
        self.quiet = 0;
        self.playing = true;
        // The first echo is the ground's, the others further and further off.
        let spread = [
            (0.004, 0.012, 0.8),
            (0.05, 0.13, 0.55),
            (0.15, 0.32, 0.45),
            (0.34, 0.68, 0.35),
        ];
        for (tap, (from, to, level)) in self.taps.iter_mut().zip(spread) {
            let seconds = from + (to - from) * self.rng.unit();
            let level = level * (0.7 + 0.6 * self.rng.unit());
            let sign = if self.rng.next_u32() & 1 == 0 {
                1.0
            } else {
                -1.0
            };
            *tap = ((seconds * self.rate) as usize, level * sign);
        }
    }

    fn level_of_body(&self) -> f32 {
        (self.env[0] + self.env[1]) * self.front + self.carry
    }

    fn stop(&mut self) {
        self.playing = false;
        self.wave = [0.0; 2];
        self.shocks = [Shock::default(); SHOCKS];
        self.softened = [0.0; 2];
        self.env = [0.0; 2];
        self.front = 0.0;
        self.carry = 0.0;
        self.noise = [0.0; 2];
        self.apart = [0.0; 2];
        self.foggy = 0.0;
        self.swirl = [0.0; 2];
        self.rumbling = 0.0;
        self.band_state = [0.0; 2];
        self.swell = [0.0; 2];
        self.line.clear();
        self.far = 0.0;
        self.over.reset();
        self.dc.reset();
        self.last = [0.0; 2];
        self.rest = [0.0; 2];
    }

    fn flush(&mut self) {
        kit::flush(&mut self.wave);
        kit::flush(&mut self.softened);
        kit::flush(&mut self.env);
        kit::flush(&mut self.noise);
        kit::flush(&mut self.apart);
        kit::flush(std::slice::from_mut(&mut self.foggy));
        kit::flush(&mut self.swirl);
        kit::flush(&mut self.band_state);
        kit::flush(&mut self.swell);
        kit::flush(std::slice::from_mut(&mut self.far));
        kit::flush(std::slice::from_mut(&mut self.rumbling));
        kit::flush(std::slice::from_mut(&mut self.carry));
        kit::flush(&mut self.rest);
        self.over.flush();
    }

    fn control(&mut self, size: f32, distance: f32, drive: f32) {
        let set = &self.set;
        let (rate, draw) = (self.rate, self.draw);
        // Sixteen times the time from the smallest to the largest, and the
        // spectrum down by a little less.
        let scale = exp2(4.0 * (size - 0.5)) * draw.time;
        let lower = exp2(-3.0 * (size - 0.5)) * draw.pitch;
        let seconds = self.age / rate;
        let near = 1.0 - distance;

        // The blast: the wave gets longer on its way.
        let length = set[BLAST_MS] * 0.001 * scale * (1.0 + 1.5 * distance) * rate;
        self.blast_step = 1.0 / length.max(2.0);
        self.blast_decay = neg_exp(self.blast_step);
        let blast = 1.5 * set[BLAST] * draw.blast * (1.0 - 0.7 * distance);
        if self.wait.is_infinite() {
            // A bullet is ahead of the sound of the shot, more the further.
            let ahead = if set[CRACK] > 0.0 {
                1.0 - set[TEAR]
            } else {
                0.0
            };
            self.wait = ahead * (0.0015 + 0.12 * distance) * rate;
        }
        self.lead = blast;

        // The cracks: one, or a tearing that thins out.
        self.crack = 1.6 * set[CRACK] * near * near * draw.blast;
        self.crack_len = (0.00035 * exp2(1.5 * (size - 0.5)) * rate).max(4.0);
        let tearing = set[TEAR] * 0.45 * scale;
        self.crack_rate = if set[TEAR] > 0.0 && seconds < 5.0 * tearing {
            set[TEAR] * 260.0 * neg_exp(seconds / tearing) / rate
        } else {
            0.0
        };

        // The air takes the highs; at the far end only what rumbles is left.
        let open = 20_000.0 * exp2(-7.2 * distance * (1.0 - 0.15 * distance));
        self.fog = 1.0 - neg_exp(std::f32::consts::TAU * open.min(0.4 * rate) / rate);

        // The fireball.
        let decay = set[DECAY] * scale;
        let falling = 0.06 * decay + 0.004;
        let steep = 0.3 + 1.5 * set[FALL];
        // Softer is duller too.
        let start = (set[BRIGHT] * lower * (0.4 + 0.6 * self.force)).min(0.42 * rate);
        let fallen = exp2(-steep * (1.0 + seconds / falling).log2());
        let hz = (start * fallen).max(55.0);
        self.low = low_pass(hz, 1.1, rate);
        // Low-passed noise loses its power with the bandwidth: some of that is
        // the ear's business, some is given back.
        let level = (0.25 * rate / hz).min(400.0).powf(0.28);
        self.body = 0.9 * set[BODY] * draw.body * level * (1.0 - 0.45 * distance);
        let front = 0.0008 * scale + 0.09 * distance * distance * scale.sqrt();
        self.body_attack = kit::time_coef(front, rate);
        // A decay is the time to a hundredth.
        let tail = decay / 4.6;
        self.body_decay = [neg_exp(4.0 / (tail * rate)), neg_exp(1.0 / (tail * rate))];
        // It boils slower and slower as it grows.
        let boil_hz = 55.0 * lower / (1.0 + 2.0 * seconds / scale) + 4.0;
        self.boil_coef = kit::one_pole(boil_hz, rate);
        // Two poles in a row leave this much of white noise's power.
        let c = self.boil_coef;
        let left = c * (2.0 - 2.0 * c + c * c) / ((2.0 - c) * (2.0 - c) * (2.0 - c));
        self.boil_scale = 1.0 / (0.577 * left.sqrt());
        self.boil = 0.85 * set[BOIL];

        // The rumble.
        let hz = set[RUMBLE_HZ] * exp2(-1.5 * (size - 0.5)) * draw.pitch.sqrt();
        let long = 1.0 + set[ROLL] + 0.5 * distance;
        self.band = low_pass(hz.max(15.0), 0.7, rate);
        // As loud at every pitch and rate.
        let narrow = (rate / hz.max(15.0)).sqrt();
        self.rumble = 0.2 * set[RUMBLE] * draw.rumble * narrow * (1.0 + 0.3 * distance);
        self.rumble_attack = kit::time_coef((0.012 + 0.12 * distance) * scale.sqrt(), rate);
        self.rumble_decay = neg_exp(4.6 / (1.1 * decay * long * rate));
        self.roll = set[ROLL];
        let slow = scale.sqrt();
        self.roll_rate = 4.5 / (slow * rate);
        self.roll_rise = kit::time_coef(0.05 * slow, rate);
        self.roll_fall = kit::time_coef(0.22 * slow, rate);

        self.echo = set[ECHOES] * (0.7 + 0.5 * distance);
        self.push = exp2(3.5 * drive);
        // It opens up a little as it is driven; softer is quieter.
        self.level = 0.88 * exp2(-0.5 * drive) * self.force;
        self.wide = 0.6 * set[WIDTH] * (1.0 - 0.5 * distance);
    }

    fn run(
        &mut self,
        size: &[f32],
        distance: &[f32],
        drive: &[f32],
        (out, side): (&mut [f32], &mut [f32]),
        from: usize,
        to: usize,
    ) {
        for i in from..to {
            if !self.playing {
                out[i..to].fill(0.0);
                side[i..to].fill(0.0);
                return;
            }
            if self.tick == 0 {
                self.control(size[i], distance[i], drive[i]);
            }
            self.tick = (self.tick + 1) % TICK;
            self.age += 1.0;
            (out[i], side[i]) = self.frame();
        }
    }

    /// The middle, and the left less it.
    #[inline(always)]
    fn frame(&mut self) -> (f32, f32) {
        // The blast wave, once the crack has passed.
        if self.wait <= 0.0 {
            if self.wait > -1.0 {
                self.wave = [self.lead, 0.0];
                self.wait = -1.0;
            }
        } else {
            self.wait -= 1.0;
        }
        let blast = self.wave[0] - self.wave[1];
        self.wave[1] = (self.wave[1] + self.wave[0] * self.blast_step) * self.blast_decay;
        self.wave[0] *= self.blast_decay;

        // The cracks. The first is there at once.
        self.due -= self.crack_rate;
        if self.cracks > 0.0 || self.due <= 0.0 {
            if self.crack > 0.0 {
                let first = self.cracks > 0.0;
                let u = self.rng.unit();
                let height = if first { 1.0 } else { 0.15 + 0.85 * u * u * u };
                let length = self.crack_len * (0.6 + 1.6 * self.rng.unit());
                self.shocks[self.shock_next] = Shock {
                    value: height * self.crack,
                    step: 2.0 * height * self.crack / length,
                    left: length as u32,
                };
                self.shock_next = (self.shock_next + 1) % SHOCKS;
            }
            self.cracks = 0.0;
            self.due = -(self.rng.unit().max(1e-6)).ln();
        }
        let mut cracks = 0.0;
        for shock in &mut self.shocks {
            if shock.left > 0 {
                shock.left -= 1;
                cracks += shock.value;
                shock.value -= shock.step;
            }
        }

        // The fireball.
        let white = self.rng.bipolar();
        let stir = self.rng.bipolar();
        self.swirl[0] += self.boil_coef * (stir - self.swirl[0]);
        self.swirl[1] += self.boil_coef * (self.swirl[0] - self.swirl[1]);
        let swirl = (1.0 + self.boil * self.swirl[1] * self.boil_scale).max(0.0);
        let boil = swirl * swirl * (1.0 / (1.0 + self.boil * self.boil));
        self.front += self.body_attack * (1.0 - self.front);
        let env = self.level_of_body();
        self.env[0] *= self.body_decay[0];
        self.env[1] *= self.body_decay[1];
        self.carry *= self.carry_decay;
        let [a1, a2, a3] = self.low;
        // Half the noise is weighted to the lows, as turbulence is.
        self.deep += self.deep_coef * (white - self.deep);
        let grain = 0.6 * white + self.deep_gain * self.deep;
        let v3 = grain * env * boil * self.body - self.noise[1];
        let v1 = a1 * self.noise[0] + a2 * v3;
        let v2 = self.noise[1] + a2 * self.noise[0] + a3 * v3;
        self.noise[0] = 2.0 * v1 - self.noise[0];
        self.noise[1] = 2.0 * v2 - self.noise[1];
        let body = v2;
        // Another such noise on the way to either side.
        let v3 = self.rng.bipolar() * env * boil * self.body - self.apart[1];
        let v1 = a1 * self.apart[0] + a2 * v3;
        let v2 = self.apart[1] + a2 * self.apart[0] + a3 * v3;
        self.apart[0] = 2.0 * v1 - self.apart[0];
        self.apart[1] = 2.0 * v2 - self.apart[1];
        let apart = v2;

        // The rumble, and its swells.
        self.swell_due -= self.roll_rate;
        if self.swell_due <= 0.0 {
            self.swell_due = -(self.rng.unit().max(1e-6)).ln();
            self.swell[0] += 0.4 + 1.6 * self.rng.unit();
        }
        self.swell[1] += self.roll_rise * (self.swell[0] - self.swell[1]);
        self.swell[0] -= self.roll_fall * self.swell[0];
        self.risen += self.rumble_attack * (1.0 - self.risen);
        let roll = 1.0 + self.roll * (self.swell[1] - 1.0);
        let env = self.rumbling * self.risen * roll;
        self.rumbling *= self.rumble_decay;
        let [a1, a2, a3] = self.band;
        let v3 = stir * env * self.rumble - self.band_state[1];
        let v1 = a1 * self.band_state[0] + a2 * v3;
        let v2 = self.band_state[1] + a2 * self.band_state[0] + a3 * v3;
        self.band_state[0] = 2.0 * v1 - self.band_state[0];
        self.band_state[1] = 2.0 * v2 - self.band_state[1];
        let rumble = v2;

        // The air, the echoes, the ear.
        let near = blast + cracks + body;
        self.line.write(near + 1e-20);
        let mut back = 0.0;
        let mut beside = 0.0;
        for (i, (delay, level)) in self.taps.iter().enumerate() {
            let echo = self.line.tap(*delay) * level;
            back += echo;
            beside += if i % 2 == 0 { echo } else { -echo };
        }
        // Ground and walls keep the highs.
        self.far += self.wall * (back * self.echo - self.far);
        let sum = near + self.far;
        self.softened[0] += self.fog * (sum - self.softened[0]);
        self.softened[1] += self.fog * (self.softened[0] - self.softened[1]);
        let heard = self.dc.next(self.softened[1] + rumble) * self.push;
        let y = self.over.run(heard, kit::tanh) * self.level;
        // The sides are noise: no need to keep what folds back out of them.
        let apart = apart + 0.6 * self.echo * beside;
        self.foggy += self.fog * self.fog * (apart - self.foggy);
        let side = kit::tanh(self.foggy * self.push) * self.level * self.wide;

        // Over when nothing has been heard for as long as the furthest echo.
        // A rumble may swell again out of a pause, if there is one.
        let ended = self.rumbling * self.rumble.min(1.0) < 1e-4 && y.abs() < 1e-5;
        self.quiet = if ended { self.quiet + 1 } else { 0 };
        let [middle, beside] = self.rest;
        self.last = [y + middle, side + beside];
        self.rest = self.rest.map(|x| x * self.carry_decay);
        let heard = self.last;
        if self.quiet as f32 > ECHO_SECONDS * self.rate {
            self.stop();
        }
        heard.into()
    }
}
