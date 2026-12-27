//! The frets, or the wood, that the string can hit: where they are, and when they matter. The
//! contact itself is worked out in [`Line::run`](super::line::Line::run).

use cubed_simd::cmp::SimdPartialOrd;
use cubed_simd::f32x4;
use cubed_simd::num::SimdFloat;

use super::line::{Line, Place};

/// The frets (or places of a bare fingerboard) the string can hit.
pub const FRETS: usize = 4;

/// The frets under the string.
#[derive(Clone, Copy, Debug)]
pub struct Frets {
    pub(super) place: [Place; FRETS],
    /// Where the string touches, where it should, and where it is. (The two differ when a fret
    /// that moves would push itself into the string: then it waits until the string is clear.)
    pub(super) floor: f32x4,
    pub(super) wanted: f32x4,
    pub(super) height: f32x4,
    /// How stiff the contact is (0: there is none), and what it gives back.
    pub(super) hold: f32x4,
    pub(super) back: f32,
    /// Fraction of the incoming speed lost on contact.
    pub(super) impact: f32x4,
    /// How close they came to each other lately, and for how many frames that was looked at. A
    /// string that swings well clear of the frets is left alone for some round trips.
    pub(super) close: f32x4,
    pub(super) seen: usize,
    pub(super) clear: bool,
}

impl Frets {
    pub fn new() -> Frets {
        let still = f32x4::splat(0.0);
        Frets {
            place: [Place { a: 4, b: 5 }; FRETS],
            floor: still,
            wanted: still,
            height: still,
            hold: still,
            back: 1.0,
            impact: still,
            close: still,
            seen: 0,
            clear: false,
        }
    }
}

impl Line {
    /// Moves a fret to a new place under the string, which a slope of `gap` from the finger on
    /// would just touch. How high the string is there goes along: it does not jump.
    pub fn put_fret(
        &mut self,
        k: usize,
        x: f32,
        gap: f32,
        hold: f32,
        back: f32,
        impact: f32,
        fresh: bool,
    ) {
        let (place, free) = self.room_of(k, self.place(x));
        let hold = if free { hold } else { 0.0 };
        let was = self.frets.place[k];
        let far = place.a.abs_diff(was.a) + place.b.abs_diff(was.b);
        let height = if self.frets.clear {
            0.0
        } else if fresh || far > 12 || self.frets.hold[k] == 0.0 {
            self.height(place)
        } else {
            let sum = |ages: std::ops::Range<usize>| -> f32 {
                ages.map(|age| self.row(age + 1)[0]).sum()
            };
            self.frets.height[k] + sum(place.a..was.a.max(place.a)) - sum(was.a..place.a.max(was.a))
                + sum(was.b..place.b.max(was.b))
                - sum(place.b..was.b.max(place.b))
        };
        self.frets.place[k] = place;
        // (Out of reach of a string too short to have a place for it.)
        let span = if free {
            (place.b - place.a) as f32
        } else {
            f32::MAX
        };
        self.frets.wanted[k] = -gap * (self.period - span);
        self.lay(k, height, fresh);
        // From how hard it is to what a frame of it does, worked out at the frame's end.
        let half = 0.5 * hold;
        self.frets.hold[k] = half / (1.0 + half);
        self.frets.impact[k] = if hold > 0.0 { impact } else { 0.0 };
        self.frets.back = back;
    }

    /// Fret `k` finds the string at `height`: no deeper in it than it was, or the move would push.
    pub(super) fn lay(&mut self, k: usize, height: f32, fresh: bool) {
        let frets = &mut self.frets;
        let deep = if fresh {
            0.0
        } else {
            (frets.floor[k] - frets.height[k]).max(0.0)
        };
        frets.height[k] = height;
        frets.floor[k] = frets.wanted[k].min(height + deep);
    }

    /// A place of its own for fret `k`, and whether there is one: how high the string is there is
    /// counted from what passes, and only the fret's own push may be among that.
    pub(super) fn room_of(&self, k: usize, mut place: Place) -> (Place, bool) {
        let mut taken = [0; FRETS + 4];
        taken[..k].copy_from_slice(&self.frets.place.map(|p| p.a)[..k]);
        taken[k] = self.hand.a;
        for (taken, touch) in taken[k + 1..].iter_mut().zip(self.touch) {
            *taken = if touch.1 > 0.0 { touch.0.a } else { 0 };
        }
        if self.feed.goal != 0.0 || self.feed.push != 0.0 {
            taken[k + 3] = self.driven().a;
        }
        while taken.contains(&place.a) {
            place.a += 1;
            place.b -= 1;
        }
        (place, place.a < place.b)
    }

    /// The string may hit the frets again.
    pub(super) fn watch(&mut self) {
        self.frets.close = f32x4::splat(-1e9);
        self.frets.seen = 0;
        if std::mem::replace(&mut self.frets.clear, false) {
            for k in 0..FRETS {
                self.lay(k, self.height(self.frets.place[k]), true);
            }
        }
    }

    /// How hard the string pressed on the frets in each of the last `n` frames.
    pub fn pressed(&self, n: usize) -> impl Iterator<Item = f32> + '_ {
        let hits = self.late.hits();
        self.late.frets[..n]
            .iter()
            .map(move |force| if hits { force.reduce_sum() } else { 0.0 })
    }

    /// Whether the frets count in the next `n` frames.
    pub(super) fn hits(&mut self, n: usize, pushed: bool) -> bool {
        if !self.frets.hold.simd_gt(f32x4::splat(0.0)).any() {
            return false;
        }
        self.frets.seen += n;
        let trips = self.frets.seen / self.cells.max(1);
        if pushed {
            self.watch();
        } else if self.frets.clear {
            if trips > 6 {
                self.watch();
            }
        } else if trips >= 2 {
            // Clear by a third of the way.
            let room = self.frets.close - self.frets.wanted * f32x4::splat(0.35);
            self.frets.clear = !room.simd_gt(f32x4::splat(0.0)).any();
            self.frets.close = f32x4::splat(-1e9);
            self.frets.seen = 0;
        }
        // What waits for the string to be out of the way.
        let frets = &mut self.frets;
        frets.floor = frets.floor.simd_max(frets.height).simd_min(frets.wanted);
        !self.frets.clear
    }
}
