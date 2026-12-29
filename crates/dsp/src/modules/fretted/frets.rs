//! The frets, or the wood, that the string can hit: where they are, and when they matter. The
//! contact itself is worked out in [`Line::run`](super::line::Line::run).
//!
//! There are two ways to have them. A few places, on a slope from the finger on, stand for all of
//! them and are there all the time. Or each fret is there, as high as on a neck, and counts for
//! one round of hits after a stroke ([`Round`]).

use cubed_simd::cmp::SimdPartialOrd;
use cubed_simd::f32x4;
use cubed_simd::num::SimdFloat;

use super::line::{Line, Place};

/// The places that stand for all frets (or for a bare fingerboard).
pub const FEW: usize = 4;
/// All the frets there can be, and how many vectors of four that is.
pub const LANES: usize = 5;
pub const FRETS: usize = 4 * LANES;
/// How long a round of hits is, in round trips. (A string that comes down on the frets once is
/// thrown ahead once, and stays in tune. If it hits them again in the next trip, and again, each
/// trip is that much shorter, and the note begins up to a semitone sharp. The hits of one trip are
/// over in a quarter of it; from four fifths on the next ones would count.)
const ROUND: f32 = 0.5;
/// For how many trips a string that was let go may take to reach the frets. (One that has not by
/// then swings clear of them.)
const REACHES: f32 = 3.0;

/// When the frets count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Round {
    /// Whenever the string is near them: the few places do.
    Always,
    /// Until the string has hit one, and for so many frames at most.
    Awaited(f32),
    /// For so many frames yet: it has.
    Begun(f32),
    /// No more, until the next stroke.
    Over,
}

/// One fret, for [`Line::put_fret`].
#[derive(Clone, Copy, Debug)]
pub struct Fret {
    /// Where it is, on the way from the bridge to the finger.
    pub x: f32,
    pub under: Under,
    /// How stiff the contact is, and what it gives back.
    pub hold: f32,
    pub back: f32,
    /// Fraction of the incoming speed lost on contact.
    pub impact: f32,
}

/// How far a fret is under the string.
#[derive(Clone, Copy, Debug)]
pub enum Under {
    /// On a slope from the finger on, that a string pulled aside by so much would just touch.
    Slope(f32),
    /// So far.
    Deep(f32),
}

/// The frets under the string.
#[derive(Clone, Copy, Debug)]
pub struct Frets {
    pub(super) place: [Place; FRETS],
    pub(super) round: Round,
    /// Where the string touches, where it should, and where it is. (The two differ when a fret
    /// that moves would push itself into the string: then it waits until the string is clear.)
    pub(super) floor: [f32x4; LANES],
    pub(super) wanted: [f32x4; LANES],
    pub(super) height: [f32x4; LANES],
    /// How stiff the contact is (0: there is none), and what it gives back.
    pub(super) hold: [f32x4; LANES],
    pub(super) back: f32,
    /// Fraction of the incoming speed lost on contact.
    pub(super) impact: [f32x4; LANES],
    /// How close the few came to it lately, and for how many frames that was looked at. A
    /// string that swings well clear of them is left alone for some round trips.
    pub(super) close: f32x4,
    pub(super) seen: usize,
    pub(super) clear: bool,
}

impl Frets {
    pub fn new() -> Frets {
        let still = [f32x4::splat(0.0); LANES];
        Frets {
            place: [Place { a: 4, b: 5 }; FRETS],
            round: Round::Always,
            floor: still,
            wanted: still,
            height: still,
            hold: still,
            back: 1.0,
            impact: still,
            close: still[0],
            seen: 0,
            clear: false,
        }
    }

    /// A stroke begins on a string whose round trip is `period` frames: with each fret under it,
    /// or with the few places.
    pub fn stroke(&mut self, each: bool, period: f32) {
        self.round = if each {
            Round::Awaited(REACHES * period)
        } else {
            Round::Always
        };
    }

    /// The places in use.
    pub(super) fn in_use(&self) -> usize {
        if self.round == Round::Always {
            FEW
        } else {
            FRETS
        }
    }

    /// For how many of the next `n` frames each fret counts.
    pub(super) fn left(&self, n: usize) -> usize {
        match self.round {
            Round::Always => n,
            Round::Awaited(left) | Round::Begun(left) => n.min(left.max(0.0) as usize),
            Round::Over => 0,
        }
    }

    /// `n` frames are over, and the string first hit a fret in frame `hit` of them.
    pub(super) fn pass(&mut self, n: usize, hit: Option<usize>, period: f32) {
        self.round = match (self.round, hit) {
            (Round::Awaited(_), Some(hit)) => {
                Round::Begun((ROUND * period).round() - (n - hit) as f32)
            }
            (Round::Awaited(left), None) => Round::Awaited(left - n as f32),
            (Round::Begun(left), _) => Round::Begun(left - n as f32),
            (round, _) => round,
        };
        if let Round::Awaited(left) | Round::Begun(left) = self.round {
            if left < 1.0 {
                self.round = Round::Over;
            }
        }
    }
}

impl Line {
    /// Moves a fret to a new place under the string. How high the string is there goes along: it
    /// does not jump.
    pub fn put_fret(&mut self, k: usize, fret: &Fret, fresh: bool) {
        let (place, free) = self.room_of(k, self.place(fret.x));
        let hold = if free { fret.hold } else { 0.0 };
        let (lane, j) = (k / 4, k % 4);
        let each = self.frets.round != Round::Always;
        if each && !free {
            self.no_fret(k);
            return;
        }
        let was = self.frets.place[k];
        let far = place.a.abs_diff(was.a) + place.b.abs_diff(was.b);
        let counts = |k: usize| {
            self.frets.hold[k / 4][k % 4] != 0.0 || self.frets.impact[k / 4][k % 4] != 0.0
        };
        let height = if self.frets.clear {
            0.0
        } else if fresh && each && k > 0 && counts(k - 1) {
            // (Under a string that has a row of them the next one is not far.)
            self.moved_to(place, k - 1)
        } else if fresh || far > 12 || !counts(k) {
            self.height(place)
        } else {
            self.moved_to(place, k)
        };
        self.frets.place[k] = place;
        // (Out of reach of a string too short to have a place for it.)
        self.frets.wanted[lane][j] = match fret.under {
            Under::Slope(gap) if free => -gap * (self.period - (place.b - place.a) as f32),
            Under::Slope(gap) => -gap * (self.period - f32::MAX),
            Under::Deep(deep) => -deep,
        };
        self.lay(k, height, fresh);
        // From how hard it is to what a frame of it does, worked out at the frame's end.
        let half = 0.5 * hold;
        self.frets.hold[lane][j] = half / (1.0 + half);
        self.frets.impact[lane][j] = if hold > 0.0 || each { fret.impact } else { 0.0 };
        self.frets.back = fret.back;
    }

    /// There is no fret `k`.
    pub fn no_fret(&mut self, k: usize) {
        self.frets.place[k] = Place { a: 4, b: 5 };
        self.frets.hold[k / 4][k % 4] = 0.0;
        self.frets.impact[k / 4][k % 4] = 0.0;
    }

    /// How far the string is from rest at `place`, from how far it is at fret `k`.
    fn moved_to(&self, place: Place, k: usize) -> f32 {
        let was = self.frets.place[k];
        let sum =
            |ages: std::ops::Range<usize>| -> f32 { ages.map(|age| self.row(age + 1)[0]).sum() };
        self.frets.height[k / 4][k % 4] + sum(place.a..was.a.max(place.a))
            - sum(was.a..place.a.max(was.a))
            + sum(was.b..place.b.max(was.b))
            - sum(place.b..was.b.max(place.b))
    }

    /// Fret `k` finds the string at `height`: no deeper in it than it was, or the move would push.
    pub(super) fn lay(&mut self, k: usize, height: f32, fresh: bool) {
        let frets = &mut self.frets;
        let (lane, j) = (k / 4, k % 4);
        let deep = if fresh {
            0.0
        } else {
            (frets.floor[lane][j] - frets.height[lane][j]).max(0.0)
        };
        frets.height[lane][j] = height;
        frets.floor[lane][j] = frets.wanted[lane][j].min(height + deep);
    }

    /// A place of its own for fret `k`, and whether there is one: how high the string is there is
    /// counted from what passes, and only the fret's own push may be among that.
    pub(super) fn room_of(&self, k: usize, mut place: Place) -> (Place, bool) {
        let mut taken = [0; FRETS + 4];
        for (taken, fret) in taken[..k].iter_mut().zip(&self.frets.place) {
            *taken = fret.a;
        }
        taken[k] = self.hand.a;
        for (taken, touch) in taken[k + 1..].iter_mut().zip(self.touch) {
            *taken = if touch.1 > 0.0 { touch.0.a } else { 0 };
        }
        if self.feed.goal != 0.0 || self.feed.push != 0.0 {
            taken[k + 3] = self.driven().a;
        }
        let taken = &taken[..k + 4];
        let each = self.frets.round != Round::Always;
        while taken.contains(&place.a) && (place.a < place.b || !each) {
            place.a += 1;
            place.b -= 1;
        }
        (place, place.a < place.b)
    }

    /// The string may hit the few places again.
    pub(super) fn watch(&mut self) {
        self.frets.close = f32x4::splat(-1e9);
        self.frets.seen = 0;
        if std::mem::replace(&mut self.frets.clear, false) {
            for k in 0..FEW {
                self.lay(k, self.height(self.frets.place[k]), true);
            }
        }
    }

    /// How hard the string pressed on the frets in each of the last `n` frames.
    pub fn pressed(&self, n: usize) -> impl Iterator<Item = f32> + '_ {
        let hits = self.late.hits();
        self.late.frets[..n].iter().map(move |force| {
            force[..hits]
                .iter()
                .map(|lane| lane.reduce_sum())
                .fold(0.0, |all, lane| all + lane)
        })
    }

    /// How many vectors of frets count in the next `n` frames.
    pub(super) fn hits(&mut self, n: usize, pushed: bool) -> usize {
        if self.frets.round != Round::Always {
            let frets = &mut self.frets;
            for lane in 0..LANES {
                let floor = frets.floor[lane].simd_max(frets.height[lane]);
                frets.floor[lane] = floor.simd_min(frets.wanted[lane]);
            }
            return if frets.left(n) > 0 { LANES } else { 0 };
        }
        if !self.frets.hold[0].simd_gt(f32x4::splat(0.0)).any() {
            return 0;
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
            let room = self.frets.close - self.frets.wanted[0] * f32x4::splat(0.35);
            self.frets.clear = !room.simd_gt(f32x4::splat(0.0)).any();
            self.frets.close = f32x4::splat(-1e9);
            self.frets.seen = 0;
        }
        // What waits for the string to be out of the way.
        let frets = &mut self.frets;
        frets.floor[0] = frets.floor[0]
            .simd_max(frets.height[0])
            .simd_min(frets.wanted[0]);
        usize::from(!self.frets.clear)
    }
}
