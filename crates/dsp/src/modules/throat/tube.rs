//! What is above the folds: a tube of sixteen pieces from the larynx to the lips, and a nose
//! beside it.
//!
//! The waves run up and down as in Kelly and Lochbaum's model of speech (1962). Two things
//! are done otherwise. The tube has its own clock: a step is the time sound needs for one
//! piece (or for a small part of one, in a long throat), so that a throat of any length is
//! exactly as long as it says, may grow while it sounds, and is the same at every sample
//! rate; what comes out of the lips is read off at the synth's rate. And the waves are
//! weighed by the root of the area they are in, so that where two pieces meet they are only
//! turned, never made louder: however tongue and lips move, the tube cannot give back more
//! than it was given.

use cubed_simd::f32x4;

/// Pieces of a tube, and of the nose. A small throat has half as many, a tiny one a quarter.
pub const PIECES: usize = 16;
pub const NOSE: usize = 8;
/// The most steps a wave needs through one piece.
const DEEPEST: usize = 64;
/// Room for a shift by one over the end.
const ROW: usize = PIECES + 4;

/// The shape at a tick: what the places where pieces meet do to a wave.
#[derive(Clone, Copy)]
pub struct Shape {
    /// Turned back, and let through; the last belongs to no place.
    back: [f32x4; PIECES / 4],
    on: [f32x4; PIECES / 4],
    /// The three ways at the velum: throat, mouth, nose.
    velum: [f32; 3],
    /// The lips' low-pass: what is under it comes back into the mouth.
    lips: f32,
    /// Where the noise of a narrow place is made, and how much of it.
    hiss: [f32x4; PIECES / 4],
    pub hissing: f32,
    /// What a piece leaves of a wave.
    keep: f32,
}

impl Shape {
    pub const CLOSED: Shape = Shape {
        back: [f32x4::splat(0.0); PIECES / 4],
        on: [f32x4::splat(1.0); PIECES / 4],
        velum: [0.7, 0.7, 0.0],
        lips: 0.5,
        hiss: [f32x4::splat(0.0); PIECES / 4],
        hissing: 0.0,
        keep: 0.99,
    };

    /// From the area of each piece in square centimetres at a man's size, the nose's
    /// opening (0 shut), the lips' low-pass, and what a piece keeps of a wave.
    pub fn of(area: &[f32], nose: f32, lips: f32, keep: f32) -> Shape {
        let mut shape = Shape {
            lips,
            keep,
            ..Shape::CLOSED
        };
        let n = area.len().min(PIECES);
        let mut back = [0.0; PIECES];
        for (back, pair) in back.iter_mut().zip(area[..n].windows(2)) {
            *back = (pair[0] - pair[1]) / (pair[0] + pair[1]);
        }
        let on = back.map(|x: f32| (1.0 - x * x).sqrt());
        shape.back = lanes(&back);
        shape.on = lanes(&on);
        let (a, b) = (area[n / 2 - 1], area[n / 2]);
        let all = 1.0 / (a + b + nose);
        shape.velum = [(a * all).sqrt(), (b * all).sqrt(), (nose * all).sqrt()];
        shape
    }

    /// A noise at `at` (0 larynx, 1 lips) of the first `n` pieces.
    pub fn hiss(&mut self, n: usize, at: f32, amount: f32) {
        let mut hiss = [0.0; PIECES];
        let at = (at * n as f32 - 1.0).max(0.0).min(n as f32 - 2.001);
        let i = at as usize;
        hiss[i] = 1.0 - (at - i as f32);
        hiss[i + 1] = at - i as f32;
        self.hiss = lanes(&hiss);
        self.hissing = amount;
    }

    pub fn has_nose(&self) -> bool {
        self.velum[2] > 1e-3
    }

    pub fn toward(&self, to: &Shape, part: f32) -> Shape {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        let parts = f32x4::splat(part);
        let all = |a: &[f32x4; PIECES / 4], b: &[f32x4; PIECES / 4]| {
            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * parts)
        };
        Shape {
            back: all(&self.back, &to.back),
            on: all(&self.on, &to.on),
            velum: std::array::from_fn(|i| mix(self.velum[i], to.velum[i])),
            lips: mix(self.lips, to.lips),
            hiss: all(&self.hiss, &to.hiss),
            hissing: mix(self.hissing, to.hissing),
            keep: mix(self.keep, to.keep),
        }
    }
}

fn lanes(x: &[f32; PIECES]) -> [f32x4; PIECES / 4] {
    std::array::from_fn(|v| load(x, 4 * v))
}

type Row = [f32; ROW];

pub struct Tube {
    /// Waves to the lips (at the entrance of their piece) and to the larynx (at its end), by
    /// the step they were sent.
    up: Vec<Row>,
    down: Vec<Row>,
    nose_up: Vec<[f32; NOSE + 4]>,
    nose_down: Vec<[f32; NOSE + 4]>,
    at: usize,
    /// Steps a wave takes through a piece, a power of two.
    deep: usize,
    /// Pieces in use: 16, 8 or 4.
    pieces: usize,
    lips: [f32; 2],
    tip: [f32; 2],
    /// The wave that comes back to the folds.
    pub back: f32,
}

#[inline(always)]
fn load(from: &[f32], at: usize) -> f32x4 {
    f32x4::from_array([from[at], from[at + 1], from[at + 2], from[at + 3]])
}

#[inline(always)]
fn store(x: f32x4, to: &mut [f32], at: usize) {
    to[at..at + 4].copy_from_slice(x.as_array());
}

impl Tube {
    pub fn new() -> Tube {
        Tube {
            up: vec![[0.0; ROW]; DEEPEST],
            down: vec![[0.0; ROW]; DEEPEST],
            nose_up: vec![[0.0; NOSE + 4]; DEEPEST],
            nose_down: vec![[0.0; NOSE + 4]; DEEPEST],
            at: 0,
            deep: 1,
            pieces: PIECES,
            lips: [0.0; 2],
            tip: [0.0; 2],
            back: 0.0,
        }
    }

    pub fn silence(&mut self) {
        for row in self.up.iter_mut().chain(&mut self.down) {
            *row = [0.0; ROW];
        }
        for row in self.nose_up.iter_mut().chain(&mut self.nose_down) {
            *row = [0.0; NOSE + 4];
        }
        self.lips = [0.0; 2];
        self.tip = [0.0; 2];
        self.back = 0.0;
    }

    pub fn pieces(&self) -> usize {
        self.pieces
    }

    /// Steps from the larynx to the lips.
    pub fn steps(&self) -> usize {
        self.pieces * self.deep
    }

    /// Another number of pieces: for a tube that is silent.
    pub fn rebuild(&mut self, pieces: usize) {
        self.pieces = pieces;
        self.silence();
    }

    /// Takes `deep` steps through a piece from now on, the waves in it kept: twice as many
    /// are read between those that are there, half as many are every other one.
    pub fn deepen(&mut self, deep: usize) {
        let deep = deep.min(DEEPEST);
        while self.deep < deep {
            let n = self.deep;
            fn finer<const N: usize>(rows: &mut [[f32; N]], n: usize, at: usize) {
                // From the oldest on, made straight first.
                rows[..n].rotate_left(at % n);
                for i in (0..n).rev() {
                    let next = if i + 1 < n { rows[i + 1] } else { rows[i] };
                    let this = rows[i];
                    rows[2 * i] = this;
                    rows[2 * i + 1] = std::array::from_fn(|k| 0.5 * (this[k] + next[k]));
                }
            }
            for rows in [&mut self.up, &mut self.down] {
                finer(rows, n, self.at);
            }
            for rows in [&mut self.nose_up, &mut self.nose_down] {
                finer(rows, n, self.at);
            }
            self.at = 0;
            self.deep *= 2;
        }
        while self.deep > deep.max(1) {
            let n = self.deep;
            fn coarser<const N: usize>(rows: &mut [[f32; N]], n: usize, at: usize) {
                rows[..n].rotate_left(at % n);
                for i in 0..n / 2 {
                    let (a, b) = (rows[2 * i], rows[2 * i + 1]);
                    rows[i] = std::array::from_fn(|k| 0.5 * (a[k] + b[k]));
                }
            }
            for rows in [&mut self.up, &mut self.down] {
                coarser(rows, n, self.at);
            }
            for rows in [&mut self.nose_up, &mut self.nose_down] {
                coarser(rows, n, self.at);
            }
            self.at = 0;
            self.deep /= 2;
        }
    }

    /// One step: `into` sets out from the folds, and what the lips and the nostrils send into
    /// the air is returned.
    #[inline(always)]
    pub fn step<const LANES: usize>(
        &mut self,
        shape: &Shape,
        nose: bool,
        hisses: bool,
        into: f32,
        noise: f32,
    ) -> f32 {
        let at = self.at & (self.deep - 1);
        self.at = at + 1;
        let keep = f32x4::splat(shape.keep);
        // What was sent `deep` steps ago arrives.
        let up = &mut self.up[at];
        let down = &mut self.down[at];
        let last = 4 * LANES - 1;
        let (a, b) = (up[last] * shape.keep, down[0] * shape.keep);
        let mid = 2 * LANES - 1;
        let (from_throat, from_mouth) = (up[mid] * shape.keep, down[mid + 1] * shape.keep);
        self.back = b;
        let mut sent = [[f32x4::splat(0.0); 4]; 2];
        for v in 0..LANES {
            let (a, b) = (load(up, 4 * v) * keep, load(down, 4 * v + 1) * keep);
            let (back, on) = (shape.back[v], shape.on[v]);
            sent[0][v] = on * a - back * b;
            sent[1][v] = back * a + on * b;
        }
        if hisses {
            for v in 0..LANES {
                let n = shape.hiss[v] * f32x4::splat(noise);
                sent[0][v] += n;
                sent[1][v] -= n;
            }
        }
        for v in 0..LANES {
            store(sent[0][v], up, 4 * v + 1);
            store(sent[1][v], down, 4 * v);
        }
        up[0] = into;
        // The lips: lows come back upside down, highs go out.
        self.lips[1] += shape.lips * (a + self.lips[0] - 2.0 * self.lips[1]);
        self.lips[0] = a;
        let turned = -0.985 * self.lips[1];
        down[last] = turned;
        // (The last lane's shift wrote past the end.)
        down[last + 1] = 0.0;
        let mut out = a + turned;
        if nose {
            let up_nose = &mut self.nose_up[at];
            let down_nose = &mut self.nose_down[at];
            let damp = 0.985 * shape.keep;
            let from_nose = down_nose[0] * damp;
            let [t, m, n] = shape.velum;
            let meet = 2.0 * (t * from_throat + m * from_mouth + n * from_nose);
            down[mid] = t * meet - from_throat;
            up[mid + 1] = m * meet - from_mouth;
            let end = 2 * LANES - 1;
            let a = up_nose[end] * damp;
            // A plain tube, as long as half the throat: only its ends turn a wave.
            for i in (1..=end).rev() {
                up_nose[i] = up_nose[i - 1] * damp;
            }
            for i in 0..end {
                down_nose[i] = down_nose[i + 1] * damp;
            }
            up_nose[0] = n * meet - from_nose;
            self.tip[1] += 0.45 * (a + self.tip[0] - 2.0 * self.tip[1]);
            self.tip[0] = a;
            let turned = -0.96 * self.tip[1];
            down_nose[end] = turned;
            out += a + turned;
        }
        out
    }

    /// Once a block: what has died away is nothing.
    pub fn flush(&mut self) {
        let rows = self.up[..self.deep].iter_mut();
        for row in rows.chain(&mut self.down[..self.deep]) {
            super::super::kit::flush(row);
        }
        let rows = self.nose_up[..self.deep].iter_mut();
        for row in rows.chain(&mut self.nose_down[..self.deep]) {
            super::super::kit::flush(row);
        }
        super::super::kit::flush(&mut self.lips);
        super::super::kit::flush(&mut self.tip);
        super::super::kit::flush(std::slice::from_mut(&mut self.back));
    }

    /// Whether the nose has something in it still.
    pub fn nose_rings(&self) -> bool {
        self.tip[0].abs() + self.tip[1].abs() > 1e-6
    }

    /// The loudest wave in it.
    pub fn loudest(&self) -> f32 {
        let rows = self.up[..self.deep].iter().chain(&self.down[..self.deep]);
        rows.flatten().fold(0.0, |m, x| m.max(x.abs()))
    }
}
