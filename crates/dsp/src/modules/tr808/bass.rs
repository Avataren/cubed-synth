//! The bass drum.

use super::net::{step_at, uf, Net, Part};
use super::parts::{exp, ln, Trigger, DIODE, SUPPLY, VT};
use super::tee::{fall, slide, taper};
use super::Settings;
use Part::{Amp, C, R};

/// The bass drum. For 5 ms after the trigger a transistor shorts most of the foot, and the
/// resonator starts at 130 Hz; then it lets go, a second pulse keeps up what is left, and the
/// drum rings at its own 49 Hz. While the swing is large the same transistor leaks a little:
/// that is the pitch that sinks by a few hertz.
#[derive(Clone, Debug)]
pub struct Bass {
    rate: f32,
    trigger: Trigger,
    net: Net<6, 2, 1, 1>,
    /// What the pulse shaper's capacitor holds.
    shaper: f32,
    /// The base that charges until the short ends, and the capacitor of the second pulse.
    base: f32,
    second: f32,
    /// How much of the short and of the leak there is.
    bend: f32,
    /// Both go with the foot, so that a tuned drum starts as far above its pitch as the
    /// machine's.
    tuned: f32,
    tune: f32,
    strike: f32,
    ringing: bool,
}

const FOOT: f32 = 6_800.0;
const SHORTED: f32 = 47_000.0;

impl Bass {
    pub fn new(rate: f32) -> Bass {
        Bass {
            rate,
            trigger: Trigger::default(),
            net: Net::default(),
            shaper: 0.0,
            base: DIODE,
            second: 0.0,
            bend: 1.0,
            tuned: 1.0,
            tune: 1.0,
            strike: 1.0,
            ringing: false,
        }
    }

    pub fn set(&mut self, s: &Settings) {
        self.bend = s.bend;
        slide(&mut self.net, self.tune, s.tune);
        (self.tune, self.tuned) = (s.tune, s.tune * s.tune);
        self.strike = strike(s.tune);
        // The pitch by the foot: all that goes from it to the ground.
        let by = 1.0 / f64::from(s.tune * s.tune);
        let foot = f64::from(FOOT + SHORTED);
        let ground = 1.0 / foot + 1.0 / 1e6 + 1.0 / 470e3;
        let foot = 1.0 / (ground / by - 1.0 / 1e6 - 1.0 / 470e3).max(1e-7);
        let hz = 49.4 * f64::from(s.tune);
        let decay = 500e3 * f64::from(s.knob);
        // 1 the pulse, 2 the second pulse, 3 the inverting input, 4 the foot, 5 the resonator's
        // output, 6 and 7 the feedback's amplifier, 8 behind its knob, 9 the tone, 10 to 12 out.
        let parts = [
            C(3, 4, uf(0.015) * s.part(41)),
            C(4, 5, uf(0.015) * s.part(42)),
            C(8, 7, uf(33.0)),
            C(9, 0, uf(0.1) * s.part(45)),
            C(9, 10, uf(0.47)),
            C(10, 11, uf(0.47)),
            R(3, 5, 1e6),
            R(4, 0, foot),
            R(4, 2, 1e6),
            R(4, 7, 470e3),
            R(5, 6, 47e3),
            R(6, 7, 47e3),
            R(6, 8, decay.max(1.0)),
            R(5, 9, 220.0 + tone_ohms(f64::from(s.tone))),
            R(10, 0, 100e3),
            R(11, 12, 82e3),
            R(12, 0, 100e3),
            Amp(5, 1, 3),
            Amp(7, 0, 6),
        ];
        self.net.wire(
            &parts,
            step_at(hz, f64::from(self.rate)),
            [(4, 0)],
            [(12, 0)],
        );
    }

    pub fn hit(&mut self, volts: f32) {
        self.trigger.fire(volts, self.rate);
        self.base = 0.0;
        self.ringing = true;
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        let t = 1.0 / self.rate;
        let up = self.trigger.next();
        let volts = self.trigger.volts;
        // The pulse shaper: 0.015 uF beside 100 k into 4.7 k, and a diode that holds what
        // comes back when the pulse ends.
        let u = if up {
            let to = volts * (100.0 / 104.7);
            let keep = 1.0 - fall(t / 67.3e-6);
            let mean = to + (self.shaper - to) * (1.0 - keep) * (67.3e-6 / t);
            self.shaper = to + (self.shaper - to) * keep;
            volts - mean
        } else {
            let was = self.shaper;
            let low = -was * (4.7 / 15.6);
            if low < -0.7 {
                self.shaper += (0.7 - was) * fall(t / 163e-6);
                -0.7
            } else {
                self.shaper -= was * fall(t / 234e-6);
                -(was - self.shaper) * (4.7 / 15.6) * (234e-6 / t)
            }
        };
        // The transistor that ends the short: its base charges through a megohm.
        let collector = if up {
            self.base = 0.0;
            SUPPLY
        } else if self.base < 0.72 {
            self.base += (SUPPLY - self.base) * t / 0.1;
            let current = 0.65e-3 * exp((self.base - 0.62) / VT);
            (SUPPLY - 22e3 * current).max(0.05)
        } else {
            0.05
        };
        // The second pulse's capacitor charges through 22 k and a diode, and empties through
        // a megohm.
        let mut kick = collector - self.second;
        if kick > DIODE {
            self.second += (kick - DIODE) * fall(t / 726e-6);
            kick = DIODE;
        } else {
            self.second += kick * t / 0.033;
        }
        let u = [u * self.strike, kick * self.strike];
        let [foot] = self.net.open(&u);
        // The short: as much of it as the transistor's base gets, a volt being enough.
        let on = ((collector - 0.65) * 2.0).max(0.0).min(1.0);
        let short = on * self.bend * self.tuned * (1.0 / FOOT - 1.0 / (FOOT + SHORTED));
        let ohms = -self.net.ohms(0, 0);
        let foot = foot / (1.0 + ohms * short);
        // (Untuned, the foot would swing by as much more as the pitch is higher.)
        let swing = foot * self.tune;
        // The leak (Werner, Abel and Smith, "A physically-informed, circuit-bendable, digital
        // model of the Roland TR-808 bass drum circuit", DAFx 2014, equation 8 and its fit).
        const SLOPE: f32 = 40e-6;
        const SHARP: f32 = 14.315;
        const KNEE: f32 = -0.556;
        let x = -SHARP * (swing - KNEE);
        let soft = if x > 12.0 { x } else { ln(1.0 + exp(x)) };
        let leak = -self.bend * self.tune * SLOPE / SHARP * soft * (SHORTED / (FOOT + SHORTED));
        self.net.step(&u, &[foot * short + leak])[0]
    }

    pub fn tick(&mut self) -> bool {
        self.net.flush();
        self.ringing &= self.trigger.is_up() || self.base < 0.7 || {
            let quiet = (self.net.held(0).abs() + self.net.held(1).abs()) < 1e-4;
            !(quiet && self.second.abs() < 1e-2)
        };
        self.ringing
    }
}

/// How hard the drum is to be struck at `tune` times its own pitch to be as loud: the
/// measured answer of the circuit above to the machine's pulses, in half octaves. The pulse is
/// short beside a cycle of the drum itself and long beside one three octaves up.
fn strike(tune: f32) -> f32 {
    const BY: [f32; 11] = [
        2.0, 2.24, 2.59, 1.8, 1.0, 0.44, 0.196, 0.098, 0.066, 0.057, 0.029,
    ];
    let at = (2.0 * tune.log2() + 4.0).clamp(0.0, 9.999);
    let (k, part) = (at as usize, at.fract());
    BY[k] + (BY[k + 1] - BY[k]) * part
}

/// The bass drum's tone knob, 10 kilohms beside 10: open, 7 kHz go through, closed, 300 Hz.
fn tone_ohms(tone: f64) -> f64 {
    // A knob of the reverse taper: in the middle it has 15 % of its ohms on the closed side.
    let ohms = 10e3 * taper(1.0 - tone);
    ohms * 10e3 / (ohms + 10e3)
}
