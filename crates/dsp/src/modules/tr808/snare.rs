//! The snare drum.

use super::net::{uf, Net, Part};
use super::parts::{Load, Noise, Spike, Swing, Trigger, DIODE};
use super::tee::{slide, Tee, TeeNet, LEVEL_FARADS, LEVEL_OHMS};
use super::Settings;
use Part::{Amp, Gain, C, R};

/// The snare drum: two resonators struck by the same pulse, mixed by the tone knob, and noise
/// through a swinging transistor whose envelope the snappy knob charges.
#[derive(Clone, Debug)]
pub struct Snare {
    rate: f32,
    /// Its pitch times its length, both times what they are in the machine.
    tuned: f32,
    /// How hard the two drums are struck, so that a tuned snare is as loud and a longer one no
    /// louder. (The pulse is as long as their cycles and heard itself: tuned, they need less of a
    /// hand than the toms.)
    strike: f32,
    trigger: Trigger,
    low: TeeNet,
    high: TeeNet,
    spike: Spike,
    /// What of the trigger reaches the two directly.
    share: [f32; 2],
    noise: Noise,
    swing: Swing,
    load: Load,
    /// The envelope, the transistor's collector and the high-pass behind it.
    snap: Net<5, 0, 1, 1>,
    snappy: f32,
    mix: Net<4, 3, 0, 1>,
}

impl Snare {
    pub fn new(rate: f32, seed: u64) -> Snare {
        Snare {
            rate,
            tuned: 1.0,
            strike: 1.0,
            trigger: Trigger::default(),
            low: Net::default(),
            high: Net::default(),
            spike: Spike::new(4.6e-6, rate),
            share: [0.0; 2],
            noise: Noise::new(seed, rate),
            swing: Swing::new(0.022e-6, 2.2e6, 0.0, 100.0, 0.197, rate),
            load: Load::default(),
            snap: Net::default(),
            snappy: 0.5,
            mix: Net::default(),
        }
    }

    pub fn set(&mut self, s: &Settings) {
        let rate = f64::from(self.rate);
        let by = 1.0 / f64::from(s.tune * s.tune);
        let ring = f64::from(s.decay);
        // "Portion changed" on the schematic: the first machines have a snare half an octave higher.
        let (c58, c61, r191, r200) = if s.early {
            (0.027, 0.0068, 8.2e3, 47e3)
        } else {
            (0.056, 0.015, 10e3, 1.0)
        };
        let low = Tee {
            foot: 680.0 * by / ring,
            bridge: 820e3 * ring,
            c: [uf(c58) * s.part(58), uf(0.027) * s.part(59)],
            back: None,
        };
        let high = Tee {
            foot: 2.2e3 * by / ring,
            bridge: 1e6 * ring,
            c: [uf(0.0068) * s.part(60), uf(c61) * s.part(61)],
            back: None,
        };
        let tuned = s.tune * s.decay;
        slide(&mut self.low, self.tuned, tuned);
        slide(&mut self.high, self.tuned, tuned);
        self.tuned = tuned;
        self.strike = 1.0 / (s.tune.powf(1.2) * s.decay);
        low.wire(&mut self.low, rate);
        high.wire(&mut self.high, rate);
        self.share = [(680.0 / 100_680.0), (220.0 / (r191 + 220.0)) as f32];
        self.snappy = s.noise;
        let slow = f64::from(s.decay);
        // 1 the envelope, 2 between its two resistors, 3 the collector, 4 and 5 the high-pass,
        // 6 its follower.
        let snap = [
            C(1, 0, uf(0.47) * slow),
            C(2, 0, uf(0.1) * slow),
            C(3, 0, uf(0.0037)),
            C(3, 4, uf(0.0018) * s.part(66)),
            C(4, 5, uf(0.0018) * s.part(67)),
            R(1, 2, 15e3),
            R(2, 3, 15e3),
            R(4, 6, 22e3),
            R(5, 0, 47e3),
            Gain(6, 5, 1.0),
        ];
        self.snap.wire(&snap, 1.0 / rate, [(3, 0)], [(6, 0)]);
        self.load = Load::new([-self.snap.ohms(0, 0)]);
        // 1 the low, 2 the high resonator, 3 the noise; 4 and 5 the ends of the tone knob, 6 its
        // wiper, 7 the last amplifier's input, 8 its output, 9 the noise's way in.
        let tone = f64::from(s.tone);
        let mix = [
            C(1, 4, uf(0.047)),
            C(2, 5, uf(0.047)),
            C(3, 9, uf(0.01)),
            C(7, 8, LEVEL_FARADS),
            R(5, 10, r200),
            R(4, 6, (100e3 * tone).max(10.0)),
            R(10, 6, (100e3 * (1.0 - tone)).max(10.0)),
            R(6, 7, 100e3),
            R(9, 7, 27e3),
            R(7, 8, LEVEL_OHMS),
            Amp(8, 0, 7),
        ];
        self.mix.wire(&mix, 1.0 / rate, [], [(0, 8)]);
    }

    pub fn hit(&mut self, volts: f32) {
        self.trigger.fire(volts, self.rate);
        self.spike.kick(volts);
        // The knob is a divider of 10 kilohms over 1; two junctions take their share.
        let height = volts * (1.0 + 10.0 * self.snappy) / 11.0 - 2.0 * DIODE;
        if height > self.snap.held(0) {
            self.snap.charge(0, height);
        }
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        let was = self.trigger.is_up();
        let up = self.trigger.next();
        if was && !self.trigger.is_up() {
            self.spike.kick(-self.trigger.volts);
        }
        let volts = if up { self.trigger.volts } else { 0.0 };
        let edge = self.spike.next() * self.strike;
        let volts = volts * self.strike;
        let low = self.low.step(&[volts * self.share[0] + edge], &[0.0])[0];
        let high = self.high.step(&[volts * self.share[1]], &[0.0])[0];
        let (sum, open) = self.snap.open(&[]);
        let most = self.load.most(open);
        let taken = self.swing.next([self.noise.white()], most);
        let snap = self.snap.close(sum, &taken)[0];
        self.mix.step(&[low, high, snap], &[])[0]
    }

    pub fn tick(&mut self) -> bool {
        self.low.flush();
        self.high.flush();
        self.snap.flush();
        self.mix.flush();
        let quiet = self.low.rests(1e-4) && self.high.rests(1e-4) && self.snap.held(0) < 0.2;
        self.trigger.is_up() || !quiet
    }

    /// What rings, `by` times as loud.
    pub fn turn_down(&mut self, by: f32) {
        self.low.scale(by);
        self.high.scale(by);
        self.snap.scale(by);
        self.mix.scale(by);
    }
}
