//! Whoever blows the flute: a breath that sets in and swells, a tongue in front of it, a
//! vibrato that comes from the belly, and air that is rough before the note stands. Looked at
//! some 750 times a second.

use super::super::kit::{exp2, sin_cycle, tanh, Rng};
use super::super::reed::player::{gives_way, part};

/// Doublings per neper.
const PER_E: f32 = std::f32::consts::LOG2_E;

/// The time constant with which a note ends, by its release: after a third of that it is 20 dB
/// down.
const STOP: f32 = 0.14;

/// How somebody plays: the settings no input moves.
#[derive(Clone, Copy)]
pub struct Manner {
    pub velocity: f32,
    pub attack: f32,
    pub tongue: f32,
    /// How much more is blown at first, and how long until that is gone.
    pub accent: f32,
    pub settle: f32,
    /// How much air there is before the tone, and for how long.
    pub chiff: f32,
    pub chiff_time: f32,
    pub scoop: f32,
    pub waver: f32,
    pub vibrato_rate: f32,
    pub vibrato_delay: f32,
    pub release: f32,
}

/// What is asked for at a moment.
#[derive(Clone, Copy)]
pub struct Asked {
    pub hz: f32,
    pub breath: f32,
    pub air: f32,
    pub vibrato: f32,
    pub flutter: f32,
    /// How far the breath gives way between two notes of a line, in dB of the sound.
    pub down: f32,
}

/// What becomes of it.
#[derive(Clone, Copy, Default)]
pub struct Moment {
    pub hz: f32,
    /// What the player means to blow, 0 to 1, and how much of it is there.
    pub force: f32,
    pub breath: f32,
    pub air: f32,
    /// How much of the breath the tongue lets go of at once, as a note begins.
    pub tongue: f32,
    /// How fast the pipe is stopped (a time constant in seconds), or 0 while the note is held.
    pub stops: f32,
}

pub struct Player {
    rng: Rng,
    gate: bool,
    velocity: f32,
    env: f32,
    age: f32,
    /// Seconds since the note began, or was joined to the one before it.
    held: f32,
    /// The note comes out of silence, and has not been looked at.
    fresh: bool,
    /// Seconds for which the tongue still stops the note before.
    hush: f32,
    wander: [f32; 2],
    drift: [f32; 2],
    shake: f32,
    trill: f32,
    /// How this note's air differs from the last one's.
    much: f32,
}

impl Player {
    pub fn new(seed: u64) -> Player {
        let mut rng = Rng::new(seed);
        Player {
            gate: false,
            velocity: 1.0,
            env: 0.0,
            age: 0.0,
            held: 0.0,
            fresh: false,
            hush: 0.0,
            wander: [0.0; 2],
            drift: [0.0; 2],
            shake: rng.unit(),
            trill: 0.0,
            much: 1.0,
            rng,
        }
    }

    pub fn start(&mut self, velocity: f32, sounding: bool) {
        self.velocity = velocity;
        self.gate = true;
        (self.age, self.held) = (0.0, 0.0);
        self.hush = if sounding { 0.008 } else { 0.0 };
        self.much = 1.0 + 0.3 * self.rng.bipolar();
        self.fresh = !sounding;
        // The vibrato of every note starts from the middle, upwards.
        self.shake = 0.05 * self.rng.bipolar();
    }

    /// Another note under the same breath: no tongue, no air before it. Its vibrato is its own.
    pub fn join(&mut self, velocity: f32) {
        self.velocity = velocity;
        self.held = 0.0;
        self.shake = 0.05 * self.rng.bipolar();
    }

    pub fn stop(&mut self) {
        self.gate = false;
        (self.age, self.held) = (0.0, 0.0);
    }

    /// The breath is gone.
    pub fn done(&self) -> bool {
        !self.gate && self.env <= 0.0
    }

    pub fn reset(&mut self) {
        self.gate = false;
        self.env = 0.0;
    }

    pub fn look(&mut self, m: &Manner, a: &Asked, dt: f32) -> Moment {
        self.age += dt;
        self.held += dt;
        self.hush -= dt;
        // Nobody blows two notes alike: harder is sooner there.
        let quick = 1.3 - 0.6 * self.velocity;
        // The breath behind the tongue is there already when it lets go.
        let tongue = m.tongue * (0.35 + 0.55 * self.velocity);
        if std::mem::take(&mut self.fresh) {
            self.env = tongue;
        }
        let ends = STOP * m.release;
        let (to, time) = match (self.gate, self.hush > 0.0) {
            (true, true) => (1.0 - m.tongue, 0.003),
            (true, false) => (1.0, 0.4 * m.attack * quick),
            // (A little below nothing, so that it does come to an end.)
            (false, _) => (-0.01, ends),
        };
        self.env = (self.env + (to - self.env) * part(dt, time)).max(0.0);
        let gone = |seconds: f32| exp2(-PER_E * self.age / seconds.max(1e-4));

        // Noise below 5 Hz and below 1 Hz, both with an RMS of 1.
        for (y, hz) in [(&mut self.wander, 5.0), (&mut self.drift, 1.0)] {
            let k = (std::f32::consts::TAU * hz * dt).min(1.0);
            y[0] += k * (self.rng.bipolar() * (12.0 / k).sqrt() - y[0]);
            y[1] += k * (y[0] - y[1]);
        }
        let (wander, drift) = (self.wander[1], self.drift[1]);
        let sway = m.waver * (0.07 * wander + 0.06 * drift);

        let ready = ((self.held - m.vibrato_delay) * 3.0).max(0.0).min(1.0);
        let ready = if self.gate { ready } else { 1.0 };
        self.shake += dt * m.vibrato_rate * (1.0 + 0.12 * m.waver * wander);
        self.shake -= self.shake.floor();
        let shake = a.vibrato * ready * sin_cycle(self.shake);

        self.trill += 23.0 * dt;
        self.trill -= self.trill.floor();
        let shut = 0.5 - 0.5 * tanh(3.0 * (sin_cycle(self.trill) + 0.2));

        let soft = 1.0 - m.velocity * (1.0 - self.velocity);
        let force = (a.breath * soft * gives_way(a.down)).max(0.0).min(1.0);
        let begins = if self.gate { 1.0 } else { 0.0 };
        let accent = begins * m.accent * gone(m.settle);
        let breath = self.env
            * (1.0 + accent)
            * (1.0 + sway)
            * (1.0 + 0.3 * shake)
            * (1.0 - 0.9 * a.flutter * shut);
        let rush = 10.0 * m.chiff * m.chiff * m.chiff;
        let chiff = begins * rush * self.much * gone(m.chiff_time);
        let late = m.scoop * gone(0.02 + 0.6 * m.attack);
        // (More breath is a little sharp by itself; the lips go with it and do the rest.)
        let cents = 4.0 * m.waver * (wander + 0.7 * drift) + 24.0 * shake - late;
        Moment {
            hz: a.hz * exp2(cents * (1.0 / 1200.0)),
            force,
            breath: breath.max(0.0),
            // (By the tone it is heard with: a soft one has more air in it.)
            air: a.air * a.air * (1.3 - 0.6 * force) + chiff,
            tongue,
            stops: if self.gate { 0.0 } else { ends },
        }
    }
}
