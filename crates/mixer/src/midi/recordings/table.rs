//! What a patch is to a recording: whether it can be recorded at all, how many takes it needs
//! and what tells one of its notes from another.

use cubed_dsp::patch_edit::PatchDoc;
use serde_json::Value;

use super::TAKES;

/// Patches of the bank whose notes are the same each time, to the ear: the mean spectrum of the
/// same note struck five times is within 0.35 dB, third octave by third octave, and its level
/// within 0.3 dB.
const ALIKE: [&str; 24] = [
    "bass_synth",
    "brass_stopped",
    "brass_trombone",
    "free_reeds",
    "fretted_bow",
    "fretted_chug",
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
const CLOSE: [&str; 78] = [
    "bass_torn",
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
    "fm_piano",
    "fretted_bass",
    "fretted_cable",
    "fretted_deep",
    "fretted_grit",
    "fretted_growl",
    "fretted_jazz",
    "fretted_lead",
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
    "strings_harp",
    "strings_section",
    "strings_solo",
    "strings_tremolo",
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

/// Patches whose sound follows the velocity so closely that a layer is 8 velocities and not 16.
const FINE: [&str; 7] = [
    "brass_horn",
    "brass_trumpet",
    "fm_piano",
    "fx_crystal",
    "plucked_banjo",
    "struck_steel",
    "tine_piano",
];

/// Nodes that sound for as long as a key is held, so that a short note is a long one let go early.
const HOLDS: [&str; 9] = [
    "section",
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
    /// Velocities to a layer.
    pub layer: u8,
    /// The macros that do something in it, a bit each.
    pub macros: u8,
    /// It dies away while its key is down.
    pub rings: bool,
    /// How its own level goes with the velocity: the power of it.
    pub power: f32,
}

impl Patch {
    /// Looks at a patch, which the bank calls `name`. `dynamics` is what the program that plays it
    /// leaves to the level outside: General MIDI's law for the velocity is what both make together.
    pub(crate) fn of(name: &str, doc: &PatchDoc, dynamics: f32) -> Patch {
        let nodes = doc.nodes();
        let has = |kinds: &[&str]| nodes.iter().any(|n| kinds.contains(&n.type_name.as_str()));
        // An LFO runs on between the notes, one for all of a chord.
        let sways = nodes.iter().any(|n| {
            let number = |key: &str| match doc.get_param(&n.id, key) {
                Ok(Value::Bool(on)) => on as u8 as f64,
                Ok(value) => value.as_f64().unwrap_or(0.0),
                Err(_) => 0.0,
            };
            n.type_name == "lfo"
                || (n.type_name == "fm6"
                    && number("lfo_sync") == 0.0
                    && (number("lfo_pitch") > 0.0 || number("lfo_level") > 0.0))
        });
        Patch {
            takes: if sways {
                0
            } else if ALIKE.contains(&name) {
                1
            } else if CLOSE.contains(&name) {
                2
            } else {
                TAKES as u8
            },
            layer: if FINE.contains(&name) { 8 } else { 16 },
            macros: (doc.macro_routes().iter())
                .filter(|route| route.macro_index < 4)
                .fold(0, |used, route| used | 1 << route.macro_index),
            rings: !has(&HOLDS) || has(&RINGS),
            power: 2.0 * (1.0 - dynamics).max(0.0),
        }
    }

    /// How loud it is for a velocity (0 to 1), before the level its program gives it.
    pub(crate) fn loudness(&self, velocity: f32) -> f32 {
        velocity.max(0.01).powf(self.power)
    }
}
