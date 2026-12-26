//! What several of the machine's circuits have in common: the trigger pulse, the transistor
//! that is an amplifier swinging between its envelope and ground, the noise.

pub use super::super::kit::{exp2, Rng};
use cubed_simd::fast::Bounded;

/// The thermal voltage of a junction at 27 °C.
pub const VT: f32 = 0.025_85;
/// A diode or a base in conduction.
pub const DIODE: f32 = 0.6;
/// How long the machine's common trigger is up (service notes, page 14).
pub const TRIGGER: f32 = 0.001;
/// The supplies.
pub const SUPPLY: f32 = 15.0;

/// `ln(x)` of a normal number above 0, relative error under 1e-5.
#[inline(always)]
pub fn ln(x: f32) -> f32 {
    const HALF: u32 = 0x3f35_04f3;
    let bits = x.to_bits().wrapping_sub(HALF);
    let octave = (bits as i32 >> 23) as f32;
    let m = f32::from_bits((bits & 0x007f_ffff).wrapping_add(HALF));
    let t = (m - 1.0) / (m + 1.0);
    let t2 = t * t;
    octave * std::f32::consts::LN_2 + t * (2.0 + t2 * (0.666_666_7 + t2 * (0.4 + t2 * 0.285_714)))
}

/// `e^x`.
#[inline(always)]
pub fn exp(x: f32) -> f32 {
    exp2(x * std::f32::consts::LOG2_E)
}

/// What a voltage that falls with the time constant `seconds` keeps after a sample.
pub fn keep(seconds: f32, rate: f32) -> f32 {
    (-1.0 / (seconds * rate)).exp()
}

/// What the board of the cowbell, the cymbal and the hats makes of the common trigger: a diode and
/// an amplifier narrow its 4 to 14 volts to 7 to 14 (Werner, Abel and Smith, "The TR-808 cymbal",
/// ICMC 2014, section 5; R18 to R23 and D1 of the service notes' page 13 come to 6.7 and 15). So
/// an accent does half as much to the metal as to the drums.
pub fn voicing(volts: f32) -> f32 {
    7.0 + 0.7 * (volts - 4.0)
}

/// The trigger pulse: its height is the accent.
#[derive(Clone, Copy, Debug, Default)]
pub struct Trigger {
    pub volts: f32,
    left: u32,
}

impl Trigger {
    pub fn fire(&mut self, volts: f32, rate: f32) {
        self.volts = volts;
        self.left = (TRIGGER * rate).round().max(1.0) as u32;
    }

    /// Whether it is up during the next sample.
    #[inline(always)]
    pub fn next(&mut self) -> bool {
        let up = self.left > 0;
        self.left -= u32::from(up);
        up
    }

    pub fn is_up(&self) -> bool {
        self.left > 0
    }
}

/// A pulse that a small capacitor lets through: it falls with a time constant which may be
/// shorter than a sample. Each sample is the mean of the pulse over that sample, so what the
/// filter behind it receives is the same at every rate.
#[derive(Clone, Copy, Debug)]
pub struct Spike {
    x: f32,
    keep: f32,
    first: f32,
}

impl Spike {
    pub fn new(seconds: f32, rate: f32) -> Spike {
        let keep = keep(seconds, rate);
        Spike {
            x: 0.0,
            keep,
            first: seconds * rate * (1.0 - keep),
        }
    }

    pub fn kick(&mut self, volts: f32) {
        self.x += volts * self.first;
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        let x = self.x;
        self.x *= self.keep;
        x
    }
}

/// The "swing type VCA" (service notes, figure 12), without its load: a transistor whose
/// collector resistor hangs on the envelope. Its base sits behind a capacitor with a trickle of
/// current into it, so that it is just about conducting; where the signal is high it pulls
/// the output to the ground, where it is low the output swings up to the envelope. So the
/// louder the signal beside the envelope, the more it is chopped and not turned down.
///
/// What a loud signal pushes into the base stays in the capacitor: then only the signal's
/// peaks open the transistor.
///
/// `N` of them that are alike are worked out side by side.
#[derive(Clone, Copy, Debug)]
pub struct Swing<const N: usize = 1> {
    /// What the coupling capacitor holds, over what opens the transistor for a milliampere.
    held: [f32; N],
    /// Ohms: a sample's worth of the capacitor.
    step: f32,
    /// What the current through the junction meets in the loop from the signal to the ground, in
    /// ohms: while the collector gives what is asked of it, and once it does not; and what of
    /// that the collector's current does not meet then.
    free: f32,
    full: f32,
    lost: f32,
    /// The logarithms of the first two, over the spread and in [`MILLI`].
    logs: [f32; 2],
    /// The trickle, in amperes.
    bias: f32,
}

/// The forward gain of a 2SC945 of the P group (its data sheet: 200 to 400).
pub const FORWARD: f32 = 300.0;
/// Its gain the wrong way round, which it shows when it is saturated. No data sheet gives it;
/// with this one the snare's noise falls as a recorded machine's does.
const REVERSE: f32 = 1.0;
/// Currents are counted in this.
const MILLI: f32 = 1e-3;
/// What the base takes of the current through the junction, and of what the collector lacks.
const F: f32 = 1.0 / FORWARD;
const R: f32 = 1.0 / REVERSE;

impl<const N: usize> Swing<N> {
    /// `farads` before the base, `ohms` from the supply to it, `series` in the signal's way,
    /// `emitter` from the emitter to the ground. `loud` is how much the signal that is there
    /// before a hit has charged the capacitor, in volts.
    pub fn new(farads: f32, ohms: f32, series: f32, emitter: f32, loud: f32, rate: f32) -> Self {
        let step = 1.0 / (farads * rate);
        let bias = (SUPPLY - DIODE) / ohms;
        // Without an envelope and without a signal the trickle is all that flows.
        let through = bias / (F + R);
        let held = loud - VT * (through / MILLI).ln() - (emitter + series) * bias;
        let series = series + step;
        let (free, full) = (
            emitter * (1.0 + F) + series * F,
            (emitter + series) * (F + R),
        );
        Swing {
            held: [held; N],
            step,
            free,
            full,
            lost: emitter - (emitter + series) * R,
            logs: [free, full].map(|ohms| (ohms * MILLI / VT).ln()),
            bias,
        }
    }

    /// The current each takes, at a `signal` in volts, if its load can give at most `most`.
    #[inline(always)]
    pub fn next(&mut self, signal: [f32; N], most: Most<N>) -> [f32; N] {
        const PER: f32 = 1.0 / VT;
        // With `through` amperes through the junction, no more than `most` of them from the
        // collector, the loop is
        //   VT ln(through / MILLI) + emitter (collector + base) + series base = volts,
        // on either side of `most` a multiple of `through` beside its logarithm.
        let trickle = self.step * self.bias;
        let volts: [f32; N] = lanes(|k| (signal[k] - self.held[k] + trickle) * PER);
        // Over zero where the collector is empty.
        let Most { most, log } = most;
        let empty: [f32; N] = lanes(|k| volts[k] - log[k] - most[k] * (self.free * PER));
        let x: [f32; N] = lanes(|k| {
            if empty[k] > 0.0 {
                volts[k] - most[k] * (self.lost * PER) + self.logs[1]
            } else {
                volts[k] + self.logs[0]
            }
        });
        let y = omega(x);
        let (free, full) = (VT / self.free, VT / self.full);
        let through: [f32; N] = lanes(|k| y[k] * if empty[k] > 0.0 { full } else { free });
        self.held = lanes(|k| {
            let over = (through[k] - most[k]).at_least(0.0);
            self.held[k] + self.step * (through[k] * F + over * R - self.bias)
        });
        lanes(|k| through[k].at_most(most[k]))
    }
}

/// The y whose sum with its own logarithm is x: what flows through a junction and some ohms.
/// One step of the fourth order (Fritsch, Shafer and Crowley, "Algorithm 443", CACM 16, 1973)
/// from a guess that is a quarter off makes it right to a hundred-thousandth.
#[inline(always)]
pub fn omega<const N: usize>(x: [f32; N]) -> [f32; N] {
    let x: [f32; N] = lanes(|k| x[k].at_least(-20.0));
    let guess: [f32; N] = lanes(|k| {
        // Below, e^x over one more, and that read from the number's bits, 3 % off; above, a line.
        let bits = (x[k].at_most(4.0) * std::f32::consts::LOG2_E + 126.957) * 8_388_608.0;
        #[cfg(target_arch = "wasm32")]
        let bits = bits as i32;
        // SAFETY: from -20 to 4 it is 8e8 to 1.2e9, and `x` is no NaN after `at_least`.
        #[cfg(not(target_arch = "wasm32"))]
        let bits = unsafe { bits.to_int_unchecked::<i32>() };
        let e = f32::from_bits(bits as u32);
        (e / (1.0 + e)).at_least(0.35 + 0.77 * x[k])
    });
    let log: [f32; N] = lanes(|k| ln(guess[k]));
    lanes(|k| {
        let (y, off) = (guess[k], x[k] - log[k] - guess[k]);
        let q = 2.0 * (1.0 + y) * (1.0 + y + off * (2.0 / 3.0));
        y * (1.0 + off * (q - off) / ((1.0 + y) * (q - 2.0 * off)))
    })
}

/// One number for each lane. (Every step by itself for all lanes is what the compiler turns
/// into vectors.)
#[inline(always)]
fn lanes<const N: usize>(f: impl Fn(usize) -> f32) -> [f32; N] {
    let mut x = [0.0; N];
    for (k, x) in x.iter_mut().enumerate() {
        *x = f(k);
    }
    x
}

/// What a [`Load`] can give at most, in amperes, and the logarithm of that in [`MILLI`].
#[derive(Clone, Copy, Debug)]
pub struct Most<const N: usize> {
    pub most: [f32; N],
    log: [f32; N],
}

/// The most a swinging transistor's load can give: what flows through some ohms and a
/// small-signal silicon diode. When the envelope has fallen to the diode's own voltage this
/// falls ever more slowly, which is the tail of the hats and of the snare's noise.
#[derive(Clone, Copy, Debug)]
pub struct Load<const N: usize = 1> {
    /// The logarithm of what the diode leaks through the ohms, over its spread.
    leak: [f32; N],
    /// Its spread over the ohms, and the logarithm of that in [`MILLI`].
    per: [f32; N],
    log: [f32; N],
}

impl<const N: usize> Default for Load<N> {
    fn default() -> Self {
        Load::new([1e6; N])
    }
}

impl<const N: usize> Load<N> {
    // The 1N4148's figures; the machine's 1S2473 is of the same kind.
    const LEAK: f32 = 2.5e-9;
    const SPREAD: f32 = 1.8 * VT;

    pub fn new(ohms: [f32; N]) -> Load<N> {
        Load {
            leak: ohms.map(|ohms| (ohms * (Self::LEAK / Self::SPREAD)).ln()),
            per: ohms.map(|ohms| Self::SPREAD / ohms),
            log: ohms.map(|ohms| (Self::SPREAD / ohms / MILLI).ln()),
        }
    }

    /// The current at so many `volts` before the ohms.
    #[inline(always)]
    pub fn most(&self, volts: [f32; N]) -> Most<N> {
        let x: [f32; N] =
            lanes(|k| (volts[k] * (1.0 / Self::SPREAD) + self.leak[k]).at_least(-20.0));
        let y = omega(x);
        Most {
            most: lanes(|k| y[k] * self.per[k]),
            // (The one is the other's logarithm: that is what was solved.)
            log: lanes(|k| x[k] - y[k] + self.log[k]),
        }
    }
}

/// The machine's noise: a transistor in breakdown and an amplifier that loses its highs above
/// 7.2 kHz (22 pF over 1 megohm, from serial number 010600 on).
#[derive(Clone, Debug)]
pub struct Noise {
    rng: Rng,
    white: f32,
    open: f32,
    level: f32,
    /// The "pink" one is no pink noise but the white one through a low-pass of two poles at
    /// 273 Hz.
    s1: f32,
    s2: f32,
    g: f32,
}

/// The white noise's level where the service notes have it set (page 14).
const NOISE_VOLTS: f32 = 0.165;
const NOISE_HZ: f32 = 7_234.0;
/// 22 kilohms twice, 0.039 and 0.018 microfarads.
const PINK_HZ: f32 = 273.0;
const PINK_DAMPING: f32 = 1.359;

impl Noise {
    pub fn new(seed: u64, rate: f32) -> Noise {
        let open = 1.0 - keep(1.0 / (std::f32::consts::TAU * NOISE_HZ), rate);
        // A uniform number's RMS is 0.577; the one-pole keeps this much of its power.
        let power = open / (2.0 - open);
        Noise {
            rng: Rng::new(seed),
            white: 0.0,
            open,
            level: NOISE_VOLTS / (0.577_35 * power.sqrt()),
            s1: 0.0,
            s2: 0.0,
            g: (std::f32::consts::PI * PINK_HZ / rate).tan(),
        }
    }

    #[inline(always)]
    pub fn white(&mut self) -> f32 {
        self.white += (self.rng.bipolar() * self.level - self.white) * self.open;
        self.white
    }

    /// The other noise, made of `white`.
    #[inline(always)]
    pub fn pink(&mut self, white: f32) -> f32 {
        let g = self.g;
        let d = 1.0 / (1.0 + g * (g + PINK_DAMPING));
        let band = (self.s1 + g * (white - self.s2)) * d;
        let low = self.s2 + g * band;
        self.s1 = 2.0 * band - self.s1;
        self.s2 = 2.0 * low - self.s2;
        low
    }
}
