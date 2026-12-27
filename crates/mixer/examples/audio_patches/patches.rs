//! The sounds of the group "Audio": what a microphone, a guitar or a bass goes through on an audio
//! track. Each takes the input and goes on with nodes and effects as any patch does, so whoever
//! opens one sees how it is made and can change it.
//!
//! Levels: a singer's phrase with a peak of -6 dB, or a guitar straight from its pickup at that peak, comes
//! out of each as loud (LUFS) as out of "Clean" with its macros where they are set, and with no higher
//! peak. A driven amplifier flattens the peaks, so at the same loudness its own are lower. The four macros
//! are what one reaches for first, and the last is always the level.

use serde_json::{json, Value};

use super::patch::{By, Node, Patch};
use cubed_dsp::PortId;

/// What a patch is for, which is the group it stands in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum For {
    Anything,
    Voice,
    Guitar,
    Bass,
}

impl For {
    pub fn name(self) -> &'static str {
        match self {
            For::Anything => "Clean",
            For::Voice => "Voice",
            For::Guitar => "Guitar",
            For::Bass => "Bass",
        }
    }

    /// What one may look for besides its name.
    fn words(self) -> &'static [&'static str] {
        match self {
            For::Anything => &["audio", "microphone", "line", "dry"],
            For::Voice => &["audio", "microphone", "vocal", "voice", "singing", "speech"],
            For::Guitar => &["audio", "guitar", "amplifier", "electric"],
            For::Bass => &["audio", "bass", "guitar", "amplifier"],
        }
    }
}

pub struct AudioPatch {
    /// Never changed, as songs and favourites may name it.
    pub id: &'static str,
    pub name: &'static str,
    pub group: For,
    /// One line for whoever chooses.
    pub about: &'static str,
    pub macros: [&'static str; 4],
    build: fn(&mut Patch),
}

impl AudioPatch {
    pub fn json(&self) -> Value {
        let mut patch = Patch::new(self.name);
        patch.voices(1);
        for index in 0..4 {
            patch.macro_at(index, 0.5);
        }
        (self.build)(&mut patch);
        // At hand, and off: nothing here needs it, and what looks ahead would come late.
        patch.add(
            "limiter",
            "Limiter",
            json!({"mode": "True peak", "ceilingDb": -1.0, "active": false}),
        );
        let mut root = patch.json();
        root["metadata"] = json!({
            "id": self.id,
            "name": self.name,
            "version": 1,
            "category": format!("Audio/{}", self.group.name()),
            "tags": self.group.words(),
        });
        root["editor"] = json!({"macroNames": self.macros, "about": self.about});
        root
    }
}

// ----- parts ----------------------------------------------------------------

/// The input at the level it came in at. (The voice's mixer lets each side through at 0.7071.)
const UNITY: f64 = std::f64::consts::SQRT_2;

fn input(p: &mut Patch) -> Node {
    p.add("audio_input", "Input", json!({"gain": UNITY}))
}

/// The input as it came, both sides, straight to the effects.
fn straight(p: &mut Patch) {
    let input = input(p);
    p.out(&input, 1.0);
}

/// One input for a cable: whatever side it is on, or both, it is in the middle.
fn cable(p: &mut Patch) -> Node {
    p.add(
        "audio_input",
        "Input",
        json!({"gain": UNITY, "channel": "Sum"}),
    )
}

/// A gate that turns down what is softer than `threshold` (a peak, dB) instead of cutting it: each dB
/// below it comes out three lower, so a chord dies away a little sooner and never flutters, and the
/// hiss of a pickup between two notes is not driven into a roar.
fn gated(p: &mut Patch, threshold: f32) -> Node {
    let sound = cable(p);
    // (A second look at the same input: the gate must not listen to what it has turned down.)
    let key = p.add("audio_input", "Gate listens", json!({"channel": "Sum"}));
    // The peaks of it, held long enough for the slowest string.
    let level = p.add(
        "combine",
        "Gate level",
        json!({"a_amount": 4.0, "curve": "Absolute", "rise": 0.0005, "fall": 0.12}),
    );
    p.mono(&key, &level, 1.0);
    // 1 at the threshold and above.
    let open = p.add(
        "combine",
        "Gate",
        json!({"curve": "Power", "low": 0.0, "high": 1.0, "rise": 0.001, "fall": 0.03}),
    );
    let amount = 10f32.powf(-threshold / 20.0) / 4.0;
    p.wire(&level, &open, PortId::AudioInput0, By::Add, amount);
    p.wire(&open, &sound, PortId::GainMod, By::Times, 1.0);
    p.out_mono(&sound, 1.0);
    sound
}

/// How the s and t of a voice are held back.
struct Esses {
    /// How far the sound goes over into itself without its top: 0.5 takes 6 dB, 0.65 takes 9.
    most: f32,
    /// What it listens to lies above this (Hz).
    above: f64,
    /// How little of that is let through: -0.5 begins at about -30 dB, nearer to 0 is sooner.
    begins: f64,
    /// Where the sound without its top ends (Hz).
    dull: f64,
}

/// The input with its s and t held back, by `most` of the way.
fn de_essed(p: &mut Patch, most: f32) {
    hold_esses(
        p,
        Esses {
            most,
            above: 5_500.0,
            begins: -0.5,
            dull: 4_500.0,
        },
    );
}

/// As an s comes the input goes over into itself without its top, and back. What is mixed is the
/// sound and the sound through a low-pass, as the two add up without a dip or a hump where they meet.
fn hold_esses(p: &mut Patch, esses: Esses) {
    let input = input(p);
    p.out(&input, 1.0);
    let sides = p.add(
        "zdf_filter",
        "S band",
        json!({"model": "Clean 12 dB", "mode": "High", "cutoff": esses.above}),
    );
    p.pair(&input, &sides, 1.0);
    let level = p.add(
        "combine",
        "S level",
        json!({"a_amount": 4.0, "curve": "Absolute", "rise": 0.001, "fall": 0.04}),
    );
    p.mono(&sides, &level, 1.0);
    let hold = p.add(
        "combine",
        "De-esser",
        json!({"a_amount": 4.0, "offset": esses.begins, "low": 0.0, "high": esses.most, "rise": 0.001, "fall": 0.02}),
    );
    p.mono(&level, &hold, 1.0);
    let dull = p.add(
        "zdf_filter",
        "Without the S",
        json!({"model": "Clean 12 dB", "mode": "Low", "cutoff": esses.dull}),
    );
    p.pair(&input, &dull, 1.0);
    p.wire(&hold, &dull, PortId::GainMod, By::Times, 1.0);
    p.out(&dull, 1.0);
    let taken = p.add("audio_input", "S taken out", json!({"gain": UNITY}));
    p.wire(&hold, &taken, PortId::GainMod, By::Times, 1.0);
    p.out(&taken, -1.0);
}

/// The compressor of all of them, with its honest times.
fn squeeze(p: &mut Patch, settings: [f64; 5]) -> Node {
    let [threshold, ratio, attack, release, makeup] = settings;
    p.add(
        "compressor",
        "Compressor",
        json!({"mode": "Smooth", "thresholdDb": threshold, "ratio": ratio, "attackMs": attack,
               "releaseMs": release, "makeupGainDb": makeup, "mix": 1.0}),
    )
}

const FIRST: usize = 0;
const TONE: usize = 1;
const SPACE: usize = 2;
const LEVEL: usize = 3;

/// The last macro: from 15 dB softer to 5 louder, at 0.75 where it is set.
fn level(p: &mut Patch, last: &Node) {
    level_from(p, last, 0.0);
}

/// The same around another level (dB) where the macro is set: what makes the patch as loud as the rest.
fn level_from(p: &mut Patch, last: &Node, at: f64) {
    p.macro_at(LEVEL, 0.75);
    p.knob_effect(LEVEL, last, "level", at - 15.0, at + 5.0);
}

// ----- the patches ----------------------------------------------------------

pub const PATCHES: &[AudioPatch] = &[
    AudioPatch {
        id: "audio_clean",
        name: "Clean",
        group: For::Anything,
        about: "What comes in, as it is. A cut for the rumble, a tone control and a room are there, at nothing.",
        macros: ["Low cut", "Tone", "Space", "Level"],
        build: |p| {
            straight(p);
            let eq = p.add("equalizer", "EQ", json!({"low_freq": 250.0, "high_freq": 4_000.0}));
            p.macro_at(FIRST, 0.0);
            p.knob_effect(FIRST, &eq, "low_cut", 10.0, 250.0);
            p.knob_effect(TONE, &eq, "low_gain", 5.0, -5.0);
            p.knob_effect(TONE, &eq, "high_gain", -9.0, 9.0);
            level(p, &eq);
            let space = p.add(
                "space",
                "Room",
                json!({"style": "Chamber", "decay": 1.2, "predelay": 12.0, "low_cut": 150.0}),
            );
            p.macro_at(SPACE, 0.0);
            p.knob_effect(SPACE, &space, "mix", 0.0, 0.4);
        },
    },
    AudioPatch {
        id: "audio_vocal_natural",
        name: "Vocal, natural",
        group: For::Voice,
        about: "A voice as if one stood beside it: held together a little, clear, in a small bright room.",
        macros: ["Even", "Air", "Space", "Level"],
        build: |p| {
            de_essed(p, 0.5);
            p.add(
                "equalizer",
                "Clean-up",
                json!({"low_cut": 85.0, "mid1_freq": 320.0, "mid1_gain": -2.0, "mid1_q": 1.0}),
            );
            let comp = squeeze(p, [-18.0, 3.0, 4.0, 130.0, 6.0]);
            p.knob_effect(FIRST, &comp, "thresholdDb", -8.0, -28.0);
            p.knob_effect(FIRST, &comp, "makeupGainDb", 0.5, 11.5);
            let eq = p.add(
                "equalizer",
                "EQ",
                json!({"mid2_freq": 3_800.0, "mid2_gain": 1.5, "mid2_q": 0.8, "high_freq": 9_000.0}),
            );
            p.knob_effect(TONE, &eq, "high_gain", -5.0, 9.0);
            level(p, &eq);
            let space = p.add(
                "space",
                "Plate",
                json!({"style": "Plate", "decay": 1.1, "predelay": 18.0, "low_cut": 180.0, "high_cut": 9_000.0}),
            );
            p.knob_effect(SPACE, &space, "mix", 0.0, 0.26);
        },
    },
    AudioPatch {
        id: "audio_vocal_warm",
        name: "Vocal, warm",
        group: For::Voice,
        about: "Close and dark, with a little tape on it. For soft songs and thin voices.",
        macros: ["Warmth", "Tone", "Space", "Level"],
        build: |p| {
            de_essed(p, 0.5);
            let body = p.add(
                "equalizer",
                "Body",
                json!({"low_cut": 70.0, "low_freq": 210.0, "mid1_freq": 480.0, "mid1_gain": -1.5}),
            );
            p.knob_effect(FIRST, &body, "low_gain", 0.0, 6.0);
            let tape = p.add("saturation", "Tape", json!({"active": true, "oversampling": 2, "mix": 0.5}));
            p.knob_effect(FIRST, &tape, "drive", 0.8, 3.2);
            // (After the tape: more of it is then not louder.)
            squeeze(p, [-18.0, 3.0, 5.0, 180.0, 4.7]);
            let eq = p.add("equalizer", "EQ", json!({"high_freq": 5_500.0, "high_cut": 16_000.0}));
            p.knob_effect(TONE, &eq, "high_gain", -9.0, 5.0);
            level(p, &eq);
            let space = p.add(
                "space",
                "Chamber",
                json!({"style": "Chamber", "decay": 1.3, "predelay": 14.0, "low_cut": 150.0, "high_cut": 6_000.0}),
            );
            p.knob_effect(SPACE, &space, "mix", 0.0, 0.3);
        },
    },
    AudioPatch {
        id: "audio_vocal_pop",
        name: "Vocal, bright pop",
        group: For::Voice,
        about: "In front of everything: close and clear, with a shine on top. Even holds it more firmly.",
        macros: ["Even", "Air", "Space", "Level"],
        build: |p| {
            // (What makes it bright lifts every s too: soft ones are held back here as well, and only what
            // lies above the brightest vowel counts as one.)
            hold_esses(
                p,
                Esses {
                    most: 0.6,
                    above: 7_000.0,
                    begins: -0.3,
                    dull: 3_500.0,
                },
            );
            p.add(
                "equalizer",
                "Clean-up",
                json!({"low_cut": 110.0, "mid1_freq": 300.0, "mid1_gain": -1.0, "mid1_q": 0.9}),
            );
            // Lightly where it is set: every dB taken off a loud word brings the breath before it up by
            // one. Even turns the ratio too, up to a voice that never moves.
            let comp = squeeze(p, [-17.0, 1.8, 5.0, 150.0, 4.0]);
            p.knob_effect(FIRST, &comp, "thresholdDb", -9.0, -25.0);
            p.knob_effect(FIRST, &comp, "ratio", 1.0, 2.6);
            p.knob_effect(FIRST, &comp, "makeupGainDb", 0.0, 8.0);
            let eq = p.add(
                "equalizer",
                "EQ",
                json!({"mid2_freq": 3_600.0, "mid2_gain": 4.0, "mid2_q": 1.2, "high_freq": 7_500.0}),
            );
            p.knob_effect(TONE, &eq, "high_gain", -4.0, 10.0);
            level(p, &eq);
            let space = p.add(
                "space",
                "Plate",
                json!({"style": "Plate", "decay": 1.5, "predelay": 35.0, "low_cut": 250.0, "high_cut": 10_000.0}),
            );
            p.knob_effect(SPACE, &space, "mix", 0.0, 0.3);
        },
    },
    AudioPatch {
        id: "audio_vocal_hall",
        name: "Vocal, big hall",
        group: For::Voice,
        about: "Alone on a large stage. Long notes and few words suit it.",
        macros: ["Size", "Air", "Space", "Level"],
        build: |p| {
            de_essed(p, 0.5);
            p.add(
                "equalizer",
                "Clean-up",
                json!({"low_cut": 90.0, "mid1_freq": 320.0, "mid1_gain": -2.0}),
            );
            squeeze(p, [-18.0, 3.0, 3.0, 150.0, 6.0]);
            let eq = p.add("equalizer", "EQ", json!({"mid2_freq": 3_800.0, "mid2_gain": 1.0, "high_freq": 8_000.0}));
            p.knob_effect(TONE, &eq, "high_gain", -7.0, 7.0);
            level(p, &eq);
            let space = p.add(
                "space",
                "Hall",
                json!({"style": "Hall", "predelay": 40.0, "low_cut": 200.0, "high_cut": 8_000.0, "early": 0.4}),
            );
            p.knob_effect(FIRST, &space, "decay", 1.2, 8.0);
            p.knob_effect(SPACE, &space, "mix", 0.0, 0.6);
        },
    },
    AudioPatch {
        id: "audio_vocal_slap",
        name: "Vocal, slap echo",
        group: For::Voice,
        about: "One quick echo from a tape right behind each word, as on old rock and roll records.",
        macros: ["Echo", "Tone", "Repeats", "Level"],
        build: |p| {
            de_essed(p, 0.55);
            p.add(
                "equalizer",
                "Clean-up",
                json!({"low_cut": 100.0, "mid1_freq": 350.0, "mid1_gain": -2.0}),
            );
            squeeze(p, [-18.0, 3.5, 3.0, 120.0, 6.4]);
            let eq = p.add("equalizer", "EQ", json!({"mid2_freq": 3_000.0, "mid2_gain": 2.0, "high_freq": 7_000.0}));
            p.knob_effect(TONE, &eq, "high_gain", -8.0, 8.0);
            level(p, &eq);
            let echo = p.add(
                "tape_delay",
                "Slap",
                json!({"time": 118.0, "low_cut": 180.0, "high_cut": 4_500.0, "wow": 0.2, "drive": 8.0}),
            );
            p.knob_effect(FIRST, &echo, "mix", 0.0, 0.5);
            p.macro_at(SPACE, 0.2);
            p.knob_effect(SPACE, &echo, "feedback", 0.0, 0.75);
            p.add(
                "space",
                "Room",
                json!({"style": "Room", "decay": 0.6, "predelay": 5.0, "low_cut": 200.0, "mix": 0.1}),
            );
        },
    },
    AudioPatch {
        id: "audio_vocal_telephone",
        name: "Voice on the telephone",
        group: For::Voice,
        about: "Through a small speaker on a bad line. For a line or an answer, not for a whole song.",
        macros: ["Bad line", "Tone", "Space", "Level"],
        build: |p| {
            let input = cable(p);
            p.out_mono(&input, 1.0);
            p.add(
                "equalizer",
                "Line",
                json!({"low_cut": 420.0, "high_cut": 3_400.0, "mid1_freq": 1_000.0, "mid1_gain": 3.0}),
            );
            let dirt = p.add("saturation", "Carbon", json!({"active": true, "oversampling": 2, "mix": 1.0}));
            p.knob_effect(FIRST, &dirt, "drive", 1.0, 8.0);
            // (After the dirt: it makes the line as loud whatever that does.)
            squeeze(p, [-22.0, 5.0, 1.0, 90.0, 4.5]);
            let eq = p.add(
                "equalizer",
                "Earpiece",
                json!({"low_cut": 380.0, "high_cut": 3_600.0, "mid2_gain": 5.0, "mid2_q": 1.2}),
            );
            p.knob_effect(TONE, &eq, "mid2_freq", 1_000.0, 3_000.0);
            level_from(p, &eq, 2.0);
            let space = p.add("space", "Room", json!({"style": "Room", "decay": 0.5, "low_cut": 300.0, "high_cut": 5_000.0}));
            p.macro_at(SPACE, 0.0);
            p.knob_effect(SPACE, &space, "mix", 0.0, 0.4);
        },
    },
    AudioPatch {
        id: "audio_guitar_chorus",
        name: "Clean guitar, chorus",
        group: For::Guitar,
        about: "Clear strings with a slow shimmer to both sides. For chords let ring and picked ones.",
        macros: ["Chorus", "Tone", "Space", "Level"],
        build: |p| {
            let input = cable(p);
            p.out_mono(&input, 1.0);
            squeeze(p, [-22.0, 3.0, 15.0, 160.0, 4.0]);
            let amp = p.add(
                "amp",
                "Amplifier",
                json!({"character": "Clean", "drive": 0.35, "cabinet": "Open 1x12", "middle": -1.0}),
            );
            p.knob_effect(TONE, &amp, "treble", -8.0, 10.0);
            level_from(p, &amp, -5.0);
            let chorus = p.add("motion", "Chorus", json!({"mode": "Chorus", "rate": 0.55, "delay": 7.0}));
            p.knob_effect(FIRST, &chorus, "mix", 0.0, 0.8);
            p.knob_effect(FIRST, &chorus, "depth", 0.25, 0.7);
            let space = p.add(
                "space",
                "Plate",
                json!({"style": "Plate", "decay": 1.6, "predelay": 15.0, "low_cut": 200.0, "high_cut": 8_000.0}),
            );
            p.knob_effect(SPACE, &space, "mix", 0.0, 0.35);
        },
    },
    AudioPatch {
        id: "audio_guitar_edge",
        name: "Edge of breakup",
        group: For::Guitar,
        about: "Clean when played softly, rough when dug into. For blues, soul and anything in between.",
        macros: ["Drive", "Tone", "Space", "Level"],
        build: |p| {
            gated(p, -52.0);
            let amp = p.add(
                "amp",
                "Amplifier",
                json!({"character": "Crunch", "cabinet": "Open 1x12", "tight": 80.0}),
            );
            p.knob_effect(FIRST, &amp, "drive", 0.0, 0.5);
            p.knob_effect(TONE, &amp, "treble", -8.0, 8.0);
            level_from(p, &amp, -7.4);
            let space = p.add(
                "space",
                "Room",
                json!({"style": "Room", "decay": 0.9, "predelay": 6.0, "low_cut": 150.0, "high_cut": 7_000.0}),
            );
            p.knob_effect(SPACE, &space, "mix", 0.0, 0.4);
        },
    },
    AudioPatch {
        id: "audio_guitar_crunch",
        name: "Crunch amp",
        group: For::Guitar,
        about: "A loud amplifier with four speakers, for riffs and power chords. Quiet between the notes.",
        macros: ["Drive", "Tone", "Space", "Level"],
        build: |p| {
            gated(p, -48.0);
            let amp = p.add(
                "amp",
                "Amplifier",
                json!({"character": "Crunch", "cabinet": "Closed 4x12", "tight": 110.0, "middle": 1.0}),
            );
            p.knob_effect(FIRST, &amp, "drive", 0.4, 1.0);
            p.knob_effect(TONE, &amp, "treble", -8.0, 8.0);
            level_from(p, &amp, -10.4);
            let space = p.add(
                "space",
                "Room",
                json!({"style": "Room", "decay": 0.7, "predelay": 4.0, "low_cut": 200.0, "high_cut": 6_000.0}),
            );
            p.macro_at(SPACE, 0.25);
            p.knob_effect(SPACE, &space, "mix", 0.0, 0.4);
        },
    },
    AudioPatch {
        id: "audio_guitar_lead",
        name: "Lead guitar",
        group: For::Guitar,
        about: "Notes that sing and hold on, with an echo in the song's time.",
        macros: ["Drive", "Tone", "Echo", "Level"],
        build: |p| {
            gated(p, -46.0);
            let amp = p.add(
                "amp",
                "Amplifier",
                json!({"character": "Lead", "cabinet": "Closed 4x12", "tight": 130.0, "middle": 2.0}),
            );
            p.knob_effect(FIRST, &amp, "drive", 0.0, 1.0);
            p.knob_effect(TONE, &amp, "treble", -8.0, 8.0);
            level_from(p, &amp, -12.0);
            let echo = p.add(
                "tape_delay",
                "Echo",
                json!({"time": 375.0, "tempo_sync": true, "division": "1/8 dotted", "feedback": 0.3,
                       "low_cut": 250.0, "high_cut": 3_500.0, "drive": 3.0}),
            );
            p.knob_effect(SPACE, &echo, "mix", 0.0, 0.4);
            p.add(
                "space",
                "Plate",
                json!({"style": "Plate", "decay": 1.8, "predelay": 20.0, "low_cut": 250.0, "high_cut": 6_000.0, "mix": 0.1}),
            );
        },
    },
    AudioPatch {
        id: "audio_guitar_ambient",
        name: "Ambient guitar",
        group: For::Guitar,
        about: "Each note leaves a cloud behind: echoes in the song's time into a very large hall.",
        macros: ["Shimmer", "Tone", "Space", "Level"],
        build: |p| {
            let input = cable(p);
            p.out_mono(&input, 1.0);
            squeeze(p, [-26.0, 4.0, 20.0, 250.0, 6.0]);
            let amp = p.add(
                "amp",
                "Amplifier",
                json!({"character": "Clean", "drive": 0.3, "cabinet": "Open 1x12"}),
            );
            p.knob_effect(TONE, &amp, "treble", -9.0, 9.0);
            level_from(p, &amp, -5.3);
            let echo = p.add(
                "tape_delay",
                "Echo",
                json!({"time": 375.0, "tempo_sync": true, "division": "1/8 dotted", "feedback": 0.45,
                       "low_cut": 200.0, "high_cut": 4_500.0, "ping_pong": 1.0, "drive": 2.0}),
            );
            p.knob_effect(SPACE, &echo, "mix", 0.0, 0.5);
            let space = p.add(
                "space",
                "Vast",
                json!({"style": "Vast", "decay": 7.0, "predelay": 30.0, "low_cut": 200.0, "high_cut": 9_000.0}),
            );
            p.knob_effect(SPACE, &space, "mix", 0.0, 0.7);
            p.macro_at(FIRST, 0.3);
            p.knob_effect(FIRST, &space, "shimmer", 0.0, 0.7);
        },
    },
    AudioPatch {
        id: "audio_bass_direct",
        name: "Bass, direct",
        group: For::Bass,
        about: "The bass straight into the desk, made even: firm at the bottom, each note as loud as the next.",
        macros: ["Even", "Tone", "Grit", "Level"],
        build: |p| {
            let input = cable(p);
            p.out_mono(&input, 1.0);
            let grit = p.add("saturation", "Grit", json!({"active": true, "oversampling": 2, "drive": 3.0}));
            p.macro_at(SPACE, 0.2);
            p.knob_effect(SPACE, &grit, "mix", 0.0, 1.0);
            // (After the grit: more of it is then not louder.)
            let comp = squeeze(p, [-14.0, 4.0, 0.3, 160.0, 5.0]);
            p.knob_effect(FIRST, &comp, "thresholdDb", -8.0, -20.0);
            p.knob_effect(FIRST, &comp, "makeupGainDb", 0.8, 7.4);
            let eq = p.add(
                "equalizer",
                "EQ",
                json!({"low_cut": 28.0, "low_freq": 85.0, "low_gain": 1.5, "mid1_freq": 350.0, "mid1_gain": -2.5,
                       "mid2_freq": 1_600.0, "high_freq": 3_500.0, "high_cut": 9_000.0}),
            );
            p.knob_effect(TONE, &eq, "mid2_gain", -5.0, 7.0);
            p.knob_effect(TONE, &eq, "high_gain", -9.0, 6.0);
            level_from(p, &eq, -2.0);
        },
    },
    AudioPatch {
        id: "audio_bass_driven",
        name: "Bass, driven",
        group: For::Bass,
        about: "A growling amplifier with eight speakers over the clean string, which keeps the bottom.",
        macros: ["Drive", "Tone", "Blend", "Level"],
        build: |p| {
            gated(p, -50.0);
            squeeze(p, [-20.0, 3.0, 15.0, 140.0, 3.0]);
            let amp = p.add(
                "amp",
                "Amplifier",
                json!({"character": "Crunch", "cabinet": "Bass 8x10", "tight": 60.0, "middle": 1.0, "level": -6.0}),
            );
            // (As loud as the string beside it, so that the blend changes the sound and not the level.)
            p.knob_effect(FIRST, &amp, "drive", 0.2, 1.0);
            p.knob_effect(TONE, &amp, "treble", -9.0, 9.0);
            p.macro_at(SPACE, 0.7);
            p.knob_effect(SPACE, &amp, "mix", 0.0, 1.0);
            let eq = p.add("equalizer", "EQ", json!({"low_cut": 28.0}));
            level_from(p, &eq, 3.2);
        },
    },
];
