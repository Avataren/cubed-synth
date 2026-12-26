//! The hand clap and the maracas, which are both made of the noise alone.

use super::net::{uf, Net, Part};
use super::parts::{exp, keep, Load, Noise, Swing, Trigger, DIODE, FORWARD, SUPPLY, VT};
use super::tee::{fall, LEVEL_FARADS, LEVEL_OHMS};
use super::Settings;
use Part::{Amp, Gain, C, R};

/// The hand clap: noise through a band-pass at a kilohertz, and that through two amplifiers.
/// One has the envelope of four claps in 30 ms, of which the last falls away slowly; the other
/// falls more slowly still and stands for the room.
#[derive(Clone, Debug)]
pub struct Clap {
    rate: f32,
    trigger: Trigger,
    noise: Noise,
    band: Net<4, 1, 0, 2>,
    /// The sawtooth of the claps: what its capacitor holds, below zero.
    saw: f32,
    /// What it keeps of a sample between the claps and after the last.
    saw_keeps: [f32; 2],
    /// The current of the claps' amplifier.
    current: f32,
    /// Samples since the hit, and the claps still to come.
    age: f32,
    next: usize,
    /// How far apart the claps are, and the voltage of the accent beside the sawtooth.
    spread: f32,
    accent: f32,
    accent_keep: f32,
    /// The room: two capacitors with a megohm between them, and one before the transistor.
    room: [f32; 2],
    slow: f32,
    level: f32,
    out: Net<4, 1, 1, 1>,
}

/// When the four claps begin, in seconds. The service notes draw the first three about 10.6 ms
/// apart and the last where the 30 ms end (figure 13); these are a recorded machine's.
const CLAPS: [f32; 4] = [0.0, 0.0112, 0.0226, 0.0308];
/// The current that the two transistors share between them.
const SHARED: f32 = (SUPPLY - DIODE) / 15e3;
/// Where the trimmer "C.P. offset" holds the other transistor's base. It is set by ear at
/// the works; here so that the claps fall between one another as a recorded machine's do.
const OFFSET: f32 = -0.465;

impl Clap {
    pub fn new(rate: f32, seed: u64) -> Clap {
        Clap {
            rate,
            trigger: Trigger::default(),
            noise: Noise::new(seed, rate),
            band: Net::default(),
            saw: 0.0,
            // 82 kilohms beside 485, and the 485 alone once a diode has cut the others off.
            saw_keeps: [keep(70.1e3 * 0.47e-6, rate), keep(485e3 * 0.47e-6, rate)],
            current: 0.0,
            age: 0.0,
            next: CLAPS.len(),
            spread: 1.0,
            accent: 0.0,
            accent_keep: keep(0.332, rate),
            room: [0.0; 2],
            slow: 1.0,
            level: 1.0,
            out: Net::default(),
        }
    }

    pub fn set(&mut self, s: &Settings) {
        let t = 1.0 / f64::from(self.rate);
        let by = 1.0 / f64::from(s.tune);
        // 1 the noise, 2 the middle of the band-pass, 3 its inverting input, 4 its output, 5
        // behind the capacitor of the claps' amplifier and 6 that amplifier's input.
        let ohms = if s.early { 22e3 } else { 27e3 };
        let band = [
            C(1, 2, uf(0.0018) * by),
            C(2, 4, uf(0.0047) * by * s.part(129)),
            C(2, 3, uf(0.0047) * by * s.part(128)),
            C(4, 5, uf(0.022)),
            R(1, 2, ohms),
            R(2, 0, 10e3),
            R(3, 4, 100e3),
            R(5, 6, 39e3),
            R(6, 0, 1e3),
            Amp(4, 0, 3),
        ];
        self.band.wire(&band, t, [], [(6, 0), (4, 0)]);
        // 1 the claps, 2 and 3 their way to the last amplifier; 4 the room's collector; 6 the
        // last amplifier's input and 7 its output.
        let out = [
            C(1, 2, uf(0.001)),
            C(3, 0, uf(0.018)),
            C(3, 4, uf(0.0047)),
            C(5, 6, LEVEL_FARADS),
            R(2, 5, 100e3),
            R(3, 0, 10e3),
            R(4, 5, 47e3),
            R(5, 6, LEVEL_OHMS),
            Amp(6, 0, 5),
        ];
        self.out.wire(&out, t, [(3, 0)], [(6, 0)]);
        self.saw_keeps[1] = keep(485e3 * 0.47e-6 * s.decay, self.rate);
        self.spread = self.rate * s.bend.max(0.05);
        self.slow = 1.0 / (self.rate * s.decay);
        self.level = 2.0 * s.noise * if s.early { 1.0 / 16.0 } else { 0.68 / 15.68 };
    }

    pub fn hit(&mut self, volts: f32) {
        self.trigger.fire(volts, self.rate);
        (self.age, self.next) = (0.0, 0);
        self.accent = self.accent.max(volts - 2.0 * DIODE);
        self.room[0] = self.room[0].max(volts - 2.0 * DIODE);
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        self.trigger.next();
        let [near, band] = self.band.step(&[self.noise.white()], &[]);
        // The sawtooth: struck down to the supply through 330 ohms, and back by itself.
        if self.next < CLAPS.len() && self.age >= CLAPS[self.next] * self.spread {
            self.saw += (-SUPPLY - self.saw) * fall(1.0 / (self.rate * 155e-6));
            self.next += usize::from(self.saw < 1.0 - SUPPLY);
        } else {
            self.saw *= self.saw_keeps[usize::from(self.next == CLAPS.len())];
        }
        self.age += 1.0;
        self.accent *= self.accent_keep;
        // Two transistors share a current by what stands between their bases, and the claps'
        // amplifier gets the one's: that makes a steep fall of a slow one. The more it gets, the
        // more its own base takes off that.
        let base = self.saw * (15.0 / 485.0) + self.current * (14.5e3 / FORWARD);
        let between = base - OFFSET - self.accent * (2.2 / 332.0);
        self.current = SHARED / (1.0 + exp((between / VT).min(40.0)));
        // A transconductance amplifier into 82 kilohms.
        let x = near / (2.0 * VT);
        let claps = -82e3 * self.current * x / (1.0 + x.abs() * 0.5);
        // The room.
        let [first, second] = self.room;
        let through = (first - second) * 1e-6;
        let base = (second - DIODE).max(0.0) * 1e-6;
        self.room = [
            first - through * self.slow / 0.018e-6,
            second + (through - base) * self.slow / 0.047e-6,
        ];
        let steep = 300.0 * base / VT;
        let room = band * self.level * steep / (1.0 + 330.0 * steep);
        self.out.step(&[claps], &[room])[0]
    }

    pub fn tick(&mut self) -> bool {
        self.band.flush();
        self.out.flush();
        self.next < CLAPS.len() || self.room[0].max(self.room[1]) > DIODE + 0.004
    }
}

/// The maracas: the noise's highs, swelling for 20 ms and gone at once, like the seeds that
/// fly through the gourd and hit its wall.
#[derive(Clone, Debug)]
pub struct Maracas {
    rate: f32,
    trigger: Trigger,
    noise: Noise,
    swing: Swing,
    load: Load,
    /// How far the capacitor of the envelope has fallen below the supply, the seconds it still
    /// falls, and what it keeps of a sample while it falls and while it comes back.
    held: f32,
    left: f32,
    keeps: [f32; 2],
    slow: f32,
    out: Net<5, 1, 1, 1>,
}

impl Maracas {
    pub fn new(rate: f32, seed: u64) -> Maracas {
        Maracas {
            rate,
            trigger: Trigger::default(),
            noise: Noise::new(seed, rate),
            swing: Swing::new(0.047e-6, 1e6, 6.8e3, 0.0, 0.156, rate),
            load: Load::default(),
            held: 0.0,
            left: 0.0,
            keeps: [0.0; 2],
            slow: 1.0,
            out: Net::default(),
        }
    }

    pub fn set(&mut self, s: &Settings) {
        let by = 1.0 / f64::from(s.tune);
        self.slow = s.decay;
        self.keeps = [
            keep(470e3 * 0.033e-6 * s.decay, self.rate),
            keep(3.3e-3 * s.decay, self.rate),
        ];
        // All of it upside down, the supply being the ground: 1 the envelope, 2 the
        // transistor's collector, 3 to 5 the high-pass and 6 its follower.
        let parts = [
            C(2, 3, uf(0.01)),
            C(4, 5, uf(0.001) * by * s.part(132)),
            C(5, 6, uf(0.001) * by * s.part(133)),
            C(7, 8, uf(0.01)),
            C(9, 10, LEVEL_FARADS),
            R(1, 2, 10e3),
            R(3, 4, 15e3),
            R(5, 7, 3.3e3),
            R(6, 0, 68e3),
            Gain(7, 6, 1.0),
            R(8, 9, 100e3),
            R(9, 10, LEVEL_OHMS),
            Amp(10, 0, 9),
        ];
        self.out
            .wire(&parts, 1.0 / f64::from(self.rate), [(2, 0)], [(10, 0)]);
        self.load = Load::new([-self.out.ohms(0, 0)]);
    }

    pub fn hit(&mut self, volts: f32) {
        self.trigger.fire(volts, self.rate);
        // A capacitor that the trigger fills holds a transistor open until it is empty.
        let time = 8.9e-3 * ((volts - 1.2) / 0.75).max(1.0).ln();
        self.left = self.left.max(time * self.slow);
    }

    #[inline(always)]
    pub fn next(&mut self) -> f32 {
        self.trigger.next();
        if self.left > 0.0 {
            self.left -= 1.0 / self.rate;
            let to = SUPPLY - DIODE;
            self.held = to + (self.held - to) * self.keeps[0];
        } else {
            self.held *= self.keeps[1];
        }
        let u = [self.held];
        let most = self.load.most(self.out.open(&u));
        let taken = self.swing.next([self.noise.white()], most);
        self.out.step(&u, &taken)[0]
    }

    pub fn tick(&mut self) -> bool {
        self.out.flush();
        self.left > 0.0 || self.held > 1e-3
    }
}
