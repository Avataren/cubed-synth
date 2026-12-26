//! What lies loose on a body and buzzes.

use super::super::kit::{self, exp2, sin_cycle};
use super::voice::{Voice, LEVEL};

/// Something light that lies loose on a body: a cap on a tongue's board, the paper over a
/// gourd's hole. A swing that falls away faster than it can throws it off, and it lands again.
#[derive(Clone, Copy, Default)]
pub struct Loose {
    /// What pulls it down, in speed a frame; how light it is against the body.
    pub falls: f32,
    pub light: f32,
    gap: f32,
    speed: f32,
    /// Its own voice: a resonance that each landing rings.
    pub cos: f32,
    pub sin: f32,
    pub loud: f32,
    /// The hardest landing that is heard as what it is.
    pub most: f32,
    re: f32,
    im: f32,
}

impl Loose {
    pub fn rest(&mut self) {
        (self.gap, self.speed, self.re, self.im) = (0.0, 0.0, 0.0, 0.0);
    }

    /// What it does to the body, which moves at `speed` there, and what is heard of it.
    #[inline(always)]
    pub fn frame(&mut self, speed: f32) -> [f32; 2] {
        self.speed -= self.falls;
        self.gap += self.speed - speed;
        let mut push = 0.0;
        if self.gap <= 0.0 {
            self.gap = 0.0;
            // How fast they meet; it bounces a little, and both share the blow.
            let meet = speed - self.speed;
            if meet > 0.0 {
                let bounce = if meet > 4.0 * self.falls { 1.35 } else { 1.0 };
                push = -bounce * meet / (1.0 + self.light);
                // (Nothing throws it higher than a full stroke could.)
                self.speed = (self.speed - self.light * push).min(0.6 * self.most);
            }
        }
        let tick = -push - self.falls;
        let tick = tick.max(0.0).min(self.most);
        // (Its weight at rest is part of the body.)
        push += self.falls / self.light.max(1.0);
        let re = self.cos * self.re - self.sin * self.im + tick;
        self.im = self.sin * self.re + self.cos * self.im;
        self.re = re;
        [push, self.loud * self.im]
    }
}

impl Voice {
    /// What lies loose on the second body (or the first, if it is alone).
    pub fn loosen(&mut self) {
        if self.set.buzz <= 0.0 {
            return;
        }
        let main = self.body().main;
        // How fast a full stroke moves it there.
        let mut speed = self.full * self.both.near.joint[main].abs().max(0.2);
        if let Some(joined) = self.joined() {
            let j = joined.main;
            let wide = self
                .both
                .trade(main, j)
                .map_or(0.05, |[wide, ..]| wide.max(0.05));
            speed = self.full * wide * self.both.far.joint[j].abs().max(0.2);
        }
        // (Under the lowest strings it would fly for seconds, and land when all is still.)
        let angle = std::f32::consts::TAU * self.both.near.hz[main].max(60.0) / self.rate;
        self.loose.falls = speed * angle * exp2(-1.9 - 2.8 * self.set.buzz);
        // (What hardly buzzes weighs hardly anything.)
        self.loose.light = 25.0 / (3.0 * self.set.buzz).min(1.0);
        let turn = (2_300.0 / self.rate).min(0.3);
        let keep = 1.0 - kit::time_coef(0.000_35, self.rate);
        self.loose.cos = keep * sin_cycle(turn + 0.25);
        self.loose.sin = keep * sin_cycle(turn);
        self.loose.most = 2.0 * speed;
        // (A note that nothing can carry has no buzz either.)
        let some = (speed > 1e-5) as u8 as f32;
        self.loose.loud = some * 13.0 * LEVEL * self.set.buzz / speed.max(1e-9);
    }
}
