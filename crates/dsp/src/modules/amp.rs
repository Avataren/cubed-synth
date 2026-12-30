//! A guitar or bass amplifier with its cabinet, for a whole instrument: the notes
//! of a chord have to distort together.
//!
//! The way through it is a real one's. The low end is cut before the distortion
//! (`tight`), for bass in a clipper turns to mud. The first stage clips softly and
//! off centre, a tube run warm, which gives even harmonics; a coupling
//! capacitor and a tube's own capacitance trim both ends; the second stage clips
//! harder. Then come the tone controls and the cabinet. The cabinet is what makes a
//! guitar of it: a 12-inch speaker plays next to nothing above 6 kHz, and without
//! it the clipping is a wasp in a can.
//!
//! The power supply sags: a loud input turns the gain down a few milliseconds later.
//! The pick is heard before that, a full chord is driven less hard than its level
//! would have it (the tones between its notes would drown it), and as a note dies
//! away the gain comes back up and holds it.
//!
//! The stages run at twice the rate on the antialiased curves of the
//! [`shaper`](super::shaper). All settings, the characters and the cabinets included,
//! are numbers that glide to their targets, so changing any while a chord rings is a
//! turn of a knob and not a cut.

use cubed_simd::f32x4;

use super::kit;
use super::shaper::{hard, soft, Halfband, CHUNK};
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};

const CHARACTER: usize = 1;
const DRIVE: usize = 2;
const TIGHT: usize = 3;
const BASS: usize = 4;
const MIDDLE: usize = 5;
const TREBLE: usize = 6;
const CABINET: usize = 7;
const MONO: usize = 8;
const LEVEL: usize = 9;
const MIX: usize = 10;

// ---------------------------------------------------------------------------
// Characters and cabinets

/// One way to build the amplifier. Gains in dB, frequencies in Hz.
struct Character {
    /// Into the first stage, with the drive down and up.
    gain: (f32, f32),
    /// The first stage's bias, the second's gain and bias.
    warm: f32,
    second: f32,
    second_bias: f32,
    /// How much of the second stage clips hard instead of softly.
    edge: f32,
    /// A bell before the distortion: which part of the sound is driven most.
    voice_hz: f32,
    voice: f32,
    /// Between the stages.
    couple_hz: f32,
    dull_hz: f32,
    sag: f32,
    /// What brings a chord (an RMS of 0.25 at its loudest) back to its level, at
    /// drives of 0, 1/4, 1/2, 3/4 and 1: measured.
    makeup: [f32; 5],
}

const CHARACTERS: [Character; 4] = [
    // Clean: warm, and hard to get to break up.
    Character {
        gain: (-10.0, 14.0),
        warm: 0.18,
        second: 0.0,
        second_bias: 0.05,
        edge: 0.0,
        voice_hz: 700.0,
        voice: -2.0,
        couple_hz: 40.0,
        dull_hz: 12_000.0,
        sag: 0.25,
        makeup: [20.9, 14.9, 9.0, 3.6, -0.8],
    },
    // Crunch: breaks up with the playing.
    Character {
        gain: (0.0, 28.0),
        warm: 0.3,
        second: 7.0,
        second_bias: 0.12,
        edge: 0.3,
        voice_hz: 750.0,
        voice: 3.0,
        couple_hz: 90.0,
        dull_hz: 8_000.0,
        sag: 0.6,
        makeup: [5.9, -0.4, -5.1, -7.8, -9.4],
    },
    // Lead: always over the top, the middle pushed so that a line sings.
    Character {
        gain: (12.0, 40.0),
        warm: 0.35,
        second: 10.0,
        second_bias: 0.12,
        edge: 0.35,
        voice_hz: 850.0,
        voice: 6.0,
        couple_hz: 130.0,
        dull_hz: 6_500.0,
        sag: 0.7,
        makeup: [-5.5, -8.2, -9.8, -10.6, -10.9],
    },
    // Fuzz: two stages of a square wave, well off centre.
    Character {
        gain: (24.0, 52.0),
        warm: 0.7,
        second: 20.0,
        second_bias: 0.35,
        edge: 1.0,
        voice_hz: 500.0,
        voice: 0.0,
        couple_hz: 50.0,
        dull_hz: 9_000.0,
        sag: 0.3,
        makeup: [-11.5, -11.8, -11.9, -11.9, -11.9],
    },
];

/// A resonance or a dip of a speaker in its box: Hz, Q, dB.
type Bell = (f32, f32, f32);

/// A cabinet as the response a microphone in front of it hears.
struct Cabinet {
    /// Whether there is one.
    on: f32,
    /// Below its resonance the speaker moves no air.
    low: (f32, f32),
    /// The cone in the box, the boxiness taken out, the presence of the stiff
    /// middle of the cone, and where it breaks up.
    bells: [Bell; 4],
    /// Above that, nothing: three second-order slopes in all.
    high: [(f32, f32); 3],
}

const CLOSED: Cabinet = Cabinet {
    on: 1.0,
    low: (78.0, 0.95),
    bells: [
        (118.0, 1.3, 4.0),
        (420.0, 0.9, -5.0),
        (2_500.0, 1.4, 5.5),
        (3_900.0, 3.0, 2.5),
    ],
    high: [(4_900.0, 1.1), (5_600.0, 0.75), (9_000.0, 0.7)],
};

const CABINETS: [Cabinet; 4] = [
    // Off: the bells of the closed one, unheard, so that it fades in and out.
    Cabinet { on: 0.0, ..CLOSED },
    Cabinet {
        on: 1.0,
        low: (95.0, 0.75),
        bells: [
            (140.0, 1.0, 1.0),
            (480.0, 0.8, -3.0),
            (2_900.0, 1.2, 4.5),
            (4_400.0, 3.0, 2.0),
        ],
        high: [(5_600.0, 1.0), (6_600.0, 0.7), (10_500.0, 0.7)],
    },
    CLOSED,
    Cabinet {
        on: 1.0,
        low: (42.0, 0.8),
        bells: [
            (85.0, 1.0, 3.0),
            (480.0, 0.8, -3.5),
            (1_700.0, 1.2, 3.5),
            (2_900.0, 2.5, 2.0),
        ],
        high: [(3_800.0, 0.9), (4_800.0, 0.65), (8_000.0, 0.7)],
    },
];

// ---------------------------------------------------------------------------
// Settings as numbers that glide

/// Which number is what. Frequencies are octaves above 1 Hz, gains dB.
const TIGHT_AT: usize = 0;
const VOICE_AT: usize = 1;
const VOICE_DB: usize = 2;
const GAIN_ONE: usize = 3;
const WARM: usize = 4;
const COUPLE_AT: usize = 5;
const DULL_AT: usize = 6;
const GAIN_TWO: usize = 7;
const BIAS_TWO: usize = 8;
const EDGE: usize = 9;
const SAG: usize = 10;
const BASS_DB: usize = 11;
const MIDDLE_DB: usize = 12;
const TREBLE_DB: usize = 13;
const BOX_ON: usize = 14;
const BOX_LOW: usize = 15;
const BOX_BELLS: usize = 17;
const BOX_HIGH: usize = 29;
const LEVEL_DB: usize = 35;
const MIX_AT: usize = 36;
const MONO_AT: usize = 37;
const NUMBERS: usize = 38;
type Numbers = [f32; NUMBERS];

/// How long a setting takes to cover 63 % of a change.
const GLIDE_SECONDS: f32 = 0.012;
/// The filters are designed anew this often while settings move.
const GLIDE_FRAMES: usize = 16;

/// The knobs as they are set.
#[derive(Clone, Copy)]
struct Knobs {
    character: usize,
    drive: f32,
    tight: f32,
    tone: [f32; 3],
    cabinet: usize,
    mono: bool,
    level: f32,
    mix: f32,
}

impl Knobs {
    fn numbers(&self) -> Numbers {
        let character = &CHARACTERS[self.character];
        let cabinet = &CABINETS[self.cabinet];
        let octaves = |hz: f32| hz.max(1.0).log2();
        let mut to = [0.0; NUMBERS];
        to[TIGHT_AT] = octaves(self.tight);
        to[VOICE_AT] = octaves(character.voice_hz);
        to[VOICE_DB] = character.voice;
        let (down, up) = character.gain;
        to[GAIN_ONE] = down + self.drive * (up - down);
        to[WARM] = character.warm;
        to[COUPLE_AT] = octaves(character.couple_hz);
        to[DULL_AT] = octaves(character.dull_hz);
        to[GAIN_TWO] = character.second;
        to[BIAS_TWO] = character.second_bias;
        to[EDGE] = character.edge;
        to[SAG] = character.sag;
        to[BASS_DB..=TREBLE_DB].copy_from_slice(&self.tone);
        to[BOX_ON] = cabinet.on;
        (to[BOX_LOW], to[BOX_LOW + 1]) = (octaves(cabinet.low.0), cabinet.low.1);
        for (to, (hz, q, db)) in to[BOX_BELLS..].chunks_exact_mut(3).zip(cabinet.bells) {
            to.copy_from_slice(&[octaves(hz), q, db]);
        }
        for (to, (hz, q)) in to[BOX_HIGH..].chunks_exact_mut(2).zip(cabinet.high) {
            to.copy_from_slice(&[octaves(hz), q]);
        }
        let at = self.drive.max(0.0).min(1.0) * 4.0;
        let i = (at as usize).min(3);
        let makeup = &character.makeup;
        let makeup = makeup[i] + (at - i as f32) * (makeup[i + 1] - makeup[i]);
        to[LEVEL_DB] = self.level + makeup;
        to[MIX_AT] = self.mix;
        to[MONO_AT] = self.mono as u8 as f32;
        to
    }
}

// ---------------------------------------------------------------------------
// Filters, four at a time

/// Four second-order filters in a row, run side by side in one vector: each works on
/// what the one before it made a frame ago. Four for the price of one, and three
/// frames late.
#[derive(Clone, Copy)]
struct Row {
    b0: f32x4,
    b1: f32x4,
    b2: f32x4,
    a1: f32x4,
    a2: f32x4,
}

#[derive(Clone, Copy, Default)]
struct RowState {
    z1: f32x4,
    z2: f32x4,
    last: f32x4,
}

const ROW_LATENCY: usize = 3;

/// `b0, b1, b2, a1, a2` of one filter, `a0` divided out.
type Biquad = [f32; 5];

const FLAT: Biquad = [1.0, 0.0, 0.0, 0.0, 0.0];

/// The designs are Robert Bristow-Johnson's (the audio EQ cookbook).
#[derive(Clone, Copy)]
struct Design {
    sample_rate: f32,
}

impl Design {
    /// The cosine and `alpha` for `octaves` above 1 Hz and a Q.
    fn angle(self, octaves: f32, q: f32) -> (f32, f32) {
        let turn = (kit::exp2(octaves) / self.sample_rate).min(0.49);
        let (sin, cos) = (kit::sin_cycle(turn), kit::sin_cycle(turn + 0.25));
        (cos, sin / (2.0 * q))
    }

    fn over(b: [f32; 3], a: [f32; 3]) -> Biquad {
        let scale = 1.0 / a[0];
        [b[0], b[1], b[2], a[1], a[2]].map(|c| c * scale)
    }

    fn low_pass(self, octaves: f32, q: f32) -> Biquad {
        let (c, alpha) = self.angle(octaves, q);
        let b = 0.5 * (1.0 - c);
        Self::over([b, 2.0 * b, b], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    fn high_pass(self, octaves: f32, q: f32) -> Biquad {
        let (c, alpha) = self.angle(octaves, q);
        let b = 0.5 * (1.0 + c);
        Self::over([b, -2.0 * b, b], [1.0 + alpha, -2.0 * c, 1.0 - alpha])
    }

    fn bell(self, octaves: f32, q: f32, db: f32) -> Biquad {
        let (c, alpha) = self.angle(octaves, q);
        let a = kit::db_gain(0.5 * db);
        Self::over(
            [1.0 + alpha * a, -2.0 * c, 1.0 - alpha * a],
            [1.0 + alpha / a, -2.0 * c, 1.0 - alpha / a],
        )
    }

    /// A shelf from `octaves` down (`up` false) or up.
    fn shelf(self, octaves: f32, db: f32, up: bool) -> Biquad {
        let (c, alpha) = self.angle(octaves, std::f32::consts::FRAC_1_SQRT_2);
        let a = kit::db_gain(0.5 * db);
        let slope = 2.0 * a.sqrt() * alpha;
        let c = if up { -c } else { c };
        let (more, less) = (a + 1.0, a - 1.0);
        let sign = if up { -1.0 } else { 1.0 };
        Self::over(
            [
                a * (more - less * c + slope),
                sign * 2.0 * a * (less - more * c),
                a * (more - less * c - slope),
            ],
            [
                more + less * c + slope,
                sign * -2.0 * (less + more * c),
                more + less * c - slope,
            ],
        )
    }
}

impl Row {
    fn of(filters: [Biquad; 4]) -> Row {
        let lane = |k: usize| f32x4::from_array(filters.map(|f| f[k]));
        Row {
            b0: lane(0),
            b1: lane(1),
            b2: lane(2),
            a1: lane(3),
            a2: lane(4),
        }
    }

    /// What to add in each of `frames` frames to end at `to`.
    fn step(&self, to: &Row, frames: usize) -> Row {
        let part = f32x4::splat(1.0 / frames as f32);
        Row {
            b0: (to.b0 - self.b0) * part,
            b1: (to.b1 - self.b1) * part,
            b2: (to.b2 - self.b2) * part,
            a1: (to.a1 - self.a1) * part,
            a2: (to.a2 - self.a2) * part,
        }
    }

    #[inline(always)]
    fn advance(&mut self, step: &Row) {
        self.b0 += step.b0;
        self.b1 += step.b1;
        self.b2 += step.b2;
        self.a1 += step.a1;
        self.a2 += step.a2;
    }

    #[inline(always)]
    fn next(&self, state: &mut RowState, x: f32) -> f32 {
        let [y0, y1, y2, _] = state.last.to_array();
        let x = f32x4::from_array([x, y0, y1, y2]);
        let y = self.b0 * x + state.z1;
        state.z1 = (self.b1 * x + state.z2) - self.a1 * y;
        state.z2 = self.b2 * x - self.a2 * y;
        state.last = y;
        y.to_array()[3]
    }
}

/// The four rows, in the order the sound goes through them.
const BEFORE: usize = 0;
const TONE: usize = 1;
const CONE: usize = 2;
const TOP: usize = 3;
type Rows = [Row; 4];

/// Runs `x` through some rows, one after the other; `first` gets what the first of
/// them makes. If there are `steps` the coefficients go on by them every frame: a
/// filter set anew with a sound in it jumps.
#[inline(always)]
fn filter<const N: usize>(
    rows: [Row; N],
    steps: Option<[Row; N]>,
    states: [&mut RowState; N],
    x: &mut [f32],
    first: impl FnMut(usize, f32),
) {
    #[inline(always)]
    fn run<const N: usize, const MOVING: bool>(
        mut rows: [Row; N],
        steps: [Row; N],
        states: [&mut RowState; N],
        x: &mut [f32],
        mut first: impl FnMut(usize, f32),
    ) {
        let mut now: [RowState; N] = std::array::from_fn(|k| *states[k]);
        for (i, x) in x.iter_mut().enumerate() {
            for k in 0..N {
                if MOVING {
                    rows[k].advance(&steps[k]);
                }
                *x = rows[k].next(&mut now[k], *x);
                if k == 0 {
                    first(i, *x);
                }
            }
        }
        for (state, now) in states.into_iter().zip(now) {
            *state = now;
        }
    }
    match steps {
        Some(steps) => run::<N, true>(rows, steps, states, x, first),
        None => run::<N, false>(rows, rows, states, x, first),
    }
}

// ---------------------------------------------------------------------------
// The effect

/// Frames from the input to the output: the half-band filters and four rows.
pub(super) const LATENCY: usize = Halfband::DELAY + 2 * ROW_LATENCY + SPEAKER_LATENCY;
const SPEAKER_LATENCY: usize = 2 * ROW_LATENCY;

/// The sag's follower: up in this many seconds, down in this many.
const SAG_ATTACK: f32 = 0.008;
const SAG_RELEASE: f32 = 0.16;

/// One side.
#[derive(Clone)]
struct Side {
    before: RowState,
    sag: f32,
    rate: Halfband,
    /// The last input of either stage.
    last: [f32; 2],
    /// The two capacitors between the stages.
    dull: f32,
    couple: f32,
    tone: RowState,
    cone: RowState,
    top: RowState,
    /// The sound without the speaker, as late as with it.
    bare: [f32; SPEAKER_LATENCY],
    dry: [f32; LATENCY],
}

impl Side {
    fn new() -> Side {
        Side {
            before: Default::default(),
            sag: 0.0,
            rate: Halfband::new(),
            last: [f32::NAN; 2],
            dull: 0.0,
            couple: 0.0,
            tone: Default::default(),
            cone: Default::default(),
            top: Default::default(),
            bare: [0.0; SPEAKER_LATENCY],
            dry: [0.0; LATENCY],
        }
    }

    fn flush(&mut self) {
        for row in [
            &mut self.before,
            &mut self.tone,
            &mut self.cone,
            &mut self.top,
        ] {
            for part in [&mut row.z1, &mut row.z2, &mut row.last] {
                let mut lanes = part.to_array();
                kit::flush(&mut lanes);
                *part = f32x4::from_array(lanes);
            }
        }
        for part in [&mut self.sag, &mut self.dull, &mut self.couple] {
            kit::flush(std::slice::from_mut(part));
        }
    }
}

/// A number's way over a chunk.
#[derive(Clone, Copy)]
struct Ramp {
    from: f32,
    step: f32,
}

impl Ramp {
    #[inline(always)]
    fn at(self, i: usize) -> f32 {
        self.from + self.step * (i + 1) as f32
    }
}

/// What a stage makes of silence with its bias at `bias`, for each of `n` frames;
/// the same for all of them if the stage is `still`.
#[inline(always)]
fn at_rest(bias: Ramp, still: bool, n: usize, stage: impl Fn(f32, usize) -> f32) -> [f32; CHUNK] {
    let mut rest = [0.0f32; CHUNK];
    if still {
        rest[..n].fill(stage(bias.from, n - 1));
    } else {
        for (i, rest) in rest[..n].iter_mut().enumerate() {
            *rest = stage(bias.at(i), i);
        }
    }
    rest
}

pub struct Amp {
    /// What is louder in the input is an accident. Not a setting: it stays when the rest is reset.
    loudest: f32,
    knobs: Knobs,
    target: Numbers,
    now: Numbers,
    /// The knobs were moved since the last block.
    turned: bool,
    /// Numbers are on their way.
    gliding: bool,
    primed: bool,
    sample_rate: f32,
    /// The filters at the start of a chunk, and at its end if they move.
    rows: Rows,
    next: Option<Rows>,
    sides: [Side; 2],
    /// The right side ran in the last block.
    wide: bool,
    /// Frames of silence in and out.
    silent: usize,
}

impl Amp {
    fn design(&self) -> Rows {
        let now = &self.now;
        let design = Design {
            sample_rate: self.sample_rate,
        };
        let octaves = |hz: f32| hz.log2();
        // The input's own treble is let in up to 7 kHz: what is above would only
        // come back as noise between the notes.
        let before = Row::of([
            design.high_pass(now[TIGHT_AT], std::f32::consts::FRAC_1_SQRT_2),
            design.bell(now[VOICE_AT], 0.6, now[VOICE_DB]),
            design.low_pass(octaves(7_000.0), 0.6),
            FLAT,
        ]);
        let tone = Row::of([
            design.high_pass(octaves(18.0), std::f32::consts::FRAC_1_SQRT_2),
            design.shelf(octaves(140.0), now[BASS_DB], false),
            design.bell(octaves(650.0), 0.7, now[MIDDLE_DB]),
            design.shelf(octaves(2_800.0), now[TREBLE_DB], true),
        ]);
        let bell = |k: usize| {
            let at = BOX_BELLS + 3 * k;
            design.bell(now[at], now[at + 1], now[at + 2])
        };
        let high = |k: usize| design.low_pass(now[BOX_HIGH + 2 * k], now[BOX_HIGH + 2 * k + 1]);
        let cone = Row::of([
            design.high_pass(now[BOX_LOW], now[BOX_LOW + 1]),
            bell(0),
            bell(1),
            bell(2),
        ]);
        let top = Row::of([bell(3), high(0), high(1), high(2)]);
        [before, tone, cone, top]
    }

    /// Moves the numbers by a chunk's worth; what they were.
    fn glide(&mut self, frames: usize) -> Numbers {
        let was = self.now;
        if self.gliding {
            let left = (-(frames as f32) / (GLIDE_SECONDS * self.sample_rate)).exp();
            self.gliding = false;
            for (now, target) in self.now.iter_mut().zip(&self.target) {
                let away = *now - *target;
                if away.abs() > 1e-4 {
                    *now = *target + away * left;
                    self.gliding = true;
                } else {
                    *now = *target;
                }
            }
            self.next = Some(self.design());
        }
        was
    }

    fn chunk(&mut self, side: usize, was: &Numbers, x: &mut [f32], dry: &[f32]) {
        let n = x.len();
        let now = &self.now;
        let ramp = |k: usize, unit: fn(f32) -> f32| {
            let (from, to) = (unit(was[k]), unit(now[k]));
            Ramp {
                from,
                step: (to - from) / n as f32,
            }
        };
        let plain: fn(f32) -> f32 = |x| x;
        let gain: fn(f32) -> f32 = kit::db_gain;
        let (one, two) = (ramp(GAIN_ONE, gain), ramp(GAIN_TWO, gain));
        let (warm, bias) = (ramp(WARM, plain), ramp(BIAS_TWO, plain));
        let (edge, sag) = (ramp(EDGE, plain), ramp(SAG, plain));
        let (level, mix) = (ramp(LEVEL_DB, gain), ramp(MIX_AT, plain));
        let boxed = ramp(BOX_ON, plain);
        let state = &mut self.sides[side];

        let rows = self.rows;
        let steps: Option<Rows> = self
            .next
            .map(|to| std::array::from_fn(|k| rows[k].step(&to[k], n)));
        filter(
            [rows[BEFORE]],
            steps.map(|steps| [steps[BEFORE]]),
            [&mut state.before],
            x,
            |_, _| {},
        );
        // The sag, on what the first stage is about to get.
        let up = kit::time_coef(SAG_ATTACK, self.sample_rate);
        let down = kit::time_coef(SAG_RELEASE, self.sample_rate);
        let mut follow = [0.0f32; CHUNK];
        let follow = &mut follow[..n];
        let mut held = state.sag;
        for i in 0..n {
            let loud = x[i].abs();
            // The larger is the quick one while it rises, the slow one while it falls.
            held = (up * loud + (1.0 - up) * held).max(down * loud + (1.0 - down) * held);
            follow[i] = held;
        }
        state.sag = held;
        for i in 0..n {
            x[i] *= one.at(i) / (1.0 + sag.at(i) * 5.0 * follow[i]);
        }

        let (mut even, mut odd) = ([0.0f32; CHUNK], [0.0f32; CHUNK + 1]);
        let (even, odd) = (&mut even[..n], &mut odd[..=n]);
        state.rate.up(x, even, &mut odd[1..]);
        for i in 0..n {
            even[i] += warm.at(i);
        }
        let after = &mut odd[1..=n];
        for i in 0..n {
            after[i] += warm.at(i);
        }
        if state.last[0].is_nan() {
            state.last = [warm.from, bias.from];
        }
        odd[0] = state.last[0];
        state.last[0] = odd[n];
        // Each stage less what silence comes out of it as.
        let (mut s0, mut s1) = ([0.0f32; CHUNK], [0.0f32; CHUNK + 1]);
        let (s0, s1) = (&mut s0[..n], &mut s1[..=n]);
        {
            let (first, next) = (&odd[..n], &odd[1..=n]);
            let out = &mut s1[1..=n];
            let rest = at_rest(warm, warm.step == 0.0, n, |at, _| soft(at, at));
            for i in 0..n {
                s0[i] = soft(first[i], even[i]) - rest[i];
                out[i] = soft(even[i], next[i]) - rest[i];
            }
        }
        // The Miller capacitance and the coupling capacitor, one pole each.
        let twice = 2.0 * self.sample_rate;
        let dulled = 1.0 - kit::exp2(-Self::NATS * kit::exp2(now[DULL_AT]) / twice);
        let coupled = 1.0 - kit::exp2(-Self::NATS * kit::exp2(now[COUPLE_AT]) / twice);
        let (mut low, mut slow) = (state.dull, state.couple);
        let after = &mut s1[1..=n];
        let (dull, couple) = (1.0 - dulled, 1.0 - coupled);
        for i in 0..n {
            let (gain, bias) = (two.at(i), bias.at(i));
            // Both halves of the frame from the end of the last one, so that the
            // second need not wait for the first.
            let (a, b) = (dulled * s0[i], dulled * after[i]);
            let first = dull * low + a;
            low = dull * dull * low + (dull * a + b);
            let (a, b) = (coupled * first, coupled * low);
            let blocked = couple * slow + a;
            slow = couple * couple * slow + (couple * a + b);
            s0[i] = (first - blocked) * gain + bias;
            after[i] = (low - slow) * gain + bias;
        }
        (state.dull, state.couple) = (low, slow);
        s1[0] = state.last[1];
        state.last[1] = s1[n];
        {
            let (first, next) = (&s1[..n], &s1[1..=n]);
            let last = &mut odd[1..=n];
            let both = |edge: f32, a: f32, b: f32| edge * hard(a, b) + (1.0 - edge) * soft(a, b);
            let still = bias.step == 0.0 && edge.step == 0.0;
            let rest = at_rest(bias, still, n, |at, i| both(edge.at(i), at, at));
            for i in 0..n {
                let edge = edge.at(i);
                even[i] = both(edge, first[i], s0[i]) - rest[i];
                last[i] = both(edge, s0[i], next[i]) - rest[i];
            }
        }
        state.rate.down(even, &odd[1..=n], x);

        let mut bare = [0.0f32; CHUNK + SPEAKER_LATENCY];
        bare[..SPEAKER_LATENCY].copy_from_slice(&state.bare);
        filter(
            [rows[TONE], rows[CONE], rows[TOP]],
            steps.map(|steps| [steps[TONE], steps[CONE], steps[TOP]]),
            [&mut state.tone, &mut state.cone, &mut state.top],
            x,
            |i, x| bare[SPEAKER_LATENCY + i] = x,
        );
        state.bare.copy_from_slice(&bare[n..n + SPEAKER_LATENCY]);
        if boxed.from != 1.0 || boxed.step != 0.0 {
            for i in 0..n {
                x[i] = bare[i] + boxed.at(i) * (x[i] - bare[i]);
            }
        }

        let mut late = [0.0f32; CHUNK + LATENCY];
        late[..LATENCY].copy_from_slice(&state.dry);
        late[LATENCY..LATENCY + n].copy_from_slice(dry);
        state.dry.copy_from_slice(&late[n..n + LATENCY]);
        let late = &late[..n];
        for i in 0..n {
            let wet = x[i] * level.at(i);
            x[i] = late[i] + mix.at(i) * (wet - late[i]);
        }
    }

    const NATS: f32 = std::f32::consts::TAU * std::f32::consts::LOG2_E;
}

impl EffectModule for Amp {
    const SPEC: NodeSpec = NodeSpec::module(
        "amp",
        "Amplifier",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::enumeration(
                "character",
                "Character",
                &["Clean", "Crunch", "Lead", "Fuzz"],
                1,
            ),
            ParamSpec::float("drive", "Drive", 0.0, 1.0, 0.5),
            ParamSpec::float("tight", "Bass cut before", 20.0, 400.0, 90.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("bass", "Bass", -12.0, 12.0, 0.0).unit("dB"),
            ParamSpec::float("middle", "Middle", -12.0, 12.0, 0.0).unit("dB"),
            ParamSpec::float("treble", "Treble", -12.0, 12.0, 0.0).unit("dB"),
            ParamSpec::enumeration(
                "cabinet",
                "Cabinet",
                &["Off", "Open 1x12", "Closed 4x12", "Bass 8x10"],
                2,
            ),
            ParamSpec::boolean("mono", "One speaker", true),
            ParamSpec::float("level", "Level", -24.0, 12.0, 0.0).unit("dB"),
            ParamSpec::float("mix", "Mix", 0.0, 1.0, 1.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let knobs = Knobs {
            character: 1,
            drive: 0.5,
            tight: 90.0,
            tone: [0.0; 3],
            cabinet: 2,
            mono: true,
            level: 0.0,
            mix: 1.0,
        };
        let mut amp = Amp {
            loudest: kit::GARBAGE,
            knobs,
            target: knobs.numbers(),
            now: knobs.numbers(),
            turned: false,
            gliding: false,
            primed: false,
            sample_rate: ctx.sample_rate,
            rows: [Row::of([FLAT; 4]); 4],
            next: None,
            sides: [Side::new(), Side::new()],
            wide: false,
            silent: 0,
        };
        amp.rows = amp.design();
        amp
    }

    fn lift(&mut self) {
        self.loudest = kit::GARBAGE * kit::LIFT;
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let knobs = &mut self.knobs;
        match index {
            CHARACTER => knobs.character = (value as usize).min(CHARACTERS.len() - 1),
            DRIVE => knobs.drive = value,
            TIGHT => knobs.tight = value,
            BASS | MIDDLE | TREBLE => knobs.tone[index - BASS] = value,
            CABINET => knobs.cabinet = (value as usize).min(CABINETS.len() - 1),
            MONO => knobs.mono = value != 0.0,
            LEVEL => knobs.level = value,
            MIX => knobs.mix = value,
            _ => return,
        }
        self.turned = true;
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.turned {
            self.turned = false;
            self.target = self.knobs.numbers();
            if self.primed {
                self.gliding = true;
            } else {
                self.now = self.target;
                self.rows = self.design();
            }
        }
        // Asleep: nothing has come in, and nothing out, for longer than any
        // filter here rings.
        let loudest = |l: &[f32], r: &[f32]| {
            let peak = |x: &[f32]| x.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            peak(l).max(peak(r))
        };
        let heard = loudest(left, right) > 1e-7;
        if heard {
            self.silent = 0;
        } else if self.silent > (0.3 * self.sample_rate) as usize && !self.gliding {
            left.fill(0.0);
            right.fill(0.0);
            return;
        }
        self.primed = true;

        for side in [&mut *left, &mut *right] {
            for x in side.iter_mut() {
                *x = kit::sound_under(*x, self.loudest);
            }
        }
        let mut at = 0;
        while at < left.len() {
            let most = if self.gliding { GLIDE_FRAMES } else { CHUNK };
            let n = most.min(left.len() - at);
            let was = self.glide(n);
            let (l, r) = (&mut left[at..at + n], &mut right[at..at + n]);
            let (mut dry_l, mut dry_r) = ([0.0f32; CHUNK], [0.0f32; CHUNK]);
            let (dry_l, dry_r) = (&mut dry_l[..n], &mut dry_r[..n]);
            dry_l.copy_from_slice(l);
            dry_r.copy_from_slice(r);
            let (from, to) = (was[MONO_AT], self.now[MONO_AT]);
            let step = (to - from) / n as f32;
            for i in 0..n {
                let mono = from + step * (i + 1) as f32;
                let middle = 0.5 * (l[i] + r[i]);
                l[i] += mono * (middle - l[i]);
                r[i] += mono * (middle - r[i]);
            }
            // One amplifier for both sides, if that is what it is and the dry
            // sound is not wanted.
            let one = from == 1.0 && to == 1.0 && was[MIX_AT] == 1.0 && self.now[MIX_AT] == 1.0;
            if one && !self.wide {
                self.chunk(0, &was, l, dry_l);
                r.copy_from_slice(l);
            } else {
                if !self.wide {
                    // The right side's amplifier has been where the left's is.
                    let (first, second) = self.sides.split_at_mut(1);
                    second[0].clone_from(&first[0]);
                    self.wide = true;
                }
                self.chunk(0, &was, l, dry_l);
                self.chunk(1, &was, r, dry_r);
                // Two that become one sag as each has played until now, and that
                // takes a while to even out.
                let apart = l
                    .iter()
                    .zip(&*r)
                    .fold(0.0f32, |m, (l, r)| m.max((l - r).abs()));
                self.wide = !one || apart > 1e-4;
            }
            if let Some(next) = self.next.take() {
                self.rows = next;
            }
            at += n;
        }
        for side in &mut self.sides {
            side.flush();
        }
        if !heard && loudest(left, right) < 1e-6 {
            self.silent += left.len();
            if self.silent > (0.3 * self.sample_rate) as usize {
                self.sides = [Side::new(), Side::new()];
            }
        } else {
            self.silent = 0;
        }
    }

    fn reset(&mut self) {
        self.sides = [Side::new(), Side::new()];
        self.wide = false;
        self.primed = false;
        self.silent = 0;
        self.now = self.target;
        self.gliding = false;
        self.rows = self.design();
    }

    fn memory_samples(&self) -> Option<usize> {
        // It sleeps by itself.
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::shaper::probe::*;
    use super::*;
    use crate::traits::PortId;

    const NAMES: [&str; 4] = ["Clean", "Crunch", "Lead", "Fuzz"];

    /// A plucked string: its harmonics from a pick near the bridge, the higher the
    /// sooner gone.
    fn pluck(hz: f32, level: f32, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames];
        for k in 1..=(6_000.0 / hz) as usize {
            let n = k as f32;
            let size = (n * 0.13 * std::f32::consts::PI).sin().abs() / n;
            let size = size / (1.0 + (n * hz / 2_500.0).powi(2));
            let fall = -(1.2 + 0.015 * n * n) / RATE;
            for (i, o) in out.iter_mut().enumerate() {
                // (Each harmonic starts at a phase of its own.)
                let cycles = (n * hz / RATE) as f64 * i as f64 + 0.37 * (k * k) as f64;
                let x = size * (std::f64::consts::TAU * cycles).sin() as f32;
                *o += x * (fall * i as f32).exp() * (i as f32 / 72.0).min(1.0);
            }
        }
        let scale = level / rms(&out[..4_800.min(frames)]);
        out.iter().map(|x| x * scale).collect()
    }

    fn chord(notes: &[f32], level: f32, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames];
        for hz in notes {
            for (o, x) in out.iter_mut().zip(pluck(*hz, level, frames)) {
                *o += x;
            }
        }
        out
    }

    #[test]
    fn the_cabinets_sound_as_a_microphone_hears_them() {
        let response = |cabinet: f32, hz: f32| {
            let turn = (hz / RATE) as f64;
            let set = [("character", 0.0), ("drive", 0.0), ("cabinet", cabinet)];
            let y = through("amp", &set, &sine(turn, 1e-3, 28_800));
            db(level_at(&y[9_600..], turn))
        };
        for (cabinet, points) in [
            (
                1.0,
                [
                    (60.0, -8.1),
                    (480.0, -2.8),
                    (3_000.0, 5.1),
                    (5_000.0, 2.1),
                    (8_000.0, -11.9),
                ],
            ),
            (
                2.0,
                [
                    (115.0, 4.4),
                    (430.0, -4.5),
                    (2_600.0, 6.8),
                    (5_000.0, 0.4),
                    (8_000.0, -17.3),
                ],
            ),
            (
                3.0,
                [
                    (40.0, -1.7),
                    (80.0, 3.0),
                    (430.0, -3.0),
                    (2_000.0, 3.4),
                    (6_000.0, -14.9),
                ],
            ),
        ] {
            for (hz, want) in points {
                let got = response(cabinet, hz) - response(0.0, hz);
                assert!((got - want).abs() < 0.5, "{cabinet} at {hz} Hz: {got} dB");
            }
        }
    }

    /// The fizz: what is between 8 and 12 kHz, hardly anything however hard it is
    /// driven. Without the cabinet there is plenty.
    #[test]
    fn the_cabinet_takes_the_fizz_away() {
        let x = pluck(110.0, 0.2, 24_000);
        let fizz = |cabinet: f32| {
            let set = [("character", 2.0), ("drive", 0.7), ("cabinet", cabinet)];
            let y = through("amp", &set, &x);
            let line = |k: usize| level_at(&y[4_800..], (k as f32 * 110.0 / RATE) as f64);
            let power = |k: std::ops::Range<usize>| k.map(|k| line(k).powi(2)).sum::<f32>();
            db((power(73..110) / power(1..110)).sqrt())
        };
        let (with, without) = (fizz(2.0), fizz(0.0));
        assert!(with < -60.0 && without > with + 18.0, "{with} {without} dB");
    }

    #[test]
    fn aliases_are_lost_under_the_strings() {
        for (character, drive, hz, most) in [
            (1.0, 0.5, 1_244.0, -70.0),
            (2.0, 0.5, 659.0, -70.0),
            (2.0, 1.0, 1_244.0, -66.0),
            (3.0, 0.5, 659.0, -56.0),
            (3.0, 0.5, 1_244.0, -50.0),
        ] {
            let got = alias("amp", &[("character", character), ("drive", drive)], hz);
            assert!(got < most, "{character} {drive} {hz} Hz: {got} dB");
        }
    }

    #[test]
    fn drive_and_character_do_not_change_the_loudness_much() {
        let sounds = [
            chord(&[82.4, 123.5, 164.8], 0.15, 14_400),
            chord(&[164.8, 207.7, 246.9, 329.6], 0.13, 14_400),
        ];
        for character in 0..4 {
            for drive in [0.0, 0.2, 0.4, 0.6, 0.8, 1.0] {
                for x in &sounds {
                    let set = [("character", character as f32), ("drive", drive)];
                    let y = through("amp", &set, x);
                    let level = db(rms(&y[1_200..]) / 0.25);
                    let name = NAMES[character];
                    assert!(level.abs() < 3.0, "{name} {drive}: {level} dB");
                    assert!(peak(&y) < 1.6, "{name} {drive}: {}", peak(&y));
                }
            }
        }
    }

    #[test]
    fn a_lead_note_sings_and_a_clean_one_dies_away() {
        let x = pluck(220.0, 0.2, 96_000);
        let lost = |y: &[f32]| db(rms(&y[2_400..12_000]) / rms(&y[76_800..86_400]));
        let sung = |character: f32| through("amp", &[("character", character)], &x);
        let (string, clean, lead) = (lost(&x), lost(&sung(0.0)), lost(&sung(2.0)));
        assert!(string > 15.0 && clean > 13.0, "{string} {clean} dB");
        assert!(lead < 7.0, "{lead} dB");
    }

    /// Crunch follows the hand: a soft note stays clean, a hard one breaks up.
    #[test]
    fn the_break_up_is_in_the_playing() {
        let turn = 220.0 / RATE as f64;
        let third = |level: f32| {
            let y = through("amp", &[("cabinet", 0.0)], &sine(turn, level, 28_800));
            db(level_at(&y[9_600..], 3.0 * turn) / level_at(&y[9_600..], turn))
        };
        let (soft, hard) = (third(0.02), third(0.3));
        assert!(soft < -38.0 && hard > -26.0, "{soft} {hard} dB");
    }

    #[test]
    fn one_amplifier_or_one_a_side() {
        let x = pluck(220.0, 0.2, 9_600);
        let quiet = vec![0.0; x.len()];
        let play = |mono: f32| {
            let take = Take {
                module: "amp",
                rate: RATE,
                set: &[("mono", mono)],
                turn: &[],
                inputs: &[(PortId::AudioInput0, &x), (PortId::AudioInput1, &quiet)],
            };
            take.play()
        };
        let [left, right] = play(1.0);
        assert_eq!(left, right);
        let [left, right] = play(0.0);
        assert!(peak(&left) > 0.1 && peak(&right) < 1e-6);
    }

    #[test]
    fn the_dry_sound_is_the_input_a_little_later() {
        let x = pluck(330.0, 0.2, 4_800);
        let y = through("amp", &[("mix", 0.0), ("mono", 0.0)], &x);
        for (y, x) in y[LATENCY..].iter().zip(&x) {
            assert!((y - x).abs() < 1e-6, "{y} {x}");
        }
    }

    #[test]
    fn turning_anything_makes_no_click() {
        let x = sine(110.0 / RATE as f64, 0.2, 19_200);
        for (key, value) in [
            ("character", 0.0),
            ("character", 2.0),
            ("cabinet", 0.0),
            ("cabinet", 3.0),
            ("drive", 1.0),
            ("tight", 300.0),
            ("bass", 12.0),
            ("mono", 0.0),
            ("level", -12.0),
        ] {
            let play = |set: &[(&str, f32)], turn: &[(usize, &str, f32)]| {
                let take = Take {
                    module: "amp",
                    rate: RATE,
                    set,
                    turn,
                    inputs: &[(PortId::AudioInput0, &x), (PortId::AudioInput1, &x)],
                };
                let [left, _] = take.play();
                corner(&left[8_000..14_000])
            };
            let turned = play(&[], &[(9_600, key, value)]);
            let after = play(&[(key, value)], &[]).max(play(&[], &[]));
            assert!(
                turned < 1.5 * after + 8e-3,
                "{key} {value}: {turned} {after}"
            );
        }
    }

    #[test]
    fn the_tone_controls_turn_without_a_click_where_no_cabinet_hides_it() {
        let x = sine(110.0 / RATE as f64, 0.2, 19_200);
        for (key, from, to) in [
            ("treble", 12.0, -12.0),
            ("treble", -3.0, 4.0),
            ("middle", -12.0, 12.0),
        ] {
            let play = |start: f32, turn: &[(usize, &str, f32)]| {
                let take = Take {
                    module: "amp",
                    rate: RATE,
                    set: &[
                        ("character", 0.0),
                        ("drive", 0.0),
                        ("cabinet", 0.0),
                        (key, start),
                    ],
                    turn,
                    inputs: &[(PortId::AudioInput0, &x)],
                };
                let [left, _] = take.play();
                left
            };
            let turned = play(from, &[(9_600, key, to)]);
            let corner = corner(&turned[8_000..14_000]);
            // The step of a click is a sixth of its corner: 45 dB under the sound.
            let limit = 6.0 * 0.0056 * peak(&turned[8_000..]);
            assert!(corner < limit, "{key} {from} to {to}: {corner} {limit}");
        }
    }

    #[test]
    fn two_amplifiers_become_one_without_a_click() {
        // One has worked hard and sags, the other has not.
        let loud = sine(220.0 / RATE as f64, 0.5, 48_000);
        let quiet = sine(220.0 / RATE as f64, 0.014, 48_000);
        let take = Take {
            module: "amp",
            rate: RATE,
            set: &[("mono", 0.0), ("cabinet", 0.0), ("tight", 400.0)],
            turn: &[(9_600, "mono", 1.0)],
            inputs: &[(PortId::AudioInput0, &loud), (PortId::AudioInput1, &quiet)],
        };
        let [left, right] = take.play();
        // When the fade is over, and long after.
        let (fading, still) = (corner(&right[13_000..]), corner(&right[40_000..]));
        assert!(fading < 1.5 * still + 4e-3, "{fading} {still}");
        assert_eq!(left[47_000..], right[47_000..], "one, in the end");
    }

    #[test]
    fn silence_stays_silent_and_the_tail_ends() {
        for character in 0..4 {
            let set = [("character", character as f32), ("drive", 1.0)];
            let y = through("amp", &set, &vec![0.0; 9_600]);
            assert!(peak(&y) < 1e-6, "{}: {}", NAMES[character], peak(&y));
            let mut x = pluck(110.0, 0.3, 12_000);
            x.resize(48_000, 0.0);
            let y = through("amp", &set, &x);
            assert!(peak(&y[24_000..]) < 1e-5, "{}", NAMES[character]);
            assert_eq!(peak(&y[40_000..]), 0.0, "{}", NAMES[character]);
        }
    }
}
