//! The players: when each one's string slips, how loud and at what pitch.

use std::sync::Arc;

use crate::modules::kit::{exp2, sin_cycle, time_coef, Rng, Shared};

/// The most players, and the desks they sit at: a desk shares a body and a place.
pub const PLAYERS: usize = 16;
pub const DESKS: usize = 4;

/// Samples one slip is drawn over, half of them ahead of it: the section runs that late.
pub const TAPS: usize = 16;
const LEAD: usize = TAPS / 2;
/// Places between two samples it is tabulated for.
const PLACES: usize = 64;

/// Seconds from one look at the players to the next, and how many looks until the slow
/// things about one of them (its drift, the weight of its arm) are drawn anew.
const TICK_SECONDS: f32 = 32.0 / 48_000.0;
const ROUND: usize = 16;

/// The deepest a player is off the note, in cents, before the hand finds it.
const SCOOP: f32 = 22.0;
/// It halves in this many seconds.
const MISS_SECONDS: f32 = 0.03;
const PER_E: f32 = std::f32::consts::LOG2_E;

/// When it is looked how loud a note begins, in seconds.
const HEARD_AT: [f32; 2] = [0.03, 0.09];

/// How much of a slip's lateness the next one has too.
const SAME: f32 = 0.6;

/// How far a player goes to meet the others, in cents.
const LEAN: f32 = 11.0;

/// Where in their cycles the players may begin. Phases that fall by chance cancel the fundamental
/// in one note and pile it up in the next: the first four, five, up to all sixteen of a row
/// add up in their first eight partials to about what as many strangers do on average.
const BEGIN: [[f32; PLAYERS]; 4] = [
    [
        0.0, 0.574, 0.689, 0.535, 0.556, 0.336, 0.945, 0.858, 0.906, 0.822, 0.369, 0.805, 0.552,
        0.474, 0.647, 0.341,
    ],
    [
        0.0, 0.611, 0.987, 0.707, 0.188, 0.053, 0.701, 0.809, 0.985, 0.251, 0.562, 0.675, 0.175,
        0.952, 0.896, 0.553,
    ],
    [
        0.0, 0.046, 0.614, 0.119, 0.757, 0.780, 0.593, 0.987, 0.713, 0.460, 0.561, 0.963, 0.309,
        0.693, 0.756, 0.117,
    ],
    [
        0.0, 0.471, 0.395, 0.160, 0.120, 0.983, 0.352, 0.437, 0.868, 0.202, 0.820, 0.449, 0.005,
        0.116, 0.756, 0.941,
    ],
];

/// A pulse with nothing above what the sample rate can carry, by its place between two
/// samples. A slip of the string is one of these, and the sawtooth their running sum.
struct Pulse(Vec<[f32; TAPS]>);

static PULSE: Shared<(), Pulse> = Shared::new();

fn build_pulse() -> Pulse {
    // Flat to a quarter of the sample rate, 60 dB down from its half.
    const CUTOFF: f64 = 0.74;
    let row = |place: usize| {
        let at = |tap: usize| tap as f64 - LEAD as f64 + place as f64 / PLACES as f64;
        let value = |x: f64| {
            let arg = std::f64::consts::PI * CUTOFF * x;
            let sinc = if x == 0.0 { 1.0 } else { arg.sin() / arg };
            let r = (x / LEAD as f64).abs().min(1.0) * std::f64::consts::PI;
            sinc * (0.42 + 0.5 * r.cos() + 0.08 * (2.0 * r).cos())
        };
        let taps: [f64; TAPS] = std::array::from_fn(|t| value(at(t)));
        let sum: f64 = taps.iter().sum();
        taps.map(|x| (x / sum) as f32)
    };
    Pulse((0..=PLACES).map(row).collect())
}

/// What the settings ask of the players.
#[derive(Clone, Copy, Debug)]
pub struct Manner {
    pub players: usize,
    /// How many times the note's pitch each desk plays.
    pub parts: [f32; DESKS],
    /// How far apart they are in tune, and how far each strays, in cents.
    pub spread: f32,
    pub drift: f32,
    /// Hz and seconds.
    pub vibrato_rate: f32,
    pub vibrato_delay: f32,
    pub release: f32,
    pub stagger: f32,
    pub stroke_rate: f32,
    /// How much rougher the string is while the bow catches it, and how far it digs in.
    pub bite: f32,
}

/// What may change from tick to tick.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub hz: f32,
    pub vibrato: f32,
    pub attack: f32,
    pub tremolo: f32,
    pub rosin: f32,
}

type All = [f32; PLAYERS];

/// How many partials the players have in their ear.
pub const HEARD: usize = 4;

/// What the body of each desk does to the first partials of the note, as it is heard in the
/// middle: real and imaginary part, a sawtooth's fall with the partials in it. And the turn of
/// the first in cycles.
#[derive(Clone, Copy, Default)]
pub struct Lean {
    pub partials: [[[f32; DESKS]; 2]; HEARD],
    pub turn: [f32; DESKS],
    /// How much of each desk is on the left and on the right.
    pub sides: [[f32; DESKS]; 2],
}

pub struct Players {
    pulse: Arc<Pulse>,
    rng: Rng,
    dt: f32,
    pub tick: usize,
    playing: usize,
    gate: bool,
    /// Seconds since the note began, and since the gate last moved.
    age: f32,
    since: f32,
    /// Cycles until the string slips, what the last slip was off by, cycles a frame.
    left: All,
    late: All,
    step: All,
    /// Each player's own chance: whose string slips first must not matter to the others.
    dice: [u32; PLAYERS],
    /// Loudness at the start and at the end of the tick.
    from: All,
    to: All,
    /// What the ramp of the sawtooths adds up to at each desk, from and to.
    ramp: [[f32; DESKS]; 2],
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
    /// The strokes of each desk, how far its players are off them, and how strong this one is.
    stroke: [f32; DESKS],
    stroke_rate: [f32; DESKS],
    behind: All,
    bow: All,
    strength: All,
    /// What wanders slowly, and its step in each tick.
    stray: All,
    stray_step: All,
    sway: All,
    sway_step: All,
    turn: usize,
    lean: Lean,
    /// What brings the start of the note to the level of the others.
    even: f32,
    parts: [f32; DESKS],
    /// 1 as the bow catches the string, then falling.
    pub catch: f32,
    rough: All,
}

impl Players {
    pub fn new(sample_rate: f32, seed: u64) -> Players {
        let tick = ((TICK_SECONDS * sample_rate).round() as usize).max(4);
        let mut players = Players {
            pulse: PULSE.get((), build_pulse),
            rng: Rng::new(seed),
            dt: tick as f32 / sample_rate,
            tick,
            playing: 8,
            gate: false,
            age: 0.0,
            since: 0.0,
            left: [0.5; PLAYERS],
            late: [0.0; PLAYERS],
            step: [0.01; PLAYERS],
            dice: [0; PLAYERS],
            from: [0.0; PLAYERS],
            to: [0.0; PLAYERS],
            ramp: [[0.0; DESKS]; 2],
            tune: [0.0; PLAYERS],
            quick: [1.0; PLAYERS],
            wait: [0.0; PLAYERS],
            miss: [0.0; PLAYERS],
            arm: [[0.0; PLAYERS]; 2],
            hand: [0.0; PLAYERS],
            hand_rate: [1.0; PLAYERS],
            hand_width: [1.0; PLAYERS],
            stroke: [0.0; DESKS],
            stroke_rate: [1.0; DESKS],
            behind: [0.0; PLAYERS],
            bow: [0.0; PLAYERS],
            strength: [1.0; PLAYERS],
            stray: [0.0; PLAYERS],
            stray_step: [0.0; PLAYERS],
            sway: [0.0; PLAYERS],
            sway_step: [0.0; PLAYERS],
            turn: 0,
            lean: Lean::default(),
            even: 1.0,
            parts: [1.0; DESKS],
            catch: 0.0,
            rough: [0.0; PLAYERS],
        };
        for k in 0..PLAYERS {
            players.dice[k] = players.rng.next_u32();
            players.stray[k] = players.wander();
            players.sway[k] = players.wander();
        }
        players
    }

    /// Bell-shaped, with a spread of one.
    fn wander(&mut self) -> f32 {
        let rng = &mut self.rng;
        rng.bipolar() + rng.bipolar() + rng.bipolar()
    }

    pub fn silent(&self) -> bool {
        self.arm[1][..self.playing].iter().all(|a| *a < 1e-5)
    }

    pub fn stop(&mut self) {
        self.gate = false;
        self.arm = [[0.0; PLAYERS]; 2];
        self.from = [0.0; PLAYERS];
        self.to = [0.0; PLAYERS];
        self.ramp = [[0.0; DESKS]; 2];
        self.late = [0.0; PLAYERS];
        self.catch = 0.0;
    }

    /// The conductor's hand comes down. `lean`: what each desk's body makes of the first two
    /// partials.
    pub fn start(&mut self, manner: &Manner, lean: Lean, hz: f32) {
        let fresh = self.silent();
        self.playing = manner.players.clamp(1, PLAYERS);
        self.gate = true;
        self.age = 0.0;
        self.since = 0.0;
        self.catch = 1.0;
        let n = self.playing;
        let hop = if n.is_multiple_of(7) { 5 } else { 7 };
        for k in 0..PLAYERS {
            // Evenly over the spread, each a little off its place, so that no two notes beat
            // alike and none has a hole in the middle.
            let seat = ((k * hop) % n) as f32 + 0.5 + 0.7 * self.rng.bipolar();
            self.tune[k] = 1.7 * (2.0 * seat / n as f32 - 1.0);
            self.quick[k] = exp2(0.3 * self.rng.bipolar());
            self.wait[k] = manner.stagger * self.rng.unit();
            self.miss[k] = SCOOP * (0.4 * self.rng.bipolar() - 0.6 * self.rng.unit());
            self.hand[k] = self.rng.unit();
            self.hand_rate[k] = 1.0 + 0.12 * self.rng.bipolar();
            self.hand_width[k] = 1.0 + 0.4 * self.rng.bipolar();
            self.behind[k] = 0.18 * self.rng.unit();
        }
        for desk in 0..DESKS {
            self.stroke[desk] = self.rng.unit();
        }
        if fresh {
            self.lean = lean;
            self.parts = manner.parts;
            (self.left, self.even) = self.begin(n, manner, hz);
            self.late = [0.0; PLAYERS];
        }
    }

    /// Whether the desks play in octaves.
    fn divided(&self) -> bool {
        self.parts != [1.0; DESKS]
    }

    /// Cycles to the first slip of each player: of a few ways to begin, the one that is nearest
    /// to as loud as strangers are on average, in all partials that are heard, as the note
    /// speaks and a little later, when they are where their tuning takes them. And what is
    /// missing to that loudness.
    fn begin(&mut self, n: usize, manner: &Manner, hz: f32) -> (All, f32) {
        let mut best = (f32::INFINITY, [0.5; PLAYERS], 1.0);
        if self.divided() {
            // Each desk is a section of its own.
            let row = BEGIN[self.rng.next_u32() as usize % BEGIN.len()];
            let turn: [f32; DESKS] = std::array::from_fn(|_| self.rng.unit());
            let left = |k: usize| 1.0 - (row[k / DESKS] + turn[k % DESKS]).rem_euclid(1.0);
            return (std::array::from_fn(left), 1.0);
        }
        // Cycles a player is ahead of the note at each of the times.
        let ahead = HEARD_AT.map(|time| {
            let slid = MISS_SECONDS * PER_E * (1.0 - exp2(-time / MISS_SECONDS));
            let part = hz * std::f32::consts::LN_2 / 1200.0;
            let own = |k: usize| manner.spread * self.tune[k] + manner.drift * self.stray[k];
            let way: All = std::array::from_fn(|k| part * (own(k) * time + self.miss[k] * slid));
            way
        });
        for _ in 0..8 {
            let row = BEGIN[self.rng.next_u32() as usize % BEGIN.len()];
            let (turn, back) = (self.rng.unit(), self.rng.bipolar() < 0.0);
            let mut left = [0.5; PLAYERS];
            for (k, left) in left.iter_mut().enumerate() {
                let phase = if back { 1.0 - row[k] } else { row[k] };
                let phase = phase + turn - self.lean.turn[k % DESKS] + 0.05 * self.rng.bipolar();
                *left = 1.0 - phase.rem_euclid(1.0);
            }
            let (mut miss, mut loud) = (0.0, 0.0);
            for ahead in &ahead {
                let (off, power) = self.together(n, &left, ahead);
                miss += off;
                loud += power * (1.0 / HEARD_AT.len() as f32);
            }
            if miss < best.0 {
                best = (miss, left, (1.0 / loud.max(0.1)).sqrt().max(0.7).min(1.4));
            }
        }
        (best.1, best.2)
    }

    /// What the partials of `n` players add up to who have `left` cycles to go, less `ahead`:
    /// how far that is from what strangers are on average, and how much of their power it has.
    fn together(&self, n: usize, left: &All, ahead: &All) -> (f32, f32) {
        let mut sum = [[[0.0f32; 2]; 2]; HEARD];
        let mut mean = [1e-12f32; HEARD];
        for k in 0..n {
            let phase = 1.0 - left[k] + ahead[k];
            let phase = phase - phase.floor();
            let (s, c) = (sin_cycle(phase), sin_cycle(phase + 0.25));
            let (mut re, mut im) = (c, s);
            for (partial, [a, b]) in self.lean.partials.iter().enumerate() {
                let (a, b) = (a[k % DESKS], b[k % DESKS]);
                for (sum, side) in sum[partial].iter_mut().zip(&self.lean.sides) {
                    let side = side[k % DESKS];
                    sum[0] += side * (re * a - im * b);
                    sum[1] += side * (re * b + im * a);
                    mean[partial] += side * side * (a * a + b * b);
                }
                (re, im) = (re * c - im * s, re * s + im * c);
            }
        }
        let power = sum.map(|[l, r]| l[0] * l[0] + l[1] * l[1] + r[0] * r[0] + r[1] * r[1]);
        let off = |power: f32, mean: f32| ((power + 0.01 * mean) / mean).log2().abs();
        let whole: f32 = mean.iter().sum();
        let all = power.iter().sum::<f32>();
        let mut miss = off(all, whole);
        for (power, mean) in power.iter().zip(mean) {
            miss += mean / whole * off(*power, mean);
        }
        (miss, all / whole)
    }

    pub fn release(&mut self, manner: &Manner) {
        self.gate = false;
        self.since = 0.0;
        for k in 0..PLAYERS {
            // Nobody lifts the bow as late as another may come in.
            self.wait[k] = 0.6 * manner.stagger * self.rng.unit();
        }
    }

    /// One player's slow ways, for the next round.
    fn stroll(&mut self, k: usize) {
        // Half of what it was in 0.6 s, always about as far from the middle.
        let keep = exp2(-self.dt * ROUND as f32 / 0.6);
        let push = (1.0 - keep * keep).sqrt();
        let part = 1.0 / ROUND as f32;
        let stray = self.stray[k] * keep + push * self.wander();
        self.stray_step[k] = (stray - self.stray[k]) * part;
        let sway = self.sway[k] * keep + push * self.wander();
        self.sway_step[k] = (sway - self.sway[k]) * part;
    }

    /// Players listen to each other. Left alone, a dozen strings on one note cancel their
    /// fundamental for half a second and pile it up in the next, and the note limps. So each
    /// goes a few cents up or down, towards where the sum of the first two partials is as
    /// strong as it is on average. Returns the cents.
    fn meet(&self, n: usize) -> All {
        let mut wave = [[0.0f32; PLAYERS]; 4];
        let mut sum = [0.0f32; 4];
        let mut power = [0.0f32; 2];
        let lean = &self.lean;
        let [mut one, mut two] = [[[0.0f32; PLAYERS]; 2]; 2];
        for k in 0..n {
            for side in 0..2 {
                one[side][k] = lean.partials[0][side][k % DESKS] * self.to[k];
                two[side][k] = lean.partials[1][side][k % DESKS] * self.to[k];
            }
        }
        for k in 0..n {
            let phase = 1.0 - self.left[k];
            let (s, c) = (sin_cycle(phase), sin_cycle(phase + 0.25));
            let (s2, c2) = (2.0 * s * c, 1.0 - 2.0 * s * s);
            wave[0][k] = c * one[0][k] - s * one[1][k];
            wave[1][k] = s * one[0][k] + c * one[1][k];
            wave[2][k] = c2 * two[0][k] - s2 * two[1][k];
            wave[3][k] = s2 * two[0][k] + c2 * two[1][k];
        }
        for k in 0..n {
            for (sum, wave) in sum.iter_mut().zip(&wave) {
                *sum += wave[k];
            }
            power[0] += wave[0][k] * wave[0][k] + wave[1][k] * wave[1][k];
            power[1] += wave[2][k] * wave[2][k] + wave[3][k] * wave[3][k];
        }
        // How far each partial of the sum is from its mean strength, over the lengths of all
        // the arrows below.
        let pull = |re: f32, im: f32, power: f32| {
            let size = (re * re + im * im).sqrt();
            let short = (1.0 - size / (power.sqrt() + 1e-9)).max(-1.0);
            let each = (power / n as f32).sqrt();
            short / ((size + 0.1 * power.sqrt()) * each + 1e-12)
        };
        let first = LEAN * pull(sum[0], sum[1], power[0]);
        let second = 0.5 * LEAN * pull(sum[2], sum[3], power[1]);
        std::array::from_fn(|k| {
            // The sine of the angle from the player to the sum, times both lengths.
            let one = wave[0][k] * sum[1] - wave[1][k] * sum[0];
            let two = wave[2][k] * sum[3] - wave[3][k] * sum[2];
            (first * one + second * two).max(-LEAN).min(LEAN)
        })
    }

    /// Settles what everybody does until the next look.
    pub fn look(&mut self, manner: &Manner, now: &Moment, sample_rate: f32) {
        let dt = self.dt;
        self.turn = (self.turn + 1) % ROUND;
        self.stroll(self.turn);
        self.age += dt;
        self.since += dt;
        self.catch *= exp2(-dt / 0.022);
        let since = self.since;
        let n = self.playing.next_multiple_of(4).min(PLAYERS);

        // The bow arm: two slow steps in a row, a curve that starts gently and is nine
        // tenths there after `attack`.
        let coef = if self.gate {
            time_coef(now.attack * 0.36, 1.0 / dt)
        } else {
            time_coef(manner.release * 0.145, 1.0 / dt)
        };
        let goal = self.gate as u32 as f32;
        for k in 0..n {
            let c = if since >= self.wait[k] {
                (coef * self.quick[k]).min(1.0)
            } else {
                0.0
            };
            self.arm[0][k] += c * (goal - self.arm[0][k]);
            let second = (2.5 * c).min(1.0);
            self.arm[1][k] += second * (self.arm[0][k] - self.arm[1][k]);
        }
        if !self.gate && self.silent() {
            self.arm = [[0.0; PLAYERS]; 2];
        }

        let meet = if self.divided() {
            [0.0; PLAYERS]
        } else {
            self.meet(n)
        };
        let cycles = now.hz / sample_rate;
        let age = self.age;
        let begun = exp2(-age / MISS_SECONDS);
        // The bow digs in, and eases.
        let dig = 1.0 + manner.bite * exp2(-age / 0.35);
        let even = 1.0 + (self.even - 1.0) * exp2(-age / 0.25);
        let level = dig * even / (self.playing as f32).sqrt();
        for k in 0..n {
            self.stray[k] += self.stray_step[k];
            self.sway[k] += self.sway_step[k];
            self.hand[k] += manner.vibrato_rate * self.hand_rate[k] * dt;
            self.hand[k] -= (self.hand[k] >= 1.0) as u32 as f32;
            // The hand starts to move when the note is there.
            let late = manner.vibrato_delay * self.hand_width[k];
            let ready = ((age - late) * 4.0).max(0.0).min(1.0);
            let vibrato = now.vibrato * self.hand_width[k] * ready * sin_cycle(self.hand[k]);
            let miss = self.miss[k] * begun;
            let own = manner.spread * self.tune[k] + manner.drift * self.stray[k];
            let cents = own + vibrato + miss + meet[k];
            let cycles = cycles * self.parts[k % DESKS];
            self.step[k] = (cycles * exp2(cents * (1.0 / 1200.0))).min(0.48);
        }
        for desk in 0..DESKS {
            self.stroke[desk] += manner.stroke_rate * self.stroke_rate[desk] * dt;
            if self.stroke[desk] >= 1.0 {
                // (No more than one stroke in a tick, also at 8 kHz.)
                self.stroke[desk] -= self.stroke[desk].floor();
                self.stroke_rate[desk] = 1.0 + 0.25 * self.rng.bipolar();
            }
        }
        for k in 0..n {
            // A desk bows together, more or less, and the bow stops between two strokes. No
            // two strokes are as strong.
            let at = self.stroke[k % DESKS] + self.behind[k];
            let at = at - (at >= 1.0) as u32 as f32;
            if at < self.bow[k] {
                self.strength[k] = 1.0 + 0.3 * self.rng.bipolar();
            }
            self.bow[k] = at;
            let still = sin_cycle(0.5 * at + 0.25).powi(4);
            let speed = 1.0 - still;
            let stroke = 1.0 - now.tremolo * (1.0 - speed * self.strength[k]);
            self.from[k] = self.to[k];
            let arm = self.arm[1][k] * (1.0 + 0.13 * self.sway[k]).max(0.3);
            self.to[k] = level * arm * stroke;
            self.rough[k] = now.tremolo * (1.0 - speed);
        }
        for k in self.playing..n {
            self.to[k] = 0.0;
        }
        self.ramp[0] = self.ramp[1];
        self.ramp[1] = [0.0; DESKS];
        for k in 0..n {
            self.ramp[1][k % DESKS] += 2.0 * self.to[k] * self.step[k];
        }
        // How unevenly the string lets go, as a part of the cycle: a cycle of a low string is
        // long, and the rosin holds and gives in its own time.
        let grain = 0.02 * (now.hz * (1.0 / 440.0)).max(0.05).min(4.0).sqrt();
        for k in 0..n {
            let caught = manner.bite * (self.catch + self.rough[k]);
            self.rough[k] = grain * (now.rosin + 3.0 * caught);
        }
    }

    /// What the sawtooths fall by in a frame at each desk, at the tick's start and its end.
    pub fn ramp(&self) -> [[f32; DESKS]; 2] {
        self.ramp
    }

    /// Draws the slips of the next `frames` frames, the `done`th of the tick and on, into
    /// the desks' buffers from `at`.
    pub fn slips(&mut self, desks: &mut [Vec<f32>; DESKS], at: usize, done: usize, frames: usize) {
        let part = 1.0 / self.tick as f32;
        for k in 0..self.playing {
            let step = self.step[k];
            let span = step * frames as f32;
            let mut left = self.left[k];
            let (from, more) = (self.from[k], (self.to[k] - self.from[k]) * part);
            while left <= span {
                let time = (left / step).max(0.0);
                let frame = (time.ceil() as usize).clamp(1, frames);
                let ago = frame as f32 - time;
                let level = 2.0 * (from + more * (done as f32 + time));
                if level > 1e-7 {
                    let place = ago.max(0.0).min(1.0) * PLACES as f32;
                    let row = (place as usize).min(PLACES - 1);
                    let f = place - row as f32;
                    let first = at + frame - 1;
                    let out = desks[k % DESKS][first..first + TAPS].as_chunks_mut::<4>().0;
                    let a = self.pulse.0[row].as_chunks::<4>().0;
                    let b = self.pulse.0[row + 1].as_chunks::<4>().0;
                    for t in 0..TAPS / 4 {
                        for j in 0..4 {
                            out[t][j] += level * (a[t][j] + f * (b[t][j] - a[t][j]));
                        }
                    }
                }
                // Not from cycle to cycle anew: that would hiss between the partials.
                let dice = &mut self.dice[k];
                *dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let chance = *dice as i32 as f32 * (1.0 / 2_147_483_648.0);
                let late = SAME * self.late[k] + self.rough[k] * chance;
                left += 1.0 + late - self.late[k];
                self.late[k] = late;
            }
            self.left[k] = left - span;
        }
    }
}
