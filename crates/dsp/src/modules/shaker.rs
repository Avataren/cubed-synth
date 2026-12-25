//! What is shaken, scraped or clapped: many small blows on one hollow thing.
//!
//! - *Beads* in a gourd, a tube, a net of steel balls round a cylinder. They fly with the
//!   hand and strike in a slug where it turns; then they fall over each other and come to
//!   rest. How many strike in a moment is chance (a Poisson process), and as they lose speed
//!   both the number and the force of the blows go down (Cook's shakers, PhISEM).
//! - A *comb*: a stick over the notches of a guiro, the teeth in a vibraslap. The blows come
//!   in order, about evenly, and follow the speed of the stick.
//! - *Hands* that clap: a few blows, each a burst of air, none quite with the others, and
//!   behind them what the place they stand in gives back.
//!
//! Every blow wakes eight resonances of the vessel, each time in another mixture, so that no
//! two grains have the same colour while the whole keeps one. That mixture is what tells
//! beads in a gourd from a hiss that is faded in and out.
//!
//! A stroke has five parts: `swell` (the way to the accent), `hold` (the accent itself, the
//! length of the scrape, the time in which the hands come together), `rest` (how far under it
//! the rest is), `decay` and `ring` (one resonance, after one blow).

use cubed_simd::f32x4;

use super::kit::{self, exp2, sin_cycle, Edge, Gate, Lane, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const MODEL: usize = 1;
const PITCH: usize = 2;
const SPREAD: usize = 3;
const BRIGHTNESS: usize = 4;
const LOWS: usize = 5;
const RING: usize = 6;
const DENSITY: usize = 7;
const CHANCE: usize = 8;
const GRAIN: usize = 9;
const SWELL: usize = 10;
const HOLD: usize = 11;
const RUSH: usize = 12;
const REST: usize = 13;
const DECAY: usize = 14;
const VELOCITY: usize = 15;
const VEL_TONE: usize = 16;
const VARIATION: usize = 17;
const WIDTH: usize = 18;
const GAIN: usize = 19;
const PARAMS: usize = 20;

const BEADS: f32 = 0.0;
const COMB: f32 = 1.0;

/// Envelopes, rates and tunings move this often, counted from the blow.
const TICK: usize = 16;
/// The RMS of a crowd of blows at full force.
const LOUD: f32 = 0.25;
/// The accent gives way to what follows it in this time, in seconds.
const FALL: f32 = 0.0025;
/// The most hands that clap.
const HANDS: usize = 24;
/// Where the eight resonances lie, from the pitch (0) to the top of the spread (1): not
/// evenly, or the ear would hear a scale.
const PLACES: [f32; 8] = [0.0, 0.11, 0.27, 0.38, 0.56, 0.69, 0.87, 1.0];
/// The side each is heard on, at full width.
const SIDES: [f32; 8] = [0.35, -0.6, 0.8, -0.9, 0.7, -0.45, -0.8, 0.95];

pub struct Shaker {
    pitch: Lane,
    brightness: Lane,
    density: Lane,
    decay: Lane,
    gain: Lane,
    gate: Gate,
    core: Core,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl VoiceModule for Shaker {
    const SPEC: NodeSpec = NodeSpec::module(
        "shaker",
        "Shaker",
        Category::Generator,
        &[
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::ParamMod1, "Pitch"),
            modulated(PortId::ParamMod2, "Brightness"),
            modulated(PortId::ParamMod3, "Decay"),
            modulated(PortId::ParamMod4, "Density"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("model", "Model", &["Beads", "Comb", "Hands"], 0),
            ParamSpec::float("pitch", "Pitch", 100.0, 12_000.0, 5_000.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("spread", "Spread", 0.0, 4.0, 1.2).unit("oct"),
            ParamSpec::float("brightness", "Brightness", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("lows", "Lows", 0.0, 1.0, 0.1),
            ParamSpec::float("ring", "Ring", 0.2, 300.0, 3.0)
                .unit("ms")
                .log(),
            ParamSpec::float("density", "Blows", 3.0, 40_000.0, 5_000.0)
                .unit("/s")
                .log()
                .modulated_by(PortId::ParamMod4),
            ParamSpec::float("chance", "Unevenness", 0.0, 1.0, 0.5),
            ParamSpec::float("grain", "Length of a blow", 0.02, 30.0, 0.3)
                .unit("ms")
                .log(),
            ParamSpec::float("swell", "Swell", 0.0, 1.0, 0.01).unit("s"),
            ParamSpec::float("hold", "Hold", 0.0, 2.0, 0.01).unit("s"),
            ParamSpec::float("rush", "Rush", -1.0, 1.0, 0.0),
            ParamSpec::float("rest", "Rest", -60.0, 0.0, -12.0).unit("dB"),
            ParamSpec::float("decay", "Decay", 0.005, 5.0, 0.15)
                .unit("s")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 1.0),
            ParamSpec::float("vel_tone", "Velocity to tone", 0.0, 1.0, 0.5),
            ParamSpec::float("variation", "Variation", 0.0, 1.0, 0.3),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.2),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Shaker {
            pitch: lane(PITCH),
            brightness: lane(BRIGHTNESS),
            density: lane(DENSITY),
            decay: lane(DECAY),
            gain: lane(GAIN),
            gate: Gate::default(),
            core: Core::new(ctx),
            left: vec![0.0; ctx.block_size],
            right: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            PITCH => self.pitch.set(value),
            BRIGHTNESS => self.brightness.set(value),
            DENSITY => self.density.set(value),
            DECAY => self.decay.set(value),
            GAIN => self.gain.set(value),
            _ => self.core.set[index] = value,
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.left.len());
        let core = &mut self.core;
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        while let (false, Some((i, Edge::Off))) = (core.playing, edge) {
            edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
        }
        if !core.playing && edge.is_none() {
            super::silence(outputs, frames);
            return;
        }
        if !core.playing {
            // What was set while it was silent is there at once.
            for lane in [
                &mut self.pitch,
                &mut self.brightness,
                &mut self.density,
                &mut self.decay,
                &mut self.gain,
            ] {
                lane.snap();
            }
        }
        let knobs = Knobs {
            pitch: self.pitch.fill(inputs, frames),
            brightness: self.brightness.fill(inputs, frames),
            density: self.density.fill(inputs, frames),
            decay: self.decay.fill(inputs, frames),
        };
        let gain = self.gain.fill(inputs, frames);
        let (left, right) = (&mut self.left[..frames], &mut self.right[..frames]);
        let mut at = 0;
        loop {
            let to = edge.map_or(frames, |(i, _)| i);
            core.run(&knobs, left, right, at, to);
            at = to;
            let Some((i, what)) = edge else { break };
            if what == Edge::On {
                core.hit(kit::velocity(inputs, i));
            }
            edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
        }
        core.flush();
        for (port, side) in [
            (PortId::AudioOutput0, &left),
            (PortId::AudioOutput1, &right),
        ] {
            if let Some(out) = outputs.get_mut(&port) {
                for ((out, x), gain) in out.iter_mut().zip(side.iter()).zip(gain) {
                    *out = ceiling(*x) * gain;
                }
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

/// Leaves what is below 1 alone and bends the rest under 1.6: a rare pile-up is louder, not
/// a click.
#[inline(always)]
fn ceiling(x: f32) -> f32 {
    let over = (x.abs() - 1.0).max(0.0);
    let bent = over / (1.0 + over * (1.0 / 0.6));
    (x.abs().min(1.0) + bent).copysign(x)
}

/// The block's control signals.
struct Knobs<'a> {
    pitch: &'a [f32],
    brightness: &'a [f32],
    density: &'a [f32],
    decay: &'a [f32],
}

/// The sum of the lanes.
#[inline(always)]
fn four(x: f32x4) -> f32 {
    (x[0] + x[2]) + (x[1] + x[3])
}

/// Eight lanes as two vectors.
#[inline(always)]
fn halves(x: [f32; 8]) -> [f32x4; 2] {
    let [a, b, c, d, e, f, g, h] = x;
    [
        f32x4::from_array([a, b, c, d]),
        f32x4::from_array([e, f, g, h]),
    ]
}

/// `e^-x`.
#[inline(always)]
fn neg_exp(x: f32) -> f32 {
    exp2(x * -std::f32::consts::LOG2_E)
}

/// What an envelope that falls 60 dB in `seconds` keeps after one of `rate` steps a second.
#[inline(always)]
fn keep(seconds: f32, rate: f32) -> f32 {
    neg_exp(6.907_755 / (seconds * rate).max(1e-3))
}

/// The eight resonances: points that turn on a shrinking circle.
struct Vessel {
    re: [f32x4; 2],
    im: [f32x4; 2],
    a: [f32x4; 2],
    b: [f32x4; 2],
    /// How much of a blow each takes.
    take: [f32x4; 2],
    side: [f32x4; 2],
    /// White noise, a stream for each.
    seeds: [[u32; 4]; 2],
    /// What the vessel does not radiate: two one-poles, the middle and the side in one.
    under: [f32x4; 2],
    cut: f32,
    /// What it was tuned for, and how much of a blow it remembers (as a loss per frame).
    tuned: [f32; 6],
    memory: f32,
}

impl Vessel {
    fn new(rng: &mut Rng) -> Vessel {
        let zero = [f32x4::splat(0.0); 2];
        Vessel {
            re: zero,
            im: zero,
            a: zero,
            b: zero,
            take: zero,
            side: zero,
            seeds: [(); 2].map(|_| std::array::from_fn(|_| rng.next_u32() | 1)),
            under: zero,
            cut: 0.0,
            tuned: [0.0; 6],
            memory: 1.0,
        }
    }

    fn silence(&mut self) {
        for state in [&mut self.re, &mut self.im, &mut self.under] {
            *state = [f32x4::splat(0.0); 2];
        }
    }

    /// One frame, struck with a force of `x`: the middle and the side.
    #[inline(always)]
    fn frame(&mut self, x: f32) -> (f32, f32) {
        let force = f32x4::splat(x * (1.0 / 2_147_483_648.0));
        let (mut mid, mut side) = (f32x4::splat(0.0), f32x4::splat(0.0));
        for h in 0..2 {
            let s = &mut self.seeds[h];
            let mut chance = [0.0f32; 4];
            for k in 0..4 {
                s[k] ^= s[k] << 13;
                s[k] ^= s[k] >> 17;
                s[k] ^= s[k] << 5;
                chance[k] = s[k] as i32 as f32;
            }
            let re = self.re[h] + f32x4::from_array(chance) * force * self.take[h];
            let im = self.im[h];
            self.re[h] = re * self.a[h] - im * self.b[h];
            self.im[h] = re * self.b[h] + im * self.a[h];
            mid += self.im[h];
            side += self.im[h] * self.side[h];
        }
        let x = f32x4::from_array([four(mid), four(side), 0.0, 0.0]);
        let cut = f32x4::splat(self.cut);
        self.under[0] += cut * (x - self.under[0]);
        let x = x - self.under[0];
        self.under[1] += cut * (x - self.under[1]);
        let y = x - self.under[1];
        (y[0], y[1])
    }

    fn loudest(&self) -> f32 {
        let mut most = 0.0f32;
        for h in 0..2 {
            for k in 0..4 {
                most = most.max(self.re[h][k].abs()).max(self.im[h][k].abs());
            }
        }
        most.max(self.under[0][0].abs()).max(self.under[1][0].abs())
    }
}

struct Core {
    rate: f32,
    set: [f32; PARAMS],
    /// The blows, drawn from every frame.
    rng: Rng,
    /// The stroke, drawn from once a stroke or a notch: the same at every rate.
    luck: Rng,
    vessel: Vessel,
    playing: bool,
    /// Frames since the stroke began, and to the next look at the controls.
    age: usize,
    tick: usize,
    /// How hard, as a gain and as it colours.
    force: f32,
    soft: f32,
    /// This stroke's own pitch (octaves), length and weights.
    pitch: f32,
    length: f32,
    weights: [f32; 8],
    /// This blow's: a notch, a pair of hands.
    tint: [f32; 8],
    /// The crowd: how likely a blow is in a frame (of 2^32), how strong, and its change.
    likely: u32,
    crowd: f32,
    crowd_step: f32,
    /// A single blow: noise under a falling envelope.
    burst: f32,
    burst_keep: f32,
    /// Notches passed, as a phase, and when the next is due.
    notch: f32,
    due: f32,
    hands: [f32; HANDS],
    clapped: usize,
    /// What the hands leave in the place they stand in.
    echo: f32,
}

impl Core {
    fn new(ctx: &Context) -> Core {
        let mut rng = Rng::new(ctx.seed);
        let vessel = Vessel::new(&mut rng);
        Core {
            rate: ctx.sample_rate,
            set: [0.0; PARAMS],
            rng,
            luck: Rng::new(ctx.seed ^ 0x7368_616b_6572),
            vessel,
            playing: false,
            age: 0,
            tick: 0,
            force: 1.0,
            soft: 0.0,
            pitch: 0.0,
            length: 1.0,
            weights: [1.0; 8],
            tint: [1.0; 8],
            likely: 0,
            crowd: 0.0,
            crowd_step: 0.0,
            burst: 0.0,
            burst_keep: 0.0,
            notch: 0.0,
            due: 0.0,
            hands: [0.0; HANDS],
            clapped: 0,
            echo: 0.0,
        }
    }

    fn stop(&mut self) {
        self.playing = false;
        self.vessel.silence();
        self.crowd = 0.0;
        self.crowd_step = 0.0;
        self.burst = 0.0;
        self.echo = 0.0;
    }

    fn flush(&mut self) {
        let vessel = &mut self.vessel;
        for state in [&mut vessel.re, &mut vessel.im, &mut vessel.under] {
            for half in state {
                kit::flush(half.as_mut_array());
            }
        }
    }

    /// The hand moves.
    fn hit(&mut self, velocity: f32) {
        let set = &self.set;
        self.playing = true;
        self.age = 0;
        self.tick = 0;
        self.force = 1.0 + set[VELOCITY] * (velocity - 1.0);
        self.soft = set[VEL_TONE] * (1.0 - velocity);
        let some = set[VARIATION];
        self.pitch = 0.12 * some * self.luck.bipolar();
        self.length = exp2(0.5 * some * self.luck.bipolar());
        self.weights = std::array::from_fn(|_| kit::db_gain(7.0 * some * self.luck.bipolar()));
        self.tint = [1.0; 8];
        self.vessel.tuned = [0.0; 6];
        self.notch = 0.0;
        self.due = 0.0;
        self.clapped = 0;
        self.echo = 0.0;
    }

    /// Another notch, another pair of hands: another colour.
    fn dye(&mut self, by: f32) {
        self.tint = std::array::from_fn(|_| kit::db_gain(by * self.luck.bipolar()));
        self.vessel.tuned = [0.0; 6];
    }

    /// A single blow of this force.
    fn blow(&mut self, force: f32) {
        self.burst = self.burst.max(0.35 * force).max(force);
    }

    /// The vessel at this pitch, its resonances `tilt` dB louder an octave.
    fn tune(&mut self, base: f32, tilt: f32) {
        let (set, rate) = (&self.set, self.rate);
        let now = [base, tilt, set[SPREAD], set[RING], set[LOWS], set[WIDTH]];
        if now == self.vessel.tuned {
            return;
        }
        let ring = set[RING] * 0.001;
        let (mut a, mut b, mut take) = ([0.0f32; 8], [0.0f32; 8], [0.0f32; 8]);
        let (mut power, mut memory) = (0.0f32, 0.0f32);
        for k in 0..8 {
            let octaves = PLACES[k] * set[SPREAD];
            let hz = base * exp2(octaves);
            let turn = (hz / rate).min(0.47);
            // Small things ring for a shorter time.
            let left = keep(ring * exp2(-0.7 * octaves), rate);
            a[k] = left * sin_cycle(turn + 0.25);
            b[k] = left * sin_cycle(turn);
            let loss = 1.0 - left * left;
            // What is above the rate's reach is not folded back, it is not there.
            let here = if hz < 0.47 * rate { 1.0 } else { 0.0 };
            let level = here * kit::db_gain(tilt * octaves) * self.weights[k] * self.tint[k];
            power += level * level;
            memory += loss * level * level;
            // As loud whatever it keeps: noise builds it up by the root of that.
            take[k] = level * (2.0 * loss).sqrt();
        }
        let power = power.max(1e-6);
        // (The noise in it has an RMS of 0.577.)
        let level = LOUD * 1.732 / power.sqrt();
        let vessel = &mut self.vessel;
        vessel.memory = (memory / power).max(1e-6);
        vessel.a = halves(a);
        vessel.b = halves(b);
        vessel.take = halves(take.map(|t| t * level));
        vessel.side = halves(SIDES.map(|s| s * set[WIDTH]));
        vessel.cut = kit::one_pole(0.8 * base * exp2(-5.0 * set[LOWS]), rate);
        vessel.tuned = now;
    }

    fn control(&mut self, pitch: f32, brightness: f32, density: f32, decay: f32) {
        let set = self.set;
        let rate = self.rate;
        let per_tick = TICK as f32 / rate;
        let seconds = self.age as f32 / rate;
        let soft = self.soft;

        let tilt = 36.0 * (brightness - 0.5) - 26.0 * soft;
        let base = pitch * exp2(self.pitch - 0.4 * soft);
        self.tune(base, tilt);
        let memory = self.vessel.memory;

        // The stroke: how much there is of it now (as an amplitude), and what blows come.
        let grain = set[GRAIN] * 0.001;
        self.burst_keep = neg_exp(1.0 / (grain * rate).max(0.05));
        // A blow as loud at its height as the crowd is on average, times three.
        let single = {
            let loss = 1.0 - self.burst_keep * self.burst_keep;
            2.2 * ((loss + memory) / memory).sqrt()
        };
        let rest = if set[REST] <= -59.9 {
            0.0
        } else {
            kit::db_gain(set[REST])
        };
        let swell = set[SWELL] * self.length * (1.0 + 0.6 * soft);
        let hold = set[HOLD] * self.length;
        let left = |since: f32| neg_exp(6.907_755 * since / decay);
        let density = density * exp2(-1.5 * soft);
        let mut crowd;
        let mut over = false;
        let model = set[MODEL];
        if model == BEADS {
            crowd = if seconds < swell {
                let x = seconds / swell;
                x * x.sqrt()
            } else if seconds < swell + hold {
                1.0
            } else {
                let since = seconds - swell - hold;
                over = left(since) < 1e-5;
                (rest + (1.0 - rest) * neg_exp(since / FALL)) * left(since)
            };
        } else if model == COMB {
            let whole = swell + hold;
            let speed = if seconds < swell {
                0.3 + 0.7 * seconds / swell
            } else {
                exp2(1.6 * set[RUSH] * ((seconds - swell) / hold.max(1e-3) - 0.5))
            };
            // (The last notch is where the stick leaves it.)
            let on = seconds <= whole;
            // How far a tooth's rattle has died away by itself.
            let force = left(seconds);
            if on {
                self.notch += density * speed * per_tick;
                if self.notch >= self.due {
                    self.dye(8.0 * set[CHANCE]);
                    let uneven = 1.0 - 0.75 * set[CHANCE] * self.luck.unit();
                    let ease = (0.4 + 0.6 * speed).min(1.4);
                    self.blow(single * force * uneven * ease);
                    self.due += 1.0 + 0.45 * set[CHANCE] * self.luck.bipolar();
                    self.due = self.due.max(self.notch);
                }
                crowd = rest * force * speed.min(1.5);
            } else {
                over = true;
                crowd = 0.0;
            }
        } else {
            if self.age == 0 {
                self.gather(density * hold);
            }
            let hands = ((density * hold) as usize + 1).min(HANDS);
            self.echo *= keep(decay, rate / TICK as f32);
            if self.clapped < hands && seconds >= self.hands[self.clapped] * hold {
                self.clapped += 1;
                self.dye(14.0 * set[CHANCE]);
                let uneven = 1.0 - 0.6 * set[CHANCE] * self.luck.unit();
                self.blow(single * uneven);
                self.echo += (uneven - self.echo).max(0.0) * 0.7;
            }
            over = self.clapped >= hands && self.echo < 1e-5;
            crowd = rest * self.echo;
        }
        if crowd < 1e-6 {
            crowd = 0.0;
        }
        // Slower beads strike less often and less hard: half of the fall is each.
        let often = if model == BEADS {
            density * crowd.sqrt()
        } else if model == COMB {
            density * 40.0
        } else {
            30_000.0
        };
        let share = (often / rate).max(1e-5).min(1.0);
        self.likely = (share * 4_294_967_040.0) as u32;
        // The fewer there are, the louder each may be, until one is told from the next.
        let each = crowd / (share + 0.12 * memory).sqrt();
        self.crowd_step = (each - self.crowd) * (1.0 / TICK as f32);
        if over && self.burst < 1e-5 && self.crowd < 1e-5 && self.vessel.loudest() < 3e-6 {
            self.stop();
        }
    }

    /// When each of the hands comes, as a part of the time they have: the first at once.
    fn gather(&mut self, count: f32) {
        let n = (count as usize + 1).min(HANDS);
        let chance = self.set[CHANCE];
        for k in 0..n {
            let even = k as f32 / (n.max(2) - 1) as f32;
            let off = chance * 0.9 * self.luck.bipolar() / n as f32;
            self.hands[k] = if k == 0 { 0.0 } else { (even + off).max(0.02) };
        }
        self.hands[..n].sort_unstable_by(f32::total_cmp);
    }

    fn run(
        &mut self,
        knobs: &Knobs<'_>,
        left: &mut [f32],
        right: &mut [f32],
        at: usize,
        to: usize,
    ) {
        let uneven = self.set[CHANCE];
        for i in at..to {
            if !self.playing {
                left[i..to].fill(0.0);
                right[i..to].fill(0.0);
                return;
            }
            if self.tick == 0 {
                self.control(
                    knobs.pitch[i],
                    knobs.brightness[i],
                    knobs.density[i],
                    knobs.decay[i],
                );
            }
            self.tick = (self.tick + 1) % TICK;
            self.age = self.age.saturating_add(1);
            self.crowd += self.crowd_step;
            let mut x = self.burst;
            self.burst *= self.burst_keep;
            if self.rng.next_u32() <= self.likely && self.crowd > 0.0 {
                // Few large ones, many small ones; as loud together as if all were alike.
                let u = self.rng.unit();
                x += self.crowd * (1.0 - uneven + uneven * 2.65 * u * u * u);
            }
            let (mid, side) = self.vessel.frame(x * self.force);
            left[i] = mid + side;
            right[i] = mid - side;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::blow_rig::{center, energy, over, peak, Rig};
    use super::Shaker;

    const RATE: f32 = 48_000.0;

    fn shaker(settings: &[(&str, f32)]) -> Rig<Shaker> {
        Rig::new(RATE, settings)
    }

    /// The energy between two times in ms, for each ms of it.
    fn between(x: &[f32], from: usize, to: usize) -> f32 {
        energy(&x[48 * from..48 * to]) / (to - from) as f32
    }

    /// How many times it rises out of what is left of the blow before.
    fn blows(x: &[f32]) -> usize {
        let loud: Vec<f32> = x.chunks(96).map(energy).collect();
        let most = loud.iter().fold(0.0f32, |a, b| a.max(*b));
        let rises = |w: &&[f32]| w[1] > 0.02 * most && w[1] > 4.0 * w[0];
        loud.windows(2).filter(rises).count() + 1
    }

    #[test]
    fn beads_swell_to_an_accent_and_come_to_rest() {
        let set = [
            ("swell", 0.04),
            ("hold", 0.01),
            ("rest", -14.0),
            ("decay", 0.3),
        ];
        for _ in 0..4 {
            let x = shaker(&set).blow(1.0, 0.6);
            let accent = between(&x, 35, 55);
            assert!(over(accent, between(&x, 0, 10)) > 8.0);
            let after = over(accent, between(&x, 70, 100));
            assert!((8.0..24.0).contains(&after), "{after} dB");
            assert!(over(accent, between(&x, 200, 260)) > after + 6.0);
        }
    }

    #[test]
    fn a_soft_stroke_is_quieter_and_duller() {
        let mut rig = shaker(&[("variation", 0.0)]);
        let strokes = [0.2, 0.5, 1.0].map(|velocity| rig.blow(velocity, 0.4));
        for pair in strokes.windows(2) {
            assert!(over(energy(&pair[1]), energy(&pair[0])) > 4.0);
            assert!(center(&pair[1], RATE) > 1.05 * center(&pair[0], RATE));
        }
    }

    #[test]
    fn strokes_are_alike_and_never_the_same() {
        let mut rig = shaker(&[]);
        let strokes: Vec<_> = (0..12).map(|_| rig.blow(0.8, 0.4)).collect();
        for pair in strokes.windows(2) {
            assert!(pair[0] != pair[1]);
        }
        let loud = strokes.iter().map(|x| over(energy(x), 1.0));
        let (most, least) = loud.fold((-99.0f32, 99.0f32), |(a, b), x| (a.max(x), b.min(x)));
        assert!(most - least < 5.0, "{} dB", most - least);
    }

    #[test]
    fn a_stick_over_a_comb_strikes_as_many_teeth_as_there_are() {
        for (density, teeth) in [(40.0, 16), (80.0, 32)] {
            let set = [
                ("model", 1.0),
                ("density", density),
                ("swell", 0.0),
                ("hold", 0.4),
                ("chance", 0.0),
                ("rest", -60.0),
                ("ring", 1.0),
                ("decay", 5.0),
                ("variation", 0.0),
            ];
            let x = shaker(&set).blow(1.0, 0.6);
            let heard = blows(&x);
            assert!(heard.abs_diff(teeth) <= 2, "{heard} of {teeth}");
            // The stick leaves it: silence at once.
            assert!(over(between(&x, 100, 300), between(&x, 440, 500)) > 60.0);
        }
    }

    #[test]
    fn hands_come_one_after_the_other_and_leave_an_echo() {
        let set = [
            ("model", 2.0),
            ("density", 100.0),
            ("hold", 0.04),
            ("chance", 0.2),
            ("rest", -8.0),
            ("decay", 0.4),
            ("ring", 1.0),
            ("grain", 1.0),
        ];
        let x = shaker(&set).blow(1.0, 0.8);
        assert!((3..=6).contains(&blows(&x[..48 * 45])), "{}", blows(&x));
        let echo = over(between(&x, 0, 45), between(&x, 80, 120));
        assert!((4.0..25.0).contains(&echo), "{echo} dB");
        assert!(over(between(&x, 80, 120), between(&x, 280, 320)) > 20.0);
    }

    #[test]
    fn it_comes_to_an_end() {
        for model in 0..3 {
            let mut rig = shaker(&[("model", model as f32), ("decay", 0.1)]);
            assert!(peak(&rig.blow(1.0, 0.5)) > 0.01);
            let rest = rig.rest(0.1);
            assert!(rest.len() > 4_000 && peak(&rest) == 0.0 && rig.is_done());
        }
    }
}
