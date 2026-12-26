//! The resonator that is struck and rings: the "bridged T" of the drums, the rim shot and the
//! claves. It is an amplifier with two capacitors in a row from its output to its inverting
//! input, a large resistor over both and a small one, the *foot*, from between them to the
//! ground. The foot tunes it and leaves the length of its ring alone; what is fed back to the
//! foot, turned over, makes it ring longer.

use super::net::{step_at, Net, Part};
use super::parts::exp;
use Part::{Amp, Gain, C, R};

/// The last amplifier of a voice with its level at the full: 100 kilohms beside 470, and a
/// capacitor over them, which takes the highs: from 8.8 kHz on with these 220 picofarads.
pub const LEVEL_OHMS: f64 = 82_456.0;
pub const LEVEL_FARADS: f64 = 220e-12;

/// What a film capacitor loses in each cycle: its loss angle. It is what makes the congas die
/// sooner than their resistors would have it.
const LOSS: f64 = 0.0018;

/// The resistance beside a capacitor that takes as much from it at `hz`.
pub fn loss(farads: f64, hz: f64) -> f64 {
    1.0 / (std::f64::consts::TAU * hz * farads * LOSS)
}

/// The parts of a bridged T.
pub struct Tee {
    pub foot: f64,
    pub bridge: f64,
    /// Towards the input and towards the output.
    pub c: [f64; 2],
    /// The gain and the resistor of the feedback.
    pub back: Option<(f64, f64)>,
}

pub type TeeNet = Net<2, 1, 1, 1>;

impl Tee {
    fn hz(&self) -> f64 {
        let foot = self
            .back
            .map_or(self.foot, |(_, r)| 1.0 / (1.0 / self.foot + 1.0 / r));
        1.0 / (std::f64::consts::TAU * (foot * self.bridge * self.c[0] * self.c[1]).sqrt())
    }

    /// Nodes: 1 the input, 2 the inverting input, 3 the foot, 4 the output, 5 the feedback.
    pub fn wire(&self, net: &mut TeeNet, rate: f64) {
        let [c1, c2] = self.c;
        let hz = self.hz();
        let step = step_at(hz, rate);
        let (gain, ohms) = self.back.unwrap_or((0.0, 1e12));
        let parts = [
            C(2, 3, c1),
            C(3, 4, c2),
            R(2, 3, loss(c1, hz)),
            R(3, 4, loss(c2, hz)),
            R(2, 4, self.bridge),
            R(3, 0, self.foot),
            Amp(4, 1, 2),
            Gain(5, 4, -gain),
            R(5, 3, ohms),
        ];
        net.wire(&parts, step, [(3, 0)], [(4, 0)]);
    }
}

/// How hard a bridged T that is tuned to `tune` times its own pitch and rings for `ring` times
/// its own time is to be struck to be as loud. What a pulse makes of it goes with the
/// conductance of its foot: an octave higher is four times louder, which is right for the few
/// semitones of a tuning knob and not for a tune on the keys, and twice as long is twice as loud.
#[inline(always)]
pub fn strike(tune: f32, ring: f32) -> f32 {
    // (Three octaves down and cut short there is only the pulse itself left to be louder.)
    (1.0 / (tune * tune * ring)).min(100.0)
}

/// Carries the ring of a bridged T over to another tuning and length, `from` and `to` being the
/// products of the two. Its first capacitor lies over the foot, whose swing is as much smaller,
/// and the two together are the output. In a circuit a foot that is changed at once makes
/// the ring louder or softer; here a slide keeps its level.
pub fn slide<const S: usize, const U: usize, const P: usize, const O: usize>(
    net: &mut Net<S, U, P, O>,
    from: f32,
    to: f32,
) {
    let (foot, by) = (net.held(0), from / to);
    net.charge(0, foot * by);
    net.charge(1, net.held(1) + foot * (1.0 - by));
}

/// `1 - e^-x`.
#[inline(always)]
pub fn fall(x: f32) -> f32 {
    1.0 - exp(-x)
}

/// What an audio-taper potentiometer has at `turn`: 15 % in the middle (JIS "A").
pub fn taper(turn: f64) -> f64 {
    if turn < 0.5 {
        0.3 * turn
    } else {
        0.15 + 1.7 * (turn - 0.5)
    }
}
