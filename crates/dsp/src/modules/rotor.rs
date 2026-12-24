//! What spins and what rushes: electric motors, turbines, fans, propellers and
//! helicopters, sirens, jets and rockets, the wind, a sword's swing. A shaft
//! gives a tone and its orders, air gives a noise, and one `speed` moves both.
//!
//! - The tone is sixteen partials locked to the shaft: the blades passing and
//!   their harmonics, a sideband a turn away on either side of the first three
//!   (no two blades are alike: `uneven`), the shaft itself, and a second pair
//!   geared to it (`gear`, a motor's whine). Partials are sines and leave before
//!   half the sample rate, so it never folds back.
//! - The noise is a jet's: a hump whose middle rises with the speed, and whose
//!   power rises with a high power of it. `whistle` narrows it to a howl, as
//!   wind round a wire; `chop` has the blades cut it; `boil` makes it roar;
//!   `crackle` gives it the steep fronts of a rocket's.
//!
//! The gate switches it on: it takes `start` seconds to run up and `stop`
//! seconds to run down.

use super::kit::{self, exp2, Edge, Gate, Lane, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const SPEED: usize = 1;
const LOAD: usize = 2;
const LOW: usize = 3;
const HIGH: usize = 4;
const BLADES: usize = 5;
const TONE: usize = 6;
const SHARP: usize = 7;
const UNEVEN: usize = 8;
const GEAR: usize = 9;
const GEAR_RATIO: usize = 10;
const JET: usize = 11;
const JET_HZ: usize = 12;
const WHISTLE: usize = 13;
const CHOP: usize = 14;
const BOIL: usize = 15;
const CRACKLE: usize = 16;
const INERTIA: usize = 17;
const START: usize = 18;
const STOP: usize = 19;
const WIDTH: usize = 20;
const GAIN: usize = 21;
const PARAMS: usize = 22;

const TICK: usize = 16;
/// The shortest fade, of all of it or of its tone: a faster one is a click.
const FADE_SECONDS: f32 = 0.006;
const PARTIALS: usize = 16;
/// Harmonics of the blades, and how many of them have sidebands.
const HARMONICS: usize = 6;
const SIDED: usize = 3;

pub struct Rotor {
    speed: Lane,
    load: Lane,
    whistle: Lane,
    tone: Lane,
    gain: Lane,
    gate: Gate,
    core: Core,
    out: Vec<f32>,
    side: Vec<f32>,
}

impl VoiceModule for Rotor {
    const SPEC: NodeSpec = NodeSpec::module(
        "rotor",
        "Rotor and jet",
        Category::Generator,
        &[
            system(PortId::CombinedGate, "Gate"),
            modulated(PortId::ParamMod1, "Speed"),
            modulated(PortId::ParamMod2, "Load"),
            modulated(PortId::ParamMod3, "Whistle"),
            modulated(PortId::ParamMod4, "Tone"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::float("speed", "Speed", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod1),
            ParamSpec::float("load", "Load", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod2),
            ParamSpec::float("low", "Lowest pitch", 1.0, 5_000.0, 60.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("high", "Highest pitch", 5.0, 10_000.0, 900.0)
                .unit("Hz")
                .log(),
            ParamSpec::int("blades", "Blades", 1.0, 48.0, 7.0),
            ParamSpec::float("tone", "Tone", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod4),
            ParamSpec::float("sharp", "Sharpness", 0.0, 1.0, 0.4),
            ParamSpec::float("uneven", "Uneven blades", 0.0, 1.0, 0.2),
            ParamSpec::float("gear", "Gear whine", 0.0, 1.0, 0.0),
            ParamSpec::float("gear_ratio", "Gear ratio", 0.1, 12.0, 2.63).log(),
            ParamSpec::float("jet", "Air", 0.0, 1.0, 0.3),
            ParamSpec::float("jet_hz", "Air pitch", 40.0, 10_000.0, 1_200.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("whistle", "Whistle", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod3),
            ParamSpec::float("chop", "Chop", 0.0, 1.0, 0.0),
            ParamSpec::float("boil", "Turbulence", 0.0, 1.0, 0.2),
            ParamSpec::float("crackle", "Crackle", 0.0, 1.0, 0.0),
            ParamSpec::float("inertia", "Inertia", 0.0, 5.0, 0.1).unit("s"),
            ParamSpec::float("start", "Start", 0.0, 10.0, 0.0).unit("s"),
            ParamSpec::float("stop", "Stop", 0.0, 10.0, 0.0).unit("s"),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.5),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Rotor {
            speed: lane(SPEED),
            load: lane(LOAD),
            whistle: lane(WHISTLE),
            tone: lane(TONE),
            gain: lane(GAIN),
            gate: Gate::default(),
            core: Core::new(ctx),
            out: vec![0.0; ctx.block_size],
            side: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            SPEED => self.speed.set(value),
            LOAD => self.load.set(value),
            WHISTLE => self.whistle.set(value),
            TONE => self.tone.set(value),
            GAIN => self.gain.set(value),
            _ => self.core.set(index, value),
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let core = &mut self.core;
        let controls = Controls {
            speed: self.speed.fill(inputs, frames),
            load: self.load.fill(inputs, frames),
            whistle: self.whistle.fill(inputs, frames),
            tone: self.tone.fill(inputs, frames),
        };
        let gain = self.gain.fill(inputs, frames);
        let out = &mut self.out[..frames];
        let side = &mut self.side[..frames];
        let mut at = 0;
        while at < frames {
            let edge = self.gate.next(inputs, PortId::CombinedGate, at, frames);
            let to = edge.map_or(frames, |(i, _)| i);
            core.run(&controls, (out, side), at, to);
            at = to;
            if let Some((i, edge)) = edge {
                core.switch(edge == Edge::On);
                core.run(&controls, (out, side), i, i + 1);
                at = i + 1;
            }
        }
        core.flush();
        if let Some(target) = outputs.get_mut(&PortId::AudioOutput0) {
            for i in 0..frames {
                target[i] = ceiling(out[i] + side[i]) * gain[i];
            }
        }
        if let Some(target) = outputs.get_mut(&PortId::AudioOutput1) {
            for i in 0..frames {
                target[i] = ceiling(out[i] - side[i]) * gain[i];
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.stop();
    }

    fn keeps_sounding(&self) -> bool {
        self.core.running
    }
}

/// Leaves what is below 0.9 alone and bends the rest under 1.5: a rare pile-up
/// is louder, not a click.
#[inline(always)]
fn ceiling(x: f32) -> f32 {
    let over = (x.abs() - 0.9).max(0.0);
    let bent = over / (1.0 + over * (1.0 / 0.6));
    (x.abs().min(0.9) + bent).copysign(x)
}

/// A fade from 0 to 1 with rounded ends.
#[inline(always)]
fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// The block's control signals.
struct Controls<'a> {
    speed: &'a [f32],
    load: &'a [f32],
    whistle: &'a [f32],
    tone: &'a [f32],
}

type Partials = [f32; PARTIALS];

struct Core {
    rate: f32,
    rng: Rng,
    set: [f32; PARAMS],
    now: [f32; PARAMS],
    glide: f32,
    started: bool,
    on: bool,
    running: bool,
    tick: usize,

    /// The control, smoothed twice, and the part of it the shaft has reached.
    speed: [f32; 2],
    load: f32,
    speed_coef: f32,
    load_coef: f32,
    spin: f32,
    level: f32,
    /// How far the fades are: the switch's, and the tone's while its blades change.
    faded_in: f32,
    toned_in: f32,
    wobble: [f32; 2],

    /// Turns of the shaft and of the gear.
    shaft: f32,
    shaft_step: f32,
    geared: f32,
    geared_step: f32,
    orders: Partials,
    blades: f32,
    offsets: Partials,
    amps: Partials,
    amp_steps: Partials,

    jet: f32,
    jet_step: f32,
    filter: [f32; 3],
    band: f32,
    state: [f32; 2],
    apart: [f32; 2],
    boil: [f32; 2],
    boil_coef: f32,
    boil_scale: f32,
    dc: kit::DcBlocker,
    /// The last sample: the blocker takes a moment to settle.
    last: f32,
}

impl Core {
    fn new(ctx: &Context) -> Core {
        let mut rng = Rng::new(ctx.seed);
        let mut offsets = [0.0; PARTIALS];
        for offset in &mut offsets[HARMONICS..] {
            *offset = rng.unit();
        }
        let tick_rate = ctx.sample_rate / TICK as f32;
        // Slow swirls: two poles at 9 Hz, scaled to unit variance.
        let c = kit::one_pole(9.0, tick_rate);
        let left = c * (2.0 - 2.0 * c + c * c) / ((2.0 - c) * (2.0 - c) * (2.0 - c));
        Core {
            rate: ctx.sample_rate,
            rng,
            set: [0.0; PARAMS],
            now: [0.0; PARAMS],
            glide: kit::time_coef(0.02, tick_rate),
            started: false,
            on: false,
            running: false,
            tick: 0,
            speed: [0.0; 2],
            load: 0.0,
            speed_coef: 1.0,
            load_coef: kit::time_coef(0.03, tick_rate),
            spin: 0.0,
            level: 0.0,
            faded_in: 0.0,
            toned_in: 1.0,
            wobble: [0.0; 2],
            shaft: 0.0,
            shaft_step: 0.0,
            geared: 0.0,
            geared_step: 0.0,
            orders: [0.0; PARTIALS],
            blades: 0.0,
            offsets,
            amps: [0.0; PARTIALS],
            amp_steps: [0.0; PARTIALS],
            jet: 0.0,
            jet_step: 0.0,
            filter: [0.0; 3],
            band: 0.0,
            state: [0.0; 2],
            apart: [0.0; 2],
            boil: [0.0; 2],
            boil_coef: c,
            boil_scale: 1.0 / (0.577 * left.sqrt()),
            dc: kit::DcBlocker::new(10.0, ctx.sample_rate),
            last: 0.0,
        }
    }

    fn set(&mut self, index: usize, value: f32) {
        self.set[index] = value;
        if !self.started {
            self.now[index] = value;
        }
        if index == INERTIA {
            // Never less than a game's frame.
            let tick_rate = self.rate / TICK as f32;
            self.speed_coef = kit::time_coef(0.5 * value.max(0.025), tick_rate);
        }
    }

    fn switch(&mut self, on: bool) {
        self.on = on;
        if on && !self.running {
            self.running = true;
            self.started = false;
            // Settings that changed while it stood still are there already.
            self.now = self.set;
            self.tick = 0;
            self.spin = 0.0;
            self.shaft = self.rng.unit();
        }
    }

    fn stop(&mut self) {
        self.running = false;
        self.on = false;
        self.spin = 0.0;
        self.level = 0.0;
        self.faded_in = 0.0;
        self.amps = [0.0; PARTIALS];
        self.amp_steps = [0.0; PARTIALS];
        self.jet = 0.0;
        self.jet_step = 0.0;
        self.state = [0.0; 2];
        self.apart = [0.0; 2];
        self.dc.reset();
    }

    fn flush(&mut self) {
        kit::flush(&mut self.state);
        kit::flush(&mut self.apart);
        kit::flush(&mut self.boil);
    }

    /// The orders of the shaft its partials are at.
    fn arrange(&mut self, blades: f32) {
        self.blades = blades;
        for h in 0..HARMONICS {
            self.orders[h] = (h + 1) as f32 * blades;
        }
        for h in 0..SIDED {
            let at = HARMONICS + 2 * h;
            self.orders[at] = self.orders[h] - 1.0;
            self.orders[at + 1] = self.orders[h] + 1.0;
        }
        self.orders[12] = 1.0;
        self.orders[13] = 2.0;
        // On the gear's phase.
        self.orders[14] = 1.0;
        self.orders[15] = 2.0;
    }

    fn control(&mut self, speed: f32, load: f32, whistle: f32, tone: f32) {
        if !self.started {
            self.speed = [speed; 2];
            self.load = load;
            self.arrange(self.set[BLADES].max(1.0));
            self.toned_in = 1.0;
        }
        self.started = true;
        for i in 0..PARAMS {
            self.now[i] += self.glide * (self.set[i] - self.now[i]);
        }
        self.speed[0] += self.speed_coef * (speed - self.speed[0]);
        self.speed[1] += self.speed_coef * (self.speed[0] - self.speed[1]);
        self.load += self.load_coef * (load - self.load);
        let tick_rate = self.rate / TICK as f32;
        // Up at a steady pace, down against the air: fast, then slowly.
        if self.on {
            let seconds = self.now[START].max(0.004);
            self.spin = (self.spin + 1.0 / (seconds * tick_rate)).min(1.0);
        } else {
            let seconds = self.now[STOP].max(0.012);
            let pull = (0.15 + 3.0 * self.spin) / (seconds * tick_rate);
            self.spin = (self.spin - pull).max(0.0);
        }
        let now = self.now;
        // Run up smoothly from rest.
        let spin = self.spin * (2.0 - self.spin);
        let turning = if now[START] + now[STOP] > 0.02 {
            spin
        } else {
            1.0
        };
        let speed = self.speed[1] * turning;
        let load = self.load;
        let most = 1.0 / (FADE_SECONDS * tick_rate);
        let open = (spin * 20.0).min(1.0);
        self.faded_in += (open - self.faded_in).max(-most).min(most);
        self.level = smooth(self.faded_in);

        // More steps a second, each of less: noise as strong at every rate.
        let fine = (self.rate / 48_000.0).sqrt();
        for w in 0..2 {
            let from = if w == 0 {
                self.rng.bipolar() * fine
            } else {
                self.wobble[0]
            };
            self.wobble[w] += 0.002 * (48_000.0 / self.rate) * (from - self.wobble[w]);
        }
        let hz = (now[LOW] * turning + (now[HIGH] - now[LOW]) * speed).max(0.2);
        let hz = hz * (1.0 + 0.4 * self.wobble[1]);
        // A change of blades waits until the old ones are silent.
        let blades = self.set[BLADES].max(1.0);
        let change = blades != self.blades;
        let toned = if change { 0.0 } else { 1.0 };
        self.toned_in += (toned - self.toned_in).max(-most).min(most);
        if change && self.amps.iter().all(|a| a.abs() < 1e-4) {
            self.arrange(blades);
        }
        let turn = hz / self.blades / self.rate;
        self.shaft_step = turn.min(0.5);
        self.geared_step = (hz * now[GEAR_RATIO] / self.rate).min(0.5);

        let mut goal = [0.0f32; PARTIALS];
        let shown = self.level * smooth(self.toned_in);
        let loud = tone * (0.3 + 0.7 * speed) * (0.55 + 0.45 * load) * shown;
        let steep = 4.0 - 3.3 * now[SHARP] * (0.7 + 0.3 * load);
        let sides = 0.55 * now[UNEVEN];
        for h in 0..HARMONICS {
            let level = exp2(-steep * ((h + 1) as f32).log2());
            goal[h] = 0.5 * loud * level * (1.0 - 0.4 * sides);
            if h < SIDED {
                goal[HARMONICS + 2 * h] = 0.5 * loud * level.sqrt() * sides * 0.6;
                goal[HARMONICS + 2 * h + 1] = 0.5 * loud * level.sqrt() * sides * 0.5;
            }
        }
        goal[12] = 0.3 * loud * sides;
        goal[13] = 0.2 * loud * sides;
        goal[14] = 0.35 * loud * now[GEAR];
        goal[15] = 0.14 * loud * now[GEAR];
        for i in 0..PARTIALS {
            let step = if i < 14 {
                self.shaft_step
            } else {
                self.geared_step
            };
            // Gone before half the rate, whatever its order.
            let room = 1.0 - (step * self.orders[i].max(0.0) - 0.36) * 10.0;
            let here = if self.orders[i] < 1.0 { 0.0 } else { 1.0 };
            goal[i] *= room.max(0.0).min(1.0) * here;
            self.amp_steps[i] = (goal[i] - self.amps[i]) * (1.0 / TICK as f32);
        }

        // The air: pitch with the speed, power with a high power of it.
        let hz = now[JET_HZ] * (0.12 + 0.88 * speed) * (0.75 + 0.25 * load);
        let hz = (hz * (1.0 + 3.0 * self.wobble[0])).min(0.4 * self.rate);
        let damp = 1.4 * exp2(-6.0 * whistle);
        let g = {
            let w = 0.5 * hz / self.rate;
            kit::sin_cycle(w) / kit::sin_cycle(w + 0.25)
        };
        let a1 = 1.0 / (1.0 + g * (g + damp));
        self.filter = [a1, g * a1, g * g * a1];
        // As loud at every pitch, width and rate.
        self.band = damp * (0.4 * self.rate / (hz * damp)).sqrt().min(40.0 * fine);
        let c = self.boil_coef;
        self.boil[0] += c * (self.rng.bipolar() - self.boil[0]);
        self.boil[1] += c * (self.boil[0] - self.boil[1]);
        let swirl = (1.0 + 0.8 * now[BOIL] * self.boil[1] * self.boil_scale).max(0.0);
        let power = (0.02 + 0.98 * speed * speed) * (0.35 + 0.65 * load);
        let jet = 0.32 * now[JET] * power * swirl * self.level;
        self.jet_step = (jet - self.jet) * (1.0 / TICK as f32);
    }

    fn run(
        &mut self,
        controls: &Controls<'_>,
        (out, side): (&mut [f32], &mut [f32]),
        from: usize,
        to: usize,
    ) {
        for i in from..to {
            if !self.running {
                out[i..to].fill(0.0);
                side[i..to].fill(0.0);
                return;
            }
            if self.tick == 0 {
                let still = self.spin <= 0.0 && self.level <= 0.0;
                if !self.on && still && self.last.abs() < 1e-5 {
                    self.stop();
                    out[i..to].fill(0.0);
                    side[i..to].fill(0.0);
                    return;
                }
                self.control(
                    controls.speed[i],
                    controls.load[i],
                    controls.whistle[i],
                    controls.tone[i],
                );
            }
            self.tick = (self.tick + 1) % TICK;
            (out[i], side[i]) = self.frame();
            self.last = out[i];
        }
    }

    #[inline(always)]
    /// The middle, and the left less it.
    fn frame(&mut self) -> (f32, f32) {
        self.shaft += self.shaft_step;
        if self.shaft >= 1.0 {
            self.shaft -= 1.0;
        }
        self.geared += self.geared_step;
        if self.geared >= 1.0 {
            self.geared -= 1.0;
        }
        let mut parts = [0.0f32; PARTIALS];
        let mut phases = [self.shaft; PARTIALS];
        phases[14] = self.geared;
        phases[15] = self.geared;
        for i in 0..PARTIALS {
            self.amps[i] += self.amp_steps[i];
            parts[i] = self.amps[i] * kit::sin_cycle(phases[i] * self.orders[i] + self.offsets[i]);
        }
        let mut sums = [0.0f32; 4];
        for i in 0..PARTIALS {
            sums[i % 4] += parts[i];
        }
        let tone = sums[0] + sums[1] + sums[2] + sums[3];

        // Each blade cuts the air: a swell that peaks as it passes.
        let pass = 0.5 + 0.5 * kit::sin_cycle(self.shaft * self.blades);
        let pass = pass * pass;
        let chop = 1.0 + self.now[CHOP] * (2.4 * pass * pass - 1.0);
        self.jet += self.jet_step;
        let white = self.rng.bipolar();
        let [a1, a2, a3] = self.filter;
        let v3 = white - self.state[1];
        let v1 = a1 * self.state[0] + a2 * v3;
        let v2 = self.state[1] + a2 * self.state[0] + a3 * v3;
        self.state[0] = 2.0 * v1 - self.state[0];
        self.state[1] = 2.0 * v2 - self.state[1];
        let air = (v1 + 0.45 * v2) * self.band;
        // Steep fronts up, shallow ones down.
        let steep = self.now[CRACKLE];
        let air = (air + 0.8 * steep * air.max(0.0) * air.min(2.5)) * (1.0 - 0.4 * steep);
        let cut = chop.max(0.0) * self.jet;
        // Another such noise on the way to either side.
        let v3 = self.rng.bipolar() - self.apart[1];
        let v1 = a1 * self.apart[0] + a2 * v3;
        let v2 = self.apart[1] + a2 * self.apart[0] + a3 * v3;
        self.apart[0] = 2.0 * v1 - self.apart[0];
        self.apart[1] = 2.0 * v2 - self.apart[1];
        let apart = v1 * self.band * self.now[WIDTH] * 0.8;
        (self.dc.next(1.3 * tone + air * cut), apart * cut)
    }
}

const _: () = assert!(HARMONICS + 2 * SIDED == 12);
