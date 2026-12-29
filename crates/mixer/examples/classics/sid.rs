//! The patches of the SID sounds: the node with the chip, whose settings a voice has, and what the
//! four knobs of a synth do with it.
//!
//! The wheel is the synth's own vibrato, which moves arpeggios too. Brightness and resonance are the
//! chip's filter where a sound uses it, and an equalizer behind the chip where it does not. What
//! breath does is the name of the patch.

use cubed_dsp::PortId;
use serde_json::json;

use super::patch::{knob, By, Node, Patch};

pub fn patches() -> Vec<Patch> {
    let breaths = [Breath::Width, Breath::Third, Breath::Trill, Breath::Echo];
    let mut all: Vec<Patch> = Vec::new();
    for breath in breaths {
        all.extend([false, true].map(|filter| panel(breath.name(), breath, filter)));
    }
    all.extend([bare(), sync("sync", true), sync("sync-slow", false)]);
    all.extend([wide(), echoes()]);
    // For high notes with corners, which fold back the most. (Through the filter less of it is
    // heard.)
    let twice = |mut p: Patch| {
        p.at_twice_the_rate();
        p
    };
    all.extend(
        breaths.map(|breath| twice(panel(&format!("{}-fine", breath.name()), breath, false))),
    );
    all.push(twice(sync("sync-fine", true)));
    all
}

/// What breath moves.
#[derive(Clone, Copy)]
enum Breath {
    /// The pulse width, by up to three tenths of all there is.
    Width,
    /// The third oscillator's pitch, by up to two octaves: the colour of a ring modulation or a
    /// sync.
    Third,
    /// The chip's vibrato, a step a frame.
    Trill,
    /// An echo.
    Echo,
}

impl Breath {
    fn name(self) -> &'static str {
        match self {
            Breath::Width => "width",
            Breath::Third => "third",
            Breath::Trill => "trill",
            Breath::Echo => "echo",
        }
    }
}

fn chip(p: &mut Patch) -> Node {
    let chip = p.add("sid", "SID", json!({ "velocity": 0.0 }));
    p.out(&chip, 1.0);
    chip
}

/// The chip's own filter. (At rest these are at a half: once, then, what the sound says.)
fn filter(p: &mut Patch, chip: &Node) {
    p.knob(knob::BRIGHTNESS, chip, PortId::CutoffMod, By::Times, 2.0);
    p.knob(knob::RESONANCE, chip, PortId::ResonanceMod, By::Times, 2.0);
}

/// An equalizer, for a sound that does not go through the chip's filter.
fn tone(p: &mut Patch) {
    let tone = p.add(
        "equalizer",
        "Tone",
        json!({ "high_freq": 3000.0, "mid2_freq": 1800.0, "mid2_q": 2.0 }),
    );
    p.macro_at(knob::BRIGHTNESS, 0.5);
    p.macro_at(knob::RESONANCE, 0.5);
    p.knob_effect(knob::BRIGHTNESS, &tone, "high_gain", -15.0, 15.0);
    p.knob_effect(knob::RESONANCE, &tone, "mid2_gain", -10.0, 10.0);
}

fn colour(p: &mut Patch, chip: &Node, filtered: bool) {
    if filtered {
        filter(p, chip);
    } else {
        tone(p);
    }
}

fn panel(name: &str, breath: Breath, filtered: bool) -> Patch {
    let mut p = Patch::new(&format!("{name}{}", if filtered { "-filter" } else { "" }));
    let chip = chip(&mut p);
    colour(&mut p, &chip, filtered);
    let mut blow = |port, amount| p.knob(knob::BREATH, &chip, port, By::Add, amount);
    match breath {
        Breath::Width => blow(PortId::ParamMod1, 0.3),
        Breath::Third => blow(PortId::ParamMod2, 2.0),
        Breath::Trill => blow(PortId::ParamMod3, 0.3),
        Breath::Echo => {
            let echo = echo(&mut p, 0.0);
            p.knob_effect(knob::BREATH, &echo, "mix", 0.0, 0.5);
        }
    }
    p
}

/// A dotted eighth at the song's tempo, to one side and the other.
fn echo(p: &mut Patch, mix: f64) -> Node {
    p.add(
        "tape_delay",
        "Echo",
        json!({ "tempo_sync": true, "division": "1/8 dotted", "feedback": 0.45, "mix": mix,
                "low_cut": 200.0, "high_cut": 5000.0, "wow": 0.0, "drive": 0.0, "ping_pong": 1.0 }),
    )
}

/// The chip alone, for the drums of a kit, of which each is a synth of its own.
fn bare() -> Patch {
    let mut p = Patch::new("bare");
    let chip = chip(&mut p);
    filter(&mut p, &chip);
    p
}

/// The third oscillator, tied to another one, is swept up and comes down again: with each note, and
/// further the harder it is struck, or slowly to and fro.
fn sync(name: &str, by_note: bool) -> Patch {
    let mut p = Patch::new(name);
    let chip = chip(&mut p);
    tone(&mut p);
    if by_note {
        let sweep = p.add(
            "envelope",
            "Sweep",
            json!({ "attack": 0.0, "decay": 0.7, "sustain": 0.12, "release": 0.4 }),
        );
        let hard = p.velocity();
        p.wire(&sweep, &chip, PortId::ParamMod2, By::Add, 2.6);
        p.wire(&hard, &chip, PortId::ParamMod2, By::Times, 1.0);
    } else {
        let sweep = p.add(
            "lfo",
            "Sweep",
            json!({ "frequency": 0.13, "waveform": "Triangle" }),
        );
        p.wire(&sweep, &chip, PortId::ParamMod2, By::Add, 0.9);
    }
    p.knob(knob::BREATH, &chip, PortId::ParamMod2, By::Add, 1.5);
    p
}

/// A chorus behind it, which makes two sides of the chip's one.
fn wide() -> Patch {
    let mut p = Patch::new("wide");
    let chip = chip(&mut p);
    tone(&mut p);
    p.knob(knob::BREATH, &chip, PortId::ParamMod2, By::Add, 1.0);
    p.add("bbd_chorus", "Chorus", json!({}));
    p
}

/// An echo in time with the song.
fn echoes() -> Patch {
    let mut p = Patch::new("echoes");
    chip(&mut p);
    tone(&mut p);
    let echo = echo(&mut p, 0.35);
    p.knob_effect(knob::BREATH, &echo, "mix", 0.35, 0.7);
    p
}
