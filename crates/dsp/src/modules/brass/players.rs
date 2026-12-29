//! Up to four who blow the same note, each with lips, haste and unrest of his own: what they
//! do with the breath, the tongue and the lips, looked at a thousand times a second. What
//! comes of it is worked out in [`super::tube`].

use super::super::kit::{self, exp2, sin_cycle, Rng};
use super::tube::{Doing, Each, Tubes, NONE, PLAYERS, STEEPEST};

/// The most frames between two looks at the controls (1 ms, up to 192 kHz).
const MOST_TICK: usize = 192;

const TAU: f32 = std::f32::consts::TAU;
/// Doublings per neper: `exp(x)` is `exp2(PER_E * x)`.
const PER_E: f32 = std::f32::consts::LOG2_E;

const LOWEST_HZ: f32 = 12.0;
const HIGHEST_HZ: f32 = 6_000.0;
/// The lowest note of the longest tube.
pub const LONGEST_HZ: f32 = 9.5;

/// What the bell and the mouthpiece of a trumpet are: the pitch above which the bell lets
/// sound out, and the one the cup resonates at.
const BELL_HZ: f32 = 1300.0;
const CUP_HZ: f32 = 850.0;

/// Where one, two, three and four of them sit, from left to right.
const SEATS: [Each; PLAYERS] = [
    NONE,
    [-0.7, 0.7, 0.0, 0.0],
    [0.0, 0.85, -0.85, 0.0],
    [-0.3, 0.85, -0.85, 0.3],
];

/// Where in a cycle each of them begins: so that no partial of theirs adds up to much more or
/// much less than four people should.
const TOGETHER: Each = [0.0, 0.92, 0.4, 0.23];

/// Those who play beside the others: what their instrument is by the first one's size, and
/// what they play by the note.
#[derive(Clone, Copy)]
pub struct Seconds {
    pub size: f32,
    pub pitch: f32,
}

/// How the instrument is built and what its player does with it, as the settings have it.
#[derive(Clone, Copy)]
pub struct Manner {
    pub players: usize,
    pub seconds: Seconds,
    /// The lowest note of the open tube.
    pub tube_hz: f32,
    pub bore: f32,
    pub bell: f32,
    pub cup: f32,
    pub lips: f32,
    pub attack: f32,
    pub tongue: f32,
    pub search: f32,
    pub slur: f32,
    pub release: f32,
    pub vibrato_rate: f32,
    pub vibrato_delay: f32,
    /// What the player hums, by the note: a ratio.
    pub voice: f32,
    pub spread: f32,
    pub width: f32,
    /// How much harder and brighter a note is blown at first, and how long until that is gone.
    pub accent: f32,
    pub settle: f32,
}

impl Manner {
    /// What is left of the accent `age` seconds into the note.
    pub fn push(&self, age: f32) -> f32 {
        if self.accent > 0.0 {
            self.accent * exp2(-PER_E * age / self.settle.max(1e-3))
        } else {
            0.0
        }
    }
}

/// What moves while a note sounds.
#[derive(Clone, Copy)]
pub struct Moment {
    pub hz: f32,
    pub pressure: f32,
    pub brightness: f32,
    pub breath: f32,
    pub vibrato: f32,
    pub flutter: f32,
    pub growl: f32,
}

/// What a player is like, and where a note finds him.
#[derive(Clone, Copy, Default)]
struct Player {
    /// -1 to 1 each: tuning, lips, the beat of the vibrato; and 0 to 1, how late he is.
    tune: f32,
    lips: f32,
    beat: f32,
    late: f32,
    /// Slow noise of an RMS of about 1: the pitch, and the breath.
    stray: f32,
    sway: f32,
    /// How far off the lips start, by what the search allows.
    miss: f32,
    /// The breath so far, and what the tongue adds as it lets go.
    breath: f32,
    burst: f32,
    /// How far the lips swing by themselves.
    buzz: f32,
    vibrato: f32,
}

/// An instrument: the first one's, or that of the seconds.
#[derive(Clone, Copy, Default)]
struct Horn {
    /// The partial of the tube that is played, and the tube's length there and back.
    partial: f32,
    length: f32,
}

pub struct Players {
    rate: f32,
    pub tick: usize,
    shortest: usize,
    rng: Rng,
    tubes: Tubes,
    horns: [Horn; 2],
    player: [Player; PLAYERS],
    playing: usize,
    gains: [Each; 2],

    pub sounding: bool,
    gate: bool,
    fresh: bool,
    velocity: f32,
    /// Seconds since the note began, and those for which the tongue still shuts the lips.
    age: f32,
    /// The same, or since it was joined to the one before it: for the vibrato.
    held: f32,
    /// Seconds since the tube was silent.
    awake: f32,
    shut: f32,
    /// Bell, cup, bore and lips on their way to what the settings say.
    build: [f32; 4],
    hz: f32,
    /// A slur: the pitch it began at in octaves from the new one, and how far it is (1 for
    /// none).
    leap: f32,
    slurred: f32,

    /// The breath, frame by frame: 1 less what the tongue and the cords take, and its hiss.
    air: [f32; 2 * MOST_TICK],
    hiss: [f32; 2],
    hiss_c: (f32, f32, f32),
    /// The voice's and the tongue's place in their cycles, and how long this one's is.
    hum: f32,
    trill: f32,
    trill_long: f32,
    /// What the tongue that rolls lets through.
    rolled: f32,
    /// Frames for which nothing has been heard.
    quiet: f32,
}

/// The larger of two, without a corner where they are alike.
fn above(a: f32, b: f32) -> f32 {
    let (a, b) = (a * a, b * b);
    (a * a + b * b).sqrt().sqrt()
}

/// `x` to the power of `p`, for what is above 0.
fn power(x: f32, p: f32) -> f32 {
    exp2(p * x.max(1e-4).log2())
}

/// The partial that gives a note on a tube that valves or a slide make longer, never
/// shorter: the lowest there is.
fn choose(hz: f32, tube: f32) -> f32 {
    (hz / tube * 0.985).ceil().max(1.0)
}

impl Players {
    pub fn new(rate: f32, seed: u64) -> Players {
        let tick = ((rate / 1000.0) as usize).max(1).min(MOST_TICK);
        let mut rng = Rng::new(seed);
        // Who sits here stays the same, note after note.
        // (Lips are what a soft note hangs on: left to chance, one seat would be 5 dB softer
        // than the next.)
        let seats = [(-0.25, 0.4), (0.45, -0.6), (-0.85, 0.65), (0.7, -0.45)];
        let player = seats.map(|(tune, lips): (f32, f32)| Player {
            tune: tune + 0.12 * rng.bipolar(),
            lips: lips + 0.12 * rng.bipolar(),
            beat: rng.bipolar(),
            late: rng.unit(),
            vibrato: rng.unit(),
            ..Player::default()
        });
        Players {
            rate,
            tick,
            shortest: tick,
            rng,
            // (The longest tube, and a note that needs all of its slide.)
            tubes: Tubes::new(rate, (rate / LONGEST_HZ * 1.6) as usize),
            horns: [Horn::default(); 2],
            player,
            playing: 1,
            gains: [NONE; 2],
            sounding: false,
            gate: false,
            fresh: false,
            velocity: 1.0,
            age: 0.0,
            held: 0.0,
            awake: 0.0,
            shut: 0.0,
            build: [1.0, 0.5, 0.5, 0.5],
            hz: 220.0,
            leap: 0.0,
            slurred: 1.0,
            air: [1.0; 2 * MOST_TICK],
            hiss: [0.0; 2],
            // White noise has the same power in every sample, so what is under a given
            // pitch thins out as the rate goes up.
            hiss_c: (
                kit::one_pole(6000.0, rate),
                kit::one_pole(500.0, rate),
                2.6 * (rate / 48_000.0).sqrt(),
            ),
            hum: 0.0,
            trill: 0.0,
            trill_long: 1.0,
            rolled: 1.0,
            quiet: 0.0,
        }
    }

    pub fn start(&mut self, manner: &Manner, velocity: f32) {
        self.gate = true;
        self.velocity = velocity;
        (self.age, self.held) = (0.0, 0.0);
        self.quiet = 0.0;
        // The tongue stops what sounds before it lets go again.
        self.shut = if self.sounding { 0.009 } else { 0.0 };
        if !self.sounding {
            self.sounding = true;
            self.fresh = true;
            self.playing = manner.players.max(1).min(PLAYERS);
        }
        for p in &mut self.player {
            // Low rather than high, and never twice the same.
            p.miss = -0.45 + 0.75 * self.rng.bipolar();
            p.late = 0.6 * p.late + 0.4 * self.rng.unit();
            p.burst = 1.0;
        }
        // The one who leads does not come in late.
        self.player[0].late *= 0.3;
    }

    /// Another note under the same breath: the lips go there, the tongue does nothing.
    pub fn join(&mut self, velocity: f32) {
        self.velocity = velocity;
        self.held = 0.0;
    }

    pub fn release(&mut self) {
        self.gate = false;
    }

    /// How long this note has been held, in seconds.
    pub fn age(&self) -> f32 {
        self.age
    }

    pub fn stop(&mut self) {
        self.sounding = false;
        self.gate = false;
        for p in &mut self.player {
            (p.breath, p.buzz, p.burst) = (0.0, 0.0, 0.0);
        }
    }

    /// Settles what everybody does until the next look.
    pub fn look(&mut self, m: &Manner, now: &Moment) {
        // A note that only lasts is looked at half as often.
        let calm = self.gate && self.age > 0.3 && self.shut <= 0.0 && self.slurred >= 1.0;
        self.tick = self.shortest << calm as u32;
        let dt = self.tick as f32 / self.rate;
        let fresh = std::mem::take(&mut self.fresh);
        // What has no smoothing of its own gets it here.
        let quick = if fresh { 1.0 } else { (dt * 70.0).min(1.0) };
        for (x, to) in self.build.iter_mut().zip([m.bell, m.cup, m.bore, m.lips]) {
            *x += (to - *x) * quick;
        }
        let [bell, cup, bore, lips] = self.build;
        self.age += dt;
        self.held += dt;
        self.awake = if fresh { dt } else { self.awake + dt };
        let decay = |seconds: f32| exp2(-PER_E * dt / seconds.max(1e-5));

        let want = now.hz.max(LOWEST_HZ).min(HIGHEST_HZ.min(0.11 * self.rate));
        let leapt = self.follow(want, m, fresh);
        let slide = if fresh { 1.0 } else { 1.0 - decay(0.006) };
        let hz = self.slurring(want);
        self.blow(now, hz * m.voice);

        let shutting = self.shut > 0.0;
        self.shut -= dt;
        // (Lips that are to come in with a push are set before the breath comes.)
        let growing = 1.0 - decay((2.2 - 1.1 * m.tongue) * (1.0 - 0.6 * m.accent) / hz);
        let dying = 1.0 - decay(3.0 / hz);
        let rise = 1.0 - decay(0.45 * m.attack * (1.25 - 0.5 * self.velocity));
        let (snap, stop) = (1.0 - decay(0.0022), 1.0 - decay(0.0025));
        let fall = 1.0 - decay(0.3 * m.release);
        let held = 0.8 * m.tongue;

        let mut to = Doing::default();
        let mut longest = 0.0f32;
        for d in 0..self.playing.min(2) {
            let (size, pitch) = [(1.0, 1.0), (m.seconds.size, m.seconds.pitch)][d];
            let (bell, tube, want) = (bell * size, m.tube_hz / size, want * pitch);
            let hz = (hz * pitch).max(LOWEST_HZ);
            let horn = &mut self.horns[d];
            // A slide goes along with the note as far as it reaches.
            let reach = horn.partial * tube / want;
            if leapt || !(0.84..1.6).contains(&reach) {
                horn.partial = choose(want, tube.max(LONGEST_HZ));
            }
            horn.length += (horn.partial * self.rate / want - horn.length) * slide;
            let (partial, length) = (horn.partial, horn.length);
            longest = longest.max(length);
            // Far above what the instrument is made for it is as small as the note needs.
            let wide = above(BELL_HZ / bell, 1.1 * hz);
            let deep = above(CUP_HZ / bell * exp2(1.4 * (0.5 - cup)), 1.3 * hz);
            let up = (hz * BELL_HZ / wide * (1.0 / 262.0)).max(0.05);
            let slack = 6.0 * exp2(1.6 * (now.brightness - 0.5)) * power(up, -0.6);
            let found = decay(0.012 + 1.1 * partial / hz);
            // The tongue's burst lasts until the tube begins to answer.
            let let_go = decay(0.008 + 0.6 * length / self.rate);
            let forget = exp2(-0.05 * self.tick as f32 * hz / self.rate);
            // By how much a pressure of 1 is ahead at the end of the bore, in frames.
            // (Its first periods have not shown yet how steep they get.)
            let known = (0.25 * self.awake * hz).min(1.0);
            let pushed = 0.085 * 0.5 * length * bore * known;
            let lag = self.tubes.build(d, hz, wide, deep);

            // One who plays alone has nobody to be apart from.
            let spread = if self.playing > 1 { m.spread } else { 0.0 };
            for k in (d..self.playing).step_by(2) {
                let p = &mut self.player[k];
                // Nobody blows quite steadily: noise below 3 Hz moves the pitch, below 2 Hz
                // the breath.
                for (y, hz) in [(&mut p.stray, 3.0), (&mut p.sway, 2.0)] {
                    let c = (TAU * hz * dt).min(1.0);
                    *y += c * (self.rng.bipolar() * (6.0 / c).sqrt() - *y);
                }
                let here = self.age - 0.03 * spread * p.late;
                let goes = self.gate && !shutting && here >= 0.0;
                if goes {
                    // The tongue lets go of a pressure that is there; without it the breath
                    // swells.
                    let c = if p.breath < held { snap } else { rise };
                    p.breath = (p.breath + c * (1.02 - p.breath)).min(1.0);
                    p.buzz += growing * (1.0 - p.buzz);
                    p.burst *= let_go;
                    p.miss *= found;
                } else if self.gate && shutting {
                    p.breath += stop * (0.15 - p.breath).min(0.0);
                    p.buzz += stop * (0.3 - p.buzz).min(0.0);
                } else if !self.gate {
                    p.breath -= fall * p.breath;
                    p.buzz += dying * 0.3 * (0.4 - p.buzz);
                }
                p.vibrato += dt * m.vibrato_rate * (1.0 + 0.12 * spread * p.beat);
                p.vibrato -= p.vibrato.floor();
                let held = self.held - 0.03 * spread * p.late;
                let ready = ((held - m.vibrato_delay) * 3.0).max(0.0).min(1.0);
                let shake = now.vibrato * ready * sin_cycle(p.vibrato);

                let burst = if goes { 0.9 * m.tongue * p.burst } else { 0.0 };
                let sway = 1.0 + 0.035 * p.sway.max(-3.0).min(3.0);
                let push = if goes { 1.0 + m.push(here) } else { 1.0 };
                let force = now.pressure * p.breath * (1.0 + burst) * sway * self.rolled * push;
                let force = (force * (1.0 + 0.0012 * shake)).max(0.0).min(1.5);
                // Louder is more pressure and a wider slit, and lips that hardly touch when
                // it is soft stay shut for a while.
                to.mouth[k] = force * (0.25 + 0.75 * force.sqrt());
                to.open[k] = slack * power(force, 1.1) * exp2(0.3 * spread * p.lips);
                to.swing[k] = p.buzz;
                let touch = (1.25 - lips - 0.12 * spread * p.lips).max(0.05);
                let rest = touch * exp2(0.9 * (0.6 - force));

                let miss = 45.0 * m.search * p.miss * (0.6 + 0.1 * partial).min(2.0);
                // (Two who agreed on the pitch would cancel each other for a whole note, and
                // two who kept their distance would sweep through each other like a flanger.)
                let (apart, astray) = if self.playing > 1 {
                    (3.0 + 12.0 * spread, 1.7 + 3.0 * spread)
                } else {
                    (0.0, 1.7)
                };
                let off = apart * p.tune + astray * p.stray + miss + shake;
                let own = (hz * exp2(off * (1.0 / 1200.0)) / self.rate).min(0.2);
                (to.cos[k], to.sin[k]) = (sin_cycle(own + 0.25), sin_cycle(own));
                let sealed = if self.gate { 1.0 } else { p.breath.min(1.0) };
                self.tubes.hold(k, rest, sealed);
                to.delay[k] = (length - lag - 1.0).max(1.0);
                // As far as the crests get before one would stand upright: a soft wave as far as
                // it goes, a loud one nearly there. (It forgets how steep they were slowly:
                // what sags between two of them bends the wave.)
                let shock = pushed * self.tubes.steepest(k, forget) * (1.0 / STEEPEST);
                let shock = shock * shock;
                to.early[k] = pushed / (1.0 + shock * shock).sqrt().sqrt();
            }
        }
        if fresh {
            self.tubes.silence((longest * 1.8) as usize + 8);
            for k in 0..self.playing {
                // They part as the breath comes.
                let near = if self.playing > 1 { 0.03 } else { 0.1 };
                let at = 0.75 + TOGETHER[k] - near * self.rng.unit();
                self.tubes.begin(k, at - at.floor());
            }
        }
        self.tubes.aim(to, 1.0 / self.tick as f32, fresh);
        self.quiet_after(longest);
        self.seat(m.width);
    }

    /// Follows the pitch that is asked for, and says whether it leaps: then the lips sweep
    /// from where they are.
    fn follow(&mut self, want: f32, m: &Manner, fresh: bool) -> bool {
        let ratio = self.hz / want;
        let leaps = !(0.95..1.06).contains(&ratio);
        if fresh {
            (self.leap, self.slurred) = (0.0, 1.0);
        } else if leaps {
            self.leap = (ratio.log2() + self.leap * self.left()).max(-6.0).min(6.0);
            self.slurred = 0.0;
        }
        self.hz = want;
        let dt = self.tick as f32 / self.rate;
        let step = if m.slur > 1e-3 { dt / m.slur } else { 1.0 };
        self.slurred = (self.slurred + step).min(1.0);
        fresh || leaps
    }

    /// How much of a slur's way is left: it starts and ends gently.
    fn left(&self) -> f32 {
        let x = self.slurred;
        1.0 - x * x * (3.0 - 2.0 * x)
    }

    /// Where the lips are in a slur to `want`: they hang on for a moment at every partial of
    /// the new tube that they pass.
    fn slurring(&self, want: f32) -> f32 {
        let left = self.left();
        if left <= 0.0 {
            return want;
        }
        let partial = self.horns[0].partial.max(1.0);
        let at = exp2(self.leap * left) * partial;
        let pull = 4.0 * left * (1.0 - left) * (0.8 / TAU);
        ((at - pull * sin_cycle(at)) * want / partial)
            .max(LOWEST_HZ)
            .min(HIGHEST_HZ.min(0.11 * self.rate))
    }

    /// The next tick's breath: its hiss, the tongue that flutters and the voice at `hum` Hz
    /// that growls.
    fn blow(&mut self, now: &Moment, hum: f32) {
        let air = &mut self.air[..self.tick];
        if now.breath > 1e-3 {
            let (low, high, gain) = self.hiss_c;
            // A quiet note has more air in it.
            let much = gain * 0.35 * now.breath * now.breath / (0.15 + now.pressure).sqrt();
            let [mut a, mut b] = self.hiss;
            for air in air.iter_mut() {
                a += low * (self.rng.bipolar() - a);
                b += high * (a - b);
                *air = 1.0 + much * (a - b);
            }
            self.hiss = [a, b];
        } else {
            air.fill(1.0);
        }
        // The tongue lets the air through for a little more than half of its cycle.
        self.trill += 24.0 * self.trill_long * self.tick as f32 / self.rate;
        if self.trill >= 1.0 {
            self.trill = self.trill.fract();
            self.trill_long = 1.0 + 0.15 * self.rng.bipolar();
        }
        let shut = 0.5 - 0.5 * kit::tanh(3.0 * (sin_cycle(self.trill) + 0.2));
        self.rolled = 1.0 - 0.85 * now.flutter * shut;
        if now.growl > 1e-3 {
            // The cords let the air through in puffs.
            let step = (hum / self.rate).min(0.45);
            for air in air.iter_mut() {
                self.hum += step;
                self.hum -= (self.hum >= 1.0) as u32 as f32;
                let s = 0.5 + 0.5 * sin_cycle(self.hum);
                *air *= 1.0 - 0.85 * now.growl * (1.0 - s * s);
            }
        }
    }

    /// Where they sit.
    fn seat(&mut self, width: f32) {
        let near = 1.0 / (self.playing as f32).sqrt();
        let place = SEATS[self.playing.max(1).min(PLAYERS) - 1];
        for (gains, sign) in self.gains.iter_mut().zip([-1.0, 1.0]) {
            for k in 0..PLAYERS {
                let on = (k < self.playing) as u32 as f32;
                gains[k] = on * near * (1.0 + sign * width * place[k]).max(0.0).sqrt();
            }
        }
    }

    /// Ends the sound once nothing has come out of the tubes for longer than a wave takes.
    fn quiet_after(&mut self, longest: f32) {
        if self.quiet > longest + 0.01 * self.rate {
            self.sounding = false;
        }
    }

    /// The next frames, the `done`th of the tick and on: what leaves the bells.
    pub fn play(&mut self, done: usize, left: &mut [f32], right: &mut [f32]) {
        let n = left.len();
        let air = &self.air[done..done + n];
        self.tubes.run(self.playing, air, self.gains, left, right);
        let peak = left.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        self.quiet = if self.gate || peak > 1e-5 {
            0.0
        } else {
            self.quiet + n as f32
        };
    }

    pub fn flush(&mut self) {
        self.tubes.flush();
    }
}
