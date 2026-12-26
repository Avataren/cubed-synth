//! What moves a voice: the LFO, the envelope and the voltages made of them.
//!
//! In the instrument a small computer renews the voltages of all voices every
//! 4.2 ms, in steps, and a resistor and a capacitor before the filter and the
//! amplifier round the steps off. Both are kept here: they are why its shortest attack
//! is a soft tick and not a click.

use super::super::kit::time_coef;
use super::{laws, FRAMES};

/// The sliders of a patch that the loop reads, and its switches.
#[derive(Clone, Copy, Default)]
pub struct Sliders {
    pub lfo_delay: f32,
    pub pwm_by_lfo: bool,
    pub filter_env: f32,
    pub env_down: bool,
    pub filter_lfo: f32,
    pub filter_key: f32,
    pub gated: bool,
    pub attack: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
}

/// The sliders in the units the loop works in.
#[derive(Clone, Copy, Default)]
pub struct Laws {
    /// Seconds to wait and to fade in.
    wait: f32,
    fade: f32,
    pwm_by_lfo: bool,
    env_steps: f32,
    lfo_steps: f32,
    key_steps: f32,
    gated: bool,
    /// What a turn adds in the attack, and what decay and release leave.
    rise: f32,
    decay: f32,
    release: f32,
    sustain: f32,
}

impl Laws {
    pub fn of(s: &Sliders) -> Laws {
        let sign = if s.env_down { -1.0 } else { 1.0 };
        Laws {
            wait: laws::attack_turns(s.lfo_delay) * laws::TURN,
            fade: laws::fade_in(s.lfo_delay),
            pwm_by_lfo: s.pwm_by_lfo,
            env_steps: sign * laws::envelope_depth(s.filter_env),
            lfo_steps: laws::cutoff_lfo_depth(s.filter_lfo),
            key_steps: laws::key_follow(s.filter_key),
            gated: s.gated,
            rise: 1.0 / laws::attack_turns(s.attack),
            decay: laws::decay_factor(s.decay),
            release: laws::decay_factor(s.release),
            sustain: s.sustain * (1.0 / laws::TOP),
        }
    }
}

/// What the player and the modulation inputs hold at the start of a segment.
#[derive(Clone, Copy)]
pub struct Hands {
    /// Semitones over middle C.
    pub key: f32,
    pub cutoff: f32,
    pub resonance: f32,
    pub pitch_lfo: f32,
    pub width: f32,
}

/// The voltages of a voice at the end of a segment.
#[derive(Clone, Copy, Default)]
pub struct Voltages {
    /// The filter's, in its steps.
    pub filter: f32,
    pub width: f32,
    pub amplifier: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage {
    Attack,
    Decay,
    Release,
}

pub struct Control {
    stage: Stage,
    level: f32,
    held: bool,
    /// Seconds since the key went down.
    age: f32,
    /// Seconds until the loop comes round.
    until: f32,
    segment: f32,
    /// What the loop has set last: the amplifier, the filter's movement in steps, the
    /// pulse's movement of 1, and the pitch in cents.
    amplifier: f32,
    moves: f32,
    breath: f32,
    pub cents: f32,
    pub now: Voltages,
    /// How far the capacitors come in a segment.
    filter_lag: f32,
    amplifier_lag: f32,
    width_lag: f32,
}

/// The LFO at `phase` of its turn: a triangle that starts at nothing and goes up.
pub fn triangle(phase: f32) -> f32 {
    let x = 4.0 * phase;
    if x < 1.0 {
        x
    } else if x < 3.0 {
        2.0 - x
    } else {
        x - 4.0
    }
}

impl Control {
    pub fn new(sample_rate: f32) -> Control {
        let segments = sample_rate / FRAMES as f32;
        Control {
            stage: Stage::Release,
            level: 0.0,
            held: false,
            age: 0.0,
            until: 0.0,
            segment: 1.0 / segments,
            amplifier: 0.0,
            moves: 0.0,
            breath: 0.0,
            cents: 0.0,
            now: Voltages::default(),
            // 10 kilohms and what is around them on 100 nanofarads, each (*Notes*, the
            // diagram of the voice board); the pulse's voltage is slower.
            filter_lag: time_coef(0.000_5, segments),
            amplifier_lag: time_coef(0.000_69, segments),
            width_lag: time_coef(0.003, segments),
        }
    }

    /// The key goes down. The envelope rises from where it is, and the loop starts here:
    /// in the instrument it may be up to 4.2 ms before it sees the key.
    pub fn press(&mut self) {
        self.stage = Stage::Attack;
        self.held = true;
        self.age = 0.0;
        self.until = 0.0;
    }

    pub fn let_go(&mut self) {
        self.stage = Stage::Release;
        self.held = false;
    }

    /// Puts the voltages where they stand before a key goes down, for a voice that has not
    /// been run for a while.
    pub fn settle(&mut self, hands: &Hands, laws: &Laws, phase: f32) {
        self.moves = laws.env_steps * self.level + laws.key_steps * hands.key;
        self.breath = 0.5 + 0.5 * triangle(phase);
        self.now = Voltages {
            filter: self.filter(hands),
            width: self.width(hands, laws),
            amplifier: 0.0,
        };
    }

    /// Whether the envelope and the amplifier behind it have come to their end.
    pub fn is_over(&self) -> bool {
        !self.held && self.amplifier <= 0.0 && self.now.amplifier <= 0.0
    }

    /// One turn of the loop: `lfo` is -1 to 1.
    fn turn(&mut self, hands: &Hands, laws: &Laws, lfo: f32) {
        match self.stage {
            Stage::Attack => {
                self.level += laws.rise;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => self.level = fall(self.level, laws.sustain, laws.decay),
            Stage::Release => self.level = fall(self.level, 0.0, laws.release),
        }
        self.amplifier = match laws.gated {
            true => self.held as u32 as f32,
            false => self.level,
        };
        // The wait is over all at once, then the LFO grows in a straight line.
        let past = self.age - laws.wait;
        let grown = if past < 0.0 {
            0.0
        } else if past >= laws.fade {
            1.0
        } else {
            past / laws.fade
        };
        let lfo = lfo * grown;
        self.moves =
            laws.env_steps * self.level + laws.lfo_steps * lfo + laws.key_steps * hands.key;
        self.cents = laws::pitch_lfo_depth(hands.pitch_lfo) * lfo;
    }

    fn filter(&self, hands: &Hands) -> f32 {
        let set = laws::PER_STEP * hands.cutoff;
        (set + self.moves).max(0.0).min(laws::FULL)
    }

    fn width(&self, hands: &Hands, laws: &Laws) -> f32 {
        let part = if laws.pwm_by_lfo { self.breath } else { 1.0 };
        laws::pulse_width(hands.width * part)
    }

    /// Goes on by a segment. `phase` is the LFO's.
    pub fn advance(&mut self, hands: &Hands, laws: &Laws, phase: f32) {
        // A turn is longer than a segment: one at most.
        if self.until <= 0.0 {
            self.until += laws::TURN;
            self.turn(hands, laws, triangle(phase));
            // The pulse's width breathes without the delay, and to one side only.
            self.breath = 0.5 + 0.5 * triangle(phase);
        }
        self.until -= self.segment;
        self.age += self.segment;
        let (filter, width) = (self.filter(hands), self.width(hands, laws));
        let now = &mut self.now;
        now.filter += self.filter_lag * (filter - now.filter);
        now.width += self.width_lag * (width - now.width);
        now.amplifier += self.amplifier_lag * (self.amplifier - now.amplifier);
        if now.amplifier < 1e-6 {
            now.amplifier = 0.0;
        }
    }

    pub fn reset(&mut self) {
        self.stage = Stage::Release;
        self.held = false;
        self.level = 0.0;
        self.amplifier = 0.0;
        self.now.amplifier = 0.0;
    }
}

/// One turn of decay or release towards `end`.
fn fall(level: f32, end: f32, factor: f32) -> f32 {
    if level > end {
        (end + (level - end) * factor - laws::DECAY_LOSS).max(end)
    } else {
        // The sustain was raised under a held key: the program goes there the same way.
        end - (end - level) * factor
    }
}
