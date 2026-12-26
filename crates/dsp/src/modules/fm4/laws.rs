//! What the numbers of a TX81Z's voice mean: levels, keys, velocities, rates, detuning and the
//! LFO's settings, in this node's units.
//!
//! The laws are facts about the instrument; no code and no table is taken from where they were
//! read. What that was:
//!
//! - the owner's manual, for what the numbers mean and for the waves;
//! - ymfm (Aaron Giles, BSD-3-Clause) and nukeykt's study of the YM2414's die (YM2414-LLE), for
//!   the wave shapes, the depth of the modulation, the envelope's rates and steps, the noise;
//! - the instrument's own program, in the disassembly by raybellis (github.com/raybellis/TX81Z),
//!   for how it turns a voice's settings into the chip's. That is written here as formulas of our
//!   own, which keep within half a decibel of it;
//! - two recordings of a real TX81Z that cesaref made for a talk at ADC 2024
//!   (github.com/cesaref/TX81Z), to measure this against, and for what its output does to the
//!   treble (`converter.rs`).
//!
//! Loudness is counted downwards here, in octaves of amplitude below full (6.02 dB each). The
//! chip has 16 of them.

use super::super::combine::log2;
use super::super::kit;

/// The chip's samples a second: its crystal divided by 64.
pub const CHIP_RATE: f64 = 3_579_545.0 / 64.0;
/// How long a segment takes.
pub const SEGMENT_SECONDS: f32 = (super::voice::SEGMENT as f64 / CHIP_RATE) as f32;
/// The bottom of an envelope.
pub const FLOOR: f32 = 16.0;
/// An envelope that has come down this far has ended (90 dB).
pub const ENDED: f32 = 15.0;
/// Where an attack begins (60 dB).
pub const ATTACK_FROM: f32 = 10.0;
/// How far OP 1's envelope has to fall for the reverb rate to take over (18 dB).
pub const REVERB_FROM: f32 = 3.0;

// ---------------------------------------------------------------------------
// Levels

/// A level of 0 to 99 as octaves below full: 0.75 dB a step from 20 up, faster below.
pub fn level(level: f32) -> f32 {
    const LOW: [f32; 21] = [
        0.0, 5.0, 9.0, 13.0, 17.0, 20.0, 23.0, 25.0, 27.0, 29.0, 31.0, 33.0, 35.0, 37.0, 39.0,
        41.0, 42.0, 43.0, 45.0, 46.0, 48.0,
    ];
    let steps = if level >= 20.0 {
        28.0 + level
    } else {
        let level = level.max(0.0);
        let i = level as usize;
        LOW[i] + (level - i as f32) * (LOW[i + 1] - LOW[i])
    };
    (127.0 - steps) * 0.125
}

/// What the instrument takes from the carriers of each algorithm, so that several are not much
/// louder than one: 0, 6, 9.75 and 12 dB.
pub fn for_carriers(algorithm: usize) -> f32 {
    match algorithm {
        0..=3 => 0.0,
        4 => 1.0,
        5 | 6 => 1.625,
        _ => 2.0,
    }
}

/// What an operator loses by the key and how hard it is struck, in octaves: both are whole
/// steps of 0.375 dB in the instrument and their sum goes to the chip in steps of 0.75 dB.
pub fn by_the_key(scaling: f32, note: f32, sense: f32, velocity: f32) -> f32 {
    let steps = up_the_keys(scaling, note) + for_velocity(sense, velocity);
    (steps * 0.5).trunc() * 0.125
}

/// The steps an operator loses up the keyboard at a level scaling of 0 to 99. It goes by
/// groups of three keys from C1 on, by little at first and then twice as much for every octave.
fn up_the_keys(scaling: f32, note: f32) -> f32 {
    if scaling <= 0.0 {
        return 0.0;
    }
    let group = ((note - 23.99) * (1.0 / 3.0)).max(0.0).min(28.0).trunc();
    let curve = if group <= 8.0 {
        group
    } else {
        (2.09 * kit::exp2(0.25 * group) + 0.1).min(255.0).trunc()
    };
    ((scaling * (165.0 / 64.0) + 0.001).trunc() * curve * (1.0 / 256.0)).trunc()
}

/// The steps an operator loses to a velocity of 0 to 1 at a sensitivity of 0 to 7. Every one
/// but 0 takes something even from the hardest key.
fn for_velocity(sense: f32, velocity: f32) -> f32 {
    if sense <= 0.0 {
        return 0.0;
    }
    // Within two steps, times an eighth of the sensitivity, of the instrument's own curve.
    let v = velocity.max(1.0 / 127.0).min(1.0);
    let softer = (216.3 - 288.4 * v.sqrt() + 72.1 * v).trunc();
    let always = if sense < 1.0 {
        13.0 * sense
    } else {
        15.0 - 2.0 * sense
    };
    always + (softer.max(0.0) * sense * 0.125).trunc()
}

// ---------------------------------------------------------------------------
// Rates

/// How fast an envelope goes at one of the chip's 64 rates.
#[derive(Clone, Copy)]
pub struct Rate {
    /// Falling: octaves a second.
    pub fall: f32,
    /// Rising: how often a second what is missing halves, and how far beyond the top it
    /// heads, which is why it gets there.
    pub rise: f32,
    pub beyond: f32,
}

/// The rate of a stage that never moves: one past the chip's own.
pub const NEVER: usize = 64;
/// At this one an attack is over as it begins.
pub const AT_ONCE: usize = 63;

/// The envelope moves every third sample, and by more at high rates. A fall adds to the level;
/// a rise takes a share of it, in up to three goes.
pub static RATES: [Rate; 65] = {
    let clock = CHIP_RATE / 3.0;
    let mut rates = [Rate {
        fall: 0.0,
        rise: 0.0,
        beyond: 1.0,
    }; 65];
    let mut r = 1;
    while r < 64 {
        // In steps of a 256th of an octave a clock: 1, 1.25, 1.5, 1.75, 2, 2.5 ..., 32 at most.
        let mut steps = (4 + r % 4) as f64 / 4.0;
        let mut double = r / 4;
        while double < 10 {
            steps *= 0.5;
            double += 1;
        }
        while double > 10 {
            steps *= 2.0;
            double -= 1;
        }
        if steps > 32.0 {
            steps = 32.0;
        }
        // A rise takes a 64th for each such step. What it takes in one clock it takes in one,
        // two or three goes, the first half of it.
        let whole = if steps < 1.0 { 1.0 } else { steps };
        let goes = if whole < 2.0 {
            1.0
        } else if whole < 4.0 {
            2.0 + (whole - 2.0) * 0.5
        } else {
            3.0
        };
        let share = whole / 64.0;
        let logs = if whole < 4.0 {
            goes * minus_ln_1m(share / goes)
        } else {
            minus_ln_1m(share * 0.5) + 2.0 * minus_ln_1m(share * 0.25)
        };
        // Rounding takes half a step more in every go.
        rates[r] = Rate {
            fall: (steps * clock / 256.0) as f32,
            rise: (logs * steps / whole * clock * std::f64::consts::LOG2_E) as f32,
            beyond: ((0.5 * goes / share + 1.0) / 256.0) as f32,
        };
        r += 1;
    }
    rates
};

/// `-ln(1 - x)` for `x` up to a quarter.
const fn minus_ln_1m(x: f64) -> f64 {
    let (mut sum, mut power, mut k) = (0.0, 1.0, 1);
    while k < 24 {
        power *= x;
        sum += power / k as f64;
        k += 1;
    }
    sum
}

/// The chip's place on the keyboard: 32 places of three keys each from C#0 up.
pub fn place(note: f32) -> f32 {
    ((note - 12.99) * (1.0 / 3.0)).max(0.0).min(31.0).trunc()
}

/// The chip's rate for a rate of 0 to 31 at a rate scaling of 0 to 3. `place` is the key's.
pub fn rate(rate: f32, scaling: f32, place: f32) -> usize {
    let rate = rate as usize;
    if rate == 0 {
        return NEVER;
    }
    let faster = place as usize >> (3 - (scaling as usize).min(3));
    (2 * rate + faster).min(63)
}

/// The same for a release rate of 1 to 15 or a reverb rate, which stand for every other one.
pub fn slow_rate(release: f32, scaling: f32, place: f32) -> usize {
    rate(2.0 * release + 1.0, scaling, place)
}

/// What a shift of the envelope leaves of its range: 96, 48, 24 or 12 dB.
pub fn shift(setting: f32) -> f32 {
    [1.0, 0.5, 0.25, 0.125][(setting as usize).min(3)]
}

/// How far below full the first decay goes, for a level of 15 (nowhere) to 0.
pub fn decay_level(level: f32) -> f32 {
    let steps = 15.0 - level.max(0.0).min(15.0);
    // 3 dB each, but the last goes down to 93 dB.
    if steps > 14.0 {
        7.0 + (steps - 14.0) * 8.5
    } else {
        0.5 * steps
    }
}

// ---------------------------------------------------------------------------
// Pitch

/// What a detuning of -3 to 3 adds, in Hz for a ratio of 1. It grows up the keyboard, but only
/// half as fast as the pitch does, so high notes beat less than their share.
pub fn detune(setting: f32, place: f32) -> f32 {
    /// Hz a unit: what the lowest bit of a phase step is worth.
    const UNIT: f32 = (CHIP_RATE / (1 << 20) as f64) as f32;
    let by = setting.abs().min(3.0);
    if by == 0.0 {
        return 0.0;
    }
    let place = place.min(28.0);
    let units = |by: usize| -> f32 {
        // The chip has eight numbers for two octaves, and drops what shifting them leaves over.
        let half_octaves = place as i32 / 4 + 9 + [0, 0, 2, 3][by];
        let nth = (half_octaves & 1) * 4 + place as i32 % 4;
        let number = (16.0 * kit::exp2(nth as f32 * 0.125) + 0.2) as i32;
        (number >> (9 - half_octaves / 2)) as f32
    };
    let whole = by as usize;
    let part = by - whole as f32;
    let mut sum = if whole > 0 {
        units(whole) * (1.0 - part)
    } else {
        0.0
    };
    if part > 0.0 {
        sum += units(whole + 1) * part;
    }
    sum * UNIT * setting.signum()
}

// ---------------------------------------------------------------------------
// The LFO

/// Cycles a second at a speed of 0 to 99, 0.0008 to 53. Of the noise it is how often a new
/// number is drawn, for which the instrument has a law of its own, 0.2 to 14 000.
pub fn lfo_speed(speed: f32, noise: bool) -> f32 {
    let x = (speed * (165.0 / 64.0)).trunc();
    let r = if noise {
        x
    } else {
        255.0 - (32.0 * log2(256.0 / x.max(1.0))).min(255.0).round()
    };
    let r = r as i32;
    let step = (16 + r % 16) as f32 * (1 << (r / 16)) as f32;
    let cycles = step * (CHIP_RATE / (1 << 30) as f64) as f32;
    if noise {
        256.0 * cycles
    } else {
        cycles
    }
}

/// Seconds the LFO waits after a key at a delay of 0 to 99, and then takes as long again to
/// open: up to 10.7.
pub fn lfo_wait(delay: f32) -> f32 {
    /// How often the instrument's program looks after it. (Its processor's clock is taken to
    /// be half the chip's: no document found says so.)
    const TICK: f32 = 2.0 * 73.0 * 128.0 * 4.0 / 7_159_090.0;
    let x = 99 - delay.max(0.0).min(99.0) as i32;
    if x == 99 {
        return 0.0;
    }
    let step = ((16 + x % 16) << 9) >> (7 - x / 16);
    (65_536 / step) as f32 * TICK
}

/// How much of the pitch depth is there, 0 to 1, at a setting of 0 to 99. The chip has 127
/// steps of it.
pub fn lfo_to_pitch(setting: f32) -> f32 {
    let x = (setting * (165.0 / 64.0)).max(0.0).min(255.0);
    (x.trunc() * 0.5).trunc() * (1.0 / 127.0)
}

/// The same for the levels. It is steep: at half the setting it is an eighth.
pub fn lfo_to_level(setting: f32) -> f32 {
    let x = (setting * (165.0 / 64.0)).max(0.0).min(255.0).trunc();
    let steps = 16.0 * log2(256.0 / (256.0 - x)) + 0.35;
    steps.trunc().min(127.0) * (1.0 / 127.0)
}

/// Octaves the pitch goes at most, up and down, at each sensitivity.
pub const PITCH_SENSE: [f32; 8] = [
    0.0,
    5.0 / 1200.0,
    10.0 / 1200.0,
    20.0 / 1200.0,
    50.0 / 1200.0,
    100.0 / 1200.0,
    400.0 / 1200.0,
    700.0 / 1200.0,
];
/// Octaves an operator's level falls at most: 24, 48 and 96 dB.
pub const LEVEL_SENSE: [f32; 4] = [0.0, 3.98, 7.97, 15.94];

#[cfg(test)]
mod tests {
    use super::*;

    /// From the instrument's program, in its steps of 0.375 dB.
    #[test]
    fn the_key_and_its_velocity_take_what_the_instrument_takes() {
        for (scaling, note, steps) in [
            (99.0, 26.0, 0.0),
            (99.0, 48.0, 7.0),
            (99.0, 84.0, 66.0),
            (50.0, 84.0, 33.0),
            (99.0, 108.0, 254.0),
        ] {
            let is = up_the_keys(scaling, note);
            assert!((is - steps).abs() <= 1.0, "{scaling} at {note}: {is}");
        }
        for (sense, velocity, steps) in [
            (1.0, 127.0, 13.0),
            (7.0, 127.0, 1.0),
            (7.0, 100.0, 15.0),
            (7.0, 64.0, 43.0),
            (4.0, 32.0, 51.0),
            (0.0, 1.0, 0.0),
        ] {
            let is = for_velocity(sense, velocity / 127.0);
            assert!((is - steps).abs() <= 2.0, "{velocity} at {sense}: {is}");
        }
        // Their sum in the chip's steps.
        assert_eq!(by_the_key(0.0, 60.0, 1.0, 1.0), 0.75);
    }

    #[test]
    fn rates_go_up_with_the_key() {
        assert_eq!(rate(10.0, 0.0, place(108.0)), 23);
        assert_eq!(rate(10.0, 3.0, place(108.0)), 51);
        assert_eq!(rate(0.0, 3.0, place(108.0)), NEVER);
    }

    /// The detuning of the highest setting in the chip's units, up the keyboard. (The table is in
    /// ymfm and in Yamaha's manual of the YM2151.)
    #[test]
    fn detuning_grows_half_as_fast_as_the_pitch() {
        let unit = CHIP_RATE / (1 << 20) as f64;
        let units =
            |setting: f32, place: f32| (detune(setting, place) as f64 / unit).round() as i32;
        let most = [
            2, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 8, 9, 10, 11, 12, 13, 14, 16, 17,
            19, 20, 22, 22, 22, 22,
        ];
        for (place, most) in most.into_iter().enumerate() {
            assert_eq!(units(3.0, place as f32), most, "place {place}");
            assert_eq!(units(-3.0, place as f32), -most);
        }
        assert_eq!([units(1.0, 28.0), units(2.0, 28.0)], [8, 16]);
        assert_eq!(units(0.0, 20.0), 0);
        // The manual has 2.6 cents at C3.
        let cents = 1_200.0 * (1.0 + detune(3.0, place(60.0)) / 261.63).log2();
        assert!((2.0..3.0).contains(&cents), "{cents:.2}");
    }
}
