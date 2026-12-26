//! A note: two lines, what they do to each other, and what moves them.

use super::panel::Panel;
use super::steps::{self, Envelope, Key, Moves, Vibrato, CHIP, STEP};
use super::waves::{self, Bend, Line, Span, SPAN};
use crate::modules::kit::{self, Rng};
use cubed_simd::fast;

/// What moves the voice, at the start of a span.
#[derive(Clone, Copy)]
pub struct Controls {
    pub hz: f32,
    /// The chip's key that is meant, whatever the node's own tuning.
    pub key: f32,
    pub second_cents: f32,
    pub mod_depth: f32,
    pub depth: f32,
    pub time: f32,
    pub width: f32,
}

/// A line that plays.
#[derive(Clone, Copy)]
struct Part {
    line: Line,
    /// Level, wave, pitch.
    envelopes: [Envelope; 3],
    /// The amplitude and the depth where the last span ended.
    amp: f32,
    deep: f32,
}

impl Part {
    fn new() -> Part {
        Part {
            line: Line::default(),
            envelopes: [Moves::Level, Moves::Wave, Moves::Pitch].map(Envelope::new),
            amp: 0.0,
            deep: 0.0,
        }
    }

    fn is_silent(&self) -> bool {
        self.amp == 0.0 && self.envelopes[0].has_ended()
    }
}

pub struct Voice {
    pub panels: [Panel; 2],
    parts: [Part; 2],
    /// What the lines are set to play, and what this note plays.
    pub lines: usize,
    playing: usize,
    pub second_semi: f32,
    pub ring: bool,
    pub pitch_mod: usize,
    pub first_silent: bool,
    pub vel_level: f32,
    pub vel_wave: f32,
    pub vibrato: Vibrato,
    /// As set, and as this note has it.
    pub grain: bool,
    grainy: bool,

    rng: Rng,
    velocity: f32,
    /// The note that is wanted while the one before is damped: the velocity.
    next: Option<f32>,
    held: bool,
    /// The pitch of the note that is damped.
    last: (f32, f32),
    /// These move a little with each span.
    touch: [f32; 2],
    ringing: f32,
    first_heard: f32,
    /// The gains of a line on its own side and on the other.
    sides: [f32; 2],
    /// The next span is a note's first: settings jump to where they are.
    fresh: bool,
    glide: f32,
}

/// 1, 2, 3, ... of the samples in a span.
const COUNT: Span = {
    let mut count = [0.0; SPAN];
    let mut i = 0;
    while i < SPAN {
        count[i] = (i + 1) as f32;
        i += 1;
    }
    count
};

/// Semitones the noise jumps by, and those the first line at full level moves the second.
const NOISE: f32 = 32.0;
const MOVED: f32 = 16.0;

impl Voice {
    pub fn new(seed: u64) -> Voice {
        Voice {
            panels: [Panel::EMPTY; 2],
            parts: [Part::new(); 2],
            lines: 0,
            playing: 0,
            second_semi: 0.0,
            ring: false,
            pitch_mod: 0,
            first_silent: false,
            vel_level: 0.0,
            vel_wave: 0.0,
            vibrato: Vibrato::new(),
            grain: false,
            grainy: false,
            rng: Rng::new(seed),
            velocity: 1.0,
            next: None,
            held: false,
            last: (440.0, 62.0),
            touch: [1.0; 2],
            ringing: 0.0,
            first_heard: 1.0,
            sides: [1.0; 2],
            fresh: true,
            glide: kit::time_coef(0.003, CHIP / STEP as f32),
        }
    }

    pub fn reset(&mut self) {
        self.parts = [Part::new(); 2];
        self.next = None;
        self.held = false;
        self.fresh = true;
    }

    pub fn is_silent(&self) -> bool {
        self.next.is_none() && self.parts.iter().all(Part::is_silent)
    }

    /// Whose settings each part plays: the second is there if two lines play.
    fn panel_of(&self, part: usize) -> Option<usize> {
        match (self.playing, part) {
            (0, 0) | (2, _) | (3, 0) => Some(0),
            (1, 0) | (3, 1) => Some(1),
            _ => None,
        }
    }

    pub fn note_on(&mut self, velocity: f32) {
        self.held = true;
        if self.parts.iter().any(|p| p.amp > 0.0) {
            // As the instrument does it: what sounds goes down first, in 9 ms at most.
            self.next = Some(velocity);
        } else {
            self.start(velocity);
        }
    }

    fn start(&mut self, velocity: f32) {
        self.velocity = velocity;
        self.playing = self.lines;
        self.grainy = self.grain;
        self.fresh = true;
        self.vibrato.start();
        self.parts = [Part::new(); 2];
        for part in 0..2 {
            let Some(panel) = self.panel_of(part) else {
                continue;
            };
            let tone = self.panels[panel].tone();
            self.parts[part].line.restart(tone);
            for envelope in &mut self.parts[part].envelopes {
                envelope.start();
            }
        }
        if !self.held {
            self.let_go();
        }
    }

    pub fn note_off(&mut self) {
        self.held = false;
        if self.next.is_none() {
            self.let_go();
        }
    }

    fn let_go(&mut self) {
        for part in 0..2 {
            if let Some(panel) = self.panel_of(part) {
                let panel = &self.panels[panel];
                for (envelope, steps) in self.parts[part].envelopes.iter_mut().zip(&panel.steps) {
                    envelope.let_go(steps);
                }
            }
        }
    }

    /// Whether this note is played with the chip's grain.
    pub fn grainy(&self) -> bool {
        self.grainy
    }

    /// Whether the two sides differ.
    pub fn is_wide(&self) -> bool {
        self.sides[0] != self.sides[1]
    }

    /// How many samples a span has.
    pub fn span(&self) -> usize {
        if self.grainy {
            STEP
        } else {
            SPAN
        }
    }

    /// The next span: 0.2 ms, both sides.
    pub fn render(&mut self, c: &Controls) -> [Span; 2] {
        let mut c = *c;
        if let Some(velocity) = self.next {
            (c.hz, c.key) = self.last;
            let mut down = true;
            for part in &mut self.parts {
                down &= part.envelopes[0].damp(STEP as f32) && part.amp == 0.0;
            }
            if down {
                self.next = None;
                self.start(velocity);
                // The new pitch comes with the next span: this one is still silent.
                return [[0.0; SPAN]; 2];
            }
        }
        self.last = (c.hz, c.key);

        let fresh = std::mem::replace(&mut self.fresh, false);
        let glide = if fresh { 1.0 } else { self.glide };
        // At 1 a soft note is as much softer as General MIDI has it.
        let soft = kit::exp2(2.0 * self.vel_level * self.velocity.max(1e-3).log2());
        let shallow = 1.0 - self.vel_wave * (1.0 - self.velocity);
        self.touch[0] += (soft - self.touch[0]) * glide;
        self.touch[1] += (shallow - self.touch[1]) * glide;
        let depth = c.depth * self.touch[1];

        let n = self.span();
        let each = 1.0 / n as f32;
        let bend = self.vibrato.next(STEP as f32, self.grainy);
        let first = self.part(0, &c, bend, depth, None);
        let two = self.panel_of(1).is_some();
        let second = if two {
            let moved = match self.pitch_mod {
                1 => NOISE * (self.rng.next_u32() >> 31) as f32,
                2 => MOVED * first[0],
                _ => 0.0,
            };
            self.part(1, &c, bend, depth, Some(moved * c.mod_depth))
        } else {
            [0.0; SPAN]
        };

        let ring = if self.ring && two {
            c.mod_depth.min(1.0)
        } else {
            0.0
        };
        let heard = if self.first_silent && two { 0.0 } else { 1.0 };
        let place = 0.8 * if two { c.width } else { 0.0 };
        let sides = [(1.0 + place).sqrt(), (1.0 - place).sqrt()];
        let line = |now: &mut f32, to: f32| {
            let from = *now;
            *now = if (to - from).abs() < 1e-4 {
                to
            } else {
                from + (to - from) * glide
            };
            let from = if fresh { *now } else { from };
            (from, (*now - from) * each)
        };
        let ring = line(&mut self.ringing, ring);
        let heard = line(&mut self.first_heard, heard);
        let near = line(&mut self.sides[0], sides[0]);
        let far = line(&mut self.sides[1], sides[1]);
        let mut out = [[0.0; SPAN]; 2];
        let [left, right] = &mut out;
        for i in 0..SPAN {
            let at = |line: (f32, f32)| line.0 + line.1 * COUNT[i];
            let ring = at(ring);
            // The product of two lines at full level is a line at full level.
            let two = second[i] * (1.0 - ring + 2.0 * first[i] * ring);
            let one = first[i] * at(heard);
            left[i] = one * at(near) + two * at(far);
            right[i] = one * at(far) + two * at(near);
        }
        out
    }

    /// A line's next span. The second line has what moves its pitch besides, in semitones.
    fn part(&mut self, i: usize, c: &Controls, bend: f32, depth: f32, second: Option<f32>) -> Span {
        let Some(panel) = self.panel_of(i) else {
            return [0.0; SPAN];
        };
        let (panel, part) = (&self.panels[panel], &mut self.parts[i]);
        if part.is_silent() {
            return [0.0; SPAN];
        }
        let n = if self.grainy { STEP } else { SPAN };
        let each = 1.0 / n as f32;
        let away = match second {
            Some(_) => self.second_semi + 0.01 * c.second_cents,
            None => 0.0,
        };
        let key = c.key + away;
        let tone = panel.tone();
        let resonates = [tone.first, tone.second].contains(&waves::RESONANCE);
        let follow = Key {
            faster: steps::faster(panel.level_key, key),
            less: steps::less(panel.wave_key, key),
            least: if resonates { 56.0 } else { 0.0 },
            room: (steps::LAST_KEY - key).max(0.0),
        };
        for (envelope, steps) in part.envelopes.iter_mut().zip(&panel.steps) {
            // (While it is damped the level goes its own way.)
            if self.next.is_none() || !envelope.has_ended() {
                envelope.advance(steps, &follow, STEP as f32 / c.time);
            }
        }
        let [level, wave, pitch] = part.envelopes.map(|e| e.value);

        let highest = steps::LAST_KEY - c.key;
        let raised = (away + bend).min(highest) + pitch + second.unwrap_or(0.0);
        // Noise may throw it above all keys of the chip, and there the wave stands still.
        let hz = if c.key + raised < steps::KEYS {
            c.hz * kit::semitones(raised)
        } else {
            0.0
        };

        // The chip bends no further than that a flank takes four of its samples.
        let limit = (1024.0 - hz * (4.0 * 2048.0 / CHIP)).max(0.0);
        let deep = (wave * depth).min(1016.0);
        let from = part.deep;
        let slope = (deep - from) * each;
        part.deep = deep;
        let mut bends = Bend {
            pivot: [0.0; SPAN],
            turns: [0.0; SPAN],
        };
        for i in 0..SPAN {
            let deep = from + slope * COUNT[i];
            bends.pivot[i] = 1.0 - fast::min(deep, limit) * (1.0 / 1024.0);
            bends.turns[i] = fast::max(fast::min(deep + 8.0, limit) * (1.0 / 64.0), 1.0);
        }
        let step = hz * each * (STEP as f32 / CHIP);
        let mut out = part.line.render(tone, step, &bends, n, self.grainy);

        let amp = steps::amplitude(level) * self.touch[0];
        let from = part.amp;
        let slope = (amp - from) * each;
        part.amp = amp;
        for i in 0..SPAN {
            out[i] *= from + slope * COUNT[i];
        }
        out
    }
}
