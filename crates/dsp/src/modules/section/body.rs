//! What the strings are on: the bodies of violins, violas, cellos and basses, whose
//! resonances stay where they are while the note moves.

use cubed_simd::f32x4;

use super::players::{Lean, DESKS};
use crate::modules::kit::exp2;

/// The mean of a section of one instrument: where it stops radiating below, its wood, the
/// hollow above that, the hill of its bridge and where it falls off.
struct Instrument {
    /// Hz and how sharp.
    low: [f32; 2],
    /// Hz, how sharp, dB.
    wood: [f32; 3],
    hollow: [f32; 3],
    hill: [f32; 3],
    top: f32,
    /// What gets past that at the very top: the air above a section.
    past: f32,
    /// The note in the middle of its range.
    middle: f32,
}

/// From the basses up.
const INSTRUMENTS: [Instrument; 4] = [
    Instrument {
        low: [32.0, 0.7],
        wood: [63.0, 1.0, 4.5],
        hollow: [280.0, 0.7, 4.0],
        hill: [750.0, 1.2, 2.0],
        top: 1250.0,
        past: 0.012,
        middle: 36.0,
    },
    Instrument {
        low: [85.0, 1.0],
        wood: [180.0, 2.0, 2.0],
        hollow: [1200.0, 2.0, -1.0],
        hill: [2100.0, 1.5, 2.5],
        top: 3000.0,
        past: 0.025,
        middle: 50.0,
    },
    Instrument {
        low: [165.0, 1.0],
        wood: [320.0, 1.2, 2.5],
        hollow: [950.0, 1.8, -1.0],
        hill: [2100.0, 1.2, 4.0],
        top: 4400.0,
        past: 0.045,
        middle: 62.0,
    },
    Instrument {
        low: [250.0, 1.0],
        wood: [490.0, 1.0, 3.0],
        hollow: [1000.0, 1.5, -1.0],
        hill: [2800.0, 0.9, 4.5],
        top: 6700.0,
        past: 0.06,
        middle: 74.0,
    },
];

/// The lowest key of the cellos, the violas and the violins, and how far off that each desk
/// changes over: there is a key where two of the four are violins already.
const CHANGE: [f32; 3] = [41.0, 54.5, 62.5];
const SEAT: [f32; DESKS] = [-1.5, 4.5, -4.5, 1.5];

/// No two desks have the same wood: their bodies' size, and two narrower resonances of each,
/// in parts of the wood's frequency, with their dB.
const BUILD: [f32; DESKS] = [0.97, 1.04, 1.0, 0.94];
const NARROW: [[[f32; 2]; DESKS]; 2] = [
    [[0.82, 4.0], [1.35, 4.0], [1.12, -4.0], [1.6, 4.0]],
    [[3.7, 4.0], [2.9, -4.0], [4.6, 4.0], [3.2, 3.5]],
];

/// Hundreds of small resonances leave no two neighbouring partials of a real instrument equally
/// strong, by 1.5 to 2 dB. Two weak echoes from within it do that: how late, in seconds, with
/// each desk's own share of that, and how strong.
const ECHOES: [(f32, f32); 2] = [(0.001, -0.24), (0.003, -0.24)];
const APART: [f32; DESKS] = [1.0, 0.94, 1.07, 0.98];

const STAGES: usize = 6;

/// How wide the corner of the tops is (the inverse of its sharpness).
const DAMP: f32 = 1.6;

/// How many partials tell how loud a note is.
const PARTIALS: usize = 6;

/// A second-order filter for each desk.
#[derive(Clone, Copy)]
struct Stage {
    b0: f32x4,
    b1: f32x4,
    b2: f32x4,
    a1: f32x4,
    a2: f32x4,
}

#[derive(Clone, Copy)]
enum Shape {
    High,
    Bell(f32),
}

/// Robert Bristow-Johnson's filters: b0, b1, b2, a1, a2.
fn design(shape: Shape, hz: f32, q: f32, sample_rate: f32) -> [f32; 5] {
    let w = std::f32::consts::TAU * (hz / sample_rate).min(0.45);
    let (sin, cos) = w.sin_cos();
    let alpha = sin / (2.0 * q);
    let (b, a) = match shape {
        Shape::High => {
            let b = 0.5 * (1.0 + cos);
            ([b, -2.0 * b, b], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
        }
        Shape::Bell(db) => {
            let a = exp2(db * 0.083_048_2);
            (
                [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
            )
        }
    };
    let scale = 1.0 / a[0];
    [b[0], b[1], b[2], a[1], a[2]].map(|c| c * scale)
}

pub struct Body {
    sample_rate: f32,
    /// The bridges' force: what the slips add up to.
    force: f32x4,
    stages: [Stage; STAGES],
    held: [[f32x4; 2]; STAGES],
    /// Where each desk falls off, in Hz, and the filter that does it.
    top: [f32; DESKS],
    past: [f32; DESKS],
    turn: f32x4,
    /// What came before, for the echoes: frames times desks, around.
    before: Vec<[f32; DESKS]>,
    at: usize,
    late: [[usize; DESKS]; 2],
    slow: [f32x4; 2],
    /// How loud each desk is at each side, and how loud it is to be.
    pan: [f32x4; 2],
    place: [f32x4; 2],
    level: [f32; DESKS],
}

impl Body {
    pub fn new(sample_rate: f32) -> Body {
        let through = Stage {
            b0: f32x4::splat(1.0),
            b1: f32x4::splat(0.0),
            b2: f32x4::splat(0.0),
            a1: f32x4::splat(0.0),
            a2: f32x4::splat(0.0),
        };
        let late = |n: usize| {
            APART.map(|apart| ((ECHOES[n].0 * apart * sample_rate).round() as usize).max(1))
        };
        let room = (ECHOES[1].0 * 1.2 * sample_rate) as usize + 2;
        Body {
            sample_rate,
            before: vec![[0.0; DESKS]; room.next_power_of_two()],
            at: 0,
            late: [late(0), late(1)],
            force: f32x4::splat(0.0),
            stages: [through; STAGES],
            held: [[f32x4::splat(0.0); 2]; STAGES],
            top: [4000.0; DESKS],
            past: [0.0; DESKS],
            turn: f32x4::splat(0.2),
            slow: [f32x4::splat(0.0); 2],
            pan: [f32x4::splat(0.0); 2],
            place: [f32x4::splat(0.0); 2],
            level: [1.0; DESKS],
        }
    }

    pub fn stop(&mut self) {
        self.force = f32x4::splat(0.0);
        self.held = [[f32x4::splat(0.0); 2]; STAGES];
        self.slow = [f32x4::splat(0.0); 2];
        self.before.fill([0.0; DESKS]);
    }

    /// Seats the players of a note: who plays it, on what. Returns what the bodies do to its
    /// first partials.
    pub fn seat(&mut self, hz: f32, size: f32, depth: f32) -> Lean {
        let key = 69.0 + 12.0 * (hz.max(8.0) * (1.0 / 440.0)).log2();
        let mut coefs = [[[0.0f32; DESKS]; 5]; STAGES];
        for desk in 0..DESKS {
            // Smaller bodies are for higher notes: so is the place where they change.
            let at = key + SEAT[desk] - 12.0 * size.log2();
            let who = CHANGE.iter().filter(|change| at >= **change).count();
            let it = &INSTRUMENTS[who];
            let scale = BUILD[desk] / size;
            let bell = |[hz, q, db]: [f32; 3]| {
                design(Shape::Bell(db * depth), hz * scale, q, self.sample_rate)
            };
            let narrow = |n: usize| {
                let [part, db] = NARROW[n][desk];
                bell([it.wood[0] * part, 6.0, db])
            };
            let designs = [
                design(Shape::High, it.low[0] * scale, it.low[1], self.sample_rate),
                bell(it.wood),
                bell(it.hollow),
                bell(it.hill),
                narrow(0),
                narrow(1),
            ];
            for (stage, design) in coefs.iter_mut().zip(designs) {
                for (c, value) in stage.iter_mut().zip(design) {
                    c[desk] = value;
                }
            }
            // Higher notes of an instrument are brighter ones: its corner is as round as the
            // string is short.
            self.top[desk] = it.top * scale * exp2((key - it.middle) * (0.45 / 12.0));
            self.past[desk] = it.past;
        }
        for (stage, c) in self.stages.iter_mut().zip(coefs) {
            let [b0, b1, b2, a1, a2] = c.map(f32x4::from_array);
            *stage = Stage { b0, b1, b2, a1, a2 };
        }
        self.weigh(hz)
    }

    /// Makes every note as loud as the others, wherever its partials fall between the
    /// resonances: what is left of them is the colour.
    fn weigh(&mut self, hz: f32) -> Lean {
        let mut lean = Lean::default();
        let mut power = [1e-6f32; DESKS];
        for partial in 1..=PARTIALS {
            let at = hz * partial as f32;
            if at > 0.45 * self.sample_rate {
                break;
            }
            let [re, im] = self.answer(at);
            // As an ear weighs them, which makes more of what is above 1.5 kHz.
            let high = at * at / (at * at + 2.2e6);
            let share = (1.0 + 1.5 * high) / (partial * partial) as f32;
            for desk in 0..DESKS {
                power[desk] += share * (re[desk] * re[desk] + im[desk] * im[desk]);
            }
            if let Some(heard) = lean.partials.get_mut(partial - 1) {
                *heard = [re, im].map(|part| part.map(|x| x / partial as f32));
            }
            if partial == 1 {
                let turn = |k: usize| im[k].atan2(re[k]) / std::f32::consts::TAU;
                lean.turn = std::array::from_fn(turn);
            }
        }
        // The lowest strings are the weakest: 3 dB down an octave under the cellos' lowest.
        let deep = (hz * (1.0 / 70.0)).min(1.0).sqrt();
        // (A note below all resonances stays quiet: 12 dB is the most.)
        self.level = power.map(|power| deep * (1.0 / power.sqrt()).min(4.0));
        for part in lean.partials.iter_mut().flatten() {
            for desk in 0..DESKS {
                part[desk] *= self.level[desk];
            }
        }
        lean
    }

    /// What each desk's body and top do to a sine: real and imaginary part.
    fn answer(&self, hz: f32) -> [[f32; DESKS]; 2] {
        let w = std::f32::consts::TAU * hz / self.sample_rate;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * s1 * c1, 1.0 - 2.0 * s1 * s1);
        let mut all = [[0.0; DESKS]; 2];
        for desk in 0..DESKS {
            let open = std::f32::consts::PI / self.sample_rate;
            let x = (0.5 * w).tan() / (self.top[desk] * open).min(1.25).tan();
            // The low pass: one over 1 - x^2 + jkx.
            let (a, b) = (1.0 - x * x, DAMP * x);
            let size = 1.0 / (a * a + b * b);
            let (mut re, mut im) = (a * size - self.past[desk], -b * size);
            let (mut er, mut ei) = (1.0, 0.0);
            for (late, (_, strong)) in self.late.iter().zip(ECHOES) {
                let (s, c) = (w * late[desk] as f32).sin_cos();
                er += strong * c;
                ei -= strong * s;
            }
            (re, im) = (re * er - im * ei, re * ei + im * er);
            for stage in &self.stages {
                let [b0, b1, b2, a1, a2] =
                    [stage.b0, stage.b1, stage.b2, stage.a1, stage.a2].map(|c| c.to_array()[desk]);
                let (nr, ni) = (b0 + b1 * c1 + b2 * c2, -b1 * s1 - b2 * s2);
                let (dr, di) = (1.0 + a1 * c1 + a2 * c2, -a1 * s1 - a2 * s2);
                let size = 1.0 / (dr * dr + di * di);
                let (hr, hi) = ((nr * dr + ni * di) * size, (ni * dr - nr * di) * size);
                (re, im) = (re * hr - im * hi, re * hi + im * hr);
            }
            all[0][desk] = re;
            all[1][desk] = im;
        }
        all
    }

    /// `width` of the stage, from one point to all of it. While something sounds it goes
    /// there within a few ticks. Returns how much of each desk is at each side.
    pub fn spread(&mut self, width: f32, gain: f32, at_once: bool) -> [[f32; DESKS]; 2] {
        const PLACE: [f32; DESKS] = [-0.85, 0.3, -0.3, 0.85];
        let side = |sign: f32| {
            PLACE.map(|at| (0.25 * std::f32::consts::PI * (1.0 + sign * width * at)).sin())
        };
        let sides = [side(-1.0), side(1.0)];
        let level = f32x4::from_array(self.level) * f32x4::splat(gain);
        self.place = sides.map(|side| f32x4::from_array(side) * level);
        if at_once {
            self.pan = self.place;
        }
        sides
    }

    /// Once a tick: opens or closes the tops by `octaves`.
    pub fn look(&mut self, octaves: f32) {
        for (pan, place) in self.pan.iter_mut().zip(self.place) {
            *pan += (place - *pan) * f32x4::splat(0.15);
        }
        let open = exp2(octaves) * std::f32::consts::PI / self.sample_rate;
        self.turn = f32x4::from_array(self.top.map(|hz| {
            let w = (hz * open).min(1.25);
            // The tangent, within a thousandth up to there.
            let w2 = w * w;
            w * (15.0 - w2) / (15.0 - 6.0 * w2)
        }));
    }

    /// The slips of the desks, less the ramps between them, through the bodies to both
    /// sides. `ramp` moves in a straight line from the first to the second in a tick of
    /// `tick` frames, of which `done` are gone.
    pub fn play(
        &mut self,
        desks: [&[f32]; DESKS],
        ramp: [[f32; DESKS]; 2],
        done: usize,
        tick: usize,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let v = f32x4::splat;
        let n = left.len();
        let desks = desks.map(|d| &d[..n]);
        let right = &mut right[..n];
        let part = v(1.0 / tick as f32);
        let from = f32x4::from_array(ramp[0]);
        let step = (f32x4::from_array(ramp[1]) - from) * part;
        let mut fall = from + step * v(done as f32 + 0.5);
        // What is left of a slow drift of the sum goes in a tenth of a second.
        let keep = v(1.0 - 10.0 / self.sample_rate);
        let damp = v(DAMP);
        let g = self.turn;
        let one = v(1.0);
        let a1 = one / (one + g * (g + damp));
        let a2 = g * a1;
        let a3 = g * a2;
        let two = v(2.0);
        let past = f32x4::from_array(self.past);
        let mut force = self.force;
        let mut held = self.held;
        let mut slow = self.slow;
        let before = &mut self.before[..];
        let mask = before.len() - 1;
        let mut at = self.at;
        let strong = ECHOES.map(|(_, strong)| v(strong));
        for i in 0..n {
            let slips = f32x4::from_array([desks[0][i], desks[1][i], desks[2][i], desks[3][i]]);
            force = force * keep + slips - fall;
            fall += step;
            let v3 = force - slow[1];
            let v1 = a1 * slow[0] + a2 * v3;
            let v2 = slow[1] + a2 * slow[0] + a3 * v3;
            slow = [two * v1 - slow[0], two * v2 - slow[1]];
            let mut x = v2 - past * force;
            // `mask` is the length less one, so every index is inside.
            at = (at + 1) & mask;
            before[at & mask] = x.to_array();
            for (late, strong) in self.late.iter().zip(strong) {
                let then = |k: usize| before[at.wrapping_sub(late[k]) & mask][k];
                x += strong * f32x4::from_array([then(0), then(1), then(2), then(3)]);
            }
            for (stage, held) in self.stages.iter().zip(held.iter_mut()) {
                let y = stage.b0 * x + held[0];
                held[0] = stage.b1 * x - stage.a1 * y + held[1];
                held[1] = stage.b2 * x - stage.a2 * y;
                x = y;
            }
            let l = (x * self.pan[0]).to_array();
            let r = (x * self.pan[1]).to_array();
            left[i] = (l[0] + l[1]) + (l[2] + l[3]);
            right[i] = (r[0] + r[1]) + (r[2] + r[3]);
        }
        self.force = force;
        self.held = held;
        self.slow = slow;
        self.at = at;
    }

    /// Keeps what has died away out of the denormals, and garbage out of all.
    pub fn flush(&mut self) {
        use crate::modules::kit::flush;
        flush(self.force.as_mut_array());
        for lane in self.held.iter_mut().flatten().chain(&mut self.slow) {
            flush(lane.as_mut_array());
        }
    }
}
