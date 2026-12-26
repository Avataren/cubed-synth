//! An operator's envelope: up to full, down to a level, on down as long as the key is held, and
//! down to nothing after it. A fall is a straight line of decibels, a rise bends: fast at first.

use super::super::combine::log2;
use super::super::kit;
use super::laws::{Rate, ATTACK_FROM, AT_ONCE, ENDED, FLOOR, NEVER, RATES};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Attack,
    /// The first decay, down to the decay level.
    Decay,
    /// The second, as long as the key is held.
    Sustain,
    Release,
    Ended,
}

/// Where an envelope goes, and by which of the chip's rates.
#[derive(Clone, Copy)]
pub struct Way {
    pub attack: usize,
    pub decay: usize,
    pub sustain: usize,
    pub release: usize,
    /// Octaves below full.
    pub decay_level: f32,
}

#[derive(Clone, Copy)]
pub struct Envelope {
    /// Octaves below full.
    pub level: f32,
    pub stage: Stage,
}

impl Envelope {
    pub const IDLE: Envelope = Envelope {
        level: FLOOR,
        stage: Stage::Ended,
    };

    /// A key goes down. The chip begins every note 60 dB down; one that is still louder goes on
    /// from there, because a jump would click.
    pub fn start(&mut self, fresh: bool, way: &Way) {
        self.level = if fresh {
            ATTACK_FROM
        } else {
            self.level.min(ATTACK_FROM)
        };
        self.stage = Stage::Attack;
        if way.attack == AT_ONCE && fresh {
            self.level = 0.0;
            self.stage = Stage::Decay;
        }
    }

    pub fn release(&mut self) {
        if self.stage != Stage::Ended {
            self.stage = Stage::Release;
        }
    }

    /// `left` seconds go by. `reverb` is the rate that has taken over from the others.
    ///
    /// Once the key is up it never makes a fall faster: the manual says it has no effect on an
    /// operator whose release is slower, though in the study of the chip's die it simply takes
    /// the place of every other rate. While the key is held the sources differ and it is open
    /// which is right: the manual speaks of the release only, in the die it takes over as soon
    /// as the first operator has come down. Here it does what it does there.
    pub fn advance(&mut self, mut left: f32, way: &Way, reverb: Option<usize>) {
        // Every turn but the last ends a stage, and there are four.
        for _ in 0..4 {
            match self.stage {
                Stage::Attack => {
                    let Rate { rise, beyond, .. } = RATES[way.attack.min(NEVER)];
                    if way.attack >= AT_ONCE {
                        if way.attack == NEVER {
                            return;
                        }
                        self.level = 0.0;
                        self.stage = Stage::Decay;
                        continue;
                    }
                    let level = (self.level + beyond) * kit::exp2(-rise * left) - beyond;
                    if level > 0.0 {
                        self.level = level;
                        return;
                    }
                    left -= log2((self.level + beyond) / beyond) / rise;
                    left = left.max(0.0);
                    self.level = 0.0;
                    self.stage = Stage::Decay;
                }
                Stage::Decay => {
                    let fall = RATES[reverb.unwrap_or(way.decay).min(NEVER)].fall;
                    let level = self.level + fall * left;
                    if level < way.decay_level && level < ENDED {
                        self.level = level;
                        return;
                    }
                    if way.decay_level >= ENDED {
                        self.end();
                        return;
                    }
                    if fall > 0.0 {
                        left -= ((way.decay_level - self.level) / fall).max(0.0);
                    }
                    self.level = self.level.max(way.decay_level);
                    self.stage = Stage::Sustain;
                }
                Stage::Sustain | Stage::Release => {
                    let rate = if self.stage == Stage::Release {
                        reverb.map_or(way.release, |r| r.min(way.release))
                    } else {
                        reverb.unwrap_or(way.sustain)
                    };
                    self.level += RATES[rate.min(NEVER)].fall * left;
                    if self.level >= ENDED {
                        self.end();
                    }
                    return;
                }
                Stage::Ended => return,
            }
        }
    }

    fn end(&mut self) {
        self.level = FLOOR;
        self.stage = Stage::Ended;
    }
}
