//! The bass drum.

use super::net::{step_at, uf, Net, Part};
use super::parts::{exp, ln, DIODE, SUPPLY, TRIGGER, VT};
use super::tee::{fall, taper};
use super::Settings;
use Part::{Amp, C, R};

/// The bass drum. For 5 ms after the trigger a transistor shorts most of the foot, and the
/// resonator starts at 130 Hz; then it lets go, a second pulse keeps up what is left, and the
/// drum rings at its own 49 Hz. While the swing is large the same transistor leaks a little:
/// that is the pitch that sinks by a few hertz.
///
/// The machine cannot tune it. Were it tuned by its foot, as the toms are, the pulses would
/// meet each pitch at another point of its cycle, and neighbouring keys be 5 dB and a semitone
/// apart. So a tuned drum is this one with its time running faster or slower, pulses and all:
/// every key starts alike. Two things keep the time that the ear measures them by, the ring and
/// the tone knob's low-pass.
#[derive(Clone, Debug)]
pub struct Bass {
    /// The rate outside.
    outside: f32,
    /// A sample in seconds of the circuit's own time.
    t: f32,
    /// What `t` lets fall of the pulse shaper while the pulse is up, and after it, with its
    /// diode in the way and without; and of the second pulse.
    falls: [f32; 4],
    volts: f32,
    /// How long the trigger is still up.
    left: f32,
    net: Net<6, 2, 1, 1>,
    /// What the pulse shaper's capacitor holds.
    shaper: f32,
    /// The base that charges until the short ends, and the capacitor of the second pulse.
    base: f32,
    second: f32,
    /// How much of the short and of the leak there is.
    bend: f32,
    ringing: bool,
}

const FOOT: f32 = 6_800.0;
const SHORTED: f32 = 47_000.0;
/// Hertz, as its parts have it.
pub const PITCH: f64 = 49.4;
/// The pulse shaper: 0.015 microfarads beside 100 kilohms into 4.7, while the pulse is up and
/// after it, when a diode holds what comes back.
const SHAPER: [f32; 3] = [67.3e-6, 163e-6, 234e-6];
/// The second pulse's 0.033 microfarads through 22 kilohms and a diode.
const SECOND: f32 = 726e-6;

impl Bass {
    pub fn new(rate: f32) -> Bass {
        Bass {
            outside: rate,
            t: 1.0 / rate,
            falls: [0.0; 4],
            volts: 0.0,
            left: 0.0,
            net: Net::default(),
            shaper: 0.0,
            base: DIODE,
            second: 0.0,
            bend: 1.0,
            ringing: false,
        }
    }

    pub fn set(&mut self, s: &Settings) {
        self.bend = s.bend;
        let tune = f64::from(s.tune);
        let rate = f64::from(self.outside) / tune;
        self.t = (1.0 / rate) as f32;
        let [up, held, down] = SHAPER;
        self.falls = [up, held, down, SECOND].map(|seconds| fall(self.t / seconds));
        // The feedback makes good what the bridge loses: with a gain of 0.94 all of it. As much
        // of it is given back as makes the ring, in this time, `tune` times as long.
        const BRIDGE: f64 = 1e6;
        const BACK: f64 = 470e3;
        let knob = (500e3 * f64::from(s.knob)).max(1.0);
        let gain = knob / (knob + 47e3);
        let gain = (gain / tune + 2.0 * BACK / BRIDGE * (1.0 - 1.0 / tune)).max(0.0);
        let decay = (47e3 * gain / (1.0 - gain)).max(1.0);
        // 1 the pulse, 2 the second pulse, 3 the inverting input, 4 the foot, 5 the resonator's
        // output, 6 and 7 the feedback's amplifier, 8 behind its knob, 9 the tone, 10 to 12 out.
        let parts = [
            C(3, 4, uf(0.015) * s.part(41)),
            C(4, 5, uf(0.015) * s.part(42)),
            C(8, 7, uf(33.0)),
            C(9, 0, uf(0.1) * tune * s.part(45)),
            C(9, 10, uf(0.47) * tune),
            C(10, 11, uf(0.47) * tune),
            R(3, 5, BRIDGE),
            R(4, 0, f64::from(FOOT + SHORTED)),
            R(4, 2, 1e6),
            R(4, 7, BACK),
            R(5, 6, 47e3),
            R(6, 7, 47e3),
            R(6, 8, decay),
            R(5, 9, 220.0 + tone_ohms(f64::from(s.tone))),
            R(10, 0, 100e3),
            R(11, 12, 82e3),
            R(12, 0, 100e3),
            Amp(5, 1, 3),
            Amp(7, 0, 6),
        ];
        self.net
            .wire(&parts, step_at(PITCH, rate), [(4, 0)], [(12, 0)]);
    }

    pub fn hit(&mut self, volts: f32) {
        self.volts = volts;
        self.left = TRIGGER;
        self.base = 0.0;
        self.ringing = true;
    }

    /// The pulse shaper while the pulse is up, for `t` seconds that take `falls` of it: the mean
    /// of what it gives.
    #[inline(always)]
    fn shape_up(&mut self, t: f32, falls: f32) -> f32 {
        let to = self.volts * (100.0 / 104.7);
        let off = self.shaper - to;
        self.shaper -= off * falls;
        self.volts - to - off * falls * (SHAPER[0] / t)
    }

    /// The same after it.
    #[inline(always)]
    fn shape_down(&mut self, t: f32, held: f32, falls: f32) -> f32 {
        let was = self.shaper;
        if was * (4.7 / 15.6) > 0.7 {
            self.shaper += (0.7 - was) * held;
            -0.7
        } else {
            self.shaper -= was * falls;
            -was * falls * (4.7 / 15.6) * (SHAPER[2] / t)
        }
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        let t = self.t;
        let [up, held, down, second] = self.falls;
        // How much of this sample the trigger is up for.
        let part = if self.left <= 0.0 {
            0.0
        } else {
            (self.left / t).min(1.0)
        };
        self.left -= t;
        let u = if part == 0.0 {
            self.shape_down(t, held, down)
        } else if part == 1.0 {
            self.shape_up(t, up)
        } else {
            // It ends in this sample.
            let (on, off) = (t * part, t * (1.0 - part));
            let first = self.shape_up(on, fall(on / SHAPER[0]));
            let rest = self.shape_down(off, fall(off / SHAPER[1]), fall(off / SHAPER[2]));
            part * first + (1.0 - part) * rest
        };
        // The transistor that ends the short: its base charges through a megohm.
        let collector = if self.base < 0.72 {
            self.base = if part > 0.0 { 0.0 } else { self.base };
            self.base += (SUPPLY - self.base) * t * (1.0 - part) / 0.1;
            let current = 0.65e-3 * exp((self.base - 0.62) / VT);
            (SUPPLY - 22e3 * current).max(0.05)
        } else {
            0.05
        };
        // The second pulse's capacitor charges through 22 k and a diode, and empties through
        // a megohm.
        let mut kick = collector - self.second;
        if kick > DIODE {
            self.second += (kick - DIODE) * second;
            kick = DIODE;
        } else {
            self.second += kick * (t / 0.033).min(1.0);
        }
        let u = [u, kick];
        let (sum, [foot]) = self.net.open(&u);
        // The short: as much of it as the transistor's base gets, a volt being enough.
        let on = ((collector - 0.65) * 2.0).max(0.0).min(1.0);
        let short = on * self.bend * (1.0 / FOOT - 1.0 / (FOOT + SHORTED));
        let foot = foot / (1.0 - self.net.ohms(0, 0) * short);
        // The leak (Werner, Abel and Smith, "A physically-informed, circuit-bendable, digital
        // model of the Roland TR-808 bass drum circuit", DAFx 2014, equation 8 and its fit).
        const SLOPE: f32 = 40e-6;
        const SHARP: f32 = 14.315;
        const KNEE: f32 = -0.556;
        let x = -SHARP * (foot - KNEE);
        let soft = if x > 12.0 { x } else { ln(1.0 + exp(x)) };
        let leak = -self.bend * SLOPE / SHARP * soft * (SHORTED / (FOOT + SHORTED));
        self.net.close(sum, &[foot * short + leak])[0]
    }

    pub fn tick(&mut self) -> bool {
        self.net.flush();
        self.ringing &= self.left > 0.0 || self.base < 0.7 || {
            let quiet = (self.net.held(0).abs() + self.net.held(1).abs()) < 1e-4;
            // (What is left in that capacitor is what a saturated transistor leaves it.)
            !(quiet && self.second.abs() < 0.06)
        };
        self.ringing
    }

    /// What rings, `by` times as loud.
    pub fn turn_down(&mut self, by: f32) {
        self.net.scale(by);
    }
}

/// The bass drum's tone knob, 10 kilohms beside 10: open, 7 kHz go through, closed, 300 Hz.
fn tone_ohms(tone: f64) -> f64 {
    // A knob of the reverse taper: in the middle it has 15 % of its ohms on the closed side.
    let ohms = 10e3 * taper(1.0 - tone);
    ohms * 10e3 / (ohms + 10e3)
}
