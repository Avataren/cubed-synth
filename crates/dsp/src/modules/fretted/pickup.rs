//! The magnetic pickups: what they hear of the string, a wave on its way out and the same on its
//! way back.

use cubed_simd::f32x4;
use cubed_simd::num::SimdFloat;

use super::frets::LANES;
use super::line::{Line, Place, Two, SHORTEST, SIDE, TICK};

/// What listens: a coil over a place that need not be a whole row, and where it was a tick ago.
#[derive(Clone, Copy, Debug, Default)]
pub struct Coil {
    pub(super) now: Two,
    pub(super) was: Two,
}

/// What pushed the string in the last frames: the hand, the frets, what lies on it, the
/// loudspeaker. The pickups read a stretch of frames at once, and may only hear a push from the
/// frame on in which it was made.
#[derive(Clone, Copy, Debug)]
pub struct Late {
    hand: Option<[Two; TICK]>,
    pub(super) frets: [[f32x4; LANES]; TICK],
    pub(super) touch: [[Two; TICK]; 2],
    pub(super) feed: [f32; TICK],
    /// How many vectors of frets counted.
    hits: usize,
    touched: bool,
    feeds: bool,
}

impl Default for Late {
    fn default() -> Late {
        Late {
            hand: None,
            frets: [[f32x4::splat(0.0); LANES]; TICK],
            touch: [[[0.0; 2]; TICK]; 2],
            feed: [0.0; TICK],
            hits: 0,
            touched: false,
            feeds: false,
        }
    }
}

impl Late {
    pub(super) fn begin(&mut self, push: Option<&[Two]>, hits: usize, touched: bool, feeds: bool) {
        self.hand = push.map(|push| {
            let mut all = [[0.0; 2]; TICK];
            all[..push.len()].copy_from_slice(push);
            all
        });
        (self.hits, self.touched, self.feeds) = (hits, touched, feeds);
    }

    pub(super) fn hits(&self) -> usize {
        self.hits
    }

    pub(super) fn any(&self) -> bool {
        self.hand.is_some() || self.hits > 0 || self.touched || self.feeds
    }
}

impl Line {
    /// The rows that came by `whole` frames from the finger in the last `n` frames, as they are
    /// now, and the one before.
    fn passed(&self, whole: usize, n: usize) -> &[Two] {
        let first = (self.at - n).saturating_sub(whole + 1);
        &self.wave[first..first + n + 1]
    }

    /// The rows that a listener `whole` frames from the finger met in the last `n` frames (the
    /// first is the one before), as they were when they came by.
    pub(super) fn met(&self, whole: usize, n: usize, rows: &mut [Two; TICK + 1]) {
        rows[..n + 1].copy_from_slice(self.passed(whole, n));
        let late = &self.late;
        let mut undo = |place: Place, by: &dyn Fn(usize) -> Two| {
            for (age, sign) in [(place.a, 1.0), (place.b, -1.0)] {
                if age > whole && age <= whole + n {
                    let ahead = age - whole - 1;
                    for (row, i) in rows.iter_mut().zip(ahead..n) {
                        let by = by(i);
                        *row = [row[0] - sign * by[0], row[1] - sign * by[1]];
                    }
                }
            }
        };
        if let Some(hand) = &late.hand {
            undo(self.hand, &|i| hand[i]);
        }
        for lane in 0..late.hits.min(LANES) {
            for k in 0..4 {
                undo(self.frets.place[4 * lane + k], &|i| {
                    [late.frets[i][lane][k], 0.0]
                });
            }
        }
        if late.touched {
            for ((place, takes), by) in self.touch.iter().zip(&late.touch) {
                if *takes > 0.0 {
                    undo(*place, &|i| by[i]);
                }
            }
        }
        if late.feeds {
            undo(self.driven(), &|i| [late.feed[i], 0.0]);
        }
    }

    /// Puts coil `c` of pickup `p` over `x`, there in `n` frames.
    pub fn put_coil(&mut self, p: usize, c: usize, x: f32, fresh: bool) {
        let n = self.way.max(SHORTEST);
        let a = (0.5 * (n - x * self.period)).max(1.0);
        let b = (n - a).max(1.0);
        let coil = &mut self.coils[p][c];
        // (Straight there if it is far: nobody moves a pickup that fast.)
        let jump = fresh || (a - coil.now[0]).abs() > 4.0;
        coil.was = if jump { [a, b] } else { coil.now };
        coil.now = [a, b];
    }

    /// The hand at `x`, clear of the coils: on the one side of each or on the other, whichever
    /// changes less. (A coil that met the hand on the wave's way out and not on its way back
    /// would hear a string move that is held still.)
    pub fn hand_at(&self, x: f32) -> Place {
        let first = self.place(x);
        let count = if self.twin { 2 } else { 1 };
        let clear = |place: Place| {
            (0..2).filter(|p| self.blend[*p] > 0.0).all(|p| {
                self.coils[p][..count].iter().all(|coil| {
                    let [a, b] = coil.now;
                    (a + 0.5 - place.a as f32).abs() >= 1.6
                        && (b + 0.5 - place.b as f32).abs() >= 1.6
                })
            })
        };
        let span = |place: Place| (place.b - place.a) as f32;
        let mut best = (f32::MAX, first);
        // Towards the bridge its tone changes the sooner the nearer it is.
        for a in first.a.saturating_sub(8).max(4)..=first.a + 8 {
            if 2 * a >= self.cells {
                break;
            }
            let place = Place {
                a,
                b: self.cells - a,
            };
            let ratio = span(place) / span(first).max(1.0);
            let change = ratio.max(1.0 / ratio);
            if change < best.0 && clear(place) {
                best = (change, place);
            }
        }
        best.1
    }

    /// How far the string is from rest over the pickups, once it has been pulled.
    pub fn settle_swing(&mut self) {
        for p in 0..2 {
            let [a, b] = self.coils[p][0].now;
            let (a, b) = (a as usize, b as usize);
            let count = if self.twin { 2.0 } else { 1.0 };
            self.swing[p] = count * self.height(Place { a, b: b.max(a) });
        }
    }

    /// Where the loudspeaker finds the string: over the first pickup.
    pub(super) fn driven(&self) -> Place {
        let [a, b] = self.coils[0][0].now;
        Place {
            a: (a as usize).max(1),
            b: (b as usize).max(1),
        }
    }

    /// What the pickups hear of the last `n` frames.
    pub(super) fn listen(&mut self, n: usize, heard: &mut [f32]) {
        heard.fill(0.0);
        let (near, leak) = (self.near, self.leak);
        let (mut rows, late) = ([[0.0; 2]; TICK + 1], self.late.any());
        for p in 0..2 {
            let blend = self.blend[p];
            if blend == 0.0 {
                continue;
            }
            // Up and down, and sideways, two frames in a row.
            let mut sum = [f32x4::splat(0.0); TICK / 2];
            let count = if self.twin { 2 } else { 1 };
            for c in 0..count {
                let coil = self.coils[p][c];
                for (leg, sign) in [(0, 1.0), (1, -1.0)] {
                    let mut hear = |place: f32, to: f32, how: f32, by: f32| {
                        let whole = place as usize;
                        let from = if late || n < TICK {
                            self.met(whole, n, &mut rows);
                            &rows[..]
                        } else {
                            self.passed(whole, n)
                        };
                        let step = (to - place) / TICK as f32;
                        let mut part = pair(place - whole as f32, step);
                        let mut much = pair(how, by);
                        let (step, by) = (f32x4::splat(2.0 * step), f32x4::splat(2.0 * by));
                        let from = &from.as_flattened()[..2 * TICK + 2];
                        for (i, sum) in sum.iter_mut().enumerate() {
                            let old = f32x4::from_slice(&from[4 * i..]);
                            let new = f32x4::from_slice(&from[4 * i + 2..]);
                            *sum += much * (new + part * (old - new));
                            part += step;
                            much += by;
                        }
                    };
                    let (was, now) = (coil.was[leg], coil.now[leg]);
                    if (was - now).abs() < 0.3 {
                        // (A little beyond the two rows is as good as between them.)
                        hear(was, now, sign, 0.0);
                    } else {
                        hear(was, was, sign, -sign / TICK as f32);
                        hear(now, now, 0.0, sign / TICK as f32);
                    }
                }
                self.coils[p][c].was = coil.now;
            }
            let [mut up, mut side, mut swings] = [[0.0f32; TICK]; 3];
            let mut swing = self.swing[p];
            for (i, sum) in sum.into_iter().enumerate() {
                let [u, s, next, beside] = sum.to_array();
                for (i, u, s) in [(2 * i, u, s), (2 * i + 1, next, beside)] {
                    swing = swing * leak + u;
                    (up[i], side[i], swings[i]) = (u, s, swing);
                }
            }
            self.swing[p] = swings[n - 1];
            let much = f32x4::splat(blend / count as f32);
            let near = f32x4::splat(near / count as f32);
            let (one, sideways) = (f32x4::splat(1.0), f32x4::splat(SIDE));
            for i in (0..n).step_by(4) {
                // The nearer to the magnet, the more of its field a swing cuts.
                let gap = one + near * f32x4::from_slice(&swings[i..]);
                let gap = gap.simd_max(f32x4::splat(0.45));
                let x = f32x4::from_slice(&up[i..]) / (gap * gap);
                let x = much * (x + sideways * f32x4::from_slice(&side[i..]));
                for (heard, x) in heard[i..].iter_mut().zip(x.to_array()) {
                    *heard += x;
                }
            }
        }
    }
}

/// The values of two frames in a row, for both directions.
fn pair(x: f32, step: f32) -> f32x4 {
    f32x4::from_array([x, x, x + step, x + step])
}
