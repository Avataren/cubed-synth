//! Calls that are made up on the way: babble, and a bird's song.
//!
//! Babble has what talk has and says nothing: phrases of a few syllables, each a consonant (a
//! stop, a hum or a hiss at lips, tongue or palate) and a vowel, some of them stressed, the
//! pitch sinking to the phrase's end or asking. A bird's syllable is one turn of an ellipse of
//! pressure and tension (Mindlin and Laje): where on the ellipse the breath sets in makes it a
//! rise, a fall, an arch or a dip. A bird has a few of them and sings each several times.

use super::super::kit::Rng;
use super::caller::Manner;
use super::calls::*;

/// Vowels, from where the settings have the mouth: how open, tongue forward, tongue up, lips
/// apart: ee, eh, a, ah, oh, oo and one that is none.
const VOWELS: [[f32; 4]; 7] = [
    [0.35, 0.42, 0.6, 0.35],
    [0.45, 0.35, 0.17, 0.4],
    [0.5, 0.3, -0.08, 0.4],
    [0.5, -0.5, 0.25, 0.3],
    [0.03, -0.5, 0.4, -0.16],
    [-0.04, -0.5, 0.35, -0.44],
    [0.2, 0.24, 0.04, 0.14],
];

/// Lips, tongue, palate, from the larynx to the lips.
const PLACES: [f32; 3] = [0.97, 0.84, 0.6];
const SYLLABLES: usize = 5;
const QUEUE: usize = 8;

/// A bird's syllable.
#[derive(Clone, Copy, Default)]
struct Syllable {
    /// Semitones: its middle from the note, and how far it goes from there.
    middle: f32,
    span: f32,
    /// Where on the ellipse the breath sets in, in half turns, and how much of it is sung.
    from: f32,
    turns: f32,
    time: f32,
    rest: f32,
    times: usize,
    rasp: f32,
}

pub struct Maker {
    queue: [Key; QUEUE],
    waiting: usize,
    next: usize,
    /// Syllables to go in this phrase, and how many it had.
    left: usize,
    all: usize,
    asks: bool,
    vowel: usize,
    /// This bird's syllables, and which of them is on, for how many times more.
    song: [Syllable; SYLLABLES],
    which: usize,
    again: usize,
    closing: bool,
}

impl Maker {
    pub fn new(rng: &mut Rng) -> Maker {
        let mut maker = Maker {
            queue: [to(0.0, 0.0, 0.0); QUEUE],
            waiting: 0,
            next: 0,
            left: 0,
            all: 1,
            asks: false,
            vowel: 0,
            song: [Syllable::default(); SYLLABLES],
            which: 0,
            again: 0,
            closing: false,
        };
        maker.learn(rng);
        maker
    }

    /// A new repertoire.
    fn learn(&mut self, rng: &mut Rng) {
        for syllable in &mut self.song {
            *syllable = Self::syllable(rng);
        }
    }

    fn syllable(rng: &mut Rng) -> Syllable {
        let quick = rng.unit();
        // Short ones come in rows.
        let time = 0.03 + 0.17 * quick * quick;
        let times = if quick < 0.55 {
            3.0 + 6.0 * rng.unit()
        } else {
            1.0 + 1.9 * rng.unit()
        };
        Syllable {
            middle: 5.0 * rng.bipolar(),
            span: 1.0 + 6.0 * rng.unit() * rng.unit() + 2.0 * (1.0 - quick),
            from: (4.0 * rng.unit()).floor() * 0.5 + 0.2 * rng.bipolar(),
            turns: 0.8 + 0.7 * rng.unit(),
            time,
            rest: 0.02 + 0.5 * time + 0.03 * rng.unit(),
            times: times as usize,
            rasp: (0.5 * rng.unit() - 0.35).max(0.0),
        }
    }

    /// A phrase begins.
    pub fn begin(&mut self, manner: &Manner, rng: &mut Rng) {
        self.waiting = 0;
        self.next = 0;
        self.closing = false;
        if manner.call == SONG {
            // Now and then a syllable it has not sung before.
            for syllable in &mut self.song {
                if rng.unit() < 0.35 * manner.chance {
                    *syllable = Self::syllable(rng);
                }
            }
            self.which = (rng.unit() * SYLLABLES as f32) as usize % SYLLABLES;
            self.left = 2 + (rng.unit() * 2.99) as usize;
            self.again = self.song[self.which].times.max(1);
        } else {
            self.left = 2 + (rng.unit() * 6.99) as usize;
        }
        self.all = self.left;
        self.asks = rng.unit() < 0.15 + 0.35 * manner.mood;
    }

    pub fn next(&mut self, manner: &Manner, rng: &mut Rng) -> Option<Key> {
        if self.next == self.waiting {
            self.next = 0;
            self.waiting = 0;
            if self.left == 0 {
                if self.closing {
                    self.closing = false;
                    self.begin(manner, rng);
                    return None;
                }
                self.closing = true;
                let mut end = to(0.07, 0.0, if self.asks { 3.0 } else { -3.0 });
                end.pose[MOUTH] = -0.15;
                return Some(end);
            }
            if manner.call == SONG {
                self.sing();
            } else {
                self.say(rng);
            }
        }
        let key = self.queue[self.next];
        self.next += 1;
        Some(key)
    }

    fn put(&mut self, key: Key) {
        if self.waiting < QUEUE {
            self.queue[self.waiting] = key;
            self.waiting += 1;
        }
    }

    /// One turn of the ellipse.
    fn sing(&mut self) {
        let it = self.song[self.which];
        let pitch = |x: f32| {
            let turn = std::f32::consts::PI * (it.from + x * it.turns);
            it.middle + it.span * turn.cos()
        };
        let mouth = |x: f32| 0.03 * (pitch(x) - it.middle);
        for (x, push) in [
            (0.0, 0.0),
            (0.15, 0.8),
            (0.5, 1.05),
            (0.85, 0.8),
            (1.0, 0.0),
        ] {
            let time = if x == 0.0 { it.rest } else { it.time * 0.3 };
            let mut key = to(time, push, pitch(x)).rasp(it.rasp).mouth(mouth(x));
            if x == 0.0 {
                key.way = Way::Fast;
            }
            self.put(key);
        }
        self.again = self.again.saturating_sub(1);
        if self.again == 0 {
            self.which = (self.which + 1) % SYLLABLES;
            self.again = self.song[self.which].times.max(1);
            self.left -= 1;
        }
    }

    /// A consonant and a vowel.
    fn say(&mut self, rng: &mut Rng) {
        let part = 1.0 - self.left as f32 / self.all as f32;
        self.left -= 1;
        let last = self.left == 0;
        let stress = if rng.unit() < 0.4 { 1.0 } else { 0.0 };
        let mut pitch = 1.8 - 3.6 * part + 2.4 * stress + rng.bipolar();
        if last {
            pitch += if self.asks { 4.0 } else { -1.5 };
        }
        let push = 0.8 + 0.2 * stress + 0.1 * rng.bipolar();
        self.vowel = (self.vowel + 1 + (rng.unit() * 5.99) as usize) % VOWELS.len();
        let vowel = VOWELS[self.vowel];
        let shape = |mut key: Key, part: f32| {
            for (at, x) in [MOUTH, TONGUE, ARCH, LIPS].into_iter().zip(vowel) {
                key.pose[at] = x * part;
            }
            key
        };
        let place = PLACES[(rng.unit() * 2.99) as usize];
        let rasp = 0.04 + 0.08 * stress;
        let kind = rng.unit();
        if kind < 0.42 {
            // A stop: shut, and it bursts.
            let voiced = rng.unit() < 0.6;
            let mut shut = shape(to(0.045, 0.35, pitch - 1.5), 0.4).shut(1.0, place);
            let mut held = shape(to(0.03, 0.3, pitch - 1.0), 0.6).shut(1.0, place);
            if !voiced {
                for key in [&mut shut, &mut held] {
                    key.pose[PRESS] = -0.4;
                    key.pose[PUSH] = 0.5;
                }
            }
            self.put(shut);
            self.put(held);
        } else if kind < 0.62 {
            // A hum.
            self.put(
                shape(to(0.05, 0.7, pitch - 1.0), 0.4)
                    .shut(1.0, place)
                    .nose(0.8),
            );
            self.put(
                shape(to(0.04, 0.75, pitch - 0.7), 0.6)
                    .shut(1.0, place)
                    .nose(0.8),
            );
        } else if kind < 0.76 {
            // A hiss, which takes less breath than the vowel.
            let place = place.min(0.92);
            self.put(
                shape(to(0.05, 0.55, pitch - 0.5), 0.5)
                    .shut(0.87, place)
                    .press(-0.45),
            );
            self.put(
                shape(to(0.07, 0.6, pitch), 0.6)
                    .shut(0.87, place)
                    .press(-0.45),
            );
        } else {
            // A glide, or nothing.
            let much = if kind < 0.9 { 0.6 } else { 0.0 };
            self.put(shape(to(0.06, 0.6, pitch - 1.0), 0.3).shut(much, place));
        }
        let long = 1.0 + 0.5 * stress + if last { 0.7 } else { 0.0 };
        self.put(shape(to(0.035, push, pitch), 0.85).rasp(rasp).fast());
        self.put(shape(to(0.075 * long, push, pitch + 0.6 * stress), 1.0).rasp(rasp));
        let bend = if last && self.asks { 3.0 } else { -0.8 };
        self.put(shape(to(0.04 * long, 0.75 * push, pitch + bend), 0.9).rasp(rasp));
    }
}
