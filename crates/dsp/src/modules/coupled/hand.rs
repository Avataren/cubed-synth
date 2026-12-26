//! The hand that rubs: how it lands, presses, wavers and listens.

use super::super::kit::{self, exp2, sin_cycle};
use super::bank::{Hiss, Push, Rub, GRID};
use super::bodies::{self, MODES};
use super::voice::{Voice, LEVEL, MOST};
use super::Knobs;

pub const FINGER: usize = 1;
pub const STICK: usize = 2;
pub const HINGE: usize = 3;
pub const BREATH: usize = 4;

/// The loudness of a note that is rubbed.
const RUBBED: f32 = 0.2;

/// The hand that rubs.
pub struct Hand {
    pub rub: Rub,
    /// Whether it lies on the body: 0 to 1.
    pub on: f32,
    /// Where it is on its way around, in turns.
    pub around: f32,
    /// Its unsteadiness: pressure and speed.
    pub drift: [f32; 2],
    pub breath: Hiss,
    /// The size of the breath, and how loud the friction itself is.
    pub blows: f32,
    pub rasp: f32,
    pub speed: f32,
    /// How the player listens and leans: where the swing was at the last look, how far that
    /// was from true, and what is made up for it, in parts of the pitch.
    pub was: Option<f32>,
    pub off: f32,
    pub leans: f32,
    /// How far the ears are pushed aside by it.
    pub load: [f32; 2],
    /// How much easier it goes than it set out to.
    pub eases: f32,
}

impl Hand {
    pub fn new() -> Hand {
        Hand {
            rub: Rub::default(),
            on: 0.0,
            around: 0.0,
            drift: [0.0; 2],
            breath: Hiss::default(),
            blows: 0.0,
            rasp: 0.0,
            speed: 0.0,
            was: None,
            off: 0.0,
            leans: 0.0,
            load: [0.0; 2],
            eases: 1.0,
        }
    }

    /// What it makes up for as long as it lies on the body.
    pub fn lean(&self) -> f32 {
        self.leans * self.on
    }
}

impl Voice {
    /// The bow is laid on: that alone sets the note going a little, so that it need not grow
    /// from nothing.
    pub fn land(&mut self, rub: f32) {
        let main = self.body().main;
        let mut only = [0.0; MODES];
        for m in [main, main + self.both.near.twins] {
            only[m] = 0.7;
        }
        self.pair.near.strike(&only);
        self.held_at = None;
        self.push = Push::default();
        self.push
            .start((0.6 / self.both.near.hz[main]).min(0.02), 0.0, self.rate);
        let reach = self.push.reach(self.both.near.half2[main]);
        let part = 0.15 + 0.2 * rub.min(1.0);
        self.push_size = part * self.rubbed_swing() / reach.max(0.05);
    }

    /// How far the note's mode is to swing when it is rubbed.
    fn rubbed_swing(&self) -> f32 {
        let body = self.body();
        let mut one = [0.0; MODES];
        one[body.main] = 1.0;
        let [heard, _] = self.both.loudness(&one, 1e-3);
        // What has its partials in a row swings with all of them.
        let in_a_row: f32 = (0..body.modes)
            .map(|k| exp2(body.log_ratio[k]))
            .filter(|ratio| *ratio > 1.5 && (ratio - ratio.round()).abs() < 0.03)
            .map(|ratio| 1.6 / (ratio * ratio))
            .sum();
        let whole = heard * (1.0 + in_a_row).sqrt();
        (RUBBED * self.hand.speed / whole.max(1e-6)).min(MOST)
    }

    /// The rubbing hand comes to the body or leaves it; whether it is there.
    pub fn hand(&mut self, knobs: &Knobs) -> bool {
        let on = self.held && knobs.rub > 0.0;
        let hand = &mut self.hand;
        if !(hand.rub.own + hand.load[0] + hand.load[1]).is_finite() {
            (hand.rub, hand.load) = (Rub::default(), [0.0; 2]);
        }
        let time = if on { 0.03 } else { 0.015 };
        let step = kit::time_coef(time, self.rate / GRID as f32);
        hand.on += step * (on as u8 as f32 - hand.on);
        if !on && hand.on < 0.01 {
            hand.on = 0.0;
            hand.was = None;
            hand.eases = 1.0;
            hand.rub.slips = false;
        }
        hand.on > 0.0
    }

    /// What rubs pulls the pitch, the more so the harder it presses and the less the body's
    /// partials lie in a row. A player hears that and makes up for it.
    pub fn listen(&mut self, knobs: &Knobs) {
        let main = self.body().main;
        let [speed, place] = self.pair.near.felt(main, main + self.both.near.twins);
        let turn = place.atan2(speed) / std::f32::consts::TAU;
        let hand = &mut self.hand;
        let should = knobs.hz * (1.0 + self.raised) * GRID as f32 / self.rate;
        if let Some(was) = hand.was {
            let off = turn - was - should;
            let off = (off - off.round()) / should;
            let looks = self.rate / GRID as f32;
            hand.off += kit::one_pole(12.0, looks) * (off.max(-0.7).min(0.7) - hand.off);
            let next = hand.leans - kit::one_pole(3.0, looks) * hand.off;
            let next = next.max(-0.1).min(0.1);
            if (next - hand.leans).abs() > 2e-6 {
                hand.leans = next;
            }
        }
        hand.was = Some(turn);
    }

    /// How hard it presses, how fast it moves, what it has hold of.
    pub fn press(&mut self, knobs: &Knobs) {
        let set = self.set;
        let body = self.body();
        let looks = self.rate / GRID as f32;
        // Nobody's hand is steady.
        for (drift, hz) in self.hand.drift.iter_mut().zip([2.5, 1.1]) {
            let coef = kit::one_pole(hz, looks);
            // (Brought back to the same size at every pace.)
            *drift += coef * (self.rng.bipolar() * (1.2 / coef).sqrt() - *drift);
        }
        let some = 0.3 + 0.7 * set.variation;
        let [press, pace] = self.hand.drift.map(|d| (some * d).max(-2.0).min(2.0));
        // Of its hold: what is left while it slides, how soon it lets go, how little a broad
        // hand has of the short waves.
        let [sliding, falls, broad] = match set.rub_with {
            FINGER => [0.5, 0.5, 1.0],
            STICK => [0.45, 0.3, 0.8],
            HINGE => [0.35, 0.2, 0.5],
            // The edge that a jet of air licks has no grip to lose: it gives way all along.
            BREATH => [0.3, 1.2, 1.2],
            _ => [0.25, 0.15, 0.7],
        };
        let place = bodies::place(body.usual, knobs.place);
        let mut shape = [0.0; MODES];
        body.shape_at(place, &mut shape);
        // Always enough of the note to make it speak.
        let main = body.main;
        let least: f32 = 0.35;
        shape[main] = least.max(shape[main].abs()).copysign(shape[main]);
        for (shape, log) in shape.iter_mut().zip(&body.log_ratio) {
            *shape *= exp2(-broad * log.abs());
        }
        // The note is the one that grows best, or another tone would take its place.
        let near = &self.both.near;
        let best = 0.4 * shape[main] * shape[main] / near.fall[main];
        for k in (0..body.modes.min(near.modes())).filter(|k| *k != main) {
            let grows = shape[k] * shape[k] / near.fall[k];
            if grows > best {
                shape[k] *= (best / grows).sqrt();
            }
        }
        let goes_round = body.round && matches!(set.rub_with, FINGER | STICK);
        if goes_round {
            let turns = if set.rub_with == FINGER { 0.45 } else { 0.8 };
            self.hand.around += turns * (1.0 + 0.3 * pace) / looks;
            self.hand.around -= self.hand.around.floor();
        }
        let around = self.hand.around;
        let touch = self.spread(&shape, |k| {
            if goes_round {
                // Around it goes, but a room hears it from more than one side at once.
                let angle = 0.125 + 0.07 * sin_cycle(around * (1.0 + 0.5 * k as f32));
                [sin_cycle(angle + 0.25), sin_cycle(angle)]
            } else {
                [0.8, 0.6]
            }
        });
        self.pair.near.touch(&touch);
        self.pair.join(self.both.turn);
        let gives: f32 = touch.iter().map(|t| t * t).sum();

        // How fast it moves: as fast as the body is to swing.
        let has = shape[main].abs();
        // Louder than it is meant to be, the player goes easier.
        let meant = (RUBBED * self.hand.speed).powi(2).max(1e-12);
        let over = (self.power() / meant - 1.0).max(-0.5).min(3.0);
        let eases = self.hand.eases * (1.0 - kit::one_pole(1.5, looks) * over);
        self.hand.eases = eases.max(1e-3).min(1.4);
        let swing = self.rubbed_swing() * eases;
        let speed = has * swing * (1.0 + 0.06 * pace);
        // How hard it presses: so that the note grows by a part in each swing, more than it
        // loses.
        let angle = std::f32::consts::TAU * self.both.near.hz[main] / self.rate;
        let falls_off = (1.0 - sliding) * falls / ((1.0 + falls) * (1.0 + falls));
        let grows = (angle * exp2(knobs.rub * 5.0 - 9.5)).max((2.0 + 16.0 * knobs.rub) / self.rate);
        let loses = 1.6 * (self.both.near.fall[main] + self.both.lost(main)) / self.rate;
        let mut grip = 2.0 * (grows + loses) * speed / (falls_off * has * has);
        grip *= (1.0 + 0.2 * press) * self.hand.on;
        let rub = &mut self.hand.rub;
        rub.gives = gives;
        rub.sliding = sliding;
        rub.falls = falls * speed;
        rub.speed = speed;
        rub.spring = 0.0;
        let was_light = std::mem::take(&mut rub.light);
        if set.rub_with == HINGE {
            // A heavy thing on a spring: it is held until the spring is stronger, jumps and is
            // held again. The harder it is pressed the longer that takes, and the more it moves.
            let jumps = swing * angle / has * (0.6 + 2.0 * knobs.rub);
            let rate =
                45.0 * exp2(1.5 - 4.0 * knobs.rub) * exp2(0.8 * pace) * (0.4 + self.velocity);
            grip = jumps * (1.0 + 0.5 * press).max(0.3) * self.hand.on;
            rub.light = 0.5 * gives;
            // Gets it hold of more or less, the spring goes on as fast as it went: or each change
            // would wind it up further, and a place that moves for ever without end.
            rub.pull *= was_light / rub.light.max(1e-9);
            let slide = std::f32::consts::TAU * 170.0 / self.rate;
            rub.spring = slide * slide / rub.light;
            rub.speed = 2.0 * grip * (1.0 - sliding) * rate / (rub.spring * self.rate);
            rub.falls = falls * 0.05 * grip / slide.max(1e-6);
        }
        rub.grip = grip;
        if set.rub_with == BREATH {
            // The noise of the air keeps the modes going too, at a height that their loss sets.
            let hz = (exp2((knobs.hardness - 0.5) * 6.0) * 2_500.0).max(100.0);
            self.hand.breath.tune(hz, self.rate);
            let mut power = 0.0;
            for k in 0..self.both.near.modes() {
                let dull = 1.0 / (1.0 + (self.both.near.hz[k] / hz).powi(2));
                let swing = self.hold[k] * self.both.near.heard[k].abs().max(0.1) * dull;
                power += 0.25 * swing * swing * self.rate / self.both.near.fall[k];
            }
            let steady = (0.1 + 0.9 * set.noise) * (1.0 + 0.25 * press) * self.hand.on;
            let loud = 0.7 * RUBBED * steady * self.hand.speed;
            self.hand.blows = loud * exp2(-0.5 * power.max(1e-5).log2());
            self.hand.rasp = 0.1 * loud / grip.max(1e-9);
            return;
        }
        // The rasp of the hair, the squeak of the skin: as loud as the push is rough.
        let loud = LEVEL * self.hand.speed * set.noise * self.hand.on;
        self.hand.rasp = loud * 0.25 / grip.max(1e-9);
        let dull = [2_600.0, 1_800.0, 2_200.0, 1_500.0][set.rub_with.min(3)];
        self.hand.breath.tune(dull, self.rate);
    }
}
