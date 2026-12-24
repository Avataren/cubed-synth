//! What the effects share: how they take a new setting while they sound (a number
//! glides to its new value, a change of algorithm is a crossfade) and what they let
//! into a line that feeds back.
//!
//! An effect whose settings stand still must not pay for this, nor differ by a
//! bit from one that has no ramps, so each asks [`Ramp::moving`] once a block and
//! keeps a plain path for the usual case.

/// How long a setting takes to reach its new value. Long enough not to be heard as
/// a step on a bass note, short enough for a game that moves it every frame.
const RAMP_SECONDS: f32 = 0.02;

/// The frames of a ramp at this rate.
pub(crate) fn ramp_frames(sample_rate: f32) -> u32 {
    (RAMP_SECONDS * sample_rate).max(1.0) as u32
}

/// `x` from 0 to 1 with no corner at either end.
#[inline(always)]
pub(crate) fn smooth(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

/// The loudest sample of a stereo block, as the bits of its magnitude: they order like
/// the numbers, and what is no number comes after all that are. One pass that tells
/// silence, sound and garbage apart.
#[inline]
pub(crate) fn loudest(left: &[f32], right: &[f32]) -> u32 {
    // Signed, because SSE2 has no comparison for the other kind; without their sign
    // bit it is the same.
    let mut most = [0i32; 8];
    for side in [left, right] {
        let (eights, rest) = side.as_chunks::<8>();
        for eight in eights {
            for (most, x) in most.iter_mut().zip(eight) {
                *most = (*most).max(x.abs().to_bits() as i32);
            }
        }
        for x in rest {
            most[0] = most[0].max(x.abs().to_bits() as i32);
        }
    }
    most.into_iter().fold(0, i32::max) as u32
}

/// No sound is louder than this (+120 dBFS): a sample that is comes from something
/// broken, and would leave a compressor shut for seconds.
const ABSURD: f32 = 1e6;

/// Whether what [`loudest`] gave is garbage: no number, infinite, or absurd.
pub(crate) fn garbage(loudest: u32) -> bool {
    loudest >= ABSURD.to_bits()
}

/// Silences the samples that are garbage.
pub(crate) fn scrub(left: &mut [f32], right: &mut [f32]) {
    for x in left.iter_mut().chain(right) {
        // False for NaN, so a NaN goes too.
        let sound = x.abs() < ABSURD;
        if !sound {
            *x = 0.0;
        }
    }
}

/// A level detector's state after a block: no number is silence, and what is absurdly
/// loud is only loud, so that it is over soon.
pub(crate) fn sane_level(level: f32) -> f32 {
    if level.is_finite() {
        level.min(LOUDEST)
    } else {
        0.0
    }
}

/// What goes into a feedback line at most (+80 dBFS). Only one that gives back all it
/// is given ever gets there: without a bound such a one grows until it is no number.
const LOUDEST: f32 = 1e4;

/// What may be written into a feedback line: `x`, or nothing if it is no number.
#[inline(always)]
pub(crate) fn held(x: f32) -> f32 {
    // Selects, no branch.
    let bounded = x.clamp(-LOUDEST, LOUDEST);
    if x.abs() < f32::INFINITY {
        bounded
    } else {
        0.0
    }
}

/// A setting on its way to a new value: slow, fast and slow again, because the corners
/// of a straight line would be heard on a bass note.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ramp {
    value: f32,
    from: f32,
    target: f32,
    left: u32,
    /// One frame's part of the way.
    part: f32,
}

impl Ramp {
    pub fn new(value: f32) -> Ramp {
        Ramp {
            value,
            from: value,
            target: value,
            left: 0,
            part: 1.0,
        }
    }

    /// Heads for `target`, there in `frames` frames; at once if that is 0. A value
    /// that is no number is not taken.
    pub fn set(&mut self, target: f32, frames: u32) {
        if !target.is_finite() || (target == self.target && frames > 0) {
            return;
        }
        self.target = target;
        self.left = frames;
        if frames == 0 {
            self.value = target;
        } else {
            self.from = self.value;
            self.part = 1.0 / frames as f32;
        }
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    /// The value the last frame had.
    pub fn value(&self) -> f32 {
        self.value
    }

    pub fn moving(&self) -> bool {
        self.left > 0
    }

    pub fn snap(&mut self) {
        self.value = self.target;
        self.left = 0;
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        self.skip(1);
        self.value
    }

    /// Goes `frames` on.
    #[inline(always)]
    pub fn skip(&mut self, frames: u32) {
        if self.left > 0 {
            self.left = self.left.saturating_sub(frames);
            self.value = if self.left == 0 {
                self.target
            } else {
                let to_go = smooth(self.left as f32 * self.part);
                self.target + (self.from - self.target) * to_go
            };
        }
    }

    /// The next `out.len()` values.
    pub fn fill(&mut self, out: &mut [f32]) {
        if self.left == 0 {
            out.fill(self.value);
        } else {
            for o in out {
                *o = self.next();
            }
        }
    }
}

/// The most frames [`Handover::run`] gives its closures at once.
pub(crate) const CHUNK: usize = 128;

/// Which of two algorithms an effect runs, and the crossfade when that changes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Handover {
    /// The one that sounds, or that is coming in.
    now: bool,
    /// The setting.
    wanted: bool,
    /// Frames of the change that are left.
    left: u32,
    /// How many of its frames the one that comes in runs unheard, until it holds as
    /// much of the sound as it can, and how many the crossfade then has.
    warm: u32,
    frames: u32,
}

impl Handover {
    pub fn new(now: bool, sample_rate: f32, warm_seconds: f32) -> Handover {
        Handover {
            now,
            wanted: now,
            left: 0,
            warm: (warm_seconds * sample_rate).ceil() as u32,
            frames: ramp_frames(sample_rate),
        }
    }

    /// Asks for the other algorithm; at once if the effect does not `sound`.
    pub fn set(&mut self, wanted: bool, sound: bool) {
        self.wanted = wanted;
        if !sound {
            self.snap();
        }
    }

    pub fn snap(&mut self) {
        self.now = self.wanted;
        self.left = 0;
    }

    /// The algorithm that runs alone, if one does.
    pub fn alone(&self) -> Option<bool> {
        (self.left == 0 && self.now == self.wanted).then_some(self.now)
    }

    /// Whether the other one starts with the next [`run`](Handover::run): it must be
    /// reset then.
    pub fn starts(&self) -> bool {
        self.left == 0 && self.now != self.wanted
    }

    pub fn wanted(&self) -> bool {
        self.wanted
    }

    /// Runs both on the next frames, at most [`CHUNK`] of them, and fades from one to
    /// the other. `play(which, left, right)` renders in place.
    pub fn run(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        mut play: impl FnMut(bool, &mut [f32], &mut [f32]),
    ) {
        if self.starts() {
            self.now = self.wanted;
            self.left = self.warm + self.frames;
        }
        let n = left.len();
        let (mut old_left, mut old_right) = ([0.0; CHUNK], [0.0; CHUNK]);
        let (old_left, old_right) = (&mut old_left[..n], &mut old_right[..n]);
        old_left.copy_from_slice(left);
        old_right.copy_from_slice(right);
        play(!self.now, old_left, old_right);
        play(self.now, left, right);
        let whole = self.frames as f32;
        for i in 0..n {
            self.left = self.left.saturating_sub(1);
            let old = smooth((self.left as f32 / whole).min(1.0));
            left[i] += (old_left[i] - left[i]) * old;
            right[i] += (old_right[i] - right[i]) * old;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ramp_arrives_exactly_and_takes_no_garbage() {
        let mut ramp = Ramp::new(0.1);
        ramp.set(0.7, 7);
        let mut last = ramp.value();
        for _ in 0..7 {
            let next = ramp.next();
            assert!(next > last && next <= 0.7);
            last = next;
        }
        assert_eq!((ramp.value(), ramp.moving()), (0.7, false));
        ramp.set(f32::NAN, 0);
        ramp.set(f32::INFINITY, 5);
        assert_eq!((ramp.next(), ramp.moving()), (0.7, false));
        ramp.set(0.2, 0);
        assert_eq!(ramp.next(), 0.2);
    }

    #[test]
    fn a_handover_ends_on_the_new_one() {
        let mut handover = Handover::new(false, 1_000.0, 0.01);
        handover.set(true, true);
        assert!(handover.starts() && handover.alone().is_none());
        let mut out = Vec::new();
        for _ in 0..4 {
            let (mut l, mut r) = ([0.0; 10], [0.0; 10]);
            handover.run(&mut l, &mut r, |new, l, r| {
                l.fill(new as u8 as f32);
                r.fill(new as u8 as f32);
            });
            out.extend(l);
        }
        assert!(out.windows(2).all(|w| (0.0..0.1).contains(&(w[1] - w[0]))));
        assert_eq!((out[8], out[29], out[39]), (0.0, 1.0, 1.0));
        assert_eq!(handover.alone(), Some(true));
        handover.set(false, false);
        assert_eq!(handover.alone(), Some(false));
    }
}
