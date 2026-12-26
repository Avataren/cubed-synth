//! The cymbal: the band-passes of the metal go through three swinging transistors, each with an
//! envelope and a high-pass of its own, and the tone knob mixes the three.

use super::metal::{band, sink, swing, Band, Cluster};
use super::net::{uf, Net, Part};
use super::parts::{voicing, Load, Swing, DIODE, FORWARD};
use super::tee::{LEVEL_FARADS, LEVEL_OHMS};
use super::Settings;
use cubed_simd::fast::Bounded;
use Part::{Amp, Gain, C, R};

#[derive(Clone, Debug)]
pub struct Cymbal {
    rate: f32,
    cluster: Cluster,
    bands: [Band; 2],
    /// Of the high, the middle and the low band. (The fourth has nothing to do; four at once
    /// cost less than three.)
    swings: Swing<4>,
    load: Load<4>,
    /// The long envelope, that of the low band, and what it keeps of a sample.
    long: f32,
    long_keep: f32,
    /// What Q20, which carries the long envelope on, takes out of its capacitor in a sample, for
    /// an ampere at its emitter.
    lean: f32,
    high: Net<6, 0, 1, 1>,
    high_rings: bool,
    middle: Net<5, 1, 1, 1>,
    low: Net<3, 1, 1, 1>,
    mix: Net<6, 3, 0, 1>,
}

impl Cymbal {
    pub fn new(rate: f32, seed: u64) -> Cymbal {
        Cymbal {
            rate,
            cluster: Cluster::new(seed),
            bands: [Net::default(), Net::default()],
            swings: swing(rate),
            load: Load::default(),
            long: 0.0,
            long_keep: 0.0,
            lean: 0.0,
            high: Net::default(),
            high_rings: false,
            middle: Net::default(),
            low: Net::default(),
            mix: Net::default(),
        }
    }

    pub fn set(&mut self, s: &Settings) {
        let t = 1.0 / f64::from(self.rate);
        let slow = f64::from(s.decay);
        self.cluster.set(s, self.rate);
        band(&mut self.bands[0], false, s, self.rate);
        band(&mut self.bands[1], true, s, self.rate);
        // The decay knob: a microfarad through 0.47 to 2.47 megohms.
        let ohms = 0.47e6 + 2e6 * s.knob;
        self.long_keep = (-1.0 / (ohms * 1e-6 * s.decay * self.rate)).exp();
        self.lean = 1.0 / (FORWARD * 1e-6 * s.decay * self.rate);
        // 1 the envelope, 2 its second part, 3 the collector, 4 to 6 the high-pass, 7 its
        // amplifier.
        let high = [
            C(1, 0, uf(1.0) * slow),
            C(2, 0, uf(2.2) * slow),
            C(3, 0, uf(0.003)),
            C(3, 4, uf(0.0033)),
            C(4, 5, uf(0.001) * s.part(53)),
            C(5, 6, uf(0.001) * s.part(54)),
            R(1, 2, 22e3),
            R(1, 3, 39e3),
            R(4, 0, 6.8e3),
            R(6, 0, 18e3),
            R(5, 7, 18e3),
            Gain(7, 6, 1.0 + 39.0 / 22.0),
        ];
        self.high.wire(&high, t, [(3, 0)], [(7, 0)]);
        // 1 the long envelope, 2 the own one, 3 between its resistors, 4 the collector, 5 and 6
        // the high-pass, 7 its amplifier.
        let middle = [
            C(2, 0, uf(1.0) * slow),
            C(3, 0, uf(0.47) * slow),
            C(4, 0, uf(0.003)),
            C(4, 5, uf(0.001) * s.part(51)),
            C(5, 6, uf(0.001) * s.part(52)),
            R(2, 3, 33e3),
            R(3, 4, 33e3),
            // 33 kilohms over 10 share the long envelope, and 33 more take it here.
            R(8, 0, 10e3),
            R(1, 8, 33e3),
            R(8, 4, 33e3),
            R(6, 0, 18e3),
            R(5, 7, 18e3),
            Gain(7, 6, 2.0),
        ];
        self.middle.wire(&middle, t, [(4, 0)], [(7, 0)]);
        // 1 the long envelope, 2 what it charges, 3 the collector, 4 and 5 the high-pass, 6 its
        // follower.
        let low = [
            C(2, 0, uf(2.2) * slow),
            C(3, 4, uf(0.0015) * s.part(48)),
            C(4, 5, uf(0.0015) * s.part(59)),
            R(1, 2, 33e3),
            R(2, 3, 22e3),
            R(4, 6, 22e3),
            R(5, 0, 82e3),
            Gain(6, 5, 1.0),
        ];
        self.low.wire(&low, t, [(3, 0)], [(6, 0)]);
        let [high, middle, low] = [
            self.high.ohms(0, 0),
            self.middle.ohms(0, 0),
            self.low.ohms(0, 0),
        ];
        self.load = Load::new([-high, -middle, -low, 1e6]);
        // 1 the high, 2 the middle, 3 the low band; 5 and 7 the ends of the tone knob, whose
        // wiper is grounded; 11 where they meet, 12 the last amplifier's input, 13 its output.
        let tone = f64::from(s.tone);
        let mix = [
            C(1, 4, uf(0.01)),
            C(2, 6, uf(0.01)),
            C(3, 8, uf(0.01)),
            C(9, 0, uf(0.0033)),
            C(11, 12, uf(0.01)),
            C(12, 13, LEVEL_FARADS),
            R(4, 5, 22e3),
            R(6, 7, 10e3),
            R(8, 9, 100e3),
            R(9, 7, 10e3),
            R(5, 0, (20e3 * tone).max(5.0)),
            R(7, 0, 2.2e3 + 20e3 * (1.0 - tone)),
            R(5, 11, 22e3),
            R(7, 11, 15e3),
            R(12, 13, LEVEL_OHMS),
            // (A node of the count that nothing hangs on would leave the net without an answer.)
            R(10, 0, 1.0),
            Amp(13, 0, 12),
        ];
        self.mix.wire(&mix, t, [], [(13, 0)]);
    }

    pub fn hit(&mut self, volts: f32) {
        let height = voicing(volts) - 2.0 * DIODE;
        self.long = self.long.max(height);
        if height > self.high.held(0) {
            self.high.charge(0, height);
            self.high_rings = true;
        }
        if height > self.middle.held(0) {
            self.middle.charge(0, height);
        }
    }

    /// How much is left in the longest envelope, of 1 for a stroke without an accent.
    pub fn left(&self) -> f32 {
        self.long * (1.0 / 5.8)
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        let sum = self.cluster.sum();
        let [dark] = self.bands[0].step(&[sum], &[]);
        let [bright] = self.bands[1].step(&[sum], &[]);
        self.long *= self.long_keep;
        let long = [(self.long - DIODE).at_least(0.0)];
        // The follower's emitter feeds R92 and R89 to ground and the low band's envelope through
        // R105. With the knob far up its base takes as much as the knob itself.
        let amperes = long[0] * (1.0 / 43e3) + (long[0] - self.low.held(0)) * (1.0 / 33e3);
        self.long -= amperes.at_least(0.0) * self.lean;
        // The high band is over long before the others.
        let (high, [a]) = if self.high_rings {
            self.high.open(&[])
        } else {
            Default::default()
        };
        let (middle, [b]) = self.middle.open(&long);
        let (low, [c]) = self.low.open(&long);
        let most = self.load.most([a, b, c, 0.0]);
        let taken = self.swings.next([bright, bright, dark, 0.0], most);
        let [high] = if self.high_rings {
            self.high.close(high, &[taken[0]])
        } else {
            [0.0]
        };
        let [middle] = self.middle.close(middle, &[taken[1]]);
        let [low] = self.low.close(low, &[taken[2]]);
        self.mix.step(&[high, middle, low], &[])[0]
    }

    pub fn tick(&mut self) -> bool {
        for net in &mut self.bands {
            net.flush();
        }
        self.high.flush();
        self.middle.flush();
        self.low.flush();
        self.mix.flush();
        sink(&mut self.high, 0);
        sink(&mut self.high, 1);
        sink(&mut self.middle, 0);
        sink(&mut self.middle, 1);
        sink(&mut self.low, 0);
        self.high_rings = self.high.held(0).max(self.high.held(1)) > 0.02;
        // (With so little over a diode's voltage the long one lets nothing through.)
        self.high_rings
            || self.long > DIODE + 0.2
            || self.middle.held(0).max(self.low.held(0)) > 0.02
    }
}
