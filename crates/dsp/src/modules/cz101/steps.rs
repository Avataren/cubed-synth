//! The instrument's numbers, and the envelopes that are made of them.
//!
//! The panel counts everything from 0 to 99. The chip has rates and levels of seven bits, and an
//! envelope is a straight line in its own unit from where it is to the next level: decibels for
//! the level, the depth for the wave, semitones for the pitch. What follows is from the format of
//! a tone's dump, the arithmetic of the chip as MAME has it (Devin Acker) and the firmware's
//! listing (ajxs, casio_cz101_rom_disassembly), read for its facts. How many decibels a step of the
//! level is, is measured ([`amplitude`]).

use crate::modules::kit;

/// Samples of the chip a second: its clock of 4.48 MHz, 112 to a sample.
pub const CHIP: f32 = 40_000.0;
/// Samples of the chip between two looks at the envelopes and the pitch. The chip draws its noise
/// as often. (Its program takes about as long to answer when an envelope arrives.)
pub const STEP: usize = 8;

/// The chip's number of the key that is struck: its A at 442 Hz is 62.
pub const FIRST_KEY: f32 = 7.0;
/// No line plays higher than this key of the chip.
pub const LAST_KEY: f32 = 113.0;
/// The chip counts so many.
pub const KEYS: f32 = 128.0;

/// What an envelope moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Moves {
    /// The level, 0 to 508: 48 steps are twice the amplitude, a number of the panel is 0.5 dB.
    Level,
    /// The depth of the wave, 0 to 1016.
    Wave,
    /// The pitch, in semitones.
    Pitch,
}

impl Moves {
    /// The seven bits of a rate of the panel.
    fn rate(self, panel: u8) -> u8 {
        let r = panel.min(99) as u32;
        (match self {
            Moves::Level => 119 * r / 99,
            Moves::Wave => 119 * r / 99 + 8,
            Moves::Pitch => 127 * r / 99,
        }) as u8
    }

    /// How far a rate goes in a sample of the chip.
    fn speed(self, rate: u8) -> f32 {
        let raw = ((8 | (rate & 7)) as u32) << (rate >> 3);
        raw as f32
            * match self {
                Moves::Level | Moves::Wave => 1.0 / 65_536.0,
                Moves::Pitch => 1.0 / 1_048_576.0,
            }
    }

    /// Where a level of the panel is.
    fn level(self, panel: u8) -> f32 {
        let l = panel.min(99) as u32;
        match self {
            Moves::Level if l == 0 => 0.0,
            Moves::Level => (4 * (l + 28)) as f32,
            Moves::Wave => (8 * (127 * l / 99)) as f32,
            // A sixteenth of a semitone each at first, and two semitones each from 64 on.
            Moves::Pitch if l < 64 => l as f32 / 16.0,
            Moves::Pitch => (2 * (l - 60)) as f32,
        }
    }
}

/// An envelope as the panel has it.
#[derive(Clone, Copy, Debug)]
pub struct Steps {
    pub rates: [u8; 8],
    pub levels: [u8; 8],
    /// The step whose level is held while the key is down, from 1; 0 for none.
    pub sustain: u8,
    /// The last step, from 1. It goes to nothing.
    pub end: u8,
}

/// What the key and the wave change about an envelope.
#[derive(Clone, Copy, Debug, Default)]
pub struct Key {
    /// Added to the rates of the level.
    pub faster: u8,
    /// Taken from the levels of the wave.
    pub less: f32,
    /// The least level of the wave: a resonance goes once through its cosine there.
    pub least: f32,
    /// The highest the pitch may be raised, in semitones.
    pub room: f32,
}

/// Where an envelope is.
#[derive(Clone, Copy, Debug)]
pub struct Envelope {
    moves: Moves,
    pub value: f32,
    step: u8,
    state: State,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Moving,
    /// At the level it holds until the key is up.
    Held,
    /// After the last step.
    Ended,
}

impl Envelope {
    pub fn new(moves: Moves) -> Envelope {
        Envelope {
            moves,
            value: 0.0,
            step: 0,
            state: State::Ended,
        }
    }

    pub fn start(&mut self) {
        self.value = 0.0;
        self.step = 0;
        self.state = State::Moving;
    }

    pub fn has_ended(&self) -> bool {
        self.state == State::Ended
    }

    /// The key is up: on from the level that is held, or from anywhere else to the last step at
    /// once, however far the envelope has come.
    pub fn let_go(&mut self, steps: &Steps) {
        match self.state {
            State::Held => self.step += 1,
            State::Moving => self.step = self.step.max(steps.end.max(1) - 1),
            State::Ended => return,
        }
        self.state = State::Moving;
    }

    /// Falls to nothing as fast as the instrument damps a voice that is wanted for another note.
    /// True when it is there.
    pub fn damp(&mut self, samples: f32) -> bool {
        const FAST: u8 = 0x6b;
        self.state = State::Ended;
        self.value = (self.value - self.moves.speed(FAST) * samples).max(0.0);
        self.value == 0.0
    }

    /// Moves on by `samples` of the chip.
    pub fn advance(&mut self, steps: &Steps, key: &Key, samples: f32) {
        let last = steps.end.clamp(1, 8) - 1;
        let step = self.step.min(last);
        let target = if step == last || self.state == State::Ended {
            0.0
        } else {
            self.moves.level(steps.levels[step as usize])
        };
        let target = match self.moves {
            Moves::Level => target,
            Moves::Wave => (target - key.less).max(key.least),
            Moves::Pitch => target.min(key.room),
        };
        if self.state != State::Moving {
            // A level that is turned while it is held.
            let way = target - self.value;
            self.value = if way.abs() < 1e-3 {
                target
            } else {
                self.value + way * (1.0 - kit::exp2(-360.0 / CHIP * samples))
            };
            return;
        }
        let mut rate = self.moves.rate(steps.rates[step as usize]);
        if self.moves == Moves::Level {
            rate = (rate + key.faster).min(127);
            if step == last {
                rate = rate.min(0x66);
            }
        }
        let far = self.moves.speed(rate) * samples;
        if (target - self.value).abs() > far {
            self.value += far.copysign(target - self.value);
            return;
        }
        self.value = target;
        if step == last {
            self.state = State::Ended;
        } else if step + 1 == steps.sustain {
            self.state = State::Held;
        } else {
            self.step = step + 1;
        }
    }
}

/// The amplitude at a level of the chip, up to 0.96 at the panel's 99.
///
/// An eighth of a decibel a step, 48 for twice the amplitude, is what recordings of a CZ-1 have
/// (Michael Rickard's, on kasploosh.com): at the chip's rate 38 the level falls 17.19 dB a second,
/// the mean of 43 partials with 0.02 between them, which is 47.9 steps, and at rate 60, the one of
/// a tone that is initialized, 118.0. (MAME has 39 steps for it, without a source.) They fall
/// faster at the end, by 0.3 dB at -40 and 1.1 at -53, as if half a step of an eleven-bit number
/// were cut off: that is what is taken away here. The chip goes from its last step, at -68 dB, to
/// nothing at once; here the last sixteen lead there.
#[inline(always)]
pub fn amplitude(level: f32) -> f32 {
    let loud = kit::exp2((level - 511.0) * (1.0 / 48.0)) - 1.0 / 4096.0;
    loud * (level * (1.0 / 16.0)).min(1.0)
}

/// The key follow's curve over the 61 keys, 0 to 127, for a key of the chip: with the octaves,
/// half of it in the last.
fn key_curve(key: f32) -> u32 {
    let up = (key - 29.0).max(0.0).min(60.0);
    (127.0 / 31.0 * (kit::exp2(up.round() / 12.0) - 1.0) + 0.5) as u32
}

/// What key follow 0 to 9 adds to the level's rates.
pub fn faster(follow: u8, key: f32) -> u8 {
    const DEPTH: [u32; 10] = [0x00, 0x08, 0x11, 0x1a, 0x24, 0x2f, 0x3a, 0x45, 0x52, 0x5f];
    ((key_curve(key) * DEPTH[follow.min(9) as usize]) >> 8) as u8
}

/// What key follow 0 to 9 takes from the wave's levels.
pub fn less(follow: u8, key: f32) -> f32 {
    const DEPTH: [u32; 10] = [0x00, 0x1f, 0x2c, 0x39, 0x46, 0x53, 0x60, 0x6e, 0x92, 0xff];
    (8 * ((key_curve(key) * DEPTH[follow.min(9) as usize]) >> 8)) as f32
}

// ----- the vibrato --------------------------------------------------------------------------

pub const VIBRATOS: &[&str] = &["Triangle", "Saw up", "Saw down", "Square"];

/// Samples of the chip between two steps of the vibrato: 122 a second.
const TICK: f32 = 0.008_19 * CHIP;

/// The instrument's slow oscillator, that moves the pitch of both lines.
#[derive(Clone, Copy, Debug)]
pub struct Vibrato {
    pub wave: usize,
    pub delay: u8,
    pub rate: u8,
    pub depth: u8,
    /// Ticks since the note began.
    ticks: f32,
}

impl Vibrato {
    pub fn new() -> Vibrato {
        Vibrato {
            wave: 0,
            delay: 0,
            rate: 50,
            depth: 0,
            ticks: 0.0,
        }
    }

    pub fn start(&mut self) {
        self.ticks = 0.0;
    }

    /// What it adds to the pitch now, in semitones. With `grain` it moves 122 times a second as
    /// in the instrument, else in one line.
    pub fn next(&mut self, samples: f32, grain: bool) -> f32 {
        let ticks = if grain {
            self.ticks as u32 as f32
        } else {
            self.ticks
        };
        self.ticks += samples / TICK;
        let since = ticks - word(self.delay) as f32;
        if self.depth == 0 || since <= 0.0 {
            return 0.0;
        }
        // Each half of the wave begins anew, however far the last tick of the one before went.
        let speed = 32 * word(self.rate + 1);
        let half = 32_768u32.div_ceil(speed) as f32;
        let at = since / half;
        let whole = at as u32;
        let (down, at) = (whole & 1 == 1, at - whole as f32);
        let depth = if self.depth >= 99 {
            0x300
        } else {
            word(self.depth + 1)
        };
        let up = match (self.wave, down) {
            (0, false) => 1.0 - (2.0 * at - 1.0).abs(),
            (0, true) => (2.0 * at - 1.0).abs() - 1.0,
            (1, false) => at,
            (1, true) => at - 1.0,
            (2, false) => 1.0 - at,
            (2, true) => -at,
            (_, down) => down as u8 as f32,
        };
        up * depth as f32 * (4.0 / 256.0)
    }
}

/// What the panel's 0 to 100 are for the vibrato: one each up to 32, then in steps that double
/// with every sixteen.
fn word(panel: u8) -> u32 {
    let v = panel.min(100) as u32;
    if v < 16 {
        return v;
    }
    let double = (v >> 4) - 1;
    ((16 | (v & 15)) << double) | ((1 << double) - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The figures are those of the 260 factory tones, where the number of the panel is written
    /// beside the one that the instrument works with.
    #[test]
    fn the_vibratos_numbers_are_the_instruments() {
        for (panel, is) in [
            (0, 0),
            (31, 31),
            (33, 35),
            (50, 75),
            (62, 0x7b),
            (92, 0x1cf),
        ] {
            assert_eq!(word(panel), is, "delay {panel}");
        }
        for (panel, is) in [
            (0, 0x20),
            (31, 0x420),
            (50, 0x9e0),
            (64, 0x11e0),
            (99, 0x53e0),
        ] {
            assert_eq!(32 * word(panel + 1), is, "rate {panel}");
        }
        for (panel, is) in [(0, 1), (27, 0x1c), (39, 0x31), (56, 0x67), (80, 0x11f)] {
            assert_eq!(word(panel + 1), is, "depth {panel}");
        }
    }

    #[test]
    fn an_envelope_takes_as_long_as_the_chip() {
        // From nothing to full at the panel's rates: levels are 262 144 each, and the rate is
        // what is added at 40 kHz.
        for (panel, rate) in [(99u8, 15u32 << 14), (50, 12 << 7), (10, 12 << 1)] {
            let steps = Steps {
                rates: [panel; 8],
                levels: [99; 8],
                sustain: 1,
                end: 2,
            };
            let mut envelope = Envelope::new(Moves::Level);
            envelope.start();
            let mut samples = 0;
            while envelope.state == State::Moving {
                envelope.advance(&steps, &Key::default(), STEP as f32);
                samples += STEP;
            }
            let should = (127u32 * 262_144).div_ceil(rate) as f64;
            let off = (samples as f64 - should).abs();
            assert!(
                off <= STEP as f64 + 0.002 * should,
                "{panel}: {samples} {should}"
            );
        }
    }

    #[test]
    fn a_key_that_comes_up_early_ends_the_envelope() {
        let steps = Steps {
            rates: [50; 8],
            levels: [90, 40, 70, 30, 0, 0, 0, 0],
            sustain: 3,
            end: 5,
        };
        let key = Key::default();
        // Held at the third level: the fourth comes next.
        let mut held = Envelope::new(Moves::Wave);
        held.start();
        while held.state != State::Held {
            held.advance(&steps, &key, 8.0);
        }
        assert_eq!((held.step, held.value), (2, 8.0 * 89.0));
        held.let_go(&steps);
        assert_eq!(held.step, 3);
        // Still on its way: nothing but the end comes next.
        let mut early = Envelope::new(Moves::Wave);
        early.start();
        early.advance(&steps, &key, 8.0);
        early.let_go(&steps);
        assert_eq!(early.step, 4);
        while !early.has_ended() {
            early.advance(&steps, &key, 8.0);
        }
        assert_eq!(early.value, 0.0);
    }

    #[test]
    fn the_key_follow_bends_as_measured() {
        // The curve at its ends and in the middle of the keyboard.
        assert_eq!([29.0, 41.0, 53.0, 89.0].map(key_curve), [0, 4, 12, 127]);
        assert_eq!(faster(9, 89.0), ((127 * 0x5f) >> 8) as u8);
        assert_eq!(less(9, 200.0), 8.0 * 126.0);
    }
}
