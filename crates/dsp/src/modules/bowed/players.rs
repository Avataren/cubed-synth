//! The players: what each one's bow and left hand do, and when.

use super::arm::{Arm, Breath, Way};
use super::body::{times, FIRSTS};
use super::room::Lean;
use super::strings::{self, Bow, Four, Scratch, FOUR, SHORTEST};
use crate::modules::kit::{exp2, one_pole, sin_cycle, time_coef, Rng};
use crate::phrase::Phrase;
use cubed_simd::f32x4;

/// The most players, and the desks they sit at: a desk shares a body and a place.
pub const PLAYERS: usize = 16;
pub const DESKS: usize = FOUR;
const ROWS: usize = PLAYERS / FOUR;

/// Seconds from one look at the players to the next, and how many looks until the slow
/// things about one of them are drawn anew.
const TICK_SECONDS: f32 = 128.0 / 48_000.0;
const ROUND: usize = 16;
/// The most frames between two looks, at any rate.
pub const MOST_TICK: usize = 512;

/// The deepest a player is off the note, in cents, before the hand finds it.
const SCOOP: f32 = 22.0;
/// It halves in this many seconds.
const MISS_SECONDS: f32 = 0.03;
/// How long a bow takes to turn round.
const TURN_SECONDS: f32 = 0.075;
/// How slow it is in the middle of that, and how light: a good player hides the turn, so that a
/// long note only dips. (In a tremolo it all but stops.)
const SLOWEST: f32 = 0.7;
const LIGHTEST: f32 = 0.75;

/// How long the scrape of a note's beginning lasts, and how long it is stronger and brighter
/// than the rest of it, in seconds to a third.
const SCRAPE_SECONDS: f32 = 0.035;
const ACCENT_SECONDS: f32 = 0.09;
/// The scrape by itself: noise that falls from the first corner on, more from the last, with
/// nothing below the middle one, in Hz.
const SCRAPE_HZ: [f32; 3] = [700.0, 600.0, 2_000.0];
/// A bow that has the string in so many seconds or less starts at its full speed.
const AT_ONCE: f32 = 0.012;

/// How soon a note has died away, as `release` has it, that a breath and another note follow.
const PASSED_SECONDS: f32 = 0.03;
/// How much less a stroke scrapes that begins softly after another.
const SMOOTHER: f32 = 0.7;
/// How long into a note it may turn out that it follows another.
const LATE_SECONDS: f32 = 0.03;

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
    /// Seconds a bow lasts, and strokes a second of a tremolo.
    pub stroke: f32,
    pub strokes: f32,
    /// How the bow is set on the string: 0 on the wave it is to settle on, 1 on a string at
    /// rest.
    pub bite: f32,
    /// How much the arm of somebody alone lives, and how much of a breath it takes between two
    /// strokes, 0 to 1.
    pub alive: f32,
    pub breath: f32,
}

/// What may change from tick to tick.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    pub hz: f32,
    pub vibrato: f32,
    pub attack: f32,
    pub tremolo: f32,
    pub hair: f32,
    /// How hard the bow presses, and how far from the bridge it is, as a part of the string.
    pub force: f32,
    pub place: f32,
    /// How far a stroke swells as it begins, before it eases to what the note is held at.
    pub accent: f32,
    /// What the instrument played before the note, and whether another one follows.
    pub phrase: Phrase,
}

type All = [f32; PLAYERS];

pub struct Players {
    rng: Rng,
    dt: f32,
    pub tick: usize,
    playing: usize,
    gate: bool,
    /// Seconds since the note began, and since the gate last moved.
    age: f32,
    since: f32,
    fresh: bool,
    rows: Vec<Four>,
    /// The noise of the hair.
    chance: [u32; FOUR],
    grain: Vec<f32x4>,
    desk: Box<[Scratch; 2]>,
    bows: [Bow; ROWS],
    hz: f32,
    sag: [f32; ROWS],
    /// Each player's own: place in the tuning, quickness, delay, first miss, place of the bow.
    tune: All,
    quick: All,
    wait: All,
    miss: All,
    place: [f32; ROWS],
    /// The bow arm, two steps of it.
    arm: [All; 2],
    /// What it does if there is only one.
    alone: Arm,
    /// How much further a note is let go that another one follows, against its release.
    hurry: f32,
    /// The hand: where in the vibrato, how fast and how wide against the others.
    hand: All,
    hand_rate: All,
    hand_width: All,
    /// How long until the bow turns, and how far it is in its turn (1 is done).
    left: All,
    turning: All,
    strength: All,
    /// Whether a player has come in.
    come: All,
    /// What wanders slowly, and its step in each tick.
    stray: All,
    stray_step: All,
    sway: All,
    sway_step: All,
    turn: usize,
    /// The noise of the hair by itself: how loud, how dull, and its filter.
    bite: f32,
    dull: [f32; 3],
    low: [f32x4; 3],
    /// What a hand on the strings leaves of them: 1 until the release is over.
    damped: f32,
    /// What is missing to an even loudness as the note begins.
    even: f32,
    /// How much stronger than the rest of it the note begins.
    pub accent: f32,
    /// 1 as the bow catches the string, then falling.
    pub catch: f32,
}

/// How much farther apart in cents players of low notes are. In Hz they are nearer to each other
/// all the same: so near that a note would be over before their beating had evened out.
fn wider(hz: f32) -> f32 {
    (262.0 / hz).max(1.0).min(1.7)
}

/// How far below middle C a note lies.
fn octaves_deep(hz: f32) -> f32 {
    (262.0 / hz).max(1.0).log2()
}

/// Cosine and sine of so many turns, for the players of some rows.
fn waves(turns: &All, rows: usize) -> [[f32x4; 2]; ROWS] {
    let mut waves = [[f32x4::splat(0.0); 2]; ROWS];
    let (mut cosine, mut sine) = ([0.0; PLAYERS], [0.0; PLAYERS]);
    for (row, wave) in waves[..rows].iter_mut().enumerate() {
        let four = FOUR * row..FOUR * (row + 1);
        let (cosine, sine) = (&mut cosine[four.clone()], &mut sine[four.clone()]);
        for ((c, s), turns) in cosine.iter_mut().zip(sine.iter_mut()).zip(&turns[four]) {
            *c = sin_cycle(turns + 0.25);
            *s = sin_cycle(*turns);
        }
        *wave = [f32x4::from_slice(cosine), f32x4::from_slice(sine)];
    }
    waves
}

impl Players {
    pub fn new(sample_rate: f32, seed: u64) -> Players {
        // (The room takes four frames at once at half the rate.)
        let tick = (0.125 * TICK_SECONDS * sample_rate).round() as usize * 8;
        let tick = tick.clamp(8, MOST_TICK);
        let mut rng = Rng::new(seed);
        let chance = std::array::from_fn(|_| rng.next_u32() | 1);
        let rows = (0..ROWS).map(|_| Four::new(sample_rate)).collect();
        let mut players = Players {
            rng,
            dt: tick as f32 / sample_rate,
            tick,
            playing: 8,
            gate: false,
            age: 0.0,
            since: 0.0,
            fresh: true,
            rows,
            chance,
            desk: Scratch::new(),
            grain: vec![f32x4::splat(0.0); 2 * MOST_TICK],
            bows: [Bow::default(); ROWS],
            hz: 440.0,
            sag: [0.0; ROWS],
            tune: [0.0; PLAYERS],
            quick: [1.0; PLAYERS],
            wait: [0.0; PLAYERS],
            miss: [0.0; PLAYERS],
            place: [0.12; ROWS],
            arm: [[0.0; PLAYERS]; 2],
            alone: Arm::new(tick as f32 / sample_rate),
            hurry: 0.0,
            hand: [0.0; PLAYERS],
            hand_rate: [1.0; PLAYERS],
            hand_width: [1.0; PLAYERS],
            left: [1.0; PLAYERS],
            turning: [1.0; PLAYERS],
            strength: [1.0; PLAYERS],
            come: [0.0; PLAYERS],
            stray: [0.0; PLAYERS],
            stray_step: [0.0; PLAYERS],
            sway: [0.0; PLAYERS],
            sway_step: [0.0; PLAYERS],
            turn: 0,
            bite: 0.0,
            dull: SCRAPE_HZ.map(|hz| one_pole(hz, sample_rate)),
            low: [f32x4::splat(0.0); 3],
            damped: 1.0,
            even: 1.0,
            accent: 0.0,
            catch: 0.0,
        };
        for k in 0..PLAYERS {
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

    /// Nobody has a bow on a string, or what still rings is damped.
    pub fn silent(&self) -> bool {
        self.damped < 1e-4 || self.arm[1][..self.playing].iter().all(|a| *a < 1e-5)
    }

    pub fn stop(&mut self) {
        self.gate = false;
        self.arm = [[0.0; PLAYERS]; 2];
        self.catch = 0.0;
        self.fresh = true;
        self.rows.iter_mut().for_each(Four::stop);
    }

    /// The conductor's hand comes down. `lean`: what the desks' bodies make of the note.
    pub fn start(&mut self, manner: &Manner, now: &Moment, lean: &Lean) {
        let fresh = self.silent();
        self.playing = manner.players.clamp(1, PLAYERS);
        self.gate = true;
        self.damped = 1.0;
        self.age = 0.0;
        self.since = 0.0;
        self.hurry = 0.0;
        let n = self.playing;
        let breath = if n == 1 { manner.breath } else { 0.0 };
        let breath = Breath::of(breath, now.phrase.before);
        let wave = self.alone.begin(breath);
        self.catch = 1.0 - SMOOTHER * breath.soft;
        let hop = if n.is_multiple_of(7) { 5 } else { 7 };
        // (Not the same one the highest every time: some bodies are louder than others at a note,
        // which would then always be too high or too low.)
        let first = (self.rng.unit() * n as f32) as usize;
        for k in 0..FOUR * self.rows() {
            // Evenly over the spread, each a little off its place, so that no two notes beat
            // alike and none has a hole in the middle.
            let seat = ((k * hop + first) % n) as f32 + 0.5 + 0.35 * self.rng.bipolar();
            self.tune[k] = 1.7 * (2.0 * seat / n as f32 - 1.0);
            self.quick[k] = exp2(0.3 * self.rng.bipolar());
            self.wait[k] = manner.stagger * self.rng.unit();
            self.miss[k] = SCOOP * (0.4 * self.rng.bipolar() - 0.6 * self.rng.unit());
            self.hand[k] = self.rng.unit();
            self.hand_rate[k] = 1.0 + 0.12 * self.rng.bipolar();
            self.hand_width[k] = 1.0 + 0.4 * self.rng.bipolar();
            // (Who plays alone has a whole bow for the note. Of many, each is somewhere in his.)
            let ahead = 0.4 + 0.6 * self.rng.unit();
            let ahead = if n == 1 { 1.0 } else { ahead };
            self.left[k] = self.length(k, manner, now.tremolo) * ahead;
            self.turning[k] = 1.0;
            self.strength[k] = 1.0;
        }
        if fresh {
            self.fresh = true;
            self.hz = now.hz;
            self.come = [0.0; PLAYERS];
            let (begin, even) = self.begin(manner, lean, now.hz);
            self.even = even;
            // A bow that is to swell slowly begins slowly.
            let begins = (AT_ONCE / now.attack).min(1.0);
            let less = 0.9 * manner.bite * exp2(-0.5 * octaves_deep(now.hz));
            let going = begins * (1.0 - less) * wave;
            let rows = self.rows();
            for row in 0..rows {
                // Four who play side by side have their bows at one place, and every four at
                // another: what no string has at one of them is heard from the next.
                let seat = (row as f32 + self.rng.unit()) / rows as f32;
                // (Farther out than that some strings settle a tenth of a semitone too high.)
                let place = (now.place * exp2(0.35 * (2.0 * seat - 1.0))).min(0.19);
                self.place[row] = place;
                let begin = std::array::from_fn(|k| begin[row * FOUR + k]);
                let moves = n == 1 && manner.alive > 0.0;
                self.rows[row].string(now.hz, place, going, begin, moves);
            }
            self.arm = [[begins; PLAYERS]; 2];
        }
    }

    fn rows(&self) -> usize {
        self.playing.div_ceil(FOUR)
    }

    /// Where in the wave each player begins: of a few ways that chance offers the one whose sum
    /// is nearest to as loud as strangers are on average, as the note speaks and a little later,
    /// when the players are where their tuning takes them. And what is missing to that. Else one
    /// short low note in a few would fall into a hole between them.
    fn begin(&mut self, manner: &Manner, lean: &Lean, hz: f32) -> (All, f32) {
        // Cycles a player is ahead of the note at each of three times.
        let spread = manner.spread * wider(hz);
        let ahead = [0.06, 0.22].map(|time| {
            let slid = MISS_SECONDS * std::f32::consts::LOG2_E * (1.0 - exp2(-time / MISS_SECONDS));
            let part = hz * std::f32::consts::LN_2 / 1200.0;
            let own = |k: usize| spread * self.tune[k] + manner.drift * self.stray[k];
            let way: All = std::array::from_fn(|k| part * (own(k) * time + self.miss[k] * slid));
            way
        });
        if self.playing == 1 {
            return ([self.rng.unit(); PLAYERS], 1.0);
        }
        let zero = f32x4::splat(0.0);
        // One for everybody who plays.
        let there: [f32x4; ROWS] = std::array::from_fn(|row| {
            let plays = |lane| (row * FOUR + lane < self.playing) as u32 as f32;
            f32x4::from_array(std::array::from_fn(plays))
        });
        let rows = self.rows();
        let sum = |x: f32x4| x.to_array().iter().sum::<f32>();
        let strangers = lean.as_flattened().iter().map(|[a, b]| {
            let one = *a * *a + *b * *b;
            there[..rows]
                .iter()
                .map(|there| sum(one * *there))
                .sum::<f32>()
        });
        let strangers = strangers.sum::<f32>().max(1e-12);
        let ahead = ahead.map(|way| waves(&way, rows));
        let mut best = (f32::INFINITY, [0.0; PLAYERS], 1.0);
        for _ in 0..4 {
            let mut begin = [0.0; PLAYERS];
            for begin in &mut begin[..FOUR * rows] {
                *begin = self.rng.unit();
            }
            let first = waves(&begin, rows);
            let (mut off, mut all) = (0.0, 0.0);
            for way in &ahead {
                // Real and imaginary part of every partial at either side.
                let mut heard = [[[zero; 2]; FIRSTS]; 2];
                for row in 0..rows {
                    let one = times(first[row], way[row]);
                    let mut wave = one.map(|x| x * there[row]);
                    for partial in 0..FIRSTS {
                        for (heard, lean) in heard.iter_mut().zip(lean) {
                            let [re, im] = times(lean[partial], wave);
                            heard[partial][0] += re;
                            heard[partial][1] += im;
                        }
                        wave = times(wave, one);
                    }
                }
                let power = heard.as_flattened().as_flattened().iter();
                let power = power.map(|x| sum(*x).powi(2)).sum::<f32>() / strangers;
                off += (power - 1.0).abs();
                all += power / ahead.len() as f32;
            }
            if off < best.0 {
                best = (off, begin, all);
            }
            // Within a decibel at each of the times is good enough.
            if off < 0.4 {
                break;
            }
        }
        (best.1, (1.0 / best.2.max(0.1).sqrt()).min(1.4).max(0.7))
    }

    /// Seconds the next bow of a player lasts.
    fn length(&mut self, _k: usize, manner: &Manner, tremolo: f32) -> f32 {
        let one = if tremolo > 0.01 {
            1.0 / manner.strokes
        } else {
            manner.stroke
        };
        one * exp2(0.35 * self.rng.bipolar())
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

    /// Settles what everybody does until the next look.
    pub fn look(&mut self, manner: &Manner, now: &Moment, sample_rate: f32) {
        let dt = self.dt;
        self.turn = (self.turn + 1) % ROUND;
        self.stroll(self.turn);
        self.age += dt;
        self.since += dt;
        self.catch *= exp2(-dt / SCRAPE_SECONDS);
        let (age, since) = (self.age, self.since);
        self.hz = now.hz;

        // Heavy strings would ring on longer: the hand comes to rest on them sooner. And they take
        // longer to get going: they are given more bow as they begin.
        let deep = octaves_deep(now.hz);
        let release = manner.release * exp2(-0.45 * deep).max(0.4);
        let push = exp2(0.75 * deep).min(3.0);
        // The bow arm: two slow steps in a row, a curve that starts gently and is nine
        // tenths there after `attack`.
        let coef = if self.gate {
            time_coef(now.attack * 0.2, 1.0 / dt)
        } else {
            time_coef(release * 0.145, 1.0 / dt)
        };
        // (As loud at any rate, and against any number of players.)
        let against = 2.0 * self.rows() as f32 / (self.dull[0] * self.playing as f32);
        self.bite = manner.bite * self.arm[1][0] * against.sqrt();
        // (The arm falls into the string, and then swells: strongest after a tenth of a second or
        // so, and over after three.)
        let swell = (age / ACCENT_SECONDS).min(8.0);
        let swell = swell * exp2((1.0 - swell) * std::f32::consts::LOG2_E);
        let alone = self.playing == 1;
        if alone && age < LATE_SECONDS && self.alone.breath == Breath::default() {
            // (The last note ran into this one a little, and has ended only now.)
            self.alone.breath = Breath::of(manner.breath, now.phrase.before);
            self.catch *= 1.0 - SMOOTHER * self.alone.breath.soft;
        }
        let life = if alone && (manner.alive > 0.0 || manner.breath > 0.0) {
            let left = self.left[0];
            (self.alone).look(&mut self.rng, dt, age, left, manner.alive)
        } else {
            Way::PLAIN
        };
        let falls = push * manner.bite * exp2(-age / ACCENT_SECONDS);
        // (After a breath it does neither, but a heavy string still wants its push.)
        let soft = self.alone.breath.soft;
        let falls = falls * (1.0 - soft / push);
        let swells = now.accent * swell * swell * (1.0 - soft);
        self.accent = (falls + swells) * (1.0 - now.tremolo);
        // A player is heard as fast as the bow takes hold.
        let lift = 1.0 / (0.7 * now.attack).min(0.05).max(0.002);
        let goal = self.gate as u32 as f32;
        let begun = exp2(-age / MISS_SECONDS);
        let highest = sample_rate / SHORTEST;
        let (rows, playing) = (self.rows(), self.playing);
        // The string sticks a little longer than Helmholtz's motion would have it, the more the
        // harder it is pressed: players put the finger higher, and so does this. (Fitted to the
        // strings of this file.)
        let hard = now.force * (1.0 / 1.2);
        let bend = 0.76 * ((0.11 * hard + 1.13) * hard - 0.24);
        let creak = 7e-4 * (now.force - 0.9).max(0.0) * sample_rate / now.hz;
        self.sag = self.place.map(|place| bend * (place * life.place) + creak);
        let turned = dt / TURN_SECONDS.min(0.45 / manner.strokes.max(1.0)).max(dt);
        let turned = if now.tremolo > 0.01 {
            turned
        } else {
            dt / TURN_SECONDS
        };
        // (Long strings would ring on for seconds.)
        self.damped = if self.gate {
            1.0
        } else {
            // (The finger of the next note stops the string, or its bow.)
            let amount = if alone { manner.breath } else { 0.0 };
            let turned = Breath::of(amount, now.phrase.passed).turn;
            self.hurry += turned * dt * (1.0 / PASSED_SECONDS - 1.0 / release).max(0.0);
            exp2(-2.7 * (since / release + self.hurry).powi(2).min(20.0))
        };
        let even = 1.0 + (self.even - 1.0) * exp2(-age / 0.25);
        let loud = self.damped * even / (playing as f32).sqrt();
        let spread = manner.spread * wider(now.hz);
        for row in 0..rows {
            for lane in 0..FOUR {
                let k = row * FOUR + lane;
                let c = if since >= self.wait[k] {
                    (coef * self.quick[k]).min(1.0)
                } else {
                    0.0
                };
                self.arm[0][k] += c * (goal - self.arm[0][k]);
                let second = (2.5 * c).min(1.0);
                self.arm[1][k] += second * (self.arm[0][k] - self.arm[1][k]);
                self.stray[k] += self.stray_step[k];
                self.sway[k] += self.sway_step[k];

                // The hand starts to move when the note is there.
                let rate = manner.vibrato_rate * self.hand_rate[k] * (1.0 + 0.04 * self.stray[k]);
                self.hand[k] += rate * dt;
                self.hand[k] -= (self.hand[k] >= 1.0) as u32 as f32;
                let late = manner.vibrato_delay * self.hand_width[k];
                let ready = ((age - late) * 4.0).max(0.0).min(1.0);
                let wide = self.hand_width[k] * (1.0 + 0.12 * self.sway[k]);
                let vibrato = now.vibrato * wide * ready * sin_cycle(self.hand[k]);
                let miss = self.miss[k] * begun;
                let own = spread * self.tune[k] + manner.drift * self.stray[k];
                let cents = own + vibrato + miss;

                // The bow comes to its end and turns round.
                self.left[k] -= dt;
                if self.left[k] <= 0.0 {
                    self.left[k] = self.length(k, manner, now.tremolo);
                    self.turning[k] = 0.0;
                    self.strength[k] = 1.0 + 0.4 * now.tremolo * self.rng.bipolar();
                }
                self.turning[k] = (self.turning[k] + turned).min(1.0);
                // It slows down for that and speeds up again. (That it then goes the other way
                // turns the wave upside down, which nobody hears; to have the string really start
                // anew is what beginners do.)
                let way = sin_cycle(0.5 * self.turning[k] - 0.25).abs();
                let least = SLOWEST - (SLOWEST - 0.05) * now.tremolo;
                let speed = (least + (1.0 - least) * way) * self.strength[k];
                let arm = self.arm[1][k] * (1.0 + 0.1 * self.sway[k]).max(0.3);
                let arm = arm * (1.0 + self.accent) * life.speed;
                let on = (k < playing) as u32 as f32;

                let bow = &mut self.bows[row];
                bow.hz[lane] = (now.hz * exp2(cents * (1.0 / 1200.0))).min(highest);
                // (What warms the rosin is the work of both.)
                bow.pace[lane] = arm * life.press.sqrt();
                bow.speed[lane] = arm * speed * on;
                // The hair is pressed as hard as the bow is quick: a string takes neither
                // without the other. As it turns it is lifted, so that the string rings on.
                bow.force[lane] =
                    now.force * arm * life.press * on * (LIGHTEST + (1.0 - LIGHTEST) * way);
                bow.hair[lane] = (now.hair + 0.15 * manner.bite * self.catch).min(0.95);
                // A bow near the bridge moves the string more.
                let come = ((since - self.wait[k]) * lift + 0.1).max(0.0).min(1.0);
                self.come[k] = self.come[k].max(come);
                // The string goes on while a tremolo's bow turns: the ear gets less of it, as the
                // hair damps it.
                let held = 1.0 - 0.8 * now.tremolo * (1.0 - way);
                bow.level[lane] = loud * on * self.come[k] * self.place[row] * life.level * held;
            }
            self.bows[row].place = if alone && manner.alive > 0.0 {
                (self.place[row] * life.place).min(0.19)
            } else {
                0.0
            };
        }
        if !self.gate && self.silent() {
            self.arm = [[0.0; PLAYERS]; 2];
        }
    }

    /// Adds the force on the bridges of the next frames to the desks'. To be called with a
    /// tick's worth of them after each look.
    pub fn play(&mut self, desks: &mut [f32x4]) {
        let fresh = std::mem::replace(&mut self.fresh, false);
        let n = desks.len();
        // One noise for all rows, each from another moment on.
        let rows = self.rows();
        let grain = &mut self.grain[..2 * n];
        let mut chance = self.chance;
        for grain in &mut grain[..n] {
            for x in &mut chance {
                *x ^= *x << 13;
                *x ^= *x >> 17;
                *x ^= *x << 5;
            }
            *grain = f32x4::from_array(chance.map(|x| x as i32 as f32 * (1.0 / 2_147_483_648.0)));
        }
        self.chance = chance;
        grain.copy_within(..n, n);
        let own = |row: usize| &grain[row * n / ROWS..][..n];
        for (two, strings) in self.rows[..rows].chunks_mut(2).enumerate() {
            let (a, b) = (2 * two, 2 * two + 1);
            let (hz, desk, bows) = (self.hz, &mut *self.desk, &self.bows);
            match strings {
                [one, other] => strings::play(
                    [one, other],
                    hz,
                    [self.sag[a], self.sag[b]],
                    [&bows[a], &bows[b]],
                    fresh,
                    [own(a), own(b)],
                    desk,
                    desks,
                ),
                [one] => strings::play(
                    [one],
                    hz,
                    [self.sag[a]],
                    [&bows[a]],
                    fresh,
                    [own(a)],
                    desk,
                    desks,
                ),
                _ => {}
            }
        }
        self.scrape(desks);
    }

    /// The hair is heard by itself as it takes hold of the string: noise with little treble.
    fn scrape(&mut self, desks: &mut [f32x4]) {
        let loud = self.bite * self.catch;
        if loud < 1e-3 {
            return;
        }
        let [dull, deep, dark] = self.dull.map(f32x4::splat);
        let loud = f32x4::splat(loud);
        let [mut low, mut lower, mut soft] = self.low;
        for (x, grain) in desks.iter_mut().zip(&self.grain) {
            low += dull * (*grain - low);
            lower += deep * (low - lower);
            soft += dark * (low - lower - soft);
            *x += soft * loud;
        }
        self.low = [low, lower, soft];
    }

    /// How fast the first player's string has moved under the bow in the last frames, against the
    /// bow's speed.
    #[cfg(test)]
    pub fn under_the_bow(&self, frames: usize) -> Vec<f32> {
        self.rows[0].under_the_bow(frames)
    }

    /// Cleans what has died away out of the strings, and says how much of them is
    /// still heard.
    pub fn flush(&mut self) -> f32 {
        let rows = self.rows();
        let still = self.rows[..rows].iter_mut().map(Four::flush);
        still.fold(0.0, f32::max) * self.damped
    }
}
