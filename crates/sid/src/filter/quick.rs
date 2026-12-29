//! The filter over many samples at once, and the way back from hertz to its register.

use super::super::revision::RevisionProfile;
use super::super::SidModel;
use super::{Filter, BP, HP, LP};

/// Below this the hyperbolic tangent is a short sum, to the last digit of an `f64`.
const SMALL: f64 = 0.02;

/// `tanh`, quickly where its argument is small: at the level a filter of every revision but one
/// works at it is under 0.003.
#[inline(always)]
fn tanh(x: f64) -> f64 {
    if x.abs() >= SMALL {
        return x.tanh();
    }
    let xx = x * x;
    let more = -1.0 / 3.0 + xx * (2.0 / 15.0 + xx * (-17.0 / 315.0 + xx * (62.0 / 2835.0)));
    x + x * xx * more
}

impl Filter {
    /// What [`process`](Filter::process) makes of each sample, in place.
    pub(crate) fn run(&mut self, x: &mut [f64]) {
        let (g, h, back) = (self.g, self.h, self.k + self.g);
        let on = |bit: u8| if self.mode & bit != 0 { 1.0 } else { 0.0 };
        let (low, band, high) = (on(LP), on(BP), on(HP));
        let limit = (self.model == SidModel::Sid6581).then_some(self.profile.sat);
        let (mut s1, mut s2) = (self.s1, self.s2);
        for x in x {
            let hp = (*x - back * s1 - s2) * h;
            let v1 = g * hp;
            let bp = v1 + s1;
            s1 = bp + v1;
            if let Some(sat) = limit {
                s1 = sat * tanh(s1 / sat);
            }
            let v2 = g * bp;
            let lp = v2 + s2;
            s2 = lp + v2;
            *x = low * lp + band * bp + high * hp;
        }
        (self.s1, self.s2) = (s1, s2);
    }

    /// The 8580's cutoff goes as far as the datasheet has it, 12 kHz, not only to the 4 kHz that
    /// GoatTracker's playback has. (A 6581 has the ceiling of its profile.)
    pub(crate) fn open(&mut self) {
        self.open = true;
        self.set(self.cutoff_reg, self.res);
    }

    /// Whether nothing is left in it.
    pub(crate) fn is_empty(&self) -> bool {
        self.s1 == 0.0 && self.s2 == 0.0
    }

    /// Lets go of what is in it.
    pub(crate) fn empty(&mut self) {
        (self.s1, self.s2) = (0.0, 0.0);
    }

    /// Lets go of what nobody could hear.
    pub(crate) fn settle(&mut self) {
        if self.s1.abs() + self.s2.abs() < 1e-12 {
            self.empty();
        }
    }

    /// The cutoff register that is nearest to `hz` on this chip, 0 to 2047: its curve the other way.
    /// Where the curve of a 6581 comes back down in its middle it is the lower of the two.
    pub fn register_for(&self, hz: f64) -> u16 {
        // (Turned round so that no number is the lowest.)
        if !(hz > 0.0) {
            return 0;
        }
        match self.model {
            SidModel::Sid8580 => {
                let per_step = (12_000.0 - 30.0) / 2047.0;
                ((hz - 30.0) / per_step).round().clamp(0.0, 2047.0) as u16
            }
            SidModel::Sid6581 => register_on(self.profile, hz),
        }
    }
}

fn register_on(profile: &RevisionProfile, hz: f64) -> u16 {
    let low = profile.cutoff_anchors_lo;
    let anchors = match low.last() {
        Some((_, top)) if hz <= *top => low,
        _ => profile.cutoff_anchors_hi,
    };
    let Some(&(first, lowest)) = anchors.first() else {
        return 0;
    };
    if hz <= lowest {
        return first;
    }
    for pair in anchors.windows(2) {
        let ((r0, f0), (r1, f1)) = (pair[0], pair[1]);
        if hz <= f1 {
            let part = if f1 > f0 {
                (hz / f0).ln() / (f1 / f0).ln()
            } else {
                0.0
            };
            return r0 + (part * f64::from(r1 - r0)).round() as u16;
        }
    }
    anchors.last().map_or(0, |(register, _)| *register)
}
