//! What a patch is to a recording: whether it can be recorded at all, how many takes it needs
//! and what tells one of its notes from another.
//!
//! Most of it was measured, of the sounds of the bank in this crate. A sound that is not one of
//! them ([`LAWS`]) is taken to vary as much as any, and as nobody knows how loud it is for
//! another velocity, its recordings play notes of their own velocity only.

use cubed_dsp::patch_edit::PatchDoc;
use serde_json::Value;

use super::laws::LAWS;
use super::TAKES;

/// Patches of the bank whose notes are the same each time, to the ear: the mean spectrum of the
/// same note struck five times is within 0.35 dB, third octave by third octave, and its level
/// within 0.3 dB.
const ALIKE: [&str; 25] = [
    "bass_synth",
    "brass_stopped",
    "brass_trombone",
    "free_reeds",
    "fretted_bow",
    "fretted_chug",
    "fretted_distortion",
    "fretted_steel",
    "fx_brightness",
    "fx_crystal",
    "fx_rain",
    "fx_sci_fi",
    "fx_soundtrack",
    "pipe",
    "reed_bagpipe",
    "reed_blues_harp",
    "reed_piano",
    "rubbed",
    "strings_synth",
    "synth_analog",
    "synth_bell_pad",
    "synth_charang",
    "talking_lead",
    "tine_pair",
    "whistle",
];

/// Those within 1 dB: two takes in turn are enough. Any other patch gets four.
const CLOSE: [&str; 75] = [
    "bass_upright",
    "bird_on_the_keys",
    "brass_alphorn",
    "brass_conch",
    "brass_didgeridoo",
    "brass_hunt",
    "brass_leviathan",
    "brass_muted",
    "brass_plunger",
    "brass_synth",
    "brass_trumpet",
    "brass_tuba",
    "brass_war_horn",
    "choir",
    "choir_pad",
    "clavinet",
    "drum_one",
    "drum_slide",
    "drum_wood",
    "fiddle",
    "flute",
    "fm_piano",
    "fretted_cable",
    "fretted_deep",
    "fretted_grit",
    "fretted_growl",
    "fretted_jazz",
    "fretted_lead",
    "fretted_overdrive",
    "fretted_surf",
    "fretted_torn",
    "fretted_twelve",
    "fx_air",
    "fx_atmosphere",
    "fx_echoes",
    "fx_goblins",
    "fx_motor",
    "fx_steps",
    "fx_telephone",
    "kalimba",
    "metal_bars",
    "organ_church",
    "organ_tonewheel",
    "overtone_monk",
    "piano",
    "piano_direct",
    "plucked_banjo",
    "plucked_berimbau",
    "plucked_harp",
    "plucked_kora",
    "plucked_koto",
    "plucked_nylon",
    "plucked_resonator",
    "plucked_santoor",
    "plucked_shamisen",
    "plucked_sitar",
    "plucked_steel",
    "plucked_tanpura",
    "plucked_taraf",
    "plucked_tsugaru",
    "reed_double",
    "reed_free",
    "reed_long_pipe",
    "reed_sax",
    "reed_single",
    "reed_uilleann",
    "struck",
    "struck_felt",
    "struck_plucked",
    "struck_wood",
    "synth_drum",
    "synth_pipe",
    "tine_piano",
    "voice_lead",
    "voice_synth",
];

/// The logarithm of the velocities at the ends of a layer: 1.36 dB from one to the other, that is
/// 109 to 127 or 50 to 57. A sound that follows the velocity follows its logarithm.
const LAYER: f32 = 0.157;
/// Patches whose sound follows the velocity so closely that their layers are half as wide.
const FINE: [&str; 19] = [
    "bass_synth",
    "bass_thumb",
    "bass_torn",
    "bass_upright",
    "brass_horn",
    "brass_synth",
    "brass_trombone",
    "brass_trumpet",
    "fm_piano",
    "fretted_bass",
    "fretted_direct",
    "fx_crystal",
    "plucked_banjo",
    "plucked_nylon",
    "reed_free",
    "struck_steel",
    "tine_piano",
    "vibraphone",
    "voice_synth",
];

/// Nodes that sound for as long as a key is held, so that a short note is a long one let go early.
const HOLDS: [&str; 12] = [
    "section",
    "ensemble",
    "bowed",
    "flute",
    "singers",
    "reed",
    "brass",
    "harmonic",
    "blown_bowed",
    "va_oscillator",
    "spectral_pad",
    "throat",
];

/// Nodes that die away under the key, whatever sounds beside them.
const RINGS: [&str; 2] = ["string", "percussion"];

/// What a patch is to a recording.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Patch {
    /// 0 if it has to be live.
    pub takes: u8,
    /// The width of a layer of velocities ([`LAYER`]); 0 if each is one of its own.
    pub layer: f32,
    /// The macros that do something in it, a bit each.
    pub macros: u8,
    /// It dies away while its key is down.
    pub rings: bool,
    /// How its own level goes with the velocity ([`loudness`](Self::loudness)).
    pub law: (f32, f32),
    /// What it does when its key comes up.
    pub after: After,
}

/// What the end of a note is like, which decides how a longer recording becomes a shorter note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum After {
    /// It dies away from where it was, as a string that is damped or a wind that stops.
    #[default]
    Falls,
    /// It is as loud after a long note as after a short one: the noise of the hand on the string.
    Same,
    /// Nothing: a bar of wood rings to its end.
    Rings,
}

/// The logarithm of the softest velocity that was measured, 15.
const SOFTEST: f32 = -2.136;

/// Tells one patch from another by its text (FNV-1a).
pub(super) fn print(patch: &str) -> u32 {
    let mix = |hash: u32, byte: u8| (hash ^ byte as u32).wrapping_mul(0x0100_0193);
    patch.bytes().fold(0x811C_9DC5, mix)
}

impl Patch {
    /// Looks at a patch, which the bank calls `name`: its text, and the same read.
    pub(crate) fn of(name: &str, text: &str, doc: &PatchDoc) -> Patch {
        let law = LAWS.binary_search_by_key(&print(text), |law| law.0);
        let law = law.ok().map(|at| LAWS[at]);
        let nodes = doc.nodes();
        let has = |kinds: &[&str]| nodes.iter().any(|n| kinds.contains(&n.type_name.as_str()));
        // An LFO runs on between the notes, one for all of a chord.
        let sways = nodes.iter().any(|n| {
            let number = |key: &str| match doc.get_param(&n.id, key) {
                Ok(Value::Bool(on)) => on as u8 as f64,
                Ok(value) => value.as_f64().unwrap_or(0.0),
                Err(_) => 0.0,
            };
            let trembles = |op: usize| {
                ["tremolo", "vibrato"]
                    .iter()
                    .any(|what| number(&format!("op{op}_{what}")) != 0.0)
            };
            n.type_name == "lfo"
                || (n.type_name == "opl" && (1..=4).any(trembles))
                || (n.type_name == "fm6"
                    && number("lfo_sync") == 0.0
                    && (number("lfo_pitch") > 0.0 || number("lfo_level") > 0.0))
        });
        // (A recording is of one tempo.)
        let live = sways || doc.notes_follow_tempo();
        Patch {
            takes: if live {
                0
            } else if law.is_none() {
                TAKES as u8
            } else if ALIKE.contains(&name) {
                1
            } else if CLOSE.contains(&name) {
                2
            } else {
                TAKES as u8
            },
            layer: match law {
                None => 0.0,
                _ if FINE.contains(&name) => LAYER * 0.5,
                _ => LAYER,
            },
            macros: (doc.macro_routes().iter())
                .filter(|route| route.macro_index < 4)
                .fold(0, |used, route| used | 1 << route.macro_index),
            rings: !has(&HOLDS) || has(&RINGS),
            law: law.map_or((0.0, 0.0), |law| (law.1, law.2)),
            after: law.map_or(After::Falls, |law| law.3),
        }
    }

    /// The layer of a velocity (0 to 1).
    pub(super) fn layer(&self, velocity: f32) -> u8 {
        if self.layer > 0.0 {
            (-velocity.max(0.001).ln() / self.layer) as u8
        } else {
            (velocity * 127.0).round() as u8
        }
    }

    /// How loud the patch is for a velocity (0 to 1), before the level its program gives it: a
    /// power of the velocity that changes along the way, `exp(a ln v + b (ln v)^2)`, and that goes
    /// on as it is below the softest that was measured.
    pub(crate) fn loudness(&self, velocity: f32) -> f32 {
        let (a, b) = self.law;
        let v = velocity.max(0.001).ln();
        let at = v.max(SOFTEST);
        (a * at + b * at * at + (a + 2.0 * b * at) * (v - at)).exp()
    }
}
