//! Whoever blows, or squeezes: breath that rises and sinks, a tongue on the reed, lips that
//! give way, a hand that is never quite steady. Looked at some 750 times a second.

use super::super::kit::{db_gain, exp2, sin_cycle, Rng};
use super::bore::log2;

/// Doublings per neper.
const PER_E: f32 = std::f32::consts::LOG2_E;

/// The power of the breath that the level follows.
const LOUDER: f32 = 1.25;

/// How somebody plays: the settings no input moves.
#[derive(Clone, Copy)]
pub struct Manner {
    pub velocity: f32,
    pub attack: f32,
    pub release: f32,
    pub tongue: f32,
    pub scoop: f32,
    pub waver: f32,
    pub hum: f32,
}

/// What is asked for at a moment.
#[derive(Clone, Copy)]
pub struct Asked {
    pub hz: f32,
    pub breath: f32,
    pub lip: f32,
    pub air: f32,
    pub growl: f32,
    /// How far the breath gives way between two notes of a line, in dB of the sound.
    pub down: f32,
}

/// What becomes of it.
#[derive(Clone, Copy, Default)]
pub struct Moment {
    pub hz: f32,
    /// The breath as it is now, and what it will be.
    pub breath: f32,
    pub steady: f32,
    pub lip: f32,
    pub air: f32,
    /// How much of the breath is on (0 to 1), and how open the tongue leaves the reed.
    pub env: f32,
    pub open: f32,
    /// What the attack adds, from the tongue's hardness down to nothing.
    pub accent: f32,
    pub gate: bool,
}

pub struct Player {
    rng: Rng,
    gate: bool,
    velocity: f32,
    env: f32,
    accent: f32,
    open: f32,
    hush: f32,
    age: f32,
    wander: [f32; 2],
    drift: [f32; 2],
    hum: f32,
    /// The pitch a vibrato swings around, in octaves, and how far it is off just now.
    mean: f32,
    lean: f32,
}

/// The part of the way that is done after `dt` of a way with the time constant `time`.
#[inline]
pub fn part(dt: f32, time: f32) -> f32 {
    1.0 - exp2(-PER_E * dt / time.max(1e-5))
}

/// What is left of a breath that is `down` dB under the note, for an instrument whose level
/// follows the breath as [`Level`](super::level::Level) has it.
#[inline]
pub fn gives_way(down: f32) -> f32 {
    if down > 0.0 {
        db_gain(-down * (1.0 / LOUDER))
    } else {
        1.0
    }
}

impl Player {
    pub fn new(seed: u64) -> Player {
        Player {
            rng: Rng::new(seed),
            gate: false,
            velocity: 1.0,
            env: 0.0,
            accent: 0.0,
            open: 0.0,
            hush: 0.0,
            age: 0.0,
            wander: [0.0; 2],
            drift: [0.0; 2],
            hum: 0.0,
            mean: 0.0,
            lean: 0.0,
        }
    }

    /// The tongue lets the reed go. One that sounds is stopped by it first, for a moment.
    pub fn start(&mut self, velocity: f32, sounding: bool) {
        self.velocity = velocity;
        self.gate = true;
        self.accent = 1.0;
        self.age = 0.0;
        self.hush = if sounding { 0.008 } else { 0.0 };
        if !sounding {
            (self.env, self.open) = (0.0, 0.0);
            self.mean = 0.0;
        }
    }

    /// Another note under the same breath: the fingers move, the tongue does not.
    pub fn join(&mut self, velocity: f32) {
        self.velocity = velocity;
    }

    pub fn stop(&mut self) {
        self.gate = false;
        self.age = 0.0;
    }

    /// The breath is gone.
    pub fn done(&self) -> bool {
        !self.gate && self.env < 3e-4
    }

    pub fn reset(&mut self) {
        self.gate = false;
        (self.env, self.accent, self.open, self.hush, self.lean) = (0.0, 0.0, 0.0, 0.0, 0.0);
        self.mean = 0.0;
    }

    pub fn look(&mut self, m: &Manner, a: &Asked, dt: f32) -> Moment {
        self.age += dt;
        self.hush -= dt;
        let quick = 1.25 - 0.6 * self.velocity;
        let (to, time) = match (self.gate, self.hush > 0.0) {
            (true, true) => (1.0 - 0.75 * m.tongue, 0.003),
            (true, false) => (1.0, 0.45 * m.attack * quick),
            (false, _) => (0.0, 0.22 * m.release),
        };
        self.env += (to - self.env) * part(dt, time);
        // A hard tongue is off the reed at once, a soft one draws back from it.
        let shut = self.gate && self.hush > 0.0;
        let to = if shut { 1.0 - m.tongue } else { 1.0 };
        let time = if shut {
            0.002
        } else {
            0.001 + 0.012 * (1.0 - m.tongue) * (1.0 - m.tongue)
        };
        self.open += (to - self.open) * part(dt, time);
        self.accent *= 1.0 - part(dt, 0.03);
        let accent = self.accent * m.tongue * (0.3 + 0.7 * self.velocity);

        // Nobody blows quite steadily: noise below 6 Hz and below 1 Hz, both with an RMS of 1.
        // (Two poles each: with one the quick part of it is heard as a hiss around the partials.)
        for (y, hz) in [(&mut self.wander, 6.0), (&mut self.drift, 1.0)] {
            let k = (std::f32::consts::TAU * hz * dt).min(1.0);
            y[0] += k * (self.rng.bipolar() * (12.0 / k).sqrt() - y[0]);
            y[1] += k * (y[0] - y[1]);
        }
        let (wander, drift) = (self.wander[1], self.drift[1]);
        let sway = m.waver * (0.06 * wander + 0.05 * drift);
        // A hum in the throat chops the breath.
        self.hum += m.hum * dt;
        self.hum -= self.hum.floor();
        let rough = a.growl * (0.5 + 0.45 * sin_cycle(self.hum));

        // A vibrato is made with the jaw or the breath: where the pitch gives way the reed
        // is freer and the tone darker.
        let at = log2(a.hz.max(1.0));
        if (at - self.mean).abs() > 0.09 {
            self.mean = at;
        }
        self.mean += (at - self.mean) * part(dt, 0.25);
        let lean = ((at - self.mean) * 24.0).max(-1.0).min(1.0);
        self.lean += (lean - self.lean) * part(dt, 0.01);
        let lean = 0.7 * self.lean;

        let soft = 1.0 - m.velocity * (1.0 - self.velocity);
        let steady = (a.breath * soft * gives_way(a.down)).max(0.0).min(1.0);
        let breath =
            steady * self.env * (1.0 + 0.35 * accent) * (1.0 + sway) * (1.0 - 0.85 * rough);
        let late = m.scoop * exp2(-PER_E * self.age / (0.05 + 0.6 * m.attack));
        let cents = 5.0 * m.waver * (wander + 0.7 * drift) - late - 8.0 * accent;
        Moment {
            hz: a.hz * exp2(cents * (1.0 / 1200.0)),
            breath: (breath + 0.12 * lean * steady * self.env).max(0.0).min(1.1),
            steady,
            lip: (a.lip + 0.22 * lean).max(0.0).min(1.0),
            air: a.air,
            env: self.env,
            open: self.open.max(0.0).min(1.0),
            accent,
            gate: self.gate,
        }
    }
}
