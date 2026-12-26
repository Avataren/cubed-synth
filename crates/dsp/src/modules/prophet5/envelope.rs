//! An envelope as the instrument's chip makes it: a capacitor that is charged towards more
//! than it may reach, turned back at the peak, and let down to a level and then to nothing.

use super::circuit::{envelope_seconds, ATTACK_TO, PEAK};

/// What the panel says of an envelope: three times and a level, as knobs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stages {
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
}

/// The older revisions had chips whose envelopes are nearly straight lines: a stage aims so
/// much further than it goes, as a part of its way. (What is said of them is "very flat,
/// almost linear"; the number is a guess.)
const FLAT: f64 = 1.5;

/// How far a stage gets in a frame.
#[derive(Clone, Copy, Debug, Default)]
struct Pace {
    towards: f64,
    /// It is over when it has passed this.
    until: f64,
    part: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Attack,
    Decay,
    Release,
    Done,
}

/// The state of one, in volts. (In `f64`: the slowest move by less than an `f32` can hold.)
#[derive(Clone, Copy, Debug)]
pub struct Envelope {
    level: f64,
    stage: Stage,
    /// The attack's, the decay's and the release's.
    paces: [Pace; 3],
    sustain: f64,
    /// Where the stage under way began, for the straight ones.
    from: f64,
    flat: bool,
}

/// `1 - exp(-1 / frames)` without the loss of a difference.
fn part(seconds: f32, rate: f32) -> f64 {
    let x = 1.0 / (seconds as f64 * rate as f64).max(1.0);
    x / (1.0 + x * (0.5 + x * (1.0 / 12.0)))
}

impl Envelope {
    pub const IDLE: Envelope = Envelope {
        level: 0.0,
        stage: Stage::Done,
        paces: [Pace {
            towards: 0.0,
            until: 0.0,
            part: 0.0,
        }; 3],
        sustain: 0.0,
        from: 0.0,
        flat: false,
    };

    pub fn note_on(&mut self) {
        self.stage = Stage::Attack;
        self.from = self.level;
    }

    pub fn note_off(&mut self) {
        if self.stage != Stage::Done {
            self.stage = Stage::Release;
            self.from = self.level;
        }
    }

    pub fn is_done(&self) -> bool {
        self.stage == Stage::Done
    }

    /// Takes the panel's settings. `slower` is what this voice's chip makes of a time and
    /// `flat` the older revisions' curves.
    pub fn set(&mut self, stages: &Stages, slower: f32, flat: bool, rate: f32) {
        let peak = PEAK as f64;
        let time = |knob: f32| envelope_seconds(knob) * slower;
        self.sustain = (stages.sustain as f64 * 0.5).min(peak);
        self.flat = flat;
        let bent = |towards, until, knob| Pace {
            towards,
            until,
            part: part(time(knob), rate),
        };
        // A straight one is over when a bent one is at 98 % of its way.
        let straight = |from: f64, until: f64, knob, lasts: f64| Pace {
            towards: until + (until - from) * FLAT,
            until,
            part: part(time(knob) * (lasts / (1.0 + 1.0 / FLAT).ln()) as f32, rate),
        };
        self.paces = if flat {
            [
                straight(0.0, peak, stages.attack, 1.47),
                straight(peak, self.sustain, stages.decay, 3.0),
                straight(self.from.max(0.5), 0.0, stages.release, 3.0),
            ]
        } else {
            [
                bent(ATTACK_TO as f64, peak, stages.attack),
                bent(self.sustain, self.sustain, stages.decay),
                bent(0.0, 0.0, stages.release),
            ]
        };
    }

    /// The next frame's level, in volts.
    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        let pace = match self.stage {
            Stage::Attack => &self.paces[0],
            Stage::Decay => &self.paces[1],
            Stage::Release => &self.paces[2],
            Stage::Done => return 0.0,
        };
        let next = self.level + (pace.towards - self.level) * pace.part;
        match self.stage {
            Stage::Attack if next >= pace.until => {
                self.level = pace.until;
                self.from = self.level;
                self.stage = Stage::Decay;
            }
            // The straight ones would go on past where they end.
            Stage::Decay if self.flat => {
                let falls = pace.towards <= pace.until;
                let over = if falls {
                    next <= pace.until
                } else {
                    next >= pace.until
                };
                self.level = if over { pace.until } else { next };
            }
            // (A decay to nothing is as good as over there: the volume closed at 0.4 V.)
            Stage::Release | Stage::Decay if next < 0.02 && pace.until < 0.02 => {
                self.level = 0.0;
                self.stage = Stage::Done;
            }
            _ => self.level = next,
        }
        self.level as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn run(stages: Stages, flat: bool, held: f32, seconds: f32) -> Vec<f32> {
        let mut e = Envelope::IDLE;
        e.note_on();
        let mut out = Vec::new();
        for i in 0..(seconds * RATE) as usize {
            if i % 16 == 0 {
                e.set(&stages, 1.0, flat, RATE);
            }
            if i == (held * RATE) as usize {
                e.note_off();
            }
            out.push(e.next());
        }
        out
    }

    #[test]
    fn the_stages_take_the_times_of_the_chip() {
        let stages = Stages {
            attack: 5.0,
            decay: 6.0,
            sustain: 5.0,
            release: 5.0,
        };
        let out = run(stages, false, 3.0, 5.0);
        let peak = out.iter().position(|v| *v == PEAK).expect("a peak") as f32 / RATE;
        let want = envelope_seconds(5.0) * (6.5f32 / 1.5).ln();
        assert!((peak / want - 1.0).abs() < 0.01, "{peak} s, not {want}");
        // One time constant into the decay 63 % of the way to the sustain is behind it.
        let at = |s: f32| out[(s * RATE) as usize];
        let way = (PEAK - at(peak + envelope_seconds(6.0))) / 2.5;
        assert!((way - 0.632).abs() < 0.005, "{way}");
        let left = at(3.0 + envelope_seconds(5.0)) / at(2.999);
        assert!((left - 0.368).abs() < 0.005, "{left}");
        assert_eq!(*out.last().unwrap(), 0.0);
    }

    #[test]
    fn the_slowest_stage_moves_at_all_rates() {
        for rate in [44_100.0, 96_000.0, 192_000.0] {
            let mut e = Envelope::IDLE;
            e.note_on();
            let stages = Stages {
                attack: 10.6,
                ..Stages::default()
            };
            e.set(&stages, 1.0, false, rate);
            let n = (10.0 * rate) as usize;
            let level = (0..n).map(|_| e.next()).last().unwrap();
            let want = 6.5 * (1.0 - (-10.0 / envelope_seconds(10.6)).exp());
            assert!((level / want - 1.0).abs() < 0.01, "{level} not {want}");
        }
    }

    #[test]
    fn the_older_curves_are_straighter_and_stop_where_they_should() {
        let stages = Stages {
            attack: 5.0,
            decay: 5.0,
            sustain: 4.0,
            release: 5.0,
        };
        let out = run(stages, true, 2.0, 4.0);
        let peak = out.iter().position(|v| *v == PEAK).expect("a peak");
        // Half way through the attack it is near half way up; the bent one is at 63 %.
        let half = out[peak / 2] / PEAK;
        assert!((0.5..0.59).contains(&half), "{half}");
        assert!((out[(1.99 * RATE) as usize] - 2.0).abs() < 1e-3);
        assert_eq!(*out.last().unwrap(), 0.0);
        let climbs = out[..peak].windows(2).all(|w| w[1] > w[0]);
        assert!(climbs, "an attack only rises");
    }

    #[test]
    fn a_key_struck_again_goes_on_from_where_the_level_is() {
        let stages = Stages {
            attack: 5.0,
            decay: 5.0,
            sustain: 8.0,
            release: 6.0,
        };
        let mut e = Envelope::IDLE;
        e.set(&stages, 1.0, false, RATE);
        e.note_on();
        let _ = (0..48_000).map(|_| e.next()).last();
        e.note_off();
        let low = (0..9_600).map(|_| e.next()).last().unwrap();
        e.note_on();
        let next = e.next();
        assert!((next - low).abs() < 0.01 && !e.is_done(), "{low} {next}");
    }
}
