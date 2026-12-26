//! The metal: six square waves that fit nothing, two band-passes, and what the closed hat,
//! the open hat and the cowbell make of them. These circuits run at twice the rate.

use super::net::{step_at, uf, Net, Part};
use super::parts::{exp, voicing, Load, Rng, Swing, DIODE, SUPPLY, VT};
use super::tee::{LEVEL_FARADS, LEVEL_OHMS};
use super::Settings;
use cubed_simd::fast::Bounded;
use Part::{Amp, Gain, C, R};

/// The six Schmitt triggers of a machine with its nominal parts, in hertz (Werner, Abel and
/// Smith, "The TR-808 cymbal", ICMC 2014, section 3); the last two are trimmed to 800 and 540
/// (service notes, page 14) and are the cowbell.
const HZ: [f32; 6] = [205.3, 304.4, 369.6, 522.7, 800.0, 540.0];
/// The part of a cycle they are up (the same paper).
const DUTY: f32 = 0.4798;
/// Their supply.
const HIGH: f32 = 5.0;

/// The six oscillators. They run all the time and nothing sets them back, so every hit finds
/// them elsewhere.
#[derive(Clone, Debug)]
pub struct Cluster {
    phase: [f32; 8],
    step: [f32; 8],
    per: [f32; 8],
}

impl Cluster {
    pub fn new(seed: u64) -> Cluster {
        let mut rng = Rng::new(seed);
        Cluster {
            phase: std::array::from_fn(|_| rng.unit()),
            step: [0.0; 8],
            per: [0.0; 8],
        }
    }

    pub fn set(&mut self, s: &Settings, rate: f32) {
        for (k, hz) in HZ.into_iter().enumerate() {
            // The trimmed pair is right in every machine.
            let part = if k < 4 { s.part(10 + k as u32) } else { 1.0 };
            self.step[k] = (hz * s.tune * part as f32 / rate).min(0.4);
            self.per[k] = 1.0 / self.step[k];
        }
    }

    /// How much of the next sample each is up. Taking the mean over the sample, and not what
    /// stands at its beginning, keeps most of what lies above the rate from coming down.
    #[inline(always)]
    pub fn next(&mut self) -> [f32; 8] {
        let mut up = [0.0; 8];
        for (((up, phase), step), per) in (up.iter_mut().zip(&mut self.phase))
            .zip(&self.step)
            .zip(&self.per)
        {
            let to = *phase + step;
            let round = if to >= 1.0 { 1.0 } else { 0.0 };
            let left = to - round;
            *up = (left.at_most(DUTY) + round * DUTY - phase.at_most(DUTY)) * per;
            *phase = left;
        }
        up
    }

    /// The sum on its way to the band-passes: each through 120 kilohms into one.
    #[inline(always)]
    pub fn sum(&mut self) -> f32 {
        let up = self.next();
        (up[0] + up[1] + up[2] + up[3] + up[4] + up[5]) * (HIGH * 0.952 / 120.0)
    }
}

/// One of the two band-passes, 3.4 and 7.1 kHz.
pub type Band = Net<3, 1, 0, 1>;

pub fn band(net: &mut Band, high: bool, s: &Settings, rate: f32) {
    // 1 the sum, 2 behind the capacitor, 3 the inverting input, 4 the foot, 5 the output.
    let (before, ohms, c, hz) = if high {
        (0.001, 22e3, 0.0033, 7_117.0)
    } else {
        (0.0033, 33e3, 0.0068, 3_454.0)
    };
    let which = 13 + 2 * u32::from(high);
    let parts = [
        C(1, 2, uf(before)),
        C(3, 4, uf(c) * s.part(which)),
        C(4, 5, uf(c) * s.part(which + 1)),
        R(2, 3, ohms + 952.0),
        R(3, 5, 82e3),
        R(4, 0, 560.0),
        Amp(5, 0, 3),
    ];
    net.wire(&parts, step_at(hz, f64::from(rate)), [], [(5, 0)]);
}

/// The swinging transistor as the hats and the cymbal have it.
pub fn swing<const N: usize>(rate: f32) -> Swing<N> {
    Swing::new(0.022e-6, 2e6, 0.0, 100.0, 0.045, rate)
}

/// The closed and the open hat.
#[derive(Clone, Debug)]
pub struct Hat {
    rate: f32,
    opened: bool,
    cluster: Cluster,
    band: Band,
    swing: Swing,
    /// The envelope of the open hat, and the time since the hit against the time it is held.
    envelope: f32,
    age: f32,
    hold: f32,
    slow: f32,
    load: Load,
    out: Net<6, 1, 1, 1>,
}

impl Hat {
    pub fn new(rate: f32, seed: u64, opened: bool) -> Hat {
        Hat {
            rate,
            opened,
            cluster: Cluster::new(seed),
            band: Net::default(),
            swing: swing(rate),
            envelope: 0.0,
            age: 0.0,
            hold: 0.0,
            slow: 1.0,
            load: Load::default(),
            out: Net::default(),
        }
    }

    pub fn set(&mut self, s: &Settings) {
        self.cluster.set(s, self.rate);
        band(&mut self.band, true, s, self.rate);
        // 1 the open hat's envelope, 2 the closed one's, 3 the collector, 4 and 5 the
        // high-pass, 6 its follower, 7 the way out, 8 the last amplifier's input, 9 its output.
        let (own, other) = if self.opened {
            (1e-3, 1e12)
        } else {
            (1e12, 1e-3)
        };
        let (c, way) = if self.opened {
            (0.0015, 39e3)
        } else {
            (0.001, 33e3)
        };
        let slow = f64::from(s.decay);
        let parts = [
            C(2, 0, uf(0.47) * slow),
            C(3, 0, uf(0.003)),
            C(4, 5, uf(c) * s.part(17)),
            C(3, 4, uf(c) * s.part(18)),
            C(6, 7, 470e-12),
            C(8, 9, LEVEL_FARADS),
            R(1, 10, own),
            R(2, 10, other),
            R(2, 0, 330e3),
            R(10, 3, 33e3),
            R(4, 6, 2.7e3),
            R(5, 0, 68e3),
            Gain(6, 5, 1.0),
            R(7, 8, way),
            R(8, 9, LEVEL_OHMS),
            Amp(9, 0, 8),
        ];
        self.out
            .wire(&parts, 1.0 / f64::from(self.rate), [(3, 0)], [(9, 0)]);
        self.load = Load::new([-self.out.ohms(0, 0)]);
        // The decay knob: 0.1 to 2.1 megohms fill 10 microfarads up to a junction's voltage.
        self.hold = (0.1e6 + 2e6 * s.knob) * 10e-6 * s.decay;
        self.slow = 1.0 / (0.47e-6 * s.decay * self.rate);
    }

    /// One that is lower than what still rings changes nothing.
    pub fn hit(&mut self, volts: f32) {
        let height = voicing(volts) - DIODE;
        if self.opened {
            (self.envelope, self.age) = (self.envelope.max(height), 0.0);
        } else if height > self.out.held(0) {
            self.out.charge(0, height);
        }
    }

    /// How much is left in the envelope, of 1 for a stroke without an accent.
    pub fn left(&self) -> f32 {
        self.envelope.max(self.out.held(0)) * (1.0 / 6.4)
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        let sum = self.cluster.sum();
        let [signal] = self.band.step(&[sum], &[]);
        let mut u = [0.0];
        if self.opened {
            // A transistor that opens as its base charges, and lets the envelope go.
            self.age += 1.0 / self.rate;
            let base = SUPPLY * self.age / self.hold;
            let on = 1.0 / (1.0 + exp(((DIODE - base) / VT).at_least(-40.0)));
            self.envelope -= self.envelope * self.slow * (1e-6 + on * 1e-5);
            u[0] = (self.envelope - DIODE).at_least(0.0);
        }
        let (sum, open) = self.out.open(&u);
        let most = self.load.most(open);
        let taken = self.swing.next([signal], most);
        self.out.close(sum, &taken)[0]
    }

    pub fn tick(&mut self) -> bool {
        self.band.flush();
        self.out.flush();
        if self.opened {
            self.envelope > DIODE + 0.02
        } else {
            sink(&mut self.out, 0);
            self.out.held(0) > 0.02
        }
    }
}

/// The last of an envelope leaves through a diode ever more slowly and is never gone. Below
/// a third of a volt, 60 dB under a hard hit, it is helped along, and more where nothing of any is
/// left (once in 16 samples).
pub fn sink<const S: usize, const U: usize, const P: usize, const O: usize>(
    net: &mut Net<S, U, P, O>,
    k: usize,
) {
    let held = net.held(k);
    if held < 0.33 {
        net.charge(k, held * if held < 0.15 { 0.97 } else { 0.998 });
    }
}

/// The cowbell: the two trimmed oscillators, each through a swinging transistor of its own,
/// and one band-pass over both.
#[derive(Clone, Debug)]
pub struct Cowbell {
    rate: f32,
    cluster: Cluster,
    swings: Swing<2>,
    load: Load<2>,
    out: Net<7, 0, 2, 1>,
}

impl Cowbell {
    pub fn new(rate: f32, seed: u64) -> Cowbell {
        Cowbell {
            rate,
            cluster: Cluster::new(seed),
            swings: Swing::new(10e-6, 470e3, 2.06e3, 100.0, 0.14, rate),
            load: Load::default(),
            out: Net::default(),
        }
    }

    pub fn set(&mut self, s: &Settings) {
        self.cluster.set(s, self.rate);
        let by = 1.0 / f64::from(s.tune);
        // (With the two capacitors that are printed it rings half as long again as a recorded
        // machine; electrolytic ones are seldom what they say.)
        let slow = 0.8 * f64::from(s.decay);
        // 1 the envelope and 2 its second part, 3 and 4 the collectors, 5 and 6 on their way, 7
        // where they meet, 8 the band-pass's inverting input, 9 its output, 10 behind the
        // level knob, 11 the output.
        let parts = [
            C(1, 0, uf(0.47) * slow),
            C(2, 0, uf(1.0) * slow),
            C(5, 7, uf(0.0022) * by),
            C(6, 7, uf(0.0022) * by),
            C(7, 8, uf(0.01) * by * s.part(28)),
            C(7, 9, uf(0.0033) * by * s.part(29)),
            C(10, 11, uf(0.022)),
            R(1, 2, 33e3),
            R(1, 3, 100e3),
            R(1, 4, 100e3),
            R(3, 5, 10e3),
            R(4, 6, 10e3),
            R(7, 0, 2.2e3),
            R(8, 9, 470e3),
            Amp(9, 0, 8),
            R(9, 10, 8.2e3),
            R(10, 0, 5e3),
            R(11, 0, 22e3),
        ];
        let step = 1.0 / f64::from(self.rate);
        self.out.wire(&parts, step, [(3, 0), (4, 0)], [(11, 0)]);
        self.load = Load::new([-self.out.ohms(0, 0), -self.out.ohms(1, 1)]);
    }

    pub fn hit(&mut self, volts: f32) {
        // A kilohm and a diode: in the millisecond of the trigger most of the way.
        let (to, held) = (voicing(volts) - DIODE, self.out.held(0));
        if to > held {
            self.out.charge(0, held + (to - held) * 0.88);
        }
    }

    /// How much is left in the envelope, of 1 for a stroke without an accent.
    pub fn left(&self) -> f32 {
        self.out.held(0) * (1.0 / 6.4)
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        let up = self.cluster.next();
        const DRIVE: f32 = HIGH * 2.2 / 35.2;
        // The two hang on one envelope and one filter but take next to nothing from each other.
        let (sum, open) = self.out.open(&[]);
        let most = self.load.most(open);
        let signals = [(up[4] - DUTY) * DRIVE, (up[5] - DUTY) * DRIVE];
        let taken = self.swings.next(signals, most);
        self.out.close(sum, &taken)[0]
    }

    pub fn tick(&mut self) -> bool {
        self.out.flush();
        sink(&mut self.out, 0);
        sink(&mut self.out, 1);
        self.out.held(0) > 0.02
    }
}
