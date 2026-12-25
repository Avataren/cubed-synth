//! The six models. Each looks at its knobs once a tick, says how loud every band of the bed is
//! to be, and strikes the events that begin before the next.
//!
//! The levels of the bands are those of recordings, as are how often something happens, how
//! long it lasts and how far it stands out.

use super::super::kit::{self, exp2, Rng};
use super::parts::*;

/// The knobs, 0 to 1.
#[derive(Clone, Copy, Debug, Default)]
pub struct Knobs {
    pub amount: f32,
    pub detail: f32,
    pub character: f32,
    pub distance: f32,
}

type Bands = [f32; BANDS];
type Lanes = [f32; LANES];

const FIRE: usize = 0;
const RAIN: usize = 1;
pub const THUNDER: usize = 2;
const WIND: usize = 3;
const SEA: usize = 4;

/// Waves on their way at a time.
const WAVES: usize = 4;
/// Places in a brook where air is caught.
const SPOUTS: usize = 6;
/// Pieces of a lightning channel.
const PIECES: usize = 220;

pub struct Models {
    rate: f32,
    tick_rate: f32,
    rng: Rng,
    luck: Rng,
    bed: Bed,
    grains: Grains,
    shocks: Shocks,
    slow: Wander,
    mid: Wander,
    fast: Wander,
    breath: [Drift; 3],
    target: Lanes,
    tick: usize,
    pub playing: bool,
    /// Seconds since the note began.
    age: f32,
    /// What the note brings: 0 to 1.
    force: f32,
    /// How much likelier the last crackles make the next (a second).
    excited: f32,
    howl: [Howl; 3],
    waves: [Wave; WAVES],
    next_wave: f32,
    side_of_wave: f32,
    spouts: [Spout; SPOUTS],
    bolt: Bolt,
}

/// A hole or an edge the wind sings in.
#[derive(Clone, Copy, Default)]
struct Howl {
    re: f32,
    im: f32,
    a: f32,
    b: f32,
    push: f32,
    push_step: f32,
    speed: f32,
}

/// One that comes in, breaks and runs back.
#[derive(Clone, Copy, Default)]
struct Wave {
    on: bool,
    age: f32,
    /// How big, where along the shore, and how long each part of it takes.
    size: f32,
    place: f32,
    rise: f32,
    fall: f32,
    back: f32,
    /// What the bands still have of it.
    left: Bands,
}

/// Where water folds over air: runs of bubbles of about one size.
#[derive(Clone, Copy, Default)]
struct Spout {
    hz: f32,
    place: f32,
    /// Bubbles still to come in this run, and seconds until the next.
    bubbles: u32,
    wait: f32,
    pace: f32,
    level: f32,
}

/// The sound of a lightning channel on its way: when each piece of it arrives, how loud and
/// how dull.
struct Bolt {
    at: [f32; PIECES],
    level: [f32; PIECES],
    far: [f32; PIECES],
    place: [f32; PIECES],
    order: [u16; PIECES],
    count: usize,
    next: usize,
    /// What still rolls about between ground and clouds, by band.
    roll: Lanes,
}

/// A level in dB as a gain.
#[inline(always)]
fn db(x: f32) -> f32 {
    exp2(x * 0.166_096_4)
}

fn between(a: f32, b: f32, x: f32) -> f32 {
    a + (b - a) * x
}

/// From 0 at `a` to 1 at `b`, smoothly.
fn step(a: f32, b: f32, x: f32) -> f32 {
    let x = ((x - a) / (b - a)).max(0.0).min(1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Models {
    pub fn new(rate: f32, seed: u64) -> Models {
        let mut rng = Rng::new(seed);
        let tick_rate = rate / TICK as f32;
        let bed = Bed::new(rate, &mut rng);
        let grains = Grains::new(rate, &mut rng);
        let slow = Wander::new(0.35, tick_rate, &mut rng);
        let mid = Wander::new(2.2, tick_rate, &mut rng);
        let fast = Wander::new(11.0, tick_rate, &mut rng);
        let breath = [0.07, 0.3, 1.4].map(|hz| Drift::new(hz, tick_rate, &mut rng));
        Models {
            rate,
            tick_rate,
            luck: Rng::new(seed ^ 0x6e61_7475_7265),
            rng,
            bed,
            grains,
            shocks: Shocks::new(rate),
            slow,
            mid,
            fast,
            breath,
            target: [0.0; LANES],
            tick: 0,
            playing: false,
            age: 0.0,
            force: 1.0,
            excited: 0.0,
            howl: [Howl::default(); 3],
            waves: [Wave::default(); WAVES],
            next_wave: 0.0,
            side_of_wave: 1.0,
            spouts: [Spout::default(); SPOUTS],
            bolt: Bolt {
                at: [0.0; PIECES],
                level: [0.0; PIECES],
                far: [0.0; PIECES],
                place: [0.0; PIECES],
                order: [0; PIECES],
                count: 0,
                next: 0,
                roll: [0.0; LANES],
            },
        }
    }

    /// The note begins. What goes on already goes on, as loud as the new note has it, but for
    /// thunder: that strikes again.
    pub fn start(&mut self, kind: usize, force: f32, knobs: &Knobs) {
        self.force = force;
        if self.playing && kind != THUNDER {
            return;
        }
        self.playing = true;
        self.age = 0.0;
        self.tick = 0;
        self.excited = 0.0;
        match kind {
            THUNDER => self.strike(knobs),
            SEA => {
                // One is about to break.
                self.waves = [Wave::default(); WAVES];
                self.wave(knobs, 0.75);
                self.next_wave = between(3.5, 5.5, self.luck.unit());
            }
            _ => {}
        }
        for i in 0..SPOUTS {
            let place = (i as f32 + 0.5) / SPOUTS as f32 * 2.0 - 1.0;
            self.spouts[i] = Spout {
                hz: 700.0,
                place: place * 0.9,
                bubbles: 0,
                wait: 0.3 * self.luck.unit(),
                pace: 0.03,
                level: 0.0,
            };
        }
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.bed.silence();
        self.grains.silence();
        self.shocks.silence();
        self.howl = [Howl::default(); 3];
        self.bolt.roll = [0.0; LANES];
    }

    pub fn flush(&mut self) {
        self.bed.flush();
        self.grains.flush();
        self.shocks.flush();
        for howl in &mut self.howl {
            let mut state = [howl.re, howl.im];
            kit::flush(&mut state);
            [howl.re, howl.im] = state;
        }
    }

    pub fn set_width(&mut self, width: f32) {
        self.bed.set_width(width);
    }

    /// One sample of each side.
    #[inline(always)]
    pub fn frame(&mut self, kind: usize, knobs: impl FnOnce() -> Knobs) -> (f32, f32) {
        if self.tick == 0 {
            self.control(kind, &knobs());
        }
        self.tick = (self.tick + 1) % TICK;
        let (mut l, mut r) = self.bed.frame();
        let (gl, gr) = self.grains.frame();
        l += gl;
        r += gr;
        if kind == THUNDER {
            let (sl, sr) = self.shocks.frame();
            l += sl;
            r += sr;
        } else if kind == WIND {
            let noise = self.rng.bipolar();
            for (i, howl) in self.howl.iter_mut().enumerate() {
                howl.push += howl.push_step;
                let re = howl.re + noise * howl.push;
                let im = howl.im;
                howl.re = re * howl.a - im * howl.b;
                howl.im = re * howl.b + im * howl.a;
                let place = [0.5, 0.25, 0.75][i];
                l += howl.im * (1.0 - place);
                r += howl.im * place;
            }
        }
        (l, r)
    }

    fn control(&mut self, kind: usize, knobs: &Knobs) {
        self.age += 1.0 / self.tick_rate;
        self.slow.tick();
        self.mid.tick();
        self.fast.tick();
        self.grains.tick();
        let mut breath = [0.0; 3];
        for (out, drift) in breath.iter_mut().zip(&mut self.breath) {
            *out = drift.tick(&mut self.rng);
        }
        match kind {
            FIRE => self.fire(knobs, &breath),
            RAIN => self.rain(knobs, &breath),
            THUNDER => self.thunder(knobs),
            WIND => self.wind(knobs, &breath),
            SEA => self.sea(knobs, &breath),
            _ => self.brook(knobs, &breath),
        }
        let force = self.force;
        self.target.iter_mut().for_each(|x| *x *= force);
        self.bed.aim(&self.target);
    }

    /// The bed at `levels` (dB), each band moving by itself: by so many dB slowly, a few times
    /// a second, and fast.
    fn lay(&mut self, levels: &Bands, slow: f32, mid: f32, fast: f32, distance: f32) {
        for i in 0..LANES {
            let band = i % BANDS;
            // The air takes the highs first.
            let far = distance * (3.0 + 0.35 * (band as f32) * (band as f32));
            let moves =
                slow * self.slow.value[i] + mid * self.mid.value[i] + fast * self.fast.value[i];
            self.target[i] = db(levels[band] - far + moves);
        }
    }

    /// How many events begin in this tick at `per_second`.
    fn count(&mut self, per_second: f32) -> u32 {
        // Knuth's: the counts are small.
        let end = neg_exp(per_second / self.tick_rate);
        let (mut left, mut n) = (self.luck.unit(), 0);
        while left > end && n < 6 {
            left *= self.luck.unit();
            n += 1;
        }
        n
    }

    fn within(&mut self) -> usize {
        (self.luck.next_u32() as usize) % TICK
    }

    /// Few large and many small: at least 1, ten times that once in ten to the `shape`.
    fn heavy(&mut self, shape: f32, most: f32) -> f32 {
        let u = self.luck.unit().max(1e-5);
        exp2(-u.log2() / shape).min(most)
    }

    // -----------------------------------------------------------------------------------

    /// Flames roar low and flutter, wood snaps. `amount`: how big; `detail`: how much it
    /// crackles; `character`: wet wood, which hisses.
    fn fire(&mut self, k: &Knobs, breath: &[f32; 3]) {
        const FLAMES: Bands = [
            -14.0, -12.5, -12.0, -17.0, -24.0, -28.5, -33.0, -38.0, -39.0, -40.0, -40.0, -43.0,
        ];
        let size = k.amount;
        let mut levels = FLAMES;
        for (i, level) in levels.iter_mut().enumerate() {
            let low = 1.0 - i as f32 / (BANDS - 1) as f32;
            *level += between(-9.0, 4.0, size) * (0.45 + 0.55 * low) + 1.5 * breath[1];
            // Hiss: sap that boils out, now here, now there.
            if i >= 7 {
                let wet = k.character * k.character;
                let boil = (0.6 * breath[1] + 0.8 * breath[2]).max(-1.5).min(1.8);
                *level += 21.0 * k.character * (0.75 + 0.25 * boil) - 4.0 * (1.0 - wet);
            }
        }
        self.lay(&levels, 1.0, 1.4, 1.2, k.distance);
        // The flames flap: the lowest bands together, some five times a second.
        for i in 0..LANES {
            let band = i % BANDS;
            if band < 5 {
                let flap = self.fast.value[5] * 1.5 + self.mid.value[5] * 1.6;
                self.target[i] *= db(flap * (1.0 - 0.14 * band as f32));
            }
        }

        // Snaps come in runs: each makes the next likelier for a moment.
        self.excited *= neg_exp(1.0 / (0.035 * self.tick_rate));
        let crackle = k.detail;
        let rate = 1.5 + 34.0 * crackle * crackle + 6.0 * crackle * size;
        let own = rate * 0.55 * exp2(1.2 * breath[1].min(2.0));
        let near = (1.0 - k.distance) * self.force;
        for _ in 0..self.count(own + self.excited) {
            self.excited = (self.excited + 0.45 / 0.035).min(120.0);
            let wait = self.within();
            let height = self.heavy(1.05, 15.0);
            let level = 0.13 * height * between(0.7, 1.25, crackle) * near;
            let (u, v) = (self.luck.unit(), self.luck.bipolar());
            let place = 0.7 * self.luck.bipolar();
            // The loud ones are the big ones: longer and lower.
            let big = height.log2() / 4.5;
            let hz = 4_600.0 * exp2(1.4 * v - 1.9 * big);
            self.grains.add(
                &Grain {
                    hz,
                    ring: 0.0007 * exp2(1.1 * u + 1.2 * big),
                    tone: level * 0.7,
                    rise: 0.0,
                    burst: 0.0011 * exp2(1.9 * u + 1.1 * big),
                    rough: level * 1.3,
                    bare: level * 2.6,
                    top: 20_000.0 * between(1.0, 0.25, k.distance),
                    place,
                },
                wait,
            );
        }
        // Now and then a log gives: a dull knock with a snap on it.
        for _ in 0..self.count(0.15 + 0.7 * crackle * (0.4 + size)) {
            let wait = self.within();
            let level = 0.12 * exp2(1.3 * self.luck.bipolar()) * near;
            let hz = 190.0 * exp2(1.1 * self.luck.unit());
            let place = 0.4 * self.luck.bipolar();
            self.grains.add(
                &Grain {
                    hz,
                    ring: 0.011,
                    tone: level * 0.8,
                    rise: -6.0,
                    burst: 0.004,
                    rough: level * 1.2,
                    bare: level * 0.8,
                    top: 2_600.0,
                    place,
                },
                wait,
            );
        }
        // Embers: fine ticks nobody counts.
        for _ in 0..self.count(6.0 + 60.0 * crackle * size) {
            let wait = self.within();
            let level = 0.035 * self.heavy(1.3, 8.0) * near;
            let hz = 6_500.0 * exp2(1.2 * self.luck.bipolar());
            let place = self.luck.bipolar();
            self.grains.add(
                &Grain {
                    hz,
                    ring: 0.0004,
                    tone: level,
                    burst: 0.0004,
                    rough: level,
                    bare: level,
                    top: 14_000.0,
                    place,
                    ..NO_GRAIN
                },
                wait,
            );
        }
    }

    /// Countless drops far off are a hiss, those within a few steps are heard one by one.
    /// `amount`: drizzle to downpour; `detail`: the drops nearby; `character`: a tin roof.
    fn rain(&mut self, k: &Knobs, breath: &[f32; 3]) {
        const LIGHT: Bands = [
            -58.0, -46.0, -34.0, -27.0, -23.0, -20.5, -19.5, -19.5, -20.0, -21.0, -22.0, -28.0,
        ];
        const HEAVY: Bands = [
            -29.0, -23.0, -19.0, -16.5, -15.0, -14.0, -13.5, -12.5, -12.0, -12.5, -13.5, -18.0,
        ];
        // Under a roof the sheet is heard, and not the sky.
        const ROOF: Bands = [
            -35.0, -29.0, -24.0, -21.0, -19.5, -17.5, -15.5, -17.5, -21.5, -25.5, -32.0, -43.0,
        ];
        let (amount, roof) = (k.amount, k.character);
        let mut levels = LIGHT;
        for (i, level) in levels.iter_mut().enumerate() {
            let open = between(LIGHT[i], HEAVY[i], amount.sqrt());
            let under = ROOF[i] + between(-13.0, 0.0, amount.sqrt());
            // (Who hears the drops at their feet hears less of the field.)
            let close = 7.0 * k.detail * (1.0 - 0.5 * amount);
            *level = between(open, under, roof) - close + 0.5 * breath[1] + 0.4 * breath[0];
        }
        self.lay(&levels, 0.7, 0.5, 0.35, k.distance);
        let near = (1.0 - k.distance) * self.force;

        // The patter: what falls a few metres away.
        let patter = between(25.0, 210.0, amount) * (1.0 - 0.6 * roof);
        for _ in 0..self.count(patter) {
            let wait = self.within();
            let height = self.heavy(1.7, 9.0);
            let level = between(0.032, 0.05, amount) * height * near * (1.0 - 0.7 * roof);
            let (u, v) = (self.luck.unit(), self.luck.bipolar());
            let place = self.luck.bipolar();
            let hz = 3_600.0 * exp2(1.5 * v - 0.18 * height);
            self.grains.add(
                &Grain {
                    hz,
                    ring: 0.0006 * exp2(1.5 * u),
                    tone: level * 0.4,
                    burst: 0.0009 * exp2(1.5 * u),
                    rough: level * 1.4,
                    bare: level * 0.7,
                    top: 11_000.0,
                    place,
                    ..NO_GRAIN
                },
                wait,
            );
        }
        // The drops nearby: a splat, and from a puddle sometimes a bubble after it.
        let drops = between(2.0, 20.0, k.detail) * between(0.45, 1.0, amount) * k.detail.sqrt();
        for _ in 0..self.count(drops) {
            let wait = self.within();
            let level = 0.55 * self.heavy(1.7, 4.5) * between(0.55, 1.0, amount) * near;
            let (u, v) = (self.luck.unit(), self.luck.bipolar());
            let place = 0.95 * self.luck.bipolar();
            self.grains.add(
                &Grain {
                    hz: 1_500.0 * exp2(1.1 * v),
                    ring: 0.0014,
                    tone: level * 0.3,
                    burst: 0.0032 * exp2(1.8 * u),
                    rough: level * 1.3,
                    bare: level * 0.45,
                    top: 5_000.0,
                    place,
                    ..NO_GRAIN
                },
                wait,
            );
            if self.luck.unit() < 0.3 {
                let after = wait + (0.006 * exp2(self.luck.unit()) * self.rate) as usize;
                let hz = 1_900.0 * exp2(1.1 * self.luck.bipolar());
                self.grains.add(
                    &Grain {
                        hz,
                        ring: 9.0 / hz,
                        tone: level * 0.5,
                        rise: 14.0,
                        place,
                        ..NO_GRAIN
                    },
                    after,
                );
            }
        }
        // The sheet: each drop somewhere else on it, a dull tock that is over at once.
        if roof > 0.0 {
            const SHEET: [f32; 8] = [
                330.0, 470.0, 610.0, 820.0, 1_040.0, 1_290.0, 1_730.0, 2_350.0,
            ];
            for _ in 0..self.count(between(18.0, 130.0, amount) * roof) {
                let wait = self.within();
                let level = 0.12 * self.heavy(1.5, 7.0) * near * roof.sqrt();
                let of = SHEET[(self.luck.next_u32() % 8) as usize];
                let hz = of * exp2(0.12 * self.luck.bipolar());
                let ring = between(0.004, 0.012, self.luck.unit());
                let place = 0.8 * self.luck.bipolar();
                self.grains.add(
                    &Grain {
                        hz,
                        ring,
                        tone: level * 0.75,
                        burst: 0.0012,
                        rough: level * 1.6,
                        bare: level * 0.6,
                        top: 3_200.0,
                        place,
                        ..NO_GRAIN
                    },
                    wait,
                );
            }
        }
    }

    /// Lightning is a crooked line kilometres long: all of it bangs at once, and what is
    /// further away arrives later, duller and softer. That is the crack, the claps and the
    /// rolling. `distance`: from the next field to over the hills; `amount`: how long the
    /// channel is and the echo rolls; `character`: how sharp the crack is.
    fn strike(&mut self, k: &Knobs) {
        let near = exp2(between(130f32.log2(), 4_200f32.log2(), k.distance));
        let length = between(1_500.0, 6_500.0, k.amount);
        let luck = &mut self.luck;
        // From the ground up, in long legs that turn, each in crooked pieces. (Metres; the
        // listener stands at the middle, it strikes ahead.)
        let mut at = [near * 0.2 * luck.bipolar(), near, 0.0f32];
        let mut leg = [0.0f32, 0.0, 1.0];
        let (mut left, mut loud) = (0.0, 1.0);
        let mut first = f32::INFINITY;
        let piece = length / PIECES as f32;
        for i in 0..PIECES {
            if left <= 0.0 {
                left = between(90.0, 480.0, luck.unit());
                // Some legs carry far more than others.
                loud = exp2(1.6 * luck.bipolar());
                // High up it runs along under the cloud.
                let flat = i as f32 / PIECES as f32;
                let up = between(1.2, 0.25, flat) + 0.5 * luck.bipolar();
                leg = [luck.bipolar() * 1.1, luck.bipolar() * 1.1 + 0.3 * flat, up];
                let size = leg.iter().map(|x| x * x).sum::<f32>().sqrt().max(0.1);
                leg = leg.map(|x| x / size);
            }
            left -= piece;
            let from = at;
            for (x, along) in at.iter_mut().zip(leg) {
                *x += piece * (along + 0.45 * luck.bipolar());
            }
            let far = at.iter().map(|x| x * x).sum::<f32>().sqrt().max(30.0);
            // Loud to its side, hardly heard along it.
            let line = [at[0] - from[0], at[1] - from[1], at[2] - from[2]];
            let size = line.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-3);
            let dot = line.iter().zip(at).map(|(a, b)| a * b).sum::<f32>();
            let along = (dot / (size * far)).abs().min(1.0);
            let side = 1.0 - along * along;
            let side = 0.05 + 0.95 * side * side;
            let bolt = &mut self.bolt;
            bolt.at[i] = far / 340.0;
            bolt.level[i] = side * loud * exp2(0.8 * luck.bipolar());
            bolt.far[i] = far;
            bolt.place[i] = (at[0] / far).max(-1.0).min(1.0);
            bolt.order[i] = i as u16;
            first = first.min(bolt.at[i]);
        }
        let bolt = &mut self.bolt;
        for t in &mut bolt.at {
            *t -= first - 0.004;
        }
        // Each strike is another, but none is a whisper: what arrives in its loudest third of
        // a second always adds up to the same.
        let mut most = 0.0f32;
        for i in 0..PIECES {
            let mut sum = 0.0;
            for j in 0..PIECES {
                let late = bolt.at[j] - bolt.at[i];
                if (0.0..0.33).contains(&late) {
                    let level = bolt.level[j] * (near / bolt.far[j]).powf(0.8);
                    sum += level * level;
                }
            }
            most = most.max(sum);
        }
        let even = 1.0 / most.sqrt().max(1e-3);
        bolt.level.iter_mut().for_each(|level| *level *= even);
        let at = &bolt.at;
        bolt.order
            .sort_unstable_by(|a, b| at[*a as usize].total_cmp(&at[*b as usize]));
        bolt.count = PIECES;
        bolt.next = 0;
    }

    fn thunder(&mut self, k: &Knobs) {
        // The further it has come, the less it falls off: loud enough to hear at any distance.
        let near = exp2(between(130f32.log2(), 4_200f32.log2(), k.distance));
        let until = self.age + 1.0 / self.tick_rate;
        // (Over open ground by the strike itself there is little to roll between.)
        let rolls = between(0.006, 0.11, k.distance.sqrt());
        while self.bolt.next < self.bolt.count {
            let i = self.bolt.order[self.bolt.next] as usize;
            if self.bolt.at[i] > until {
                break;
            }
            self.bolt.next += 1;
            let (far, place) = (self.bolt.far[i], self.bolt.place[i]);
            let level = self.bolt.level[i] * (near / far).powf(0.8);
            // What the air leaves.
            let top = (15_000.0 / (1.0 + (far / 330.0).powf(1.45))).max(75.0);
            let seconds = 0.0032 * exp2(0.7 * self.luck.bipolar()) * (1.0 + far / 1_800.0);
            // (A dull shock is a small one: it is made up for.)
            let up = (1.0 + 0.35 * (420.0 / top)).min(2.6);
            let sharp = between(0.5, 1.6, k.character);
            self.shocks.add(
                1.5 * level * up * sharp * self.force,
                seconds,
                top,
                0.8 * place,
            );
            // Close by, the many small branches tear like cloth.
            let tears = (1.0 - far / 1_500.0).max(0.0) * k.character;
            if tears > 0.0 {
                let wait = self.within();
                let level = 2.6 * level * tears * self.force;
                let burst = 0.004 * exp2(1.6 * self.luck.unit());
                self.grains.add(
                    &Grain {
                        hz: 900.0 * exp2(1.2 * self.luck.bipolar()),
                        ring: 0.002,
                        burst,
                        rough: level * 0.8,
                        bare: level,
                        top,
                        place: 0.8 * place,
                        ..NO_GRAIN
                    },
                    wait,
                );
            }
            // It sets the air rolling: every band for its own time.
            for b in 0..BANDS {
                let over = HZ[b] / top;
                let dull = 1.0 / (1.0 + over * over * over);
                let hump = [
                    0.5, 0.9, 1.0, 0.9, 0.7, 0.52, 0.38, 0.26, 0.17, 0.1, 0.05, 0.02,
                ][b];
                let adds = level * level * dull * hump * hump * rolls;
                self.bolt.roll[b] += adds * (1.0 - 0.6 * place);
                self.bolt.roll[b + BANDS] += adds * (1.0 + 0.6 * place);
            }
        }
        let echo = between(0.55, 1.5, k.amount);
        for i in 0..LANES {
            let band = i % BANDS;
            let seconds = [
                1.5, 1.3, 1.0, 0.72, 0.52, 0.38, 0.29, 0.23, 0.18, 0.15, 0.12, 0.1,
            ][band];
            self.bolt.roll[i] *= neg_exp(1.0 / (seconds * 0.5 * echo * self.tick_rate));
            let moves = 2.6 * self.mid.value[i] + 2.8 * self.fast.value[i];
            self.target[i] = self.bolt.roll[i].sqrt() * db(moves);
        }
        let most = self.target.iter().fold(0.0f32, |m, x| m.max(*x));
        if self.bolt.next >= self.bolt.count && most < 3e-5 && self.age > 1.0 {
            self.stop();
        }
    }

    /// `amount`: a breeze to a storm; `detail`: gusts; `character`: how much it howls.
    fn wind(&mut self, k: &Knobs, breath: &[f32; 3]) {
        let gust = 0.55 * breath[0] + 0.65 * breath[1] + 0.3 * breath[2];
        let speed = between(0.09, 1.0, k.amount)
            * exp2(between(0.08, 0.6, k.detail) * gust.max(-2.6).min(1.9));
        let speed = speed.min(1.5);
        // The harder it blows the more of the high there is, and there is never much.
        let corner = 260.0 + 720.0 * speed.powf(1.4);
        let loud = 20.0 * speed.max(0.02).log10() * 1.15;
        let mut levels = [0.0; BANDS];
        for (i, level) in levels.iter_mut().enumerate() {
            let x = HZ[i] / corner;
            let falls = 10.0 * (1.0 + x * x).log10() * 1.45;
            let lows = 2.4 * (1.0 - (i as f32 / 3.0)).max(0.0);
            *level = -12.5 - lows + loud - falls;
            // Leaves and grass: a rustle that comes with the gusts.
            if i >= 7 {
                let rustle = -56.0 + 32.0 * (speed - 0.25).max(0.0).min(0.7);
                let sum = db(*level) + db(rustle - 2.0 * (i as f32 - 9.0).abs());
                *level = 6.020_6 * sum.log2();
            }
        }
        self.lay(&levels, 1.2, 1.3, 0.7, k.distance);
        // It buffets: the lowest bands thump by themselves.
        for i in 0..LANES {
            if i % BANDS < 3 {
                self.target[i] *= db(1.8 * self.fast.value[(i + 7) % LANES] * speed.min(1.0));
            }
        }
        const HOLES: [f32; 3] = [390.0, 610.0, 270.0];
        for (i, howl) in self.howl.iter_mut().enumerate() {
            // Each hears the gust a little later, and not quite the same one.
            let own = speed * exp2(0.22 * self.slow.value[3 + i] + 0.05 * self.mid.value[3 + i]);
            howl.speed += kit::one_pole(0.8, self.tick_rate) * (own - howl.speed);
            let hz = HOLES[i] * (0.62 + 0.75 * howl.speed);
            let wide = hz / between(16.0, 30.0, k.character);
            let decay = neg_exp(std::f32::consts::PI * wide / self.rate);
            howl.a = decay * kit::sin_cycle(hz / self.rate + 0.25);
            howl.b = decay * kit::sin_cycle(hz / self.rate);
            let sings = (howl.speed - 0.18 - 0.09 * i as f32).max(0.0);
            let level = 0.5 * k.character * sings.powf(1.6) * db(1.5 * self.mid.value[9 + i]);
            // (To the same level whatever the width.)
            let push = level * (1.0 - decay * decay).sqrt() * 5.5 * self.force;
            howl.push_step = (push - howl.push) * (1.0 / TICK as f32);
        }
    }

    /// Another wave, `drawn` of the way up already.
    fn wave(&mut self, k: &Knobs, drawn: f32) {
        self.side_of_wave = -self.side_of_wave;
        let luck = &mut self.luck;
        let size = between(0.5, 1.0, luck.unit());
        let mut wave = Wave {
            on: true,
            age: 0.0,
            size,
            place: self.side_of_wave * between(0.1, 0.8, luck.unit()),
            rise: between(1.9, 3.3, luck.unit()) * between(0.8, 1.2, k.amount),
            fall: between(0.8, 1.25, luck.unit()) * between(0.75, 1.3, k.amount),
            back: between(1.6, 3.0, luck.unit()),
            left: [0.0; BANDS],
        };
        wave.age = drawn * wave.rise;
        let slot = (0..WAVES)
            .min_by(|a, b| {
                let left = |i: &usize| {
                    if self.waves[*i].on {
                        -self.waves[*i].age
                    } else {
                        -1e9
                    }
                };
                left(a).total_cmp(&left(b))
            })
            .unwrap_or(0);
        self.waves[slot] = wave;
    }

    /// The surf far along the shore never stops; before it each wave draws up, tumbles from
    /// low to high, hisses out and runs back. `amount`: how high they are; `detail`: foam;
    /// `character`: shingle that the water drags along.
    fn sea(&mut self, k: &Knobs, breath: &[f32; 3]) {
        const SURF: Bands = [
            -38.0, -32.0, -26.0, -21.5, -19.0, -17.0, -17.0, -18.0, -20.5, -24.0, -28.5, -35.0,
        ];
        const CRASH: Bands = [
            -24.0, -17.0, -10.5, -7.0, -5.0, -3.5, -3.5, -5.5, -8.5, -12.0, -16.5, -23.0,
        ];
        let height = k.amount;
        self.next_wave -= 1.0 / self.tick_rate;
        if self.next_wave <= 0.0 {
            self.wave(k, 0.0);
            self.next_wave = between(3.6, 7.0, self.luck.unit()) * between(0.85, 1.25, height);
        }
        let mut energy = [0.0f32; LANES];
        for i in 0..LANES {
            let band = i % BANDS;
            let level = SURF[band] + between(-9.0, 1.0, height) + 1.2 * breath[1];
            energy[i] = db(2.0 * level);
        }
        let mut fizz = 0.0;
        let mut drag = 0.0;
        let mut fizz_place = 0.0;
        for wave in &mut self.waves {
            if !wave.on {
                continue;
            }
            wave.age += 1.0 / self.tick_rate;
            let after = wave.age - wave.rise;
            let tall = db(2.0 * between(-11.0, 1.0, height) + 10.0 * (wave.size - 1.0));
            let run = after / wave.fall;
            for b in 0..BANDS {
                let up = b as f32 / (BANDS - 1) as f32;
                // It draws up as a low murmur, breaks over a third of a second, the low
                // first, and then every band has its own way of dying away: foam is slow.
                let murmur = 0.05 * step(0.0, wave.rise, wave.age) * (1.0 - up);
                let breaks = 0.18 + 0.6 * up;
                let into = if after > 0.0 {
                    step(0.0, breaks * wave.fall, after)
                } else {
                    0.0
                };
                let lasts = wave.fall * between(0.75, 1.55, up);
                let dies = neg_exp((after - 0.25 * wave.fall).max(0.0) / lasts);
                let foam = 0.09 * k.detail * up * step(0.2, 1.5, run);
                let foam = foam * neg_exp((run - 1.5).max(0.0) / 1.6);
                let aim = murmur * neg_exp(after.max(0.0) * 2.0) + into * dies + foam;
                wave.left[b] = aim * db(2.0 * CRASH[b]) * tall;
                // Along the shore: loudest where it breaks, and the break runs on.
                let place = (wave.place * (1.0 - 0.5 * run.max(0.0).min(2.0))).max(-0.9);
                energy[b] += wave.left[b] * (1.0 - 0.75 * place);
                energy[b + BANDS] += wave.left[b] * (1.0 + 0.75 * place);
            }
            let out = step(0.5, 2.0, run) * neg_exp((run - 2.0).max(0.0) / 1.2) * wave.size;
            if out > fizz {
                (fizz, fizz_place) = (out, wave.place);
            }
            let pull = after - 2.0 * wave.fall;
            drag +=
                wave.size * step(0.0, 0.6, pull) * neg_exp((pull - 0.8).max(0.0) / wave.back * 2.5);
            if run > 9.0 {
                wave.on = false;
            }
        }
        for i in 0..LANES {
            let band = i % BANDS;
            let far = k.distance * (2.0 + 0.32 * (band * band) as f32);
            let moves =
                0.9 * self.slow.value[i] + 1.1 * self.mid.value[i] + 0.9 * self.fast.value[i];
            self.target[i] = energy[i].sqrt() * db(moves - far);
        }
        let near = (1.0 - k.distance) * self.force * between(0.5, 1.0, height);
        // Foam: bubbles that burst.
        for _ in 0..self.count(520.0 * fizz * k.detail) {
            let wait = self.within();
            let level = 0.0052 * self.heavy(2.0, 5.0) * near;
            let hz = 4_600.0 * exp2(1.1 * self.luck.bipolar());
            let place = (fizz_place * 0.5 + 0.7 * self.luck.bipolar())
                .max(-1.0)
                .min(1.0);
            self.grains.add(
                &Grain {
                    hz,
                    ring: 0.0006,
                    tone: level,
                    burst: 0.0005,
                    rough: level * 1.4,
                    bare: level * 0.4,
                    place,
                    ..NO_GRAIN
                },
                wait,
            );
        }
        // Shingle: stones that knock as the water runs back.
        for _ in 0..self.count(230.0 * drag * k.character) {
            let wait = self.within();
            let level = 0.011 * self.heavy(1.8, 6.0) * near;
            let hz = 2_300.0 * exp2(0.9 * self.luck.bipolar());
            let place = 0.8 * self.luck.bipolar();
            self.grains.add(
                &Grain {
                    hz,
                    ring: 0.0016,
                    tone: level,
                    burst: 0.0006,
                    rough: level,
                    bare: 0.0,
                    place,
                    ..NO_GRAIN
                },
                wait,
            );
        }
    }

    /// Air that the water folds in and lets go: runs of bubbles that ring at their size's
    /// pitch and rise a little, over a rush. `amount`: a trickle to a torrent; `character`: how
    /// large the stream is (lower, wider); `detail`: how much it gurgles.
    fn brook(&mut self, k: &Knobs, breath: &[f32; 3]) {
        const RUSH: Bands = [
            -42.0, -41.0, -40.0, -41.0, -41.0, -32.0, -27.0, -26.0, -30.0, -34.0, -36.0, -40.0,
        ];
        let (flow, size) = (k.amount, k.character);
        let mut levels = RUSH;
        for (i, level) in levels.iter_mut().enumerate() {
            let low = 1.0 - i as f32 / (BANDS - 1) as f32;
            *level += between(-15.0, 3.5, flow) + size * (13.0 * low - 4.5) + 0.8 * breath[1];
        }
        // It murmurs: the bands around a thousand hertz move a lot, and by themselves.
        self.lay(&levels, 0.8, 1.2, 2.2, k.distance);
        let near = (1.0 - k.distance) * self.force;
        let base = between(1_150.0, 480.0, size);
        let dt = 1.0 / self.tick_rate;
        for i in 0..SPOUTS {
            let mut spout = self.spouts[i];
            spout.wait -= dt;
            while spout.wait <= 0.0 {
                if spout.bubbles == 0 {
                    // A new run: a glug of a few, about one pitch.
                    let u = self.luck.unit();
                    spout.bubbles = 2 + (self.heavy(1.3, 9.0) * between(1.0, 2.4, k.detail)) as u32;
                    spout.hz = base * exp2(1.7 * u * u + 0.45 * self.luck.bipolar());
                    spout.pace = between(0.014, 0.05, self.luck.unit());
                    spout.level = 0.11 * self.heavy(1.6, 5.0) * between(0.45, 1.0, k.detail);
                    let rest = between(0.75, 0.09, flow) * self.heavy(1.6, 6.0);
                    spout.wait += rest * between(1.4, 0.8, k.detail);
                    continue;
                }
                spout.bubbles -= 1;
                spout.wait += spout.pace * exp2(0.9 * self.luck.bipolar());
                // Each run climbs: the hole closes.
                spout.hz *= exp2(0.05 + 0.10 * self.luck.bipolar());
                let hz = spout.hz * exp2(0.28 * self.luck.bipolar());
                let level = spout.level * exp2(1.1 * self.luck.bipolar()) * near;
                let quality = between(4.0, 9.0, self.luck.unit());
                let rises = self.luck.unit();
                let wait = self.within();
                self.grains.add(
                    &Grain {
                        hz,
                        ring: quality / hz,
                        tone: level,
                        rise: rises * rises * 22.0,
                        burst: 0.0015,
                        rough: level * 0.35,
                        place: spout.place + 0.1 * self.luck.bipolar(),
                        ..NO_GRAIN
                    },
                    wait,
                );
            }
            self.spouts[i] = spout;
        }
        // The small ones: a sparkle all over.
        for _ in 0..self.count(between(50.0, 420.0, flow)) {
            let wait = self.within();
            let level = 0.075 * self.heavy(1.2, 9.0) * near * between(0.6, 1.0, flow);
            let hz = between(3_300.0, 1_900.0, size) * exp2(1.35 * self.luck.bipolar());
            let quality = between(3.0, 8.0, self.luck.unit());
            let rise = 26.0 * self.luck.unit().powi(3);
            let place = self.luck.bipolar();
            self.grains.add(
                &Grain {
                    hz,
                    ring: quality / hz,
                    tone: level,
                    rise,
                    burst: 0.0012,
                    rough: level * 0.5,
                    bare: level * 0.55,
                    top: 16_000.0,
                    place,
                },
                wait,
            );
        }
    }
}
