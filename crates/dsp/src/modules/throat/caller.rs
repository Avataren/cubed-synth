//! Plays a call: from pose to pose, with the knobs' and the dice's part in it.

use super::super::kit::Rng;
use super::calls::*;
use super::talk;

/// What the player's knobs do to a call.
#[derive(Clone, Copy, Debug)]
pub struct Manner {
    pub call: usize,
    /// Times as far from the note, times as quick.
    pub reach: f32,
    pub pace: f32,
    /// How many of them; 0 as long as the key is down.
    pub repeats: usize,
    pub chance: f32,
    /// 0 downcast, 1 glad.
    pub mood: f32,
    /// To its end, key or no key.
    pub whole: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Silent,
    /// On the way to a key.
    Going(usize),
    Holding,
    Resting,
}

/// Plays a call.
pub struct Caller {
    state: State,
    gate: bool,
    pub now: Pose,
    from: Pose,
    to: Pose,
    way: Way,
    time: f32,
    left: f32,
    done: usize,
    /// This call's own: semitones off, times as far, times as slow.
    own: (f32, f32, f32),
    /// Seconds since it began, and how much quicker a call ends that was cut short.
    age: f32,
    hurry: f32,
    shake: f32,
    /// Slow wanderings of pitch, push and mouth.
    waver: [[f32; 2]; 3],
    pub maker: talk::Maker,
    rng: Rng,
}

impl Caller {
    pub fn new(mut rng: Rng) -> Caller {
        let maker = talk::Maker::new(&mut rng);
        Caller {
            state: State::Silent,
            gate: false,
            now: REST,
            from: REST,
            to: REST,
            way: Way::Eased,
            time: 1.0,
            left: 0.0,
            done: 0,
            own: (0.0, 1.0, 1.0),
            age: 0.0,
            hurry: 1.0,
            shake: 0.0,
            waver: [[0.0; 2]; 3],
            maker,
            rng,
        }
    }

    pub fn is_silent(&self) -> bool {
        self.state == State::Silent
    }

    pub fn stop(&mut self) {
        self.state = State::Silent;
        self.gate = false;
        self.now = REST;
    }

    pub fn press(&mut self, manner: &Manner) {
        self.gate = true;
        self.done = 0;
        self.left = 0.0;
        self.maker.begin(manner, &mut self.rng);
        self.begin(manner);
    }

    pub fn release(&mut self, manner: &Manner) {
        self.gate = false;
        if manner.whole {
            return;
        }
        self.leave(manner);
    }

    /// On to the end from wherever it is.
    fn leave(&mut self, manner: &Manner) {
        let call = &CALLS[manner.call];
        match (self.state, manner.call) {
            (State::Going(_) | State::Holding, TALK | SONG) => {
                let mut key = to(0.06, 0.0, self.now[PITCH] - 1.0);
                key.pose = self.now;
                key.pose[PUSH] = 0.0;
                self.state = State::Going(usize::MAX);
                self.head(&key, manner, false);
            }
            (State::Going(i), _) if i <= call.hold => {
                let all: f32 = call.keys[..=call.hold].iter().map(|key| key.time).sum();
                self.hurry = (self.age * manner.pace / all.max(0.01)).max(0.25).min(1.0);
                self.go(call.hold + 1, manner)
            }
            (State::Holding, _) => self.go(call.hold + 1, manner),
            (State::Resting, _) => self.state = State::Silent,
            _ => {}
        }
    }

    fn begin(&mut self, manner: &Manner) {
        let chance = manner.chance;
        self.age = 0.0;
        self.hurry = 1.0;
        let dice = |rng: &mut Rng| rng.bipolar() * chance;
        // (A held note is one that is played.)
        let off = if manner.call == 0 { 0.0 } else { 2.0 };
        self.own = (
            off * dice(&mut self.rng),
            1.0 + 0.4 * dice(&mut self.rng),
            1.0 + 0.3 * dice(&mut self.rng),
        );
        self.go(0, manner);
    }

    /// Sets out for key `i`, or ends.
    fn go(&mut self, i: usize, manner: &Manner) {
        let key = match manner.call {
            TALK | SONG => self.maker.next(manner, &mut self.rng),
            _ => CALLS[manner.call].keys.get(i).copied(),
        };
        let Some(key) = key else {
            self.end(manner);
            return;
        };
        self.state = State::Going(i);
        self.head(&key, manner, i == 0);
    }

    fn head(&mut self, key: &Key, manner: &Manner, first: bool) {
        let call = &CALLS[manner.call];
        let chance = manner.chance;
        let made = matches!(manner.call, TALK | SONG);
        self.from = self.now;
        self.way = key.way;
        let quick = manner.pace * ((manner.mood - 0.5) * 0.9).exp2();
        let own = if made { 1.0 } else { self.own.2 * self.hurry };
        let uneven = 1.0 + 0.35 * chance * self.rng.bipolar();
        self.time = (key.time * own * uneven / quick.max(0.05)).max(0.004);
        let mut pose = key.pose;
        let loose = if manner.call == 0 { 0.0 } else { 0.7 };
        // How far along a table's call is: moods bend it up or down at the end.
        let along = match (made, self.state) {
            (false, State::Going(i)) => i.min(call.keys.len()) as f32 / call.keys.len() as f32,
            _ => 0.5,
        };
        let mood = manner.mood - 0.5;
        let far = manner.reach * self.own.1 * (1.0 + 0.6 * mood);
        pose[PITCH] = pose[PITCH] * far
            + self.own.0
            + mood * (3.0 + 6.0 * (along - 0.4))
            + self.done as f32 * call.next.0
            + chance * loose * self.rng.bipolar();
        pose[PUSH] *=
            call.next.1.powi(self.done as i32) * (1.0 + 0.12 * chance * self.rng.bipolar());
        pose[MOUTH] += 0.12 * chance * self.rng.bipolar();
        pose[TONGUE] += 0.12 * chance * self.rng.bipolar();
        pose[LIPS] += 0.35 * mood;
        if pose[RASP] > 0.0 {
            pose[RASP] = (pose[RASP] + 0.15 * chance * self.rng.bipolar()).max(0.0);
        }
        self.to = pose;
        if first {
            // From silence it is there; from another sound it goes there in a moment.
            if self.now[PUSH] <= 0.0 {
                self.from = pose;
                self.from[PUSH] = 0.0;
            }
            // What is over soon starts at once; what swells sets out softly, or the first
            // breath of it would thump.
            let next = call.keys.get(1).map_or(0.0, |key| key.time);
            let soft = if manner.call == 0 { 0.0 } else { 0.2 * next };
            self.time = soft.max(0.006).min(0.04);
        }
        // (What the last one was too long by.)
        self.left = self.time + self.left.max(-0.005).min(0.0);
    }

    fn end(&mut self, manner: &Manner) {
        self.done += 1;
        let more = match manner.repeats {
            0 => self.gate,
            n => self.done < n && (self.gate || manner.whole),
        };
        if !more {
            self.state = State::Silent;
            self.now[PUSH] = 0.0;
            return;
        }
        let uneven = 1.0 + 0.8 * manner.chance * self.rng.bipolar();
        let quick = manner.pace * ((manner.mood - 0.5) * 0.9).exp2();
        self.left = CALLS[manner.call].gap * uneven / quick.max(0.05);
        self.state = State::Resting;
        self.now[PUSH] = 0.0;
    }

    /// `seconds` later.
    pub fn look(&mut self, seconds: f32, manner: &Manner) -> Pose {
        let call = &CALLS[manner.call];
        self.left -= seconds;
        self.age += seconds;
        match self.state {
            State::Silent => return self.now,
            State::Resting => {
                if self.left <= 0.0 {
                    self.begin(manner);
                }
                return self.now;
            }
            State::Going(i) => {
                let x = (1.0 - self.left / self.time).max(0.0).min(1.0);
                let part = match self.way {
                    Way::Eased => x * x * (3.0 - 2.0 * x),
                    Way::Fast => 1.0 - (1.0 - x) * (1.0 - x) * (1.0 - x),
                };
                for k in 0..PARTS {
                    self.now[k] = self.from[k] + (self.to[k] - self.from[k]) * part;
                }
                if self.left <= 0.0 {
                    let made = matches!(manner.call, TALK | SONG);
                    if i == usize::MAX {
                        self.state = State::Silent;
                    } else if !made && i == call.hold && (self.gate || call.stay > 0.0) {
                        self.state = State::Holding;
                        self.left = call.stay * (1.0 + 0.5 * manner.chance * self.rng.bipolar());
                    } else {
                        self.go(i + 1, manner);
                    }
                }
            }
            State::Holding => {
                // A row of calls does not wait at one of them, and neither does a whole one.
                let on = self.gate && !manner.whole && manner.repeats == 1;
                if !on && self.left <= 0.0 {
                    self.go(call.hold + 1, manner);
                }
            }
        }
        let mut pose = self.now;
        // It never stands quite still.
        let ways = [call.waver.0, call.waver.1, 0.04].map(|x| x * (0.6 + manner.chance));
        for (k, way) in ways.into_iter().enumerate() {
            let [slow, slower] = &mut self.waver[k];
            let rate = (seconds * 14.0).min(1.0);
            *slow += rate * (3.0 * self.rng.bipolar() / rate.max(1e-3).sqrt() - *slow);
            *slower += rate * (*slow - *slower);
            let by = (*slower).max(-1.5).min(1.5) * way;
            match k {
                0 => pose[PITCH] += by,
                1 => pose[PUSH] *= 1.0 + by,
                _ => pose[MOUTH] += by,
            }
        }
        if pose[SHAKE] > 0.0 {
            self.shake += seconds * call.rate * (1.0 + 0.3 * self.waver[0][1]);
            self.shake -= self.shake.floor();
            let swing = (std::f32::consts::TAU * self.shake).sin();
            pose[PITCH] += 1.6 * pose[SHAKE] * swing;
            pose[PUSH] *= 1.0 - pose[SHAKE] * (0.35 - 0.35 * swing);
        }
        pose
    }
}
