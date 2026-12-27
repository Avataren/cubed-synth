//! The players: how each one's bow and hand move from frame to frame.
//!
//! Nobody's string is drawn here. A player is a place in the cycle beside the others', a
//! loudness, and the noise of a bow; [`super::wave`] makes the sound of all of them out of
//! that.

use crate::modules::kit::{exp2, sin_cycle, time_coef, Rng};

use super::body::SEATS;

/// The most players.
pub const PLAYERS: usize = 24;

/// How far a hand may be off the note, in cents, before it finds it, and how fast that
/// halves: a section's partials are broad as it begins and draw together.
const SCOOP: f32 = 45.0;
const MISS_SECONDS: f32 = 0.05;

/// How quickly what wanders does, in seconds.
const STROLL: f32 = 0.6;

/// How far the corners of the strings are shut as a note begins, in octaves.
const SHUT: f32 = 0.55;

/// How quickly the breath they share does.
const BREATH: f32 = 0.35;

/// Seconds until a note that was begun together is half its players' own.
const TOGETHER: f32 = 0.25;

/// How long the bow's noise takes to come and the turn of a bow to pass, in seconds.
const TURN: f32 = 0.03;

/// What the settings ask of the players.
#[derive(Clone, Copy, Debug)]
pub struct Manner {
    pub players: usize,
    /// How far apart they are in tune, and how far each strays, in cents.
    pub spread: f32,
    pub drift: f32,
    /// Hz and seconds.
    pub vibrato_rate: f32,
    pub vibrato_delay: f32,
    pub release: f32,
    pub stagger: f32,
    pub stroke_rate: f32,
    /// How long the bow scrapes before the string speaks.
    pub settle: f32,
    /// How far the bow digs in, and how much it scrapes.
    pub bite: f32,
    pub scrape: f32,
    /// How long a bow lasts, in seconds: 0 is for ever.
    pub bow: f32,
    /// How much all of them swell and ebb together.
    pub breath: f32,
    /// How strongly a change of bow pressure colours the sound.
    pub pressure: f32,
}

/// What may change from frame to frame.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub hz: f32,
    pub vibrato: f32,
    pub attack: f32,
    pub tremolo: f32,
    pub hair: f32,
    /// How loud the note is.
    pub level: f32,
}

pub type All = [f32; PLAYERS];

/// What they all do in common.
#[derive(Clone, Copy, Default)]
pub struct Together {
    /// How far their middle is off the note, in cents.
    pub cents: f32,
    /// The noise of the hair on the moving string, and that of bows that scrape: amplitudes
    /// where the sound of the strings is 1.
    pub hiss: f32,
    pub scrape: f32,
}

pub struct Players {
    rng: Rng,
    /// Everybody's own chance.
    dice: [u32; PLAYERS],
    pub playing: usize,
    gate: bool,
    /// Seconds since the note began, and since the gate last moved.
    age: f32,
    since: f32,
    /// Cycles ahead of the middle of all, and the loudness, where a crowd's is 1.
    pub ahead: All,
    pub loud: All,
    /// Each player's own: place in the tuning, quickness, delay, first miss.
    tune: All,
    quick: All,
    wait: All,
    miss: All,
    /// The bow arm, two steps of it.
    arm: [All; 2],
    /// The hand: where in the vibrato, how fast and how wide against the others.
    hand: All,
    hand_rate: All,
    hand_width: All,
    /// The strokes of a tremolo, by desk; how far each player is off them, how strong this
    /// one is.
    stroke: [f32; SEATS],
    stroke_rate: [f32; SEATS],
    behind: All,
    last: All,
    strength: All,
    /// How much of a bow is left until it turns.
    turn: All,
    /// How much a bow scrapes.
    catch: All,
    /// What wanders: the pitch and the pressure.
    stray: All,
    sway: All,
    /// How loud the note is, on its way there from the last.
    level: f32,
    /// How far the note lies below middle C, in octaves.
    pub deep: f32,
    /// The breath they share: two slow steps after chance.
    breath: [f32; 2],
    /// How far that opens the corners of the strings, in octaves.
    pub open: f32,
}

impl Players {
    pub fn new(seed: u64) -> Players {
        let mut rng = Rng::new(seed);
        let dice = std::array::from_fn(|_| rng.next_u32() | 1);
        let mut wander = || std::array::from_fn(|_| rng.bipolar() + rng.bipolar() + rng.bipolar());
        let (stray, sway) = (wander(), wander());
        Players {
            rng,
            dice,
            playing: 12,
            gate: false,
            age: 0.0,
            since: 0.0,
            ahead: [0.0; PLAYERS],
            loud: [0.0; PLAYERS],
            tune: [0.0; PLAYERS],
            quick: [1.0; PLAYERS],
            wait: [0.0; PLAYERS],
            miss: [0.0; PLAYERS],
            arm: [[0.0; PLAYERS]; 2],
            hand: [0.0; PLAYERS],
            hand_rate: [1.0; PLAYERS],
            hand_width: [1.0; PLAYERS],
            stroke: [0.0; SEATS],
            stroke_rate: [1.0; SEATS],
            behind: [0.0; PLAYERS],
            last: [0.0; PLAYERS],
            strength: [1.0; PLAYERS],
            turn: [1e9; PLAYERS],
            catch: [0.0; PLAYERS],
            stray,
            sway,
            level: 0.0,
            deep: 0.0,
            breath: [0.0; 2],
            open: 0.0,
        }
    }

    pub fn rng(&mut self) -> &mut Rng {
        &mut self.rng
    }

    /// Nobody's bow is on a string, and none is on its way to one.
    pub fn silent(&self) -> bool {
        !self.gate && self.arm[1][..self.playing].iter().all(|arm| *arm < 4e-4)
    }

    pub fn stop(&mut self) {
        self.gate = false;
        self.arm = [[0.0; PLAYERS]; 2];
        self.loud = [0.0; PLAYERS];
        self.catch = [0.0; PLAYERS];
    }

    /// The conductor's hand comes down. A note tied to the last one (`fresh` is false) keeps
    /// its bows on the strings: the hands move, and the arms only lean in again.
    pub fn start(&mut self, manner: &Manner, fresh: bool, hz: f32) {
        self.gate = true;
        self.age = 0.0;
        self.since = 0.0;
        self.deep = (262.0 / hz).max(1.0).min(8.0).log2();
        let n = manner.players.clamp(1, PLAYERS);
        if fresh {
            self.playing = n;
            self.level = 0.0;
        }
        let rng = &mut self.rng;
        let hop = if n.is_multiple_of(7) { 5 } else { 7 };
        let alone = (n == 1) as u32 as f32;
        for k in 0..n.max(self.playing) {
            // Evenly over the spread, each a little off its place, so that no two notes beat
            // alike and none has a hole in the middle.
            let seat = ((k * hop) % n) as f32 + 0.5 + 0.7 * rng.bipolar();
            self.tune[k] = (1.0 - alone) * 1.7 * (2.0 * seat / n as f32 - 1.0);
            self.quick[k] = exp2(0.3 * rng.bipolar() * (1.0 - 0.7 * alone));
            self.wait[k] = manner.stagger * rng.unit();
            self.miss[k] = SCOOP * (1.0 - 0.6 * alone) * (0.7 * rng.bipolar() - 0.3 * rng.unit());
            self.hand[k] = rng.unit() * (1.0 - alone);
            self.hand_rate[k] = 1.0 + 0.12 * rng.bipolar();
            self.hand_width[k] = 1.0 + 0.4 * rng.bipolar() * (1.0 - 0.6 * alone);
            self.behind[k] = 0.18 * rng.unit();
            self.turn[k] = 0.6 + 0.8 * rng.unit();
            if fresh {
                self.ahead[k] = rng.unit();
                self.catch[k] = 0.0;
            } else {
                self.wait[k] *= 0.5;
            }
        }
        for desk in 0..SEATS {
            self.stroke[desk] = rng.unit();
        }
    }

    /// Where in their cycles the players of a new note begin: of a few ways that chance offers the
    /// one that is nearest to as loud as strangers are on average, as the note speaks and a
    /// little later, when their tunings have taken them on. Else one short note in a few falls
    /// into a hole between them. `loud` tells how loud that is, 1 on average.
    pub fn begin(&mut self, manner: &Manner, hz: f32, loud: impl Fn(&All) -> f32) {
        if self.playing < 3 {
            return;
        }
        let part = hz * std::f32::consts::LN_2 / 1200.0;
        let ways = [0.07, 0.22].map(|time| {
            let slid = MISS_SECONDS * std::f32::consts::LOG2_E * (1.0 - exp2(-time / MISS_SECONDS));
            let own = |k: usize| manner.spread * self.tune[k] + manner.drift * self.stray[k];
            let way: All = std::array::from_fn(|k| part * (own(k) * time + self.miss[k] * slid));
            way
        });
        let mut best = f32::INFINITY;
        for _ in 0..4 {
            let first: All = std::array::from_fn(|_| self.rng.unit());
            let off = ways.iter().map(|way| {
                let power = loud(&std::array::from_fn(|k| first[k] + way[k]));
                (power + 0.1).log2().abs()
            });
            let off = off.sum::<f32>();
            if off < best {
                (best, self.ahead) = (off, first);
            }
            // Within a decibel or so is good enough.
            if off < 0.8 {
                break;
            }
        }
    }

    /// How much they listen to each other, who heed each other by `heed` later on: a note is
    /// begun together, and as loud as the last one.
    pub fn heed(&self, heed: f32) -> f32 {
        heed + (1.0 - heed) * exp2(-self.age / TOGETHER)
    }

    pub fn release(&mut self, manner: &Manner) {
        self.gate = false;
        self.since = 0.0;
        for wait in &mut self.wait {
            // Nobody lifts the bow as late as another may come in.
            *wait = 0.6 * manner.stagger * self.rng.unit();
        }
    }

    /// Settles what everybody does until the next frame, `dt` seconds on.
    #[inline(never)]
    pub fn step(&mut self, manner: &Manner, now: &Moment, dt: f32) -> Together {
        let before = self.since;
        self.age += dt;
        self.since += dt;
        let n = self.playing.next_multiple_of(SEATS).min(PLAYERS);

        // What wanders goes on by chance, always about as far from the middle.
        let keep = exp2(-dt / STROLL);
        let push = 1.7 * (1.0 - keep * keep).sqrt();
        for k in 0..n {
            let dice = &mut self.dice[k];
            *dice ^= *dice << 13;
            *dice ^= *dice >> 17;
            *dice ^= *dice << 5;
            let one = (*dice >> 16) as i32 as f32 * (1.0 / 32_768.0) - 1.0;
            let two = (*dice & 0xffff) as i32 as f32 * (1.0 / 32_768.0) - 1.0;
            self.stray[k] = self.stray[k] * keep + push * one;
            self.sway[k] = self.sway[k] * keep + push * two;
        }

        // The bow arm: two steps in a row, nine tenths there after `attack`. The second is quick
        // as the note begins, for a section is heard from the first moment on.
        let coef = if self.gate {
            time_coef(now.attack * 0.36, 1.0 / dt)
        } else {
            time_coef(manner.release * 0.145, 1.0 / dt)
        };
        let goal = self.gate as u32 as f32;
        let follow = if self.gate { 8.0 } else { 2.5 };
        let settle = -dt / manner.settle.max(0.004);
        // A bow thrown at the string scrapes at once; one that is laid on it hisses no more
        // than it sings.
        let thrown = (0.07 / now.attack.max(0.001)).min(1.0);
        let thrown = thrown * thrown.sqrt();
        for k in 0..n {
            let ready = self.since >= self.wait[k];
            // (They lift their bows less together than they set them down, so a note leaves
            // with a step and then hangs on for a while.)
            let quick = self.quick[k];
            let quick = if self.gate { quick } else { quick * quick };
            let c = ready as u32 as f32 * (coef * quick).min(1.0);
            self.arm[0][k] += c * (goal - self.arm[0][k]);
            let second = (follow * c).min(1.0);
            self.arm[1][k] += second * (self.arm[0][k] - self.arm[1][k]);
            let begins = self.gate && ready && before <= self.wait[k];
            self.catch[k] = if begins {
                // A bow that is on the string already has less to catch.
                1.0 - 0.7 * self.arm[1][k].min(1.0)
            } else {
                // One bow is clean at once, another takes its time.
                self.catch[k] * exp2(settle * self.quick[k] * self.quick[k])
            };
        }

        for desk in 0..SEATS {
            self.stroke[desk] += manner.stroke_rate * self.stroke_rate[desk] * dt;
            if self.stroke[desk] >= 1.0 {
                self.stroke[desk] -= self.stroke[desk].floor();
                self.stroke_rate[desk] = 1.0 + 0.25 * self.rng.bipolar();
            }
        }
        // The bow digs in, and eases: more so into a thick string.
        let dig = 1.0 + manner.bite * (1.0 + 0.8 * self.deep) * exp2(-self.age / 0.3);
        // Whoever plays together swells and ebbs together, in strength and in brightness.
        let push = 1.7 * (dt * (1.0 / BREATH)).sqrt() * (self.rng.bipolar() + self.rng.bipolar());
        let [first, second] = &mut self.breath;
        *first += push - *first * dt * (1.0 / BREATH);
        *second += (*first - *second) * (dt * (2.0 / BREATH)).min(1.0);
        self.open = 0.4 * manner.breath * *second;
        // (A string that is taken hold of gives its lowest partials first.)
        self.open -= SHUT * exp2(-self.age / 0.035);
        let dig = dig * (1.0 + 0.1 * manner.breath * *second).max(0.3);
        self.level = if self.level == 0.0 {
            now.level
        } else {
            self.level + 0.25 * (now.level - self.level)
        };
        let level = self.level * dig / (self.playing as f32).sqrt();
        let age = self.age;
        let begun = exp2(-age / MISS_SECONDS);
        // After the initial catch, the arm relaxes into a lighter stroke. When the
        // bow lifts, friction disappears before the string has stopped vibrating.
        let pressure = manner.pressure;
        let contact = if self.gate {
            1.0
        } else {
            exp2(-self.since / TURN)
        };
        let mut turning = 0.0;
        let mut cents = [0.0; PLAYERS];
        let (mut sum, mut weight, mut hiss, mut noise) = (0.0, 1e-9, 0.0, 0.0);
        for k in 0..self.playing {
            // A desk bows together, more or less, and the bow stops between two strokes. No
            // two strokes are as strong.
            let at = self.stroke[k % SEATS] + self.behind[k];
            let at = at - (at >= 1.0) as u32 as f32;
            if at < self.last[k] {
                self.strength[k] = 1.0 + 0.3 * self.rng.bipolar();
                self.catch[k] = self.catch[k].max(0.08 * now.tremolo * self.arm[1][k]);
            }
            self.last[k] = at;
            let speed = 1.0 - sin_cycle(0.5 * at + 0.25).powi(4);
            let mut stroke = 1.0 - now.tremolo * (1.0 - speed * self.strength[k]);
            if manner.bow > 0.0 {
                self.turn[k] -= dt / manner.bow;
                let off = self.turn[k] * manner.bow * (1.0 / TURN);
                let stopped = exp2(-off * off);
                stroke *= 1.0 - 0.6 * stopped;
                turning += stopped * self.arm[1][k];
                if self.gate && off <= 0.0 && off > -dt / TURN {
                    self.catch[k] = self.catch[k].max(0.22 * pressure * self.arm[1][k]);
                }
                if off < -4.0 {
                    self.turn[k] = 0.6 + 0.8 * self.rng.unit();
                }
            }
            let arm = self.arm[1][k] * (1.0 + 0.13 * self.sway[k]).max(0.3) * stroke;
            self.loud[k] = level * arm;
            hiss += arm;
            let scrapes = self.catch[k] * (thrown + (1.0 - thrown) * self.arm[1][k]);
            noise += scrapes * scrapes;

            self.hand[k] += manner.vibrato_rate * self.hand_rate[k] * dt;
            self.hand[k] -= (self.hand[k] >= 1.0) as u32 as f32;
            // The hand starts to move when the note is there.
            let late = manner.vibrato_delay * self.hand_width[k];
            let ready = ((age - late) * 4.0).max(0.0).min(1.0);
            let vibrato = now.vibrato * self.hand_width[k] * ready * sin_cycle(self.hand[k]);
            let own = manner.spread * self.tune[k] + manner.drift * self.stray[k];
            cents[k] = own + vibrato + self.miss[k] * begun;
            let power = arm * arm + 1e-6;
            sum += power * cents[k];
            weight += power;
        }
        self.loud[self.playing..].fill(0.0);
        // The middle of all moves the wave itself; what is left of each is slow enough to be
        // drawn from frame to frame.
        let middle = sum / weight;
        // (A crowd that hears itself stray together comes half of the way back.)
        let heard = if self.playing > 4 { 0.5 } else { 1.0 };
        let part = now.hz * dt * std::f32::consts::LN_2 / 1200.0;
        for k in 0..self.playing {
            let ahead = self.ahead[k] + part * (cents[k] - middle);
            self.ahead[k] = ahead - ahead.floor();
        }
        let each = 1.0 / self.playing as f32;
        if pressure > 0.0 {
            let relax = 1.0 - exp2(-age / (0.26 + 0.35 * now.attack));
            let lift = 1.0 - contact;
            let easing = 0.42 * relax + 0.5 * lift + 0.4 * turning * each;
            // The wave linearises the change in colour, with a slope up to 2 ln 2.
            self.open = (self.open - pressure * easing).max(-0.7);
            let friction = 1.0 - pressure * lift;
            hiss *= friction;
            noise *= friction * friction;
        }
        Together {
            cents: heard * middle,
            hiss: self.level * now.hair * hiss * each,
            scrape: self.level * manner.scrape * (noise * each).sqrt(),
        }
    }
}
