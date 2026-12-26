//! The rim shot and the claves.

use super::net::{uf, Net, Part};
use super::parts::{Load, Spike, Swing, Trigger, DIODE};
use super::tee::{fall, slide, strike, Tee, TeeNet, LEVEL_OHMS};
use super::Settings;
use Part::{Amp, Gain, C, R};

/// The rim shot: two resonators for a few milliseconds through a swinging transistor, which
/// makes a crack of them. Or the claves: the higher one alone, fed back so that it rings.
#[derive(Clone, Debug)]
pub struct Rim {
    rate: f32,
    tune: f32,
    /// How long it rings, times what it does in the machine.
    ring: f32,
    claves: bool,
    trigger: Trigger,
    high: TeeNet,
    low: TeeNet,
    spikes: [Spike; 2],
    swing: Swing,
    load: Load,
    /// The envelope, the high-pass and the last amplifier.
    out: Net<5, 1, 1, 1>,
}

impl Rim {
    pub fn new(rate: f32, claves: bool) -> Rim {
        Rim {
            rate,
            tune: 1.0,
            ring: 1.0,
            claves,
            trigger: Trigger::default(),
            high: Net::default(),
            low: Net::default(),
            // 0.001 uF into 22 and 43 kilohms; 0.01 into 100 and 57.
            spikes: [Spike::new(14.6e-6, rate), Spike::new(363e-6, rate)],
            swing: Swing::new(10e-6, 2.2e6, 6_670.0, 0.0, 0.0, rate),
            load: Load::default(),
            out: Net::default(),
        }
    }

    pub fn set(&mut self, s: &Settings) {
        let rate = f64::from(self.rate);
        let by = 1.0 / f64::from(s.tune * s.tune);
        let ring = f64::from(s.decay);
        let high = Tee {
            foot: 1_000.0 * by / ring,
            bridge: 820e3 * ring,
            c: [
                uf(0.0022) * s.part(119),
                uf(if self.claves { 0.0022 } else { 0.0047 }) * s.part(117),
            ],
            // By the schematic 390 kilohms, with which it would never stop. Real ones do (one
            // was measured: a time constant of 9.4 ms), so its parts are a little off.
            back: self.claves.then_some((1.0, CLAVES_BACK * ring)),
        };
        let low = Tee {
            foot: 5_600.0 * by / ring,
            bridge: 1e6 * ring,
            c: [uf(0.0047) * s.part(116), uf(0.0047) * s.part(115)],
            back: None,
        };
        let (from, to) = (self.tune * self.ring, s.tune * s.decay);
        slide(&mut self.low, from, to);
        slide(&mut self.high, from, to);
        (self.tune, self.ring) = (s.tune, s.decay);
        high.wire(&mut self.high, rate);
        low.wire(&mut self.low, rate);
        let slow = f64::from(s.decay);
        // 1 the claves' resonator; 2 the envelope, 3 the collector, 4 and 5 the high-pass, 6 its
        // follower; 7 before the last amplifier's capacitor, 8 its input, 9 its output.
        let (rim, claves) = if self.claves {
            (1e12, 220e3)
        } else {
            (RIM_OHMS, 1e12)
        };
        let parts = [
            C(2, 0, uf(0.47) * slow),
            C(3, 4, uf(0.0047)),
            C(4, 5, uf(0.0047)),
            C(7, 8, uf(0.01)),
            C(10, 9, 22e-12),
            R(2, 3, 10e3),
            R(4, 6, 10e3),
            R(5, 0, 330e3),
            Gain(6, 5, 1.0),
            R(1, 7, claves),
            R(6, 7, rim),
            R(8, 10, 10e3),
            R(10, 9, LEVEL_OHMS),
            Amp(9, 0, 10),
        ];
        self.out.wire(&parts, 1.0 / rate, [(3, 0)], [(9, 0)]);
        self.load = Load::new([-self.out.ohms(0, 0)]);
    }

    pub fn hit(&mut self, volts: f32) {
        self.trigger.fire(volts, self.rate);
        let volts = (volts - DIODE).max(0.0) * strike(self.tune, self.ring);
        self.spikes[0].kick(volts * (10.0 / 43.0));
        self.spikes[1].kick(volts * (10.0 / 57.0));
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        let up = self.trigger.next();
        let high = -self.high.step(&[self.spikes[0].next()], &[0.0])[0];
        if self.claves {
            return self.out.step(&[high], &[0.0])[0];
        }
        let low = self.low.step(&[self.spikes[1].next()], &[0.0])[0];
        if up {
            // Through a diode and a kilohm; another diode stands before the collector.
            let (to, held) = (self.trigger.volts - DIODE, self.out.held(0));
            if to > held {
                self.out
                    .charge(0, held + (to - held) * fall(1.0 / (self.rate * 0.47e-3)));
            }
        }
        let (sum, open) = self.out.open(&[0.0]);
        let most = self.load.most(open);
        let taken = self.swing.next([0.303 * high + 0.0303 * low], most);
        self.out.close(sum, &taken)[0]
    }

    pub fn tick(&mut self) -> bool {
        self.high.flush();
        self.low.flush();
        self.out.flush();
        let quiet = self.high.rests(1e-4) && self.low.rests(1e-4);
        // (The rim shot's envelope outlasts them and has nothing left to chop.)
        self.trigger.is_up() || !quiet
    }

    /// What rings, `by` times as loud.
    pub fn turn_down(&mut self, by: f32) {
        self.high.scale(by);
        self.low.scale(by);
        self.out.scale(by);
    }
}

/// See `Rim::set`.
const CLAVES_BACK: f64 = 480e3;
/// Before the last amplifier: the schematic names the resistor and not its ohms. With this
/// one the rim shot is as loud as the service notes' table has it.
const RIM_OHMS: f64 = 100e3;
