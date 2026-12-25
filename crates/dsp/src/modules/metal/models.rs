//! What each piece of metal is: where its modes lie, how strongly a stroke moves them and
//! how long they ring, at the octaves from 250 Hz to 16 kHz.

use super::plate::{Mode, MODES};
use crate::modules::kit::{exp2, Rng};

/// 250 Hz, 500 Hz, 1, 2, 4, 8 and 16 kHz.
pub type Octaves = [f32; 7];

#[derive(Clone, Debug)]
pub struct Piece {
    /// The lowest mode, and how far it is from one to the next, in Hz.
    pub lowest: f32,
    pub gap: Octaves,
    /// Below this a mode is two that beat: no plate is quite round.
    pub twins: f32,
    /// How unequal the modes are, in octaves of level: at the middle and at the edge.
    pub peaks: [f32; 2],
    /// The spectrum in dB of an octave, struck in the middle (the bell) and at the edge.
    pub bell: Octaves,
    pub edge: Octaves,
    /// Decay times by the setting.
    pub ring: Octaves,
    /// Seconds until the highs of a hard stroke are there.
    pub bloom: f32,
    pub seed: u64,
    /// What has a pitch: the modes one can name, as (times the lowest, dB, decay time).
    /// The others begin above them.
    pub named: &'static [[f32; 3]],
    /// Struck as one, not thrown about: a bell, not a plate.
    pub bell_like: bool,
}

pub const KINDS: usize = 12;

const HI_HAT: Piece = Piece {
    lowest: 290.0,
    gap: [30.0, 30.0, 30.0, 32.0, 36.0, 42.0, 50.0],
    twins: 1_200.0,
    peaks: [0.4, 0.25],
    bell: [-24.0, -15.0, -14.0, -11.0, -5.0, 0.0, -4.0],
    edge: [-25.0, -18.0, -17.0, -13.0, -7.0, 0.0, -2.0],
    ring: [1.4, 1.25, 1.1, 1.0, 0.95, 0.9, 0.8],
    bloom: 0.012,
    seed: 0x4A,
    named: &[],
    bell_like: false,
};

const RIDE: Piece = Piece {
    lowest: 240.0,
    gap: [24.0, 26.0, 28.0, 32.0, 40.0, 50.0, 64.0],
    twins: 1_500.0,
    peaks: [1.5, 0.6],
    bell: [-20.0, -17.0, -18.0, -7.0, 0.0, -3.0, -11.0],
    edge: [-14.0, -13.0, -15.0, -13.0, -7.0, -1.0, -5.0],
    ring: [1.3, 1.2, 1.0, 0.9, 0.75, 0.55, 0.35],
    bloom: 0.02,
    seed: 0x21,
    named: &[],
    bell_like: false,
};

/// Its sound lies around 4 kHz over a body of some hundred Hz that rings on. What is above
/// 10 kHz is little and soon gone: with more of it, evenly spread, one hears hiss.
const CRASH: Piece = Piece {
    lowest: 190.0,
    gap: [24.0, 24.0, 26.0, 30.0, 38.0, 46.0, 56.0],
    twins: 1_500.0,
    peaks: [1.0, 0.8],
    bell: [-20.0, -6.0, -8.0, -5.0, 0.0, -4.0, -17.0],
    edge: [-20.0, -5.0, -8.0, -7.0, 0.0, -2.0, -14.0],
    ring: [1.23, 1.14, 1.1, 1.01, 0.84, 0.53, 0.28],
    bloom: 0.06,
    seed: 0x7C,
    named: &[],
    bell_like: false,
};

/// A pair of cymbals clapped together: large, thick and dark beside a drummer's crash.
const HAND_CYMBALS: Piece = Piece {
    lowest: 160.0,
    gap: [22.0, 22.0, 24.0, 28.0, 36.0, 46.0, 60.0],
    twins: 1_500.0,
    peaks: [1.0, 0.8],
    bell: [-18.0, -8.0, -8.0, -4.0, 0.0, -7.0, -22.0],
    edge: [-20.0, -6.0, -8.0, -5.0, 0.0, -4.0, -20.0],
    ring: [1.24, 1.15, 1.1, 1.05, 0.86, 0.53, 0.27],
    bloom: 0.04,
    seed: 0x6D,
    named: &[],
    bell_like: false,
};

const SPLASH: Piece = Piece {
    lowest: 420.0,
    gap: [60.0, 60.0, 60.0, 60.0, 62.0, 66.0, 70.0],
    twins: 2_500.0,
    peaks: [0.8, 0.45],
    bell: [-36.0, -22.0, -16.0, -8.0, -4.0, 0.0, -4.0],
    edge: [-36.0, -22.0, -16.0, -10.0, -6.0, 0.0, -4.0],
    ring: [1.3, 1.1, 1.0, 1.0, 0.9, 0.75, 0.6],
    bloom: 0.012,
    seed: 0x35,
    named: &[],
    bell_like: false,
};

const CHINA: Piece = Piece {
    lowest: 210.0,
    gap: [26.0, 28.0, 30.0, 34.0, 42.0, 52.0, 64.0],
    twins: 1_500.0,
    peaks: [0.8, 0.5],
    bell: [-24.0, -12.0, -3.0, 0.0, -3.0, -8.0, -16.0],
    edge: [-24.0, -12.0, -5.0, 0.0, -1.0, -5.0, -12.0],
    ring: [1.1, 1.1, 1.05, 1.0, 0.85, 0.7, 0.5],
    bloom: 0.05,
    seed: 0x5E,
    named: &[],
    bell_like: false,
};

/// Two shells of sheet iron: a low tone and its fifths and sixths, and a crowd of thin
/// ones over them.
const COWBELL: Piece = Piece {
    lowest: 540.0,
    gap: [300.0, 300.0, 300.0, 340.0, 420.0, 700.0, 1_200.0],
    twins: 0.0,
    peaks: [0.7, 0.7],
    bell: [-30.0, -30.0, -30.0, -26.0, -24.0, -28.0, -38.0],
    edge: [-30.0, -30.0, -24.0, -18.0, -16.0, -20.0, -30.0],
    ring: [1.0, 1.0, 1.0, 0.9, 0.75, 0.6, 0.4],
    bloom: 0.0,
    seed: 0x13,
    named: &[
        [1.0, 0.0, 1.0],
        [1.5, -7.0, 0.8],
        [2.12, -15.0, 0.9],
        [2.72, -13.0, 0.8],
    ],
    bell_like: true,
};

/// A cone of iron on a stem.
const AGOGO: Piece = Piece {
    lowest: 1_050.0,
    gap: [500.0, 500.0, 500.0, 500.0, 600.0, 900.0, 1_500.0],
    twins: 0.0,
    peaks: [0.7, 0.7],
    bell: [-30.0, -30.0, -30.0, -26.0, -20.0, -20.0, -30.0],
    edge: [-30.0, -30.0, -30.0, -14.0, -8.0, -6.0, -16.0],
    ring: [1.0, 1.0, 1.0, 1.0, 0.8, 0.6, 0.4],
    bloom: 0.0,
    seed: 0x29,
    named: &[
        [1.0, 0.0, 1.0],
        [1.03, -16.0, 0.7],
        [2.35, -12.0, 1.1],
        [3.25, -8.0, 0.9],
        [4.1, -9.0, 0.8],
    ],
    bell_like: true,
};

/// A bent rod: each bend is slower one way than the other, and so each tone is two that
/// beat. The striker hides the lowest.
const TRIANGLE: Piece = Piece {
    lowest: 1_700.0,
    gap: [450.0, 450.0, 450.0, 480.0, 560.0, 700.0, 900.0],
    twins: 20_000.0,
    peaks: [0.9, 0.9],
    bell: [-30.0, -30.0, -26.0, -14.0, -5.0, 0.0, -7.0],
    edge: [-30.0, -30.0, -26.0, -14.0, -5.0, 0.0, -7.0],
    ring: [1.6, 1.6, 1.5, 1.3, 1.0, 0.65, 0.4],
    bloom: 0.0,
    seed: 0x31,
    named: &[],
    bell_like: true,
};

/// The pairs of little plates in the frame of a tambourine.
const JINGLES: Piece = Piece {
    lowest: 1_900.0,
    gap: [60.0, 60.0, 60.0, 60.0, 56.0, 60.0, 70.0],
    twins: 0.0,
    peaks: [1.0, 1.0],
    bell: [-60.0, -52.0, -34.0, -22.0, -7.0, 0.0, -5.0],
    edge: [-60.0, -52.0, -34.0, -22.0, -7.0, 0.0, -5.0],
    ring: [1.0, 1.0, 1.0, 1.0, 1.0, 0.9, 0.75],
    bloom: 0.004,
    seed: 0x42,
    named: &[],
    bell_like: false,
};

/// Many small bells on a strap, no two alike.
const BELLS: Piece = Piece {
    lowest: 2_100.0,
    gap: [80.0, 80.0, 80.0, 80.0, 90.0, 110.0, 130.0],
    twins: 0.0,
    peaks: [1.5, 1.5],
    bell: [-60.0, -50.0, -34.0, -6.0, -3.0, 0.0, -6.0],
    edge: [-60.0, -50.0, -34.0, -6.0, -3.0, 0.0, -6.0],
    ring: [1.2, 1.2, 1.2, 1.1, 1.0, 0.8, 0.6],
    bloom: 0.004,
    seed: 0x57,
    named: &[],
    bell_like: false,
};

/// One small bell: a hum, and the two tones a third over the octave and near the double
/// octave that one hears it by.
const BELL: Piece = Piece {
    lowest: 1_000.0,
    gap: [900.0, 900.0, 900.0, 900.0, 900.0, 1_300.0, 2_000.0],
    twins: 20_000.0,
    peaks: [0.7, 0.7],
    bell: [-36.0, -36.0, -36.0, -36.0, -34.0, -30.0, -34.0],
    edge: [-28.0, -28.0, -28.0, -28.0, -26.0, -20.0, -24.0],
    ring: [1.0, 1.0, 1.0, 1.0, 0.8, 0.5, 0.3],
    bloom: 0.0,
    seed: 0x66,
    named: &[
        [1.0, -5.0, 1.0],
        [1.003, -13.0, 1.0],
        [2.7, 0.0, 0.9],
        [2.706, -9.0, 0.9],
        [3.9, -4.0, 0.8],
        [5.6, -17.0, 0.6],
        [6.7, -19.0, 0.5],
    ],
    bell_like: true,
};

pub fn piece(kind: usize) -> Piece {
    let all = [
        HI_HAT,
        RIDE,
        CRASH,
        SPLASH,
        CHINA,
        COWBELL,
        AGOGO,
        TRIANGLE,
        JINGLES,
        BELLS,
        BELL,
        HAND_CYMBALS,
    ];
    all[kind.min(KINDS - 1)].clone()
}

/// What a table says `octave` octaves above 1 kHz.
pub fn read(table: &Octaves, octave: f32) -> f32 {
    let at = (octave + 2.0).max(0.0).min(5.999);
    let i = at as usize;
    table[i] + (table[i + 1] - table[i]) * (at - i as f32)
}

/// The modes of a plate, each with what is its own whatever the stroke.
pub struct Modes {
    pub count: usize,
    pub mode: [Mode; MODES],
    /// Octaves above 1 kHz (of a bell: were it of size 1).
    pub octave: [f32; MODES],
    /// Level in octaves, struck in the middle and at the edge.
    pub level: [[f32; MODES]; 2],
}

impl Modes {
    pub const fn new() -> Modes {
        Modes {
            count: 0,
            mode: [Mode { hz: 0.0, ring: 1.0 }; MODES],
            octave: [0.0; MODES],
            level: [[0.0; MODES]; 2],
        }
    }

    /// Works out a plate `size` times as large, up to `highest` Hz: the same one every
    /// time, down to the last mode.
    pub fn make(
        &mut self,
        piece: &Piece,
        size: f32,
        decay: f32,
        [damping, ping]: [f32; 2],
        highest: f32,
    ) {
        let mut rng = Rng::new(piece.seed);
        // Near enough to a normal one.
        let normal = |rng: &mut Rng| rng.bipolar() + rng.bipolar() + rng.bipolar();
        let mut hz = piece.lowest / size;
        let mut twin = None;
        self.count = 0;
        for [times, level, ring] in piece.named {
            let mode = Mode {
                hz: hz * times,
                ring: decay * ring,
            };
            if mode.hz >= highest {
                break;
            }
            let i = self.count;
            self.mode[i] = mode;
            self.octave[i] = (mode.hz * size * 0.001).log2();
            self.level[0][i] = level * (1.0 / 6.02);
            self.level[1][i] = level * (1.0 / 6.02);
            self.count += 1;
        }
        if let Some([times, ..]) = piece.named.last() {
            hz *= times * 1.12;
        }
        while self.count < MODES && hz < highest {
            let octave = (hz * 0.001).log2();
            // (The table is that of a plate of size 1.)
            let gap = read(&piece.gap, octave + size.log2()) / size;
            let i = self.count;
            self.count += 1;
            // (A bell keeps its sound whatever its size; a plate is heard through how the
            // stick and the air go with the pitch.)
            let at = if piece.bell_like {
                octave + size.log2()
            } else {
                octave
            };
            // The level of an octave is shared by the modes in it.
            let mut share = 0.5 * (2.0 * gap / (0.707 * hz)).log2();
            let pair = twin.take();
            if pair.is_some() {
                // (Were the two alike, the beats would go down to nothing.)
                share -= 1.4;
            }
            // Always the same number of draws, so that a mode stays who it is.
            let draws = [
                normal(&mut rng),
                normal(&mut rng),
                rng.unit(),
                rng.unit(),
                rng.unit(),
            ];
            // Half of the modes give their sound away at once: the ping.
            let quick = if draws[4] < 0.5 {
                ping * (octave + 0.5).max(0.0).min(1.0)
            } else {
                0.0
            };
            for (level, (table, peaks)) in self
                .level
                .iter_mut()
                .zip([(&piece.bell, piece.peaks[0]), (&piece.edge, piece.peaks[1])])
            {
                let spread = peaks * draws[0].min(1.6) - 0.69 * peaks * peaks;
                level[i] = read(table, at) * (1.0 / 6.02) + share + spread + 1.3 * quick;
            }
            let ring = read(&piece.ring, at).max(1e-3);
            let ring =
                decay * exp2(2.0 * damping * ring.log2() + 0.3 * draws[1].min(1.0) - 3.3 * quick);
            self.mode[i] = Mode { hz, ring };
            self.octave[i] = at;
            hz = match pair {
                None if hz < piece.twins / size => {
                    twin = Some(hz);
                    hz + 0.4 + 2.6 * draws[2]
                }
                None => hz + gap * (0.4 + 1.2 * draws[3]),
                // (Each after the one before it, however large the plate.)
                Some(first) => hz.max(first + 2.0 * gap * (0.4 + 1.2 * draws[3])),
            };
        }
    }
}
