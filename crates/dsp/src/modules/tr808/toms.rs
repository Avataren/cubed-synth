//! The toms and congas.

use super::net::{step_at, uf, Net, Part};
use super::parts::{exp, keep, ln, Noise, Spike, Trigger, DIODE, VT};
use super::tee::{loss, slide, strike, LEVEL_OHMS};
use super::Settings;
use Part::{Amp, Gain, C, R};

/// A tom, or the conga that the same circuit is with one capacitor less. Two germanium diodes
/// lie over a part of the foot: a large swing opens them, and the pitch starts higher. Behind
/// a tom there is a little dark noise that lasts longer than the tone.
#[derive(Clone, Debug)]
pub struct Tom {
    rate: f32,
    tune: f32,
    /// How long it rings, times what it does in the machine.
    ring: f32,
    kind: &'static TomParts,
    trigger: Trigger,
    net: Net<2, 1, 1, 1>,
    spike: Spike,
    share: f32,
    /// How much of the diodes there is, and what lies in a row with them.
    bend: f32,
    series: f32,
    noise: Noise,
    level: f32,
    /// The envelope of the noise: what its base's capacitor holds.
    held: f32,
    held_keep: f32,
    /// A low-pass and a high-pass at the noise's way out, and the last amplifier.
    out: Net<4, 2, 0, 1>,
}

/// What tells the six of them apart, as the schematic has it. Microfarads and ohms.
#[derive(Debug)]
pub struct TomParts {
    /// The capacitors of the bridged T.
    c: [f64; 2],
    /// The capacitor of the pulse, the resistors that divide it.
    pulse: (f64, f64, f64),
    /// For a tom the noise: the envelope's capacitor, the two of its filter.
    noise: Option<(f64, f64, f64)>,
    /// What couples the two to the last amplifier.
    out: f64,
}

/// Low, mid and high tom, low, mid and high conga.
pub const TOMS: [TomParts; 6] = [
    TomParts {
        c: [0.056, 0.059],
        pulse: (0.0068, 22e3, 4_700.0),
        noise: Some((0.039, 0.047, 0.018)),
        out: 0.047,
    },
    TomParts {
        c: [0.0352, 0.039],
        pulse: (0.0027, 22e3, 6_800.0),
        noise: Some((0.033, 0.033, 0.015)),
        out: 0.039,
    },
    TomParts {
        c: [0.027, 0.0276],
        pulse: (0.0027, 22e3, 5_600.0),
        noise: Some((0.033, 0.027, 0.01)),
        out: 0.033,
    },
    TomParts {
        c: [0.056, 0.012],
        pulse: (0.0068, 22e3, 1_137.0),
        noise: None,
        out: 0.047,
    },
    TomParts {
        c: [0.027, 0.012],
        pulse: (0.0027, 22e3, 1_662.0),
        noise: None,
        out: 0.039,
    },
    TomParts {
        c: [0.027, 0.0056],
        pulse: (0.0027, 22e3, 1_183.0),
        noise: None,
        out: 0.033,
    },
];

/// The foot with the tuning knob in the middle. By the schematic it is 1250 ohms; with a tenth
/// more all six are within 2 % of the frequencies in the service notes' table and of a
/// recorded machine's.
const TOM_FOOT: f64 = 1_375.0;

/// The 1S188FM germanium diodes, back to back: `i = 2 LEAK sinh(v / SPREAD)`. A fit to how far
/// the pitch of a real machine's toms falls, no data sheet.
const LEAK: f32 = 4e-6;
const SPREAD: f32 = 1.6 * VT;

/// The current through the diodes with `ohms` in a row, `volts` over all of it.
#[inline(always)]
fn diodes(volts: f32, ohms: f32) -> f32 {
    let size = volts.abs();
    // Newton's steps from above, where the curve bends towards the solution.
    let mut v = size.min(SPREAD * ln(1.0 + size / (ohms * LEAK)));
    for _ in 0..3 {
        let x = exp((v / SPREAD).min(40.0));
        let (i, g) = (LEAK * (x - 1.0 / x), LEAK / SPREAD * (x + 1.0 / x));
        v -= (v + ohms * i - size) / (1.0 + ohms * g);
    }
    ((size - v) / ohms).copysign(volts)
}

impl Tom {
    pub fn new(rate: f32, seed: u64, which: usize) -> Tom {
        let kind = &TOMS[which];
        let (farads, series, shunt) = kind.pulse;
        let envelope = kind.noise.map_or(0.03, |n| n.0);
        Tom {
            rate,
            tune: 1.0,
            ring: 1.0,
            kind,
            trigger: Trigger::default(),
            net: Net::default(),
            spike: Spike::new((farads * 1e-6 * (series + shunt)) as f32, rate),
            share: (shunt / (series + shunt)) as f32,
            bend: 1.0,
            series: 0.0,
            noise: Noise::new(seed, rate),
            level: 0.0,
            held: 0.0,
            held_keep: keep(envelope as f32 * 2.2, rate),
            out: Net::default(),
        }
    }

    pub fn set(&mut self, s: &Settings) {
        let rate = f64::from(self.rate);
        // The foot is a kilohm and as much of the 500 ohms of the tuning knob as is turned in;
        // the diodes and the rest of the knob lie over the kilohm. What the knob cannot reach
        // scales the whole foot.
        let ring = f64::from(s.decay);
        let foot = TOM_FOOT / f64::from(s.tune * s.tune);
        let turned = (foot - 1_000.0).max(0.0).min(500.0);
        let by = foot / (1_000.0 + turned) / ring;
        let back = 820e3 * ring;
        let [c1, c2] = [
            uf(self.kind.c[0]) * s.part(76),
            uf(self.kind.c[1]) * s.part(78),
        ];
        let ground = 1.0 / (1.0 / (foot / ring) + 1.0 / back);
        let hz = 1.0 / (std::f64::consts::TAU * (ground * back * c1 * c2).sqrt());
        // 1 the pulse, 2 the inverting input, 3 the foot, 4 the output, 5 that turned over, 6
        // the knob's wiper.
        let tee = [
            C(2, 3, c1),
            C(3, 4, c2),
            R(2, 3, loss(c1, hz)),
            R(3, 4, loss(c2, hz)),
            R(2, 4, back),
            R(3, 6, 1_000.0 * by),
            R(6, 0, (turned * by).max(1.0)),
            R(5, 3, back),
            Amp(4, 1, 2),
            Gain(5, 4, -1.0),
        ];
        self.net.wire(&tee, step_at(hz, rate), [(3, 6)], [(4, 0)]);
        slide(&mut self.net, self.tune * self.ring, s.tune * s.decay);
        (self.tune, self.ring) = (s.tune, s.decay);
        self.bend = s.bend;
        self.series = ((500.0 - turned) * by) as f32;
        self.level = if self.kind.noise.is_some() {
            2.0 * s.noise
        } else {
            0.0
        };
        let (_, couple, dark) = self.kind.noise.unwrap_or((0.0, 0.03, 0.013));
        // 1 the resonator, turned over; 2 the noise's collector, 3 and 4 its filter, 5 where the
        // two meet, 6 the last amplifier's input, 7 its output.
        let parts = [
            C(5, 6, uf(self.kind.out)),
            C(2, 3, uf(couple)),
            C(4, 0, uf(dark)),
            C(6, 7, uf(0.001)),
            R(1, 5, 100e3),
            R(3, 0, 22e3),
            R(3, 4, 22e3),
            R(4, 5, 100e3),
            R(6, 7, LEVEL_OHMS),
            Amp(7, 0, 6),
        ];
        self.out.wire(&parts, 1.0 / rate, [], [(7, 0)]);
    }

    pub fn hit(&mut self, volts: f32) {
        self.trigger.fire(volts, self.rate);
        self.spike
            .kick(volts * self.share * strike(self.tune, self.ring));
        self.held = self.held.max(volts - DIODE);
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        self.trigger.next();
        let u = [self.spike.next()];
        let (sum, [open]) = self.net.open(&u);
        // A swing of the foot opens the diodes. The foot of a drum tuned higher or ringing longer
        // swings less; the diodes are given what it would be in the machine.
        let ohms = self.series - self.net.ohms(0, 0);
        let (tune, by) = (self.tune, self.tune * self.ring);
        let current = self.bend * tune * diodes(open * by, ohms * tune * by);
        let ring = self.net.close(sum, &[current])[0];
        // The noise: a transistor that conducts as much as the envelope's capacitor gives its
        // base through 2.2 megohms, into 4.7 kilohms.
        let hiss = if self.level > 0.0 && self.held > DIODE {
            self.held = DIODE + (self.held - DIODE) * self.held_keep;
            let white = self.noise.white();
            let pink = self.noise.pink(white) * (3.3 / 18.3);
            let base = (self.held - DIODE) / 2.2e6;
            let gain = 300.0 * 4_700.0 * base / (base * 35.7e3 + VT);
            pink * gain * self.level
        } else {
            0.0
        };
        self.out.step(&[ring, -hiss], &[])[0]
    }

    pub fn tick(&mut self) -> bool {
        self.net.flush();
        self.out.flush();
        let noise = self.level > 0.0 && self.held > DIODE + 0.01;
        self.trigger.is_up() || noise || !self.net.rests(1e-4)
    }

    /// What rings, `by` times as loud.
    pub fn turn_down(&mut self, by: f32) {
        self.net.scale(by);
        self.out.scale(by);
    }
}
