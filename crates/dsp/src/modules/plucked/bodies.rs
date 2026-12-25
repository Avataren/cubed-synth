//! What the strings pull at: a box of wood with air in it, a skin, a plank, a cone.
//!
//! A body is a set of modes. Each says how readily the bridge moves at its pitch (its
//! mobility: what it takes out of the string) and how much of that is heard. The lowest are
//! known one by one, from measured instruments; above them they stand so close together that
//! only their crowd counts: how dense, how damped, and the shape they have in common.

use cubed_simd::f32x4;
use cubed_simd::num::SimdFloat;

use super::super::kit::{exp2, Rng};
use super::bank::WIDE;

/// Modes, the known ones and the crowd.
pub const MODES: usize = 3 * WIDE;

pub const KINDS: [&str; 10] = [
    "None", "Guitar", "Flat-top", "Lute", "Banjo", "Shamisen", "Gourd", "Plank", "Cone", "Harp",
];

/// Hz, Q, mobility, what is heard of it.
type Mode = (f32, f32, f32, f32);

struct Kind {
    few: &'static [Mode],
    /// The crowd: from here up, how damped, how loud, how readily it moves.
    from: f32,
    q: f32,
    loud: f32,
    moves: f32,
    /// Its shape: a hill (Hz, octaves wide, dB), and how it falls from its middle up (Hz, dB
    /// an octave).
    hill: (f32, f32, f32),
    top: (f32, f32),
}

/// A concert guitar: the air at 98 Hz, the top at 205, the back beside it, then the top's
/// halves and thirds (Christensen and Vistisen 1980; Woodhouse 2004).
const GUITAR: Kind = Kind {
    few: &[
        (98.0, 14.0, 0.22, -0.9),
        (205.0, 22.0, 1.0, 1.25),
        (238.0, 30.0, 0.35, 0.5),
        (296.0, 28.0, 0.16, -0.6),
        (388.0, 26.0, 0.5, 0.85),
        (452.0, 28.0, 0.24, -0.75),
        (538.0, 28.0, 0.3, 0.85),
        (616.0, 30.0, 0.26, -0.75),
        (702.0, 30.0, 0.3, 0.75),
        (790.0, 32.0, 0.24, -0.7),
        (884.0, 32.0, 0.26, 0.65),
    ],
    from: 960.0,
    q: 30.0,
    loud: 0.62,
    moves: 0.24,
    hill: (2300.0, 1.0, 4.0),
    top: (3200.0, 5.0),
};

/// A steel-strung flat-top: larger, stiffer, its crowd louder.
const FLAT_TOP: Kind = Kind {
    few: &[
        (102.0, 15.0, 0.16, -0.8),
        (188.0, 22.0, 0.75, 1.1),
        (226.0, 28.0, 0.35, 0.55),
        (268.0, 28.0, 0.14, -0.55),
        (354.0, 28.0, 0.4, 0.75),
        (422.0, 32.0, 0.22, -0.6),
        (506.0, 32.0, 0.3, 0.75),
        (588.0, 34.0, 0.26, -0.65),
        (672.0, 34.0, 0.3, 0.7),
        (764.0, 34.0, 0.26, -0.7),
        (858.0, 34.0, 0.28, 0.7),
    ],
    from: 940.0,
    q: 30.0,
    loud: 0.78,
    moves: 0.3,
    hill: (3000.0, 1.3, 5.0),
    top: (5200.0, 5.0),
};

/// A round back of thin ribs, a flat top without much air under it: lute, oud, mandolin.
const LUTE: Kind = Kind {
    few: &[
        (124.0, 12.0, 0.2, -0.8),
        (218.0, 18.0, 0.8, 1.1),
        (305.0, 22.0, 0.45, 0.7),
        (402.0, 24.0, 0.4, -0.7),
        (495.0, 26.0, 0.5, 0.95),
        (610.0, 26.0, 0.4, -0.8),
        (735.0, 28.0, 0.4, 0.85),
        (868.0, 28.0, 0.35, -0.7),
    ],
    from: 960.0,
    q: 24.0,
    loud: 0.72,
    moves: 0.34,
    hill: (1700.0, 1.1, 4.0),
    top: (3600.0, 6.0),
};

/// A drum skin on a rim: light, so that the strings move it well and are soon done. Its
/// modes are a membrane's, damped by all the air they move.
const BANJO: Kind = Kind {
    few: &[
        (212.0, 7.0, 0.55, -0.6),
        (318.0, 9.0, 1.0, 1.1),
        (505.0, 11.0, 0.95, -0.95),
        (678.0, 12.0, 0.9, 1.0),
        (742.0, 12.0, 0.75, 0.8),
        (905.0, 13.0, 0.8, -0.95),
        (1012.0, 13.0, 0.75, 0.9),
    ],
    from: 1120.0,
    q: 14.0,
    loud: 0.95,
    moves: 0.75,
    hill: (2600.0, 1.2, 4.0),
    top: (4600.0, 6.0),
};

/// A small thick skin glued over a box of wood: it speaks from its own pitch up.
const SHAMISEN: Kind = Kind {
    few: &[
        (190.0, 8.0, 0.2, -0.3),
        (418.0, 8.0, 0.8, 0.85),
        (596.0, 9.0, 1.0, 1.2),
        (830.0, 10.0, 0.9, -1.0),
        (1080.0, 11.0, 0.9, 1.05),
    ],
    from: 1240.0,
    q: 12.0,
    loud: 0.95,
    moves: 0.7,
    hill: (2200.0, 1.2, 5.0),
    top: (4200.0, 6.5),
};

/// A gourd behind a thin face of wood, with the hollow neck joined on: sitar, veena, kora.
const GOURD: Kind = Kind {
    few: &[
        (118.0, 11.0, 0.2, 0.6),
        (196.0, 16.0, 0.45, -0.75),
        (276.0, 16.0, 0.8, 1.0),
        (372.0, 20.0, 0.4, -0.7),
        (468.0, 20.0, 0.5, 0.85),
        (612.0, 22.0, 0.4, -0.75),
        (748.0, 22.0, 0.4, 0.85),
        (905.0, 24.0, 0.35, -0.8),
    ],
    from: 1010.0,
    q: 20.0,
    loud: 0.85,
    moves: 0.3,
    hill: (2900.0, 1.4, 5.0),
    top: (5400.0, 5.0),
};

/// A long hollow plank with movable bridges: koto, guzheng, dulcimer. Many modes, none of
/// them much louder than the rest.
const PLANK: Kind = Kind {
    few: &[
        (92.0, 16.0, 0.3, -0.6),
        (138.0, 20.0, 0.4, 0.75),
        (182.0, 22.0, 0.45, 0.9),
        (236.0, 24.0, 0.45, 0.85),
        (302.0, 26.0, 0.4, -0.85),
        (368.0, 26.0, 0.4, 0.9),
        (437.0, 28.0, 0.38, -0.85),
        (522.0, 28.0, 0.38, 0.85),
        (613.0, 28.0, 0.35, -0.8),
        (715.0, 28.0, 0.35, 0.85),
        (826.0, 28.0, 0.33, -0.8),
    ],
    from: 930.0,
    q: 26.0,
    loud: 0.82,
    moves: 0.3,
    hill: (2400.0, 1.3, 3.5),
    top: (5000.0, 5.0),
};

/// A spun cone of aluminium under the bridge: resonator guitar.
const CONE: Kind = Kind {
    few: &[
        (138.0, 8.0, 0.25, 0.5),
        (262.0, 9.0, 0.7, -0.8),
        (390.0, 10.0, 0.9, 1.0),
        (575.0, 11.0, 1.0, 1.25),
        (790.0, 12.0, 0.9, -1.15),
        (1040.0, 13.0, 0.9, 1.3),
        (1330.0, 14.0, 0.85, -1.3),
    ],
    from: 1500.0,
    q: 20.0,
    loud: 1.15,
    moves: 0.5,
    hill: (2100.0, 0.9, 5.0),
    top: (4400.0, 7.0),
};

/// A harp's long box: a board that is narrow under the high strings and wide under the low
/// ones.
const HARP: Kind = Kind {
    few: &[
        (132.0, 14.0, 0.3, 0.7),
        (178.0, 18.0, 0.45, 0.95),
        (236.0, 20.0, 0.5, 1.0),
        (304.0, 22.0, 0.45, 0.95),
        (392.0, 24.0, 0.4, -0.85),
        (486.0, 24.0, 0.38, 0.85),
        (594.0, 26.0, 0.35, -0.8),
        (716.0, 26.0, 0.35, 0.8),
        (852.0, 26.0, 0.32, -0.75),
    ],
    from: 960.0,
    q: 24.0,
    loud: 0.7,
    moves: 0.28,
    hill: (1900.0, 1.4, 3.0),
    top: (3800.0, 5.0),
};

/// Nothing: the string's pull is what one hears.
const NONE: Kind = Kind {
    few: &[],
    from: 1000.0,
    q: 10.0,
    loud: 0.0,
    moves: 0.0,
    hill: (1000.0, 1.0, 0.0),
    top: (20_000.0, 0.0),
};

fn kind(index: usize) -> &'static Kind {
    match index {
        1 => &GUITAR,
        2 => &FLAT_TOP,
        3 => &LUTE,
        4 => &BANJO,
        5 => &SHAMISEN,
        6 => &GOURD,
        7 => &PLANK,
        8 => &CONE,
        9 => &HARP,
        _ => &NONE,
    }
}

/// A body as large as it was asked for.
pub struct Body {
    built: Option<(usize, f32)>,
    /// Radians a second, their half width in 1/s, and what of each is moved and heard.
    pub turn: [f32; MODES],
    pub loss: [f32; MODES],
    pub moves: [f32; MODES],
    pub heard: [f32; MODES],
    /// Whether it has modes at all.
    pub sounds: bool,
}

impl Body {
    pub const fn new() -> Body {
        Body {
            built: None,
            turn: [1000.0; MODES],
            loss: [100.0; MODES],
            moves: [0.0; MODES],
            heard: [0.0; MODES],
            sounds: false,
        }
    }

    pub fn build(&mut self, index: usize, size: f32) {
        if self.built == Some((index, size)) {
            return;
        }
        self.built = Some((index, size));
        let kind = kind(index);
        self.sounds = !kind.few.is_empty();
        let mut rng = Rng::new(0x626f_6478 + index as u64);
        let mut hz = kind.from;
        let mut sign = 1.0;
        for m in 0..MODES {
            let (at, q, moves, heard) = if let Some(mode) = kind.few.get(m) {
                *mode
            } else if !self.sounds || hz > 13_000.0 {
                (1000.0, 10.0, 0.0, 0.0)
            } else {
                let at = hz;
                // Thin wood and skin lose more the higher they swing.
                let q = kind.q * (2000.0 / at).min(1.0).sqrt();
                // As far from the next as they are wide, more or less: hills and valleys.
                hz *= 1.0 + (1.5 + 0.8 * rng.bipolar()) / q;
                sign = -sign;
                let (middle, wide, db) = kind.hill;
                let off = (at / middle).log2() / wide;
                let (top, slope) = kind.top;
                let db = db * exp2(-off * off) - slope * (at / top).log2().max(0.0);
                let shape = exp2(db / 6.02);
                let one = 1.0 + 0.45 * rng.bipolar();
                (at, q, kind.moves, sign * kind.loud * shape * one)
            };
            let turn = std::f32::consts::TAU * at / size;
            self.turn[m] = turn;
            self.loss[m] = 0.5 * turn / q;
            self.moves[m] = moves;
            self.heard[m] = heard;
        }
    }

    /// At a sine of `turn` radians a second that dies at `loss` a second: how readily the
    /// bridge moves, and what is heard, both as complex numbers.
    pub fn at(&self, turn: f32, loss: f32) -> [f32; 4] {
        let zero = f32x4::splat(0.0);
        let mut sums = [zero; 4];
        if !self.sounds {
            return [0.0; 4];
        }
        let (w, lost) = (f32x4::splat(turn), f32x4::splat(loss));
        let two = f32x4::splat(2.0);
        for g in 0..MODES / 4 {
            let load = |of: &[f32; MODES]| f32x4::from_slice(&of[4 * g..]);
            let (at, half) = (load(&self.turn), load(&self.loss));
            // 2 h s / (s^2 + 2 h s + at^2) at s = -loss + i turn.
            let half = (half - lost).simd_max(half * f32x4::splat(0.2));
            let (up, down) = (two * half * w, at * at - w * w);
            let over = up / (down * down + up * up);
            let (re, im) = (up * over, down * over);
            let (moves, heard) = (load(&self.moves), load(&self.heard));
            sums[0] += re * moves;
            sums[1] += im * moves;
            sums[2] += re * heard;
            sums[3] += im * heard;
        }
        sums.map(|s| s.reduce_sum())
    }
}
