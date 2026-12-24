//! Many small sounds: a fire's crackle, rain, gravel under a boot, bubbles, a
//! falling wall, shell cases on concrete, sparks. Each grain is one event, a
//! moment of noise or of ringing at a pitch of its own; when they come is
//! chance, and how it is loaded makes the difference between a drizzle and a
//! fire.
//!
//! - Grains arrive as a Poisson process: the wait for the next one is
//!   exponential, whatever `density` does meanwhile. `cluster` makes them come
//!   in runs: each grain makes the next likelier for a moment (Hawkes' process),
//!   and the whole swells and thins slowly, as fire and wind do.
//! - A grain is a struck resonance (`tone` 1: droplets, glass, coins), a puff of
//!   noise through a broad one (`tone` 0: crackle, grit, splashes), or between.
//!   Large ones are lower and ring longer. `glide` bends the pitch as it rings: a
//!   little up is a bubble (its air shrinks as it rises), far down is a laser.
//! - A grain may bounce: it strikes again, sooner and softer each time.
//! - Where there are more grains than can be told apart, `wash` is their sum: noise
//!   in the same band, following the same swells.
//!
//! As a stream it runs while the note is held; as a burst each note is a shower
//! that begins after `delay`, builds up and dies away in `time`.

use super::kit::{self, exp2, Edge, Gate, Lane, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const MODE: usize = 1;
const DENSITY: usize = 2;
const CLUSTER: usize = 3;
const PITCH: usize = 4;
const SPREAD: usize = 5;
const RING: usize = 6;
const TONE: usize = 7;
const GLIDE: usize = 8;
const RANGE: usize = 9;
const BOUNCE: usize = 10;
const WASH: usize = 11;
const DELAY: usize = 12;
const BUILD: usize = 13;
const TIME: usize = 14;
const WIDTH: usize = 15;
const GAIN: usize = 16;
const PARAMS: usize = 17;

/// Slow things (and pitches) move this often, counted from the start.
const TICK: usize = 16;
/// Grains that sound at once.
const LANES: usize = 16;
/// How long a grain makes others likelier.
const EXCITED: f32 = 0.03;

pub struct Particles {
    density: Lane,
    pitch: Lane,
    ring: Lane,
    tone: Lane,
    gain: Lane,
    gate: Gate,
    core: Core,
    out: Vec<f32>,
    side: Vec<f32>,
}

impl VoiceModule for Particles {
    const SPEC: NodeSpec = NodeSpec::module(
        "particles",
        "Particles",
        Category::Generator,
        &[
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::ParamMod1, "Density"),
            modulated(PortId::ParamMod2, "Pitch"),
            modulated(PortId::ParamMod3, "Ring"),
            modulated(PortId::ParamMod4, "Tone"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("mode", "Mode", &["Stream", "Burst"], 0),
            ParamSpec::float("density", "Density", 0.2, 5_000.0, 30.0)
                .unit("/s")
                .log()
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("cluster", "Clustering", 0.0, 1.0, 0.3),
            ParamSpec::float("pitch", "Pitch", 30.0, 14_000.0, 1_500.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("spread", "Pitch spread", 0.0, 6.0, 2.0).unit("oct"),
            ParamSpec::float("ring", "Ring", 0.5, 3_000.0, 12.0)
                .unit("ms")
                .log()
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("tone", "Tone", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod4),
            ParamSpec::float("glide", "Glide", -5.0, 5.0, 0.0).unit("oct"),
            ParamSpec::float("range", "Dynamics", 0.0, 1.0, 0.5),
            ParamSpec::float("bounce", "Bounce", 0.0, 1.0, 0.0),
            ParamSpec::float("wash", "Wash", 0.0, 1.0, 0.0),
            ParamSpec::float("delay", "Delay", 0.0, 2.0, 0.0).unit("s"),
            ParamSpec::float("build", "Build-up", 0.0, 1.0, 0.0),
            ParamSpec::float("time", "Time", 0.01, 10.0, 0.6)
                .unit("s")
                .log(),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.6),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Particles {
            density: lane(DENSITY),
            pitch: lane(PITCH),
            ring: lane(RING),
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
            DENSITY => self.density.set(value),
            PITCH => self.pitch.set(value),
            RING => self.ring.set(value),
            TONE => self.tone.set(value),
            GAIN => self.gain.set(value),
            _ => self.core.set[index] = value,
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let core = &mut self.core;
        let controls = Controls {
            density: self.density.fill(inputs, frames),
            pitch: self.pitch.fill(inputs, frames),
            ring: self.ring.fill(inputs, frames),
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
                match edge {
                    Edge::On => core.start(kit::velocity(inputs, i)),
                    Edge::Off => core.held = false,
                }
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
        self.core.playing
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

/// The block's control signals.
struct Controls<'a> {
    density: &'a [f32],
    pitch: &'a [f32],
    ring: &'a [f32],
    tone: &'a [f32],
}

type Lanes = [f32; LANES];

/// The grains that sound: each a decaying rotation (its imaginary part is heard),
/// struck, or fed noise under a decaying envelope.
struct Grains {
    re: Lanes,
    im: Lanes,
    a: Lanes,
    b: Lanes,
    puff: Lanes,
    puff_decay: Lanes,
    seeds: [u32; LANES],
    /// Cycles per sample, the rotation's decay, the octaves still to bend and
    /// what a tick leaves of them.
    turn: Lanes,
    decay: Lanes,
    bend: Lanes,
    bend_left: Lanes,
    /// Samples to the next bounce (0: none), the wait after it, and the blow.
    bounce_in: Lanes,
    bounce_wait: Lanes,
    strike: Lanes,
    puff_strike: Lanes,
    /// Where it is, -1 to 1 times half the width.
    place: Lanes,
}

struct Core {
    rate: f32,
    /// The noise: drawn from as often as the rate has it.
    rng: Rng,
    /// When grains come and what they are: drawn from once a grain, so a seed is
    /// the same shower at every rate.
    luck: Rng,
    set: [f32; PARAMS],
    tick: usize,
    held: bool,
    /// How hard the note was struck, as a gain: of what it brings, not of what
    /// still rings.
    force: f32,
    playing: bool,
    /// Samples since the note began.
    age: f32,
    /// The hazard left until the next grain comes, and its rate per sample.
    due: f32,
    hazard: f32,
    burst: f32,
    /// How much likelier the last grains make the next (per second).
    excited: f32,
    excited_decay: f32,
    /// The slow swells: two noises smoothed, and what comes of them.
    drift: [f32; 4],
    swell: f32,
    grains: Grains,
    /// The wash: its level now, where it goes and its filters.
    wash: f32,
    wash_step: f32,
    band: [f32; 4],
    beside: [f32; 3],
    high: f32,
    low: f32,
    quiet: u32,
}

/// `e^-x`.
#[inline(always)]
fn neg_exp(x: f32) -> f32 {
    exp2(x * -std::f32::consts::LOG2_E)
}

impl Grains {
    fn new(rng: &mut Rng) -> Grains {
        let zero = [0.0; LANES];
        Grains {
            re: zero,
            im: zero,
            a: zero,
            b: zero,
            puff: zero,
            puff_decay: zero,
            seeds: std::array::from_fn(|_| rng.next_u32() | 1),
            turn: zero,
            decay: zero,
            bend: zero,
            bend_left: zero,
            bounce_in: zero,
            bounce_wait: zero,
            strike: zero,
            puff_strike: zero,
            place: zero,
        }
    }

    fn silence(&mut self) {
        for lane in [
            &mut self.re,
            &mut self.im,
            &mut self.puff,
            &mut self.bend,
            &mut self.bounce_in,
        ] {
            lane.fill(0.0);
        }
    }

    /// The lane that is heard least.
    fn quietest(&self) -> usize {
        let mut best = (0, f32::INFINITY);
        for i in 0..LANES {
            let waiting = if self.bounce_in[i] > 0.0 {
                self.strike[i] * self.strike[i]
            } else {
                0.0
            };
            let loud = self.re[i] * self.re[i]
                + self.im[i] * self.im[i]
                + self.puff[i] * self.puff[i]
                + waiting;
            if loud < best.1 {
                best = (i, loud);
            }
        }
        best.0
    }

    #[inline(always)]
    fn frame(&mut self) -> (f32, f32) {
        let mut sums = [0.0f32; 4];
        let mut sides = [0.0f32; 4];
        for i in 0..LANES {
            let mut s = self.seeds[i];
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            self.seeds[i] = s;
            let noise = s as i32 as f32 * (1.0 / 2_147_483_648.0);
            let (re, im) = (self.re[i] + noise * self.puff[i], self.im[i]);
            self.puff[i] *= self.puff_decay[i];
            self.re[i] = re * self.a[i] - im * self.b[i];
            self.im[i] = re * self.b[i] + im * self.a[i];
        }
        for i in 0..LANES {
            sums[i % 4] += self.im[i];
            sides[i % 4] += self.im[i] * self.place[i];
        }
        (sums.iter().sum(), sides.iter().sum())
    }

    /// A tick's worth of bending and bouncing, until a blow is the `softest`.
    fn move_on(&mut self, restitution: f32, softest: f32) {
        for i in 0..LANES {
            let step = self.bend[i] * (1.0 - self.bend_left[i]);
            self.bend[i] -= step;
            self.turn[i] = (self.turn[i] * exp2(step)).min(0.46);
            self.a[i] = self.decay[i] * kit::sin_cycle(self.turn[i] + 0.25);
            self.b[i] = self.decay[i] * kit::sin_cycle(self.turn[i]);
        }
        for i in 0..LANES {
            if self.bounce_in[i] > 0.0 {
                self.bounce_in[i] -= TICK as f32;
                if self.bounce_in[i] <= 0.0 {
                    self.strike[i] *= restitution;
                    self.puff_strike[i] *= restitution;
                    self.bounce_wait[i] *= restitution;
                    self.re[i] += self.strike[i];
                    self.puff[i] += self.puff_strike[i];
                    let on = self.strike[i].abs() + self.puff_strike[i] > softest
                        && self.bounce_wait[i] > TICK as f32;
                    self.bounce_in[i] = if on { self.bounce_wait[i] } else { 0.0 };
                }
            }
        }
    }
}

impl Core {
    fn new(ctx: &Context) -> Core {
        let mut rng = Rng::new(ctx.seed);
        let grains = Grains::new(&mut rng);
        Core {
            rate: ctx.sample_rate,
            rng,
            luck: Rng::new(ctx.seed ^ 0x6772_6169_6e73),
            set: [0.0; PARAMS],
            tick: 0,
            held: false,
            force: 1.0,
            playing: false,
            age: 0.0,
            due: 0.0,
            hazard: 0.0,
            burst: 0.0,
            excited: 0.0,
            excited_decay: neg_exp(TICK as f32 / (EXCITED * ctx.sample_rate)),
            drift: [0.0; 4],
            swell: 1.0,
            grains,
            wash: 0.0,
            wash_step: 0.0,
            band: [0.0; 4],
            beside: [0.0; 3],
            high: 0.0,
            low: 0.0,
            quiet: 0,
        }
    }

    fn start(&mut self, velocity: f32) {
        self.force = 1.2 * velocity;
        self.held = true;
        self.playing = true;
        self.age = 0.0;
        self.tick = 0;
        self.quiet = 0;
        self.excited = 0.0;
        // A burst's first grain is there at once.
        self.due = if self.bursts() { 0.0 } else { self.wait() };
    }

    fn stop(&mut self) {
        self.playing = false;
        self.held = false;
        self.grains.silence();
        self.wash = 0.0;
        self.wash_step = 0.0;
        self.band = [0.0; 4];
        self.beside = [0.0; 3];
        self.excited = 0.0;
        self.burst = 0.0;
    }

    fn flush(&mut self) {
        let grains = &mut self.grains;
        kit::flush(&mut grains.re);
        kit::flush(&mut grains.im);
        kit::flush(&mut grains.puff);
        kit::flush(&mut grains.bend);
        kit::flush(&mut self.band);
        kit::flush(&mut self.beside);
    }

    fn bursts(&self) -> bool {
        self.set[MODE] != 0.0
    }

    /// An exponentially distributed hazard.
    fn wait(&mut self) -> f32 {
        -(self.luck.unit().max(1e-7)).ln()
    }

    fn control(&mut self, density: f32, pitch: f32, ring: f32) {
        let tick_rate = self.rate / TICK as f32;
        let cluster = self.set[CLUSTER];
        // Swells of a second or so, and shorter ones on them, each of unit
        // variance.
        for (at, hz) in [(0, 0.5f32), (2, 3.5)] {
            let c = kit::one_pole(hz, tick_rate);
            self.drift[at] += c * (self.rng.bipolar() - self.drift[at]);
            self.drift[at + 1] += c * (self.drift[at] - self.drift[at + 1]);
        }
        let unit = |hz: f32| 1.0 / (0.577 * (0.25 * kit::one_pole(hz, tick_rate)).sqrt());
        let drift = 0.75 * self.drift[1] * unit(0.5) + 0.6 * self.drift[3] * unit(3.5);
        self.swell = exp2((1.7 * cluster * drift).min(3.0));

        let seconds = self.age / self.rate - self.set[DELAY];
        self.burst = if !self.bursts() {
            // A stream opens and closes, over a twentieth of a second.
            let open = self.held as u8 as f32;
            let left = open - self.burst;
            if left.abs() < 1e-3 {
                open
            } else {
                self.burst + left * kit::time_coef(0.017, tick_rate)
            }
        } else if seconds < 0.0 {
            0.0
        } else {
            let time = self.set[TIME];
            let build = 0.3 * self.set[BUILD] * time;
            let risen = if build > 0.0 {
                1.0 - neg_exp(seconds / build)
            } else {
                1.0
            };
            risen * neg_exp(4.6 * seconds / time)
        };
        // Each grain calls up `branch` more on average, so this many of its own
        // accord make up the density asked for.
        let branch = 0.75 * cluster;
        self.excited *= self.excited_decay;
        let own = density * (1.0 - branch) * self.swell * self.burst;
        self.hazard = ((own + self.excited * self.burst) / self.rate).min(0.25);

        // The wash is as loud as grains that dense would be, in their band.
        let half = 0.5 * self.set[SPREAD] + 0.4;
        self.high = kit::one_pole((pitch * exp2(-half)).max(20.0), self.rate);
        let top = (pitch * exp2(half)).min(0.4 * self.rate);
        self.low = kit::one_pole(top, self.rate);
        let fullness = (density * ring * 0.001).min(1.0).sqrt().max(0.05);
        let width = (0.5 * self.rate / (top - pitch * exp2(-half)).max(50.0)).sqrt();
        let rush = (self.swell * self.burst).max(0.0).sqrt();
        let wash = 0.3 * self.force * self.set[WASH] * fullness * width.min(12.0) * rush;
        self.wash_step = (wash - self.wash) * (1.0 / TICK as f32);
        let restitution = 0.4 + 0.45 * self.set[BOUNCE];
        self.grains.move_on(restitution, 0.004 * self.force);
    }

    /// A grain begins.
    fn grain(&mut self, density: f32, pitch: f32, ring: f32, tone: f32) {
        let rate = self.rate;
        let (u, v, w) = (self.luck.unit(), self.luck.bipolar(), self.luck.bipolar());
        let place = self.luck.bipolar();
        // Struck from either side, so that they add up to no offset.
        let side = if self.luck.next_u32() & 1 == 0 {
            1.0
        } else {
            -1.0
        };
        // Few loud ones, many soft ones.
        let height = exp2(self.set[RANGE] * 6.0 * (u.max(1e-3) - 1.0));
        let spread = self.set[SPREAD];
        // The loud ones are the big ones: lower.
        let octaves = spread * (0.5 * v + 0.35 * (0.5 - height));
        let hz = (pitch * exp2(octaves)).max(20.0).min(0.45 * rate);
        let time = ring * 0.001 * exp2(0.7 * w - 0.6 * octaves);
        let time = (time * rate).max(6.0);
        // A noisy grain's resonance is over in a cycle or so, a tonal one's lasts.
        let brief = (0.45 * rate / hz).min(time);
        let lasts = brief * exp2(tone * (time / brief).log2());
        let puff = (1.0 - tone).sqrt();
        // Many at once add up like noise (most of them are far smaller than the
        // largest, which counts here).
        let fall = 8.3 * self.set[RANGE];
        let power = if fall > 0.01 {
            (1.0 - neg_exp(fall)) / fall
        } else {
            1.0
        };
        let crowd = 1.0 / (1.0 + 1.5 * power * density * ring * 0.001).sqrt();
        let height = 0.5 * height * crowd * self.force;
        let i = self.grains.quietest();
        let g = &mut self.grains;
        g.turn[i] = hz / rate;
        g.decay[i] = neg_exp(1.0 / lasts);
        g.a[i] = g.decay[i] * kit::sin_cycle(g.turn[i] + 0.25);
        g.b[i] = g.decay[i] * kit::sin_cycle(g.turn[i]);
        g.bend[i] = self.set[GLIDE];
        g.bend_left[i] = neg_exp(TICK as f32 / time);
        g.strike[i] = height * tone.sqrt() * side;
        // Noise builds the resonance up by the root of how long it lasts.
        g.puff_strike[i] = height * puff * (10.0 / lasts).sqrt();
        g.puff_decay[i] = neg_exp(1.0 / time);
        g.place[i] = 0.9 * self.set[WIDTH] * place;
        g.re[i] += g.strike[i];
        g.puff[i] = g.puff_strike[i];
        g.bounce_in[i] = 0.0;
        if self.set[BOUNCE] > 0.0 {
            let fall = (0.05 + 0.2 * self.luck.unit()) * rate;
            g.bounce_wait[i] = fall * (0.4 + self.set[BOUNCE]);
            g.bounce_in[i] = g.bounce_wait[i];
        }
        let branch = 0.75 * self.set[CLUSTER];
        self.excited += branch / EXCITED;
    }

    fn run(
        &mut self,
        controls: &Controls<'_>,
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
                self.control(controls.density[i], controls.pitch[i], controls.ring[i]);
            }
            self.tick = (self.tick + 1) % TICK;
            self.age += 1.0;
            self.due -= self.hazard;
            if self.due <= 0.0 && self.hazard > 0.0 {
                self.grain(
                    controls.density[i],
                    controls.pitch[i],
                    controls.ring[i],
                    controls.tone[i],
                );
                self.due += self.wait();
            }
            let (mut y, mut apart) = self.grains.frame();
            self.wash += self.wash_step;
            if self.wash > 1e-6 {
                let x = self.rng.bipolar();
                let band = &mut self.band;
                band[0] += self.low * (x - band[0]);
                band[1] += self.low * (band[0] - band[1]);
                band[2] += self.high * (band[1] - band[2]);
                band[3] += self.high * (band[1] - band[2] - band[3]);
                y += (band[1] - band[2] - band[3]) * self.wash;
                let x = self.rng.bipolar();
                let band = &mut self.beside;
                band[0] += self.low * (x - band[0]);
                band[1] += self.low * (band[0] - band[1]);
                band[2] += self.high * (band[1] - band[2]);
                apart += (band[1] - band[2]) * self.wash * self.set[WIDTH];
            }
            out[i] = y;
            side[i] = apart;
            // Over when nothing is held, due or heard for a while.
            let done = if self.bursts() {
                self.age > (self.set[DELAY] + 1.6 * self.set[TIME]) * self.rate
            } else {
                !self.held
            };
            self.quiet = if done && y.abs() < 1e-5 {
                self.quiet + 1
            } else {
                0
            };
            if self.quiet as f32 > 0.4 * self.rate {
                self.stop();
            }
        }
    }
}
