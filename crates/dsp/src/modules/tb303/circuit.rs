//! What moves the filter and the loudness: two envelopes, and what an accent does with them.
//!
//! - The *main envelope* is a capacitor that every new note fills at once and that empties through the
//!   decay knob. It goes to the filter through the knob for the envelope's depth. That knob does more
//!   than it says: the envelope ends below the voltage the filter rests on, so that more depth also
//!   lets the filter sink further when the envelope is over.
//! - The *volume envelope* is another capacitor with a decay that no knob moves: a held note is gone
//!   after some three and a half seconds.
//! - An *accent* sets the main envelope to its shortest decay and lets it out on two more ways, both
//!   through the accent knob. One adds it to the loudness. The other fills a capacitor through a diode
//!   and through the second half of the resonance knob, and what that capacitor holds opens the
//!   filter. With little resonance the filter jumps with the envelope; with much of it the capacitor
//!   makes a slow swell of it. Nothing empties it but the filter's own input, in a tenth of a second
//!   and more: so accents close behind one another pile up, each opening the filter further, and the
//!   plain note after them is brighter too.
//!
//! The network is that of Roland's service notes (page 5, and "VCF envelope modulation" on page 8);
//! the filter's current grows by e for every 26 mV at the base of a transistor, where the ways meet.
//! Compared with a simulation of the whole network and with the range of a real one that Robin Schmidt
//! measured for his Open303 (0.74 to 0.86 octaves with the depth at nothing, 4.5 to 5.1 at the most).

use cubed_simd::fast;

use super::super::kit::exp2;

/// Volts: the main envelope's fall and where it ends, and what the filter's inputs rest on.
const PEAK: f32 = 9.9;
const FLOOR: f32 = 0.21;
const RAIL: f32 = 3.27;
/// What a volt over the rail does to the filter in octaves, through the depth knob's 220k and the
/// sweep's 100k, into 2.2k.
const DEPTH: f32 = 0.541;
const SWEEP: f32 = 1.19;
/// The ways of the accent: a diode and 47k before the resonance knob's 50k, 100k behind it, 1 uF.
const DIODE: f32 = 0.5;
const SERIES: f32 = 47.0;
const KNOB: f32 = 50.0;
const LOAD: f32 = 100.0;
/// Seconds that 1 uF and 1k make.
const MICRO: f32 = 0.001;
/// The accent's current into the amplifier: over 69k, from two diodes up, beside the 49 uA of a plain
/// note.
const LOUDER: f32 = 1.0 / (69.0 * 0.0487);
const TWO_DIODES: f32 = 1.12;
/// The volume envelope: a capacitor on its way down to below where the amplifier closes.
const VOLUME_SPAN: f32 = 1.11;

/// The knobs, as [`Circuit::step`] takes them.
#[derive(Clone, Copy, Debug)]
pub struct Knobs {
    /// 0..1: how deep the envelope goes into the filter, the resonance, the accent.
    pub depth: f32,
    pub resonance: f32,
    pub accent: f32,
    /// Seconds until the main envelope is down to a tenth, and with an accent.
    pub decay: f32,
    pub accent_decay: f32,
    /// How much slower (above 1) or faster the sweep's capacitor fills and empties.
    pub sweep: f32,
    /// Seconds until a held note is silent.
    pub volume_decay: f32,
    pub attack: f32,
    pub release: f32,
}

pub struct Circuit {
    /// The main envelope, 0 to 1.
    main: f32,
    /// Volts on the sweep's capacitor over the rail.
    charge: f32,
    /// What the volume's capacitor has left, 0 to 1.
    volume: f32,
    /// The gate behind the amplifier, 0 to 1, and how long it has been let go.
    open: f32,
    closing: f32,
    accented: bool,
    gate: bool,
    /// The accent's part of the loudness: a little capacitor rounds it.
    louder: f32,
    /// What the accent knob is loaded with, in mA.
    drawn: f32,
}

/// What the circuit says to the sound.
#[derive(Clone, Copy, Debug, Default)]
pub struct Says {
    /// Octaves that the filter stands over or under where its knob is.
    pub octaves: f32,
    /// The loudness: 1 for a plain note's first moment.
    pub level: f32,
}

impl Circuit {
    pub fn new() -> Circuit {
        Circuit {
            main: 0.0,
            charge: 0.0,
            volume: 0.0,
            open: 0.0,
            closing: 0.0,
            accented: false,
            gate: false,
            louder: 0.0,
            drawn: 0.0,
        }
    }

    /// A note starts: both envelopes from the top. If the one before is still open, the loudness goes
    /// up from where that one has left it: a jump would click.
    pub fn strike(&mut self, accented: bool) {
        self.open *= self.falls();
        (self.main, self.volume) = (1.0, 1.0);
        self.gate = true;
        self.accented = accented;
    }

    /// The gate stays up into the next note: only the accent is that note's own.
    pub fn slide(&mut self, accented: bool) {
        self.accented = accented;
    }

    pub fn let_go(&mut self) {
        self.gate = false;
        self.closing = 0.0;
    }

    /// `seconds` further.
    pub fn step(&mut self, k: &Knobs, seconds: f32) -> Says {
        const TENTH: f32 = std::f32::consts::LOG2_10; // the decays are times to a tenth
        const E: f32 = std::f32::consts::LOG2_E;
        let decay = if self.accented {
            k.accent_decay
        } else {
            k.decay
        };
        self.main *= exp2(-TENTH * seconds / decay);
        let volts = FLOOR + PEAK * self.main;
        // The depth knob's lower end stands on 10k, so that a sixth of the envelope is always there.
        let depth = (10.0 + KNOB * k.depth) / (10.0 + KNOB);
        let mut octaves = DEPTH * depth * (volts - RAIL);

        // The accent knob, and what its wiper has left of the volts when two circuits draw on it.
        let inner = KNOB * k.accent * (1.0 - k.accent);
        let wiper = if self.accented {
            fast::max(k.accent * volts - inner * self.drawn, 0.0)
        } else {
            0.0
        };
        // The sweep: from the diode over 47k and a part of the resonance knob to its wiper, from there
        // over the rest of it to the capacitor, and over 100k to the filter. Volts over the rail.
        let (near, far) = (
            SERIES + KNOB * k.resonance,
            fast::max(KNOB * (1.0 - k.resonance), 0.5),
        );
        let source = wiper - DIODE - RAIL;
        let quiet = self.charge * LOAD / (LOAD + far);
        let (at, before) = if source > quiet {
            let (a, b, c) = (1.0 / near, 1.0 / far, 1.0 / LOAD);
            let all = 1.0 / (a + b + c);
            // Where the capacitor would end, and what it sees on the way there.
            let end = source * LOAD / (LOAD + near);
            let through = far + 1.0 / (a + c);
            let was = self.charge;
            self.charge = end + (was - end) * exp2(-E * seconds / (MICRO * through * k.sweep));
            ((source * a + self.charge * b) * all, true)
        } else {
            self.charge *= exp2(-E * seconds / (MICRO * (LOAD + far) * k.sweep));
            (self.charge * LOAD / (LOAD + far), false)
        };
        octaves += SWEEP * at;

        // The loudness.
        let into = fast::max(wiper - TWO_DIODES, 0.0);
        self.louder += (1.0 - exp2(-E * seconds / 0.0006)) * (into * LOUDER - self.louder);
        self.drawn = into / 69.0
            + if before {
                fast::max(source - at, 0.0) / near
            } else {
                0.0
            };
        // (The capacitor's time is such that the note is silent at the time the knob says.)
        const ENDS: f32 = 2.312; // ln(1.11 / 0.11)
        self.volume *= exp2(-E * ENDS * seconds / k.volume_decay);
        if self.gate {
            self.open = fast::min(self.open + seconds / k.attack, 1.0);
        } else {
            // Half of the release at the old level, then straight down.
            self.closing += seconds;
            if self.closing > 0.5 * k.release {
                let down = fast::min(self.closing - 0.5 * k.release, seconds);
                self.open = fast::max(self.open - down / (0.5 * k.release), 0.0);
            }
        }
        // An accent outlives the gate: its way to the amplifier has no switch.
        Says {
            octaves,
            level: self.open * self.falls() + self.louder,
        }
    }

    /// The volume envelope, 1 to 0.
    fn falls(&self) -> f32 {
        fast::max(VOLUME_SPAN * self.volume - (VOLUME_SPAN - 1.0), 0.0)
    }

    pub fn is_up(&self) -> bool {
        self.gate
    }

    /// Whether there is anything more to hear.
    pub fn is_over(&self) -> bool {
        !self.gate && self.open <= 0.0 && self.louder < 1e-4
    }

    /// Time that passed without a sound: the envelope and the charge go on falling.
    pub fn rest(&mut self, decay: f32, sweep: f32, seconds: f32) {
        self.main *= exp2(-3.32 * seconds / decay);
        self.charge *= exp2(-1.44 * seconds / (MICRO * (LOAD + 25.0) * sweep));
        self.accented = false;
    }

    /// Silence. The sweep's charge stays, as it does from one note to the next in the instrument: a
    /// synth takes back its voice between two notes that are apart.
    pub fn silence(&mut self) {
        let charge = self.charge;
        *self = Circuit::new();
        self.charge = charge;
    }

    #[cfg(test)]
    pub fn main(&self) -> f32 {
        self.main
    }

    pub fn flush(&mut self) {
        for x in [&mut self.main, &mut self.charge, &mut self.volume] {
            if x.abs() < 1e-9 {
                *x = 0.0;
            }
        }
    }
}
