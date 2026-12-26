//! The instrument's own way to play: a pattern of up to sixteen steps that goes round.
//!
//! A step is a pitch and what is done with it. A plain note is up for three and a half of the six
//! pulses its step has, then the gate falls. After a step that slides, and into a tie, it stays up:
//! the envelopes are not started again and the pitch goes over within some 60 ms. (Roland's service
//! notes and Robin Whittle's description of the sequencer.)

/// The most steps of a pattern.
pub const STEPS: usize = 16;

/// What a step does, in the order of the `step` parameters' options.
pub const REST: u8 = 0;
pub const ACCENT: u8 = 2;
pub const SLIDE: u8 = 3;
pub const ACCENT_SLIDE: u8 = 4;
pub const TIE: u8 = 5;

/// Three and a half pulses of six.
const GATE: f64 = 3.5 / 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// A note, in semitones from the key: with a new start, or tied to the one before.
    Note {
        semitones: f32,
        accented: bool,
        tied: bool,
    },
    /// The gate falls.
    Off,
}

pub struct Pattern {
    /// Semitones and what is done, for each step.
    pub notes: [f32; STEPS],
    pub kinds: [u8; STEPS],
    pub steps: usize,
    /// How far every second step is behind, in parts of a step.
    pub swing: f64,
    /// The step that sounds, and how much of a step has passed since it should have begun.
    now: usize,
    at: f64,
    /// The gate stays up until the next step begins, and the note slides into the next one,
    /// however many ties are between them.
    held: bool,
    slides: bool,
    /// The gate is up.
    up: bool,
    /// The step's beginning has not been told yet.
    due: bool,
}

impl Pattern {
    pub fn new() -> Pattern {
        Pattern {
            notes: [0.0; STEPS],
            kinds: [1; STEPS],
            steps: STEPS,
            swing: 0.0,
            now: 0,
            at: 0.0,
            held: false,
            slides: false,
            up: false,
            due: false,
        }
    }

    /// From the first step.
    pub fn start(&mut self) {
        (self.now, self.at) = (0, 0.0);
        (self.held, self.up, self.due) = (false, false, true);
    }

    pub fn stop(&mut self) {
        (self.up, self.due) = (false, false);
    }

    fn kind(&self, step: usize) -> u8 {
        self.kinds[step % self.steps.clamp(1, STEPS)]
    }

    /// How long this step is: with swing the first of a pair is longer.
    fn length(&self) -> f64 {
        if self.now.is_multiple_of(2) {
            1.0 + self.swing
        } else {
            1.0 - self.swing
        }
    }

    /// What comes next, and in how many steps' time.
    fn next(&self) -> f64 {
        if self.due {
            0.0
        } else if self.up && !self.held {
            GATE - self.at
        } else {
            self.length() - self.at
        }
    }

    /// The frames until something happens, at `rate` steps a frame.
    pub fn wait(&self, rate: f64) -> usize {
        // (Less a trace, so that how a block is cut does not show in the rounding.)
        let frames = (self.next() / rate - 1e-6).ceil();
        frames.clamp(0.0, 1e9) as usize
    }

    /// `frames` pass, no more than [`Pattern::wait`] said.
    pub fn pass(&mut self, frames: usize, rate: f64) {
        self.at += frames as f64 * rate;
    }

    /// What happens now, if it is time.
    pub fn event(&mut self) -> Option<Event> {
        if self.next() > 1e-9 {
            return None;
        }
        if !self.due {
            if self.up && !self.held {
                self.up = false;
                return Some(Event::Off);
            }
            self.at = (self.at - self.length()).max(0.0);
            self.now = (self.now + 1) % self.steps.clamp(1, STEPS);
        }
        self.due = false;
        let kind = self.kind(self.now);
        let next_ties = self.kind(self.now + 1) == TIE;
        let tied = self.up;
        if kind != TIE {
            self.slides = kind == SLIDE || kind == ACCENT_SLIDE;
        }
        self.held = kind != REST && (next_ties || self.slides);
        match kind {
            REST => {
                (self.held, self.up) = (false, false);
                tied.then_some(Event::Off)
            }
            // (A tie with nothing before it is a rest.)
            TIE if !tied => {
                self.held = false;
                None
            }
            TIE => None,
            _ => {
                self.up = true;
                Some(Event::Note {
                    semitones: self.notes[self.now],
                    accented: kind == ACCENT || kind == ACCENT_SLIDE,
                    tied,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The events of `steps` steps of 100 frames, with their frames.
    fn play(pattern: &mut Pattern, steps: usize) -> Vec<(usize, Event)> {
        let (mut out, mut at) = (Vec::new(), 0);
        pattern.start();
        while at < steps * 100 {
            while pattern.wait(0.01) == 0 {
                if let Some(event) = pattern.event() {
                    out.push((at, event));
                }
            }
            let n = pattern.wait(0.01);
            pattern.pass(n, 0.01);
            at += n;
        }
        out
    }

    fn note(semitones: f32, accented: bool, tied: bool) -> Event {
        Event::Note {
            semitones,
            accented,
            tied,
        }
    }

    #[test]
    fn notes_rests_slides_and_ties() {
        let mut p = Pattern::new();
        p.steps = 6;
        p.kinds[..6].copy_from_slice(&[1, SLIDE, ACCENT, REST, 1, TIE]);
        p.notes[..6].copy_from_slice(&[0.0, 12.0, 3.0, 0.0, 5.0, 0.0]);
        let events = play(&mut p, 7);
        let wanted = [
            (0, note(0.0, false, false)),
            (59, Event::Off),
            (100, note(12.0, false, false)),
            (200, note(3.0, true, true)),
            (259, Event::Off),
            (400, note(5.0, false, false)),
            (559, Event::Off),
            (600, note(0.0, false, false)),
            (659, Event::Off),
        ];
        assert_eq!(events, wanted);
        // A slide goes on through a tie, as the flag is the note's and not the step's.
        (p.steps, p.kinds[1]) = (3, TIE);
        p.kinds[0] = SLIDE;
        let ends = |(at, e): &(usize, Event)| (*e == Event::Off).then_some(*at);
        assert_eq!(
            play(&mut p, 5).iter().filter_map(ends).collect::<Vec<_>>(),
            [259]
        );
    }

    #[test]
    fn swing_moves_every_second_step_and_keeps_the_bar() {
        let mut p = Pattern::new();
        (p.steps, p.swing) = (2, 0.25);
        let on: Vec<usize> = play(&mut p, 4)
            .into_iter()
            .filter(|(_, e)| *e != Event::Off)
            .map(|(at, _)| at)
            .collect();
        assert_eq!(on, [0, 125, 200, 325]);
    }

    #[test]
    fn a_pattern_of_rests_or_ties_waits() {
        for kind in [REST, TIE] {
            let mut p = Pattern::new();
            p.kinds = [kind; STEPS];
            assert_eq!(play(&mut p, 40), []);
        }
    }
}
