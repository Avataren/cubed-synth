//! What sets a string off: a finger that lets it slip, a nail, a plectrum, a small hammer.
//!
//! A string that is plucked is pulled aside and let go, and how it is let go is the tone: over
//! flesh it slips off within milliseconds, softly; then, if there is a nail, it runs along it
//! and snaps off its edge in a few hundredths of one (Pavlidou, "A physical model of the
//! string-finger interaction on the classical guitar", 1997; Chadefaux, Le Carrou and others,
//! "Harp plucking", JASA 2012). Pulled harder it goes quicker. What drives the string is the
//! change of the finger's force, and that is what is made here, frame by frame.

use std::f32::consts::{PI, TAU};

use super::super::kit::{self, exp2, sin_cycle, Rng};

/// What a smooth push from 0 to 1 has reached at `x` of its way.
#[inline(always)]
fn pushed(x: f32) -> f32 {
    let x = x.max(0.0).min(1.0);
    x - sin_cycle(x) / TAU
}

/// How much of a sine a push that takes `turns` of its cycles has in it.
fn smooth(turns: f32) -> f32 {
    let x = turns.max(1e-3);
    let below = 1.0 - x * x;
    if below.abs() < 1e-3 {
        return 0.5;
    }
    sin_cycle(0.5 * x) / (PI * x * below)
}

/// A string let go.
#[derive(Clone, Copy, Default)]
pub struct Release {
    rate: f32,
    clock: f32,
    /// Frames over the flesh, along the nail, and off its edge.
    flesh: f32,
    nail: f32,
    /// How much of the force is left for the nail.
    snap: f32,
    /// How much of the way is by fits and starts: a wound string under a finger.
    rough: f32,
    level: f32,
    /// Frames from the first string of a course to the second, and which is first.
    apart: f32,
    turned: bool,
}

impl Release {
    /// `harder`: how much faster than usual, in octaves.
    pub fn of(hz: f32, hardness: f32, harder: f32, rate: f32) -> Release {
        let low = (220.0 / hz).max(0.1).min(8.0);
        let faster = exp2(-0.5 * harder);
        let flesh = 0.0036 * (0.16f32).powf(hardness) * low.powf(0.35) * faster;
        let nail = 0.000_55 * (0.12f32).powf(hardness) * low.powf(0.2) * faster;
        // The harder the finger pulls, the more of it the nail gets to hold.
        let snap = hardness.powf(1.4) * exp2(0.25 * harder.min(0.0));
        Release {
            rate,
            flesh: flesh.min(0.4 / hz) * rate,
            nail: nail.max(0.000_05).min(0.3 / hz) * rate,
            snap: snap.max(0.0).min(1.0),
            ..Release::default()
        }
    }

    pub fn start(&mut self, level: f32, rough: f32, apart: f32, turned: bool) {
        self.clock = 0.0;
        self.level = level;
        self.rough = rough;
        self.apart = apart * self.rate;
        self.turned = turned;
    }

    fn end(&self) -> f32 {
        self.flesh + self.nail + self.apart
    }

    pub fn lasts(&self) -> bool {
        self.level != 0.0 && self.clock <= self.end()
    }

    pub fn stop(&mut self) {
        self.level = 0.0;
    }

    pub fn fill(&mut self, hands: &mut [&mut [f32]; 2], rng: &mut Rng) {
        if !self.lasts() {
            return;
        }
        let gone = |t: f32| {
            (1.0 - self.snap) * pushed(t / self.flesh)
                + self.snap * pushed((t - self.flesh) / self.nail)
        };
        let [first, second] = hands;
        for (a, b) in first.iter_mut().zip(second.iter_mut()) {
            let t = self.clock;
            let uneven = if self.rough > 0.0 && t < self.flesh {
                1.0 + self.rough * rng.bipolar()
            } else {
                1.0
            };
            let one = self.level * uneven * (gone(t + 1.0) - gone(t));
            let late = t - self.apart;
            let two = self.level * uneven * (gone(late + 1.0) - gone(late));
            let (one, two) = if self.turned { (two, one) } else { (one, two) };
            *a += one;
            *b += two;
            self.clock += 1.0;
        }
    }

    /// How much of a sine at `hz` it has in it.
    pub fn response(&self, hz: f32) -> f32 {
        let turns = hz / self.rate;
        let flesh = (1.0 - self.snap) * smooth(turns * self.flesh);
        let nail = self.snap * smooth(turns * self.nail);
        let between = sin_cycle(0.25 + 0.5 * turns * (self.flesh + self.nail));
        (flesh * flesh + nail * nail + 2.0 * flesh * nail * between)
            .max(0.0)
            .sqrt()
    }
}

/// The steps a hammer's touch is worked out in.
const STEPS: usize = 96;

/// A light hammer of wood, bare or in leather, that falls on the string and is thrown back by
/// it. Its force is worked out when it lands: a mass on a spring that stiffens as it is
/// squeezed, on a string whose waves come back from both ends (Chaigne and Askenfelt 1994, for
/// the piano's).
pub struct Hammer {
    rate: f32,
    clock: f32,
    level: f32,
    /// What the force has added up to at each step, 1 in the end, and the steps in a frame.
    given: [f32; STEPS + 1],
    speed: f32,
    seconds: f32,
    /// It is a finger: [`response`](Self::response) then knows that there is nothing left above
    /// what it looks at. (To the others it says too much of a soft, long blow, and they are
    /// tuned to that.)
    pub finger: bool,
}

impl Hammer {
    pub fn new(rate: f32) -> Hammer {
        Hammer {
            rate,
            clock: 0.0,
            level: 0.0,
            given: [0.0; STEPS + 1],
            speed: 1.0,
            seconds: 0.0,
            finger: false,
        }
    }

    pub fn swing(&mut self, hz: f32, position: f32, hardness: f32, harder: f32) {
        let octaves = (hz / 261.6).log2().max(-3.0).min(4.0);
        // Against the string: how long that alone would take to stop the hammer.
        let mass = 0.000_42 * exp2(-0.5 * octaves);
        let stiff = 5_200.0 * exp2(0.75 * octaves + 6.0 * (hardness - 0.5));
        let speed = 3.0 * exp2(harder);
        let squeeze = (speed * mass * stiff).max(1e-3);
        let swing = mass * 6.0 * squeeze.powf(-0.72) + 2.0 * mass;
        let longest = (2.4 * swing).min(0.012).min(6.0 / hz);
        let dt = longest / STEPS as f32;
        let (near, far) = (position / hz / dt, (1.0 - position) / hz / dt);
        let (mut right, mut left) = ([0.0f32; STEPS], [0.0f32; STEPS]);
        let back = |sent: &[f32; STEPS], i: usize, delay: f32| {
            let t = i as f32 - delay.max(1.0);
            if t < 0.0 {
                return 0.0;
            }
            let j = (t as usize).min(STEPS - 1);
            let next = sent[(j + 1).min(i.max(1) - 1)];
            -(sent[j] + (t - j as f32) * (next - sent[j]))
        };
        let (mut flies, mut felt, mut force, mut total) = (speed, 0.0f32, 0.0f32, 0.0f32);
        for i in 0..STEPS {
            let from_left = back(&left, i, near);
            let from_right = back(&right, i, far);
            let free = felt + dt * (flies - from_left - from_right);
            // The push that agrees with the squeeze it leaves (Newton's method).
            for _ in 0..3 {
                let x = (free - dt * force).max(0.0) * stiff;
                let slope = 2.2 * stiff * x.powf(1.2);
                let gives = x.powf(2.2);
                force =
                    ((force * (1.0 + dt * slope) + gives - force) / (1.0 + dt * slope)).max(0.0);
            }
            felt = free - dt * force;
            flies -= dt / mass * force;
            right[i] = from_left + force;
            left[i] = from_right + force;
            let end = ((STEPS - i) as f32 / (STEPS / 8) as f32).min(1.0);
            total += force * end;
            self.given[i + 1] = total;
        }
        let one = 1.0 / total.max(1e-9);
        for given in &mut self.given {
            *given *= one;
        }
        self.seconds = longest;
        self.speed = 1.0 / (dt * self.rate);
    }

    /// A fingertip instead, that pushes for so many seconds: softer than any hammer, for it begins
    /// and ends without a corner.
    pub fn press(&mut self, seconds: f32) {
        for (i, given) in self.given.iter_mut().enumerate() {
            let t = i as f32 / STEPS as f32;
            *given = t - sin_cycle(t) / TAU;
        }
        self.finger = true;
        self.seconds = seconds;
        self.speed = STEPS as f32 / (seconds * self.rate).max(1.0);
    }

    pub fn start(&mut self, level: f32) {
        (self.clock, self.level) = (0.0, level);
    }

    pub fn stop(&mut self) {
        self.level = 0.0;
    }

    pub fn lasts(&self) -> bool {
        self.level != 0.0 && self.clock <= STEPS as f32
    }

    pub fn fill(&mut self, hands: &mut [&mut [f32]; 2]) {
        if !self.lasts() {
            return;
        }
        let given = |t: f32| {
            let t = t.max(0.0).min(STEPS as f32);
            let i = (t as usize).min(STEPS - 1);
            self.given[i] + (t - i as f32) * (self.given[i + 1] - self.given[i])
        };
        let [first, second] = hands;
        for (a, b) in first.iter_mut().zip(second.iter_mut()) {
            let push = self.level * (given(self.clock + self.speed) - given(self.clock));
            *a += push;
            *b += push;
            self.clock += self.speed;
        }
    }

    /// How much of a sine at `hz` its push has in it.
    pub fn response(&self, hz: f32) -> f32 {
        const EACH: usize = 3;
        let turn = hz * self.seconds * EACH as f32 / STEPS as f32;
        if self.finger && turn > 0.5 {
            return 0.0;
        }
        let (cos, sin) = (sin_cycle(turn + 0.25), sin_cycle(turn));
        let (mut at, mut sum) = ((1.0f32, 0.0f32), (0.0f32, 0.0f32));
        for i in 0..STEPS / EACH {
            let push = self.given[EACH * (i + 1)] - self.given[EACH * i];
            sum = (sum.0 + push * at.0, sum.1 + push * at.1);
            at = (at.0 * cos - at.1 * sin, at.0 * sin + at.1 * cos);
        }
        (sum.0 * sum.0 + sum.1 * sum.1).sqrt()
    }
}

/// A burst of noise: skin on a string, a plectrum's click, a nail that touches the wood.
#[derive(Clone, Copy, Default)]
pub struct Scrape {
    level: f32,
    clock: f32,
    length: f32,
    cut: f32,
    floor: f32,
    y: [f32; 2],
}

impl Scrape {
    pub fn start(&mut self, rate: f32, level: f32, seconds: f32, hz: f32) {
        let hz = hz.min(0.3 * rate);
        self.cut = kit::one_pole(hz, rate);
        self.floor = kit::one_pole(400.0, rate);
        // As strong at any sample rate and wherever `hz` is.
        self.level = level * (0.3 / self.cut).sqrt();
        self.clock = 0.0;
        self.length = seconds * rate;
        self.y = [0.0; 2];
    }

    pub fn stop(&mut self) {
        self.level = 0.0;
    }

    pub fn lasts(&self) -> bool {
        self.level != 0.0 && self.clock < self.length
    }

    pub fn fill(&mut self, out: &mut [f32], rng: &mut Rng) {
        if !self.lasts() {
            return;
        }
        for out in out.iter_mut() {
            let t = (self.clock / self.length).min(1.0);
            // Up fast, down slowly.
            let shape = 6.75 * t * (1.0 - t) * (1.0 - t);
            self.y[0] += self.cut * (rng.bipolar() - self.y[0]);
            self.y[1] += self.floor * (self.y[0] - self.y[1]);
            *out += self.level * shape * (self.y[0] - self.y[1]);
            self.clock += 1.0;
        }
    }
}
