//! What several of the machine's circuits have in common: the trigger pulse, the transistor
//! that is an amplifier swinging between its envelope and ground, the noise.

pub use super::super::kit::{exp2, Rng};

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
#[derive(Clone, Copy, Debug)]
pub struct Swing {
    /// What the coupling capacitor holds, over what opens the transistor for a milliampere.
    held: f32,
    /// Ohms: a sample's worth of the capacitor, that and what stands in series, the emitter's.
    step: f32,
    series: f32,
    emitter: f32,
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

impl Swing {
    /// `farads` before the base, `ohms` from the supply to it, `series` in the signal's way,
    /// `emitter` from the emitter to the ground. `loud` is how much the signal that is there
    /// before a hit has charged the capacitor, in volts.
    pub fn new(farads: f32, ohms: f32, series: f32, emitter: f32, loud: f32, rate: f32) -> Swing {
        let step = 1.0 / (farads * rate);
        let bias = (SUPPLY - DIODE) / ohms;
        // Without an envelope and without a signal the trickle is all that flows.
        let through = bias / (1.0 / FORWARD + 1.0 / REVERSE);
        let held = loud - VT * (through / MILLI).ln() - (emitter + series) * bias;
        Swing {
            held,
            step,
            series: series + step,
            emitter,
            bias,
        }
    }

    /// The current it takes, at a `signal` in volts, if its load can give at most `most`.
    #[inline(always)]
    pub fn next(&mut self, signal: f32, most: f32) -> f32 {
        const F: f32 = 1.0 / FORWARD;
        const R: f32 = 1.0 / REVERSE;
        let volts = signal - self.held + self.step * self.bias;
        // The current through the junction, as a logarithm: from above, where the curve that
        // is to be solved bends towards the solution and Newton's steps cannot overshoot.
        let mut j = volts / VT;
        if j > 0.0 {
            // No more than the resistors let into the base, were there no junction in the way.
            let base = volts / (self.emitter + self.series);
            j = j.min(ln(1.0 + (base + most * R) * (1.0 / ((F + R) * MILLI))));
        }
        let (mut through, mut base);
        let mut round = 0;
        loop {
            through = MILLI * exp(j);
            let over = (through - most).max(0.0);
            base = through * F + over * R;
            if round == 3 {
                break;
            }
            let full = over > 0.0;
            let collector = if full { most } else { through };
            let slope = through * (F + if full { R } else { 0.0 });
            let off = VT * j + self.emitter * (collector + base) + self.series * base - volts;
            let by = VT
                + self.emitter * (slope + if full { 0.0 } else { through })
                + self.series * slope;
            j -= off / by;
            round += 1;
        }
        self.held += self.step * (base - self.bias);
        through.min(most)
    }
}

/// The most a swinging transistor's load can give: what flows from `volts` through `ohms` and a
/// small-signal silicon diode. When the envelope has fallen to the diode's own voltage this
/// falls ever more slowly, which is the tail of the hats and of the snare's noise.
#[inline(always)]
pub fn load(volts: f32, ohms: f32) -> f32 {
    // The 1N4148's figures; the machine's 1S2473 is of the same kind.
    const LEAK: f32 = 2.5e-9;
    const SPREAD: f32 = 1.8 * VT;
    // y + ln(y) = x, by one step of Newton's from a guess that is right at both ends.
    let x = volts / SPREAD + ln(ohms * (LEAK / SPREAD));
    let guess = if x > 12.0 {
        x
    } else {
        ln(1.0 + exp(x)).max(1e-12)
    };
    (guess * (1.0 + x - ln(guess)) / (1.0 + guess)).max(0.0) * SPREAD / ohms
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
