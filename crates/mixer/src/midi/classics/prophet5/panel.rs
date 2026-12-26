//! The panel of the instrument, and what the node `polymod` is told of it.
//!
//! The knobs are in the steps of its converter: 0 to 120 from 0 to 10, up to 127 beyond. A step
//! is 83.3 mV, a semitone of an oscillator at low frequency and half of one otherwise
//! (technical manual TM1000D, 2-22 and 4-3; the maker's patch sheets name the interval of a
//! dozen programs, and it comes out).

use serde_json::{json, Map, Value};

/// How many settings a program has: those of the instrument of 2020, which are the ones of 1978
/// and a few more, in the order in which it sends them.
pub const SETTINGS: usize = 55;
const UNUSED: u8 = 127;

/// Their names in a voice, the most each may be, and what it is if the voice does not say.
#[rustfmt::skip]
const NAMES: [(&str, u8, u8); SETTINGS] = [
    ("a_freq", 127, 48), ("b_freq", 127, 48), ("b_fine", 127, 0),
    ("a_saw", 1, 0), ("a_pulse", 1, 0), ("b_saw", 1, 0), ("b_triangle", 1, 0), ("b_pulse", 1, 0),
    ("a_width", 127, 63), ("b_width", 127, 63),
    ("sync", 1, 0), ("b_low", 1, 0), ("b_keys", 1, 1),
    ("glide", 127, 0),
    ("mix_a", 127, 0), ("mix_b", 127, 0), ("noise", 127, 0),
    ("cutoff", 127, 0), ("resonance", 127, 0), ("filter_keys", 2, 0), ("filter", 1, 1),
    ("lfo_rate", 127, 0), ("wheel", 127, 0),
    ("lfo_saw", 1, 0), ("lfo_triangle", 1, 0), ("lfo_square", 1, 0), ("wheel_mix", 127, 0),
    ("wheel_a", 1, 0), ("wheel_b", 1, 0), ("wheel_width_a", 1, 0), ("wheel_width_b", 1, 0),
    ("wheel_filter", 1, 0),
    ("pm_env", 127, 0), ("pm_osc", 127, 0), ("pm_pitch", 1, 0), ("pm_width", 1, 0), ("pm_filter", 1, 0),
    ("vintage", 127, 42),
    ("press_filter", 1, 0), ("press_lfo", 1, 0),
    ("sweep", 127, 0), ("touch_filter", 1, 0), ("touch_volume", 1, 0),
    ("f_attack", 127, 0), ("v_attack", 127, 0), ("f_decay", 127, 0), ("v_decay", 127, 0),
    ("f_sustain", 127, 0), ("v_sustain", 127, 0), ("f_release", 127, 0), ("v_release", 127, 0),
    ("release", 1, 1), ("unison", 1, 0), ("unison_voices", 10, 4), ("unison_detune", 7, 0),
];

/// Where a setting is in [`NAMES`].
const fn at(name: &str) -> usize {
    let mut i = 0;
    while i < SETTINGS {
        let (a, b) = (NAMES[i].0.as_bytes(), name.as_bytes());
        let mut same = a.len() == b.len();
        let mut k = 0;
        while same && k < a.len() {
            same = a[k] == b[k];
            k += 1;
        }
        if same {
            return i;
        }
        i += 1;
    }
    panic!("no such setting")
}

/// The value of a setting by its name, which is looked up as the program is compiled.
macro_rules! of {
    ($panel:expr, $name:literal) => {{
        const AT: usize = at($name);
        $panel.steps[AT]
    }};
}

/// A `unison_voices` that stands for a chord.
const CHORD: u8 = 10;
/// The voices of a key.
const STACK: usize = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    steps: [u8; SETTINGS],
    /// The semitones of a chord on one key, [`UNUSED`] where there is none.
    chord: [u8; STACK],
    /// How far the wheel at the player's hand goes, 127 as far as the instrument's. It is a knob
    /// of ours: most of a song's vibratos are meant to be narrower than that.
    reach: u8,
}

/// All of the wheel.
const FULL: u8 = 127;

impl Panel {
    /// Nothing on, and nothing heard.
    pub fn new() -> Panel {
        Panel {
            steps: NAMES.map(|(_, _, rest)| rest),
            chord: [UNUSED; STACK],
            reach: FULL,
        }
    }

    /// The settings in the order of a dump, each cut to what it may be, and the chord.
    pub fn from_steps(steps: &[u8; SETTINGS], chord: [u8; STACK]) -> Panel {
        let mut panel = Panel::new();
        for ((own, step), (_, most, _)) in panel.steps.iter_mut().zip(steps).zip(NAMES) {
            *own = (*step).min(most);
        }
        panel.chord = chord.map(|c| if c > 48 { UNUSED } else { c });
        panel
    }

    /// Sets one by its name.
    pub fn set(&mut self, name: &str, step: u8) -> Result<(), String> {
        if name == "reach" {
            self.reach = step.min(FULL);
            return Ok(());
        }
        let found = NAMES.iter().position(|(n, _, _)| *n == name);
        let i = found.ok_or_else(|| format!("there is no setting '{name}'"))?;
        let most = NAMES[i].1;
        if step > most {
            return Err(format!("'{name}' is {step}, more than {most}"));
        }
        self.steps[i] = step;
        Ok(())
    }

    /// From an object of settings by name; one that is not there is at rest.
    pub fn from_json(voice: &Value) -> Result<Panel, String> {
        let settings = voice.as_object();
        let settings = settings.ok_or("a voice is an object of settings, or 24 bytes")?;
        let mut panel = Panel::new();
        let step = |v: &Value| {
            let n = v.as_u64().or(v.as_bool().map(u64::from));
            n.and_then(|n| u8::try_from(n).ok())
        };
        for (name, value) in settings {
            if name == "chord" {
                let notes = value.as_array().map(Vec::as_slice).unwrap_or_default();
                if notes.is_empty() || notes.len() > STACK {
                    return Err("a chord is a list of up to five semitones".into());
                }
                for (own, note) in panel.chord.iter_mut().zip(notes) {
                    let note = step(note).filter(|n| *n <= 48);
                    *own = note.ok_or("a note of a chord is 0 to 48 semitones above the key")?;
                }
                continue;
            }
            let value = step(value).ok_or_else(|| format!("'{name}' is a step, 0 to 127"))?;
            panel.set(name, value)?;
        }
        Ok(panel)
    }

    /// The object that [`from_json`](Panel::from_json) reads: what is not at rest.
    pub fn json(&self) -> Value {
        let mut voice = Map::new();
        for ((name, _, rest), step) in NAMES.iter().zip(&self.steps) {
            if step != rest {
                voice.insert(name.to_string(), json!(step));
            }
        }
        let chord: Vec<u8> = self.notes().collect();
        if !chord.is_empty() {
            voice.insert("chord".into(), json!(chord));
        }
        if self.reach != FULL {
            voice.insert("reach".into(), json!(self.reach));
        }
        Value::Object(voice)
    }

    fn notes(&self) -> impl Iterator<Item = u8> + '_ {
        self.chord.iter().copied().filter(|n| *n != UNUSED)
    }

    pub fn is_unison(&self) -> bool {
        of!(self, "unison") == 1
    }

    pub fn touches_volume(&self) -> bool {
        of!(self, "touch_volume") == 1
    }

    /// In unison a key struck while another is held only changes the pitch. (Nothing of ours:
    /// the first instrument did so always. The later one can do otherwise, but which number is
    /// which is not written down.)
    pub fn is_legato(&self) -> bool {
        true
    }

    /// Seconds from one key to the next in unison, where the player glides: those of a fifth. The
    /// instrument glides at a rate, 4320 octaves a second at 0 and e times less for each volt
    /// (worked out from the circuit around U382; its manual tests for more than 5 s at 10).
    pub fn glide(&self) -> Option<f64> {
        let knob = knob(of!(self, "glide"));
        let seconds = 7.0 / 12.0 * (1.0 + (1.012 * knob).exp()) / 4320.0;
        (seconds > 0.003).then(|| (seconds * 1e4).round() / 1e4)
    }

    /// What the node `polymod` is set to.
    pub fn settings(&self) -> Vec<(&'static str, Value)> {
        let mut set: Vec<(&'static str, Value)> = Vec::new();
        let mut knobs = |pairs: &[(&'static str, u8)]| {
            for (key, step) in pairs {
                set.push((key, json!(short(knob(*step)))));
            }
        };
        knobs(&[
            ("level_a", of!(self, "mix_a")),
            ("level_b", of!(self, "mix_b")),
            ("noise", of!(self, "noise")),
            ("cutoff", of!(self, "cutoff")),
            ("resonance", of!(self, "resonance")),
            ("sweep", of!(self, "sweep")),
            ("f_attack", of!(self, "f_attack")),
            ("f_decay", of!(self, "f_decay")),
            ("f_sustain", of!(self, "f_sustain")),
            ("f_release", self.released(of!(self, "f_release"))),
            ("v_attack", of!(self, "v_attack")),
            ("v_decay", of!(self, "v_decay")),
            ("v_sustain", of!(self, "v_sustain")),
            ("v_release", self.released(of!(self, "v_release"))),
            ("pm_env", of!(self, "pm_env")),
            ("pm_osc", of!(self, "pm_osc")),
            ("lfo_rate", of!(self, "lfo_rate")),
            ("wheel", of!(self, "wheel")),
            ("wheel_mix", of!(self, "wheel_mix")),
        ]);
        // These go from one end to the other in 127 steps and not in 120: in every third pulse of
        // the maker's programs of 2020 it is 63, a square.
        for (key, step) in [
            ("a_width", of!(self, "a_width")),
            ("b_width", of!(self, "b_width")),
        ] {
            set.push((key, json!(short(step as f64 * (10.0 / 127.0)))));
        }
        let mut switches = |pairs: &[(&'static str, u8)]| {
            for (key, step) in pairs {
                set.push((key, json!(*step == 1)));
            }
        };
        switches(&[
            ("a_saw", of!(self, "a_saw")),
            ("a_pulse", of!(self, "a_pulse")),
            ("sync", of!(self, "sync")),
            ("b_saw", of!(self, "b_saw")),
            ("b_triangle", of!(self, "b_triangle")),
            ("b_pulse", of!(self, "b_pulse")),
            ("b_low", of!(self, "b_low")),
            ("b_keyed", of!(self, "b_keys")),
            ("pm_pitch", of!(self, "pm_pitch")),
            ("pm_width", of!(self, "pm_width")),
            ("pm_filter", of!(self, "pm_filter")),
            ("lfo_saw", of!(self, "lfo_saw")),
            ("lfo_triangle", of!(self, "lfo_triangle")),
            ("lfo_square", of!(self, "lfo_square")),
            ("wheel_a", of!(self, "wheel_a")),
            ("wheel_b", of!(self, "wheel_b")),
            ("wheel_width_a", of!(self, "wheel_width_a")),
            ("wheel_width_b", of!(self, "wheel_width_b")),
            ("wheel_filter", of!(self, "wheel_filter")),
        ]);
        // The pitch of the lowest key at 0 is 16.35 Hz, two octaves under what it plays.
        let four_octaves = |step: u8| (step as i32 / 2).min(48) - 24;
        let low = of!(self, "b_low") == 1;
        let keyed = of!(self, "b_keys") == 1;
        let b = of!(self, "b_freq");
        let b_semi = match (keyed, low) {
            (true, false) => four_octaves(b),
            // Over the whole of its range the knob counts semitones, nine octaves of them.
            (true, true) => b.min(108) as i32 - 24,
            (false, _) => b.min(108) as i32 - 48,
        };
        set.push(("a_semi", json!(four_octaves(of!(self, "a_freq")))));
        set.push(("b_semi", json!(b_semi)));
        // The fine knob is a semitone in 128 steps.
        let cents = of!(self, "b_fine") as f64 * (100.0 / 128.0);
        set.push(("b_fine", json!(short(cents))));
        set.push(("filter_keys", json!(of!(self, "filter_keys") as f64 * 0.5)));
        let kind = 1 - of!(self, "filter");
        set.push(("filter_kind", json!(kind)));
        // How far a velocity of 0 closes the filter's sweep: a guess.
        let touch = of!(self, "touch_filter") as f64 * 0.7;
        set.push(("touch_filter", json!(touch)));
        // "4" is 0 and stands for an instrument of today, "3" is 42 and stands for one of the
        // third revision, "1" is 127 and stands for one of the first. What each is worth is a
        // guess.
        let spread = 0.1 + 0.9 * of!(self, "vintage") as f64 / 127.0;
        set.push(("spread", json!(short(spread))));
        set.push(("reach", json!(short(self.reach as f64 / FULL as f64))));
        // With several keys at a time each voice glides from the key that it played before. (The
        // manual of 2020: "whenever that voice changes to a different note", in both modes.)
        if !self.is_unison() && self.glide().is_some() {
            set.push(("glide", json!(short(knob(of!(self, "glide"))))));
        }
        self.stack(&mut set);
        set
    }

    /// How many voices a key has and how they are tuned.
    fn stack(&self, set: &mut Vec<(&'static str, Value)>) {
        if !self.is_unison() {
            return;
        }
        let count = of!(self, "unison_voices");
        let chord: Vec<u8> = self.notes().collect();
        let voices = match count {
            CHORD => chord.len().max(1),
            _ => (count as usize + 1).min(STACK),
        };
        set.push(("unison", json!(voices)));
        if count == CHORD {
            let keys = ["interval_2", "interval_3", "interval_4", "interval_5"];
            for (key, note) in keys.into_iter().zip(chord.iter().skip(1)) {
                set.push((key, json!(*note as i32 - chord[0] as i32)));
            }
        }
        // Cents from the lowest to the highest of them: a guess, 42 at the most.
        let cents = of!(self, "unison_detune") as f64 * 6.0;
        set.push(("detune", json!(cents)));
    }

    /// With its switch off a release is short whatever the knob says. How short is a guess: 8 ms
    /// for a time constant, about 20 for what is heard.
    fn released(&self, step: u8) -> u8 {
        if of!(self, "release") == 1 {
            step
        } else {
            step.min(38)
        }
    }
}

/// The knob, 0 to 10.6, at a step.
fn knob(step: u8) -> f64 {
    step as f64 / 12.0
}

/// With no more digits than an `f32` holds of it.
fn short(x: f64) -> f64 {
    (x * 1e4).round() / 1e4
}
