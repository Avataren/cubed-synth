//! The four-pole low-pass, at twice the host's rate. The signal is in volts at the filter's
//! output, where the instrument's own is.
//!
//! Four one-pole stages in a loop that inverts, solved without the delay of a sample, so that
//! the resonance is where the cutoff is and the pitch of a filter that sings is right. What
//! holds a singing filter is the element that feeds the output back: its current cannot get
//! larger than the one that controls it. So a loud signal has less resonance than a soft one.

use super::super::kit;
use super::oscillators::INNER;

/// Which revision's filter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Revision 3: the CEM 3320, whose stages are straight up to 12 V from peak to peak.
    #[default]
    Third,
    /// Revisions 1 and 2: the SSM 2040, whose stages bend, with a feedback from an amplifier
    /// that clips.
    Second,
}

/// Volts at the output at which the feedback has reached 0.76 of the most it gives.
///
/// The CEM 3320's data sheet gives its element 1 millisiemens at 100 microamperes, so its
/// curve is 100 mV wide; the output is 3.4 times amplified and reaches it through 51 kilohms
/// into 1.64 (3.6 in the chip beside 3 outside).
const HOLDS_THIRD: f32 = 0.95;
/// The older one's amplifier makes +-13 V of the output times 20, with a saw of about 0.4 V
/// there. The level is a guess, as nothing gives it in the drawings as they are scanned: it
/// sings about as loud as the other one, whose programs the maker kept.
const HOLDS_SECOND: f32 = 1.1;
/// Volts across a stage of the older one at which it bends no further. Its curve is 52 mV wide
/// behind 10 kilohms and 200 ohms, 9 V in a mix that is about 3.5 times as loud here;
/// [`bends`] turns off as soon as a `tanh` of that width does.
const BENDS_SECOND: f32 = 6.0;
/// Half of the 12 V that a stage of the CEM 3320 can swing.
const CLIPS: f32 = 6.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct Ladder {
    stages: [f32; 4],
}

/// `tan(x)` up to 1.1, within 0.3 %.
#[inline(always)]
fn tangent(x: f32) -> f32 {
    let x2 = x * x;
    x * (15.0 - x2) / (15.0 - 6.0 * x2)
}

/// Bends like a `tanh` and ends at 1, without a division: there are four in a row for every
/// sample, each waiting for the one before.
#[inline(always)]
fn bends(x: f32) -> f32 {
    let x = x.max(-1.5).min(1.5);
    x * (1.0 - (4.0 / 27.0) * x * x)
}

impl Ladder {
    /// Singing already, at a random point of its cycle, if the feedback is enough for it: the
    /// instrument's filter never stops, whether its volume is open or not.
    pub fn start(&mut self, feedback: f32, kind: Kind, phase: f32) {
        self.stages = [0.0; 4];
        let over = feedback * 0.25 - 1.0;
        if over <= 0.0 {
            return;
        }
        let holds = match kind {
            Kind::Third => HOLDS_THIRD,
            Kind::Second => HOLDS_SECOND,
        };
        // A sine through `tanh` loses about a quarter of its amplitude squared.
        let mut level = holds * (4.0 * over / (1.0 + 1.6 * over)).sqrt();
        for (i, stage) in self.stages.iter_mut().enumerate().rev() {
            *stage = level * kit::sin_cycle(phase + 0.125 * (3 - i) as f32);
            level *= std::f32::consts::SQRT_2;
        }
    }

    /// Filters `n` samples in place. `omega` is `pi * cutoff / rate` at each sample, 1.1 at
    /// most.
    pub fn run(
        &mut self,
        kind: Kind,
        signal: &mut [f32; INNER],
        omega: &[f32; INNER],
        feedback: f32,
        n: usize,
    ) {
        let n = n.min(INNER);
        let (mut part, mut own) = ([0.0; INNER], [0.0; INNER]);
        let mut open = [0.0; INNER];
        let mut inside = [0.0; INNER];
        for i in 0..INNER {
            let g = tangent(omega[i]);
            own[i] = 1.0 / (1.0 + g);
            part[i] = g * own[i];
            open[i] = part[i] * part[i] * part[i] * part[i];
            inside[i] = 1.0 / (1.0 + feedback * open[i]);
        }
        let [mut s1, mut s2, mut s3, mut s4] = self.stages;
        let holds = match kind {
            Kind::Third => HOLDS_THIRD,
            Kind::Second => HOLDS_SECOND,
        };
        let within = 1.0 / holds;
        for i in 0..n {
            let (g, a, g4) = (part[i], own[i], open[i]);
            let x = signal[i];
            // What the output would be without the bend in the feedback, and then with it: one
            // step of Newton's from there.
            let rest = a * (g * (g * (g * s1 + s2) + s3) + s4);
            let straight = (g4 * x + rest) * inside[i];
            let bent = kit::tanh(straight * within);
            let slope = 1.0 - bent * bent;
            let loops = feedback * g4;
            let less = loops * (straight - holds * bent) / (1.0 + loops * slope);
            let back = feedback * (holds * bent + slope * less);
            let input = x - back;
            let stage = |s: &mut f32, input: f32| {
                let mut across = input - *s;
                if kind == Kind::Second {
                    across = BENDS_SECOND * bends(across * (1.0 / BENDS_SECOND));
                }
                let step = across * g;
                let out = *s + step;
                *s = out + step;
                out
            };
            let y = stage(&mut s1, input);
            let y = stage(&mut s2, y);
            let y = stage(&mut s3, y);
            let y = stage(&mut s4, y);
            signal[i] = y;
        }
        self.stages = [s1, s2, s3, s4];
        for y in signal.iter_mut() {
            *y = kit::ceiling(*y, CLIPS);
        }
        kit::flush(&mut self.stages);
    }
}
