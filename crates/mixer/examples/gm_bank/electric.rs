//! Electric pianos and the clavinet: programs 4, 5 and 7.

use cubed_dsp::PortId;
use serde_json::json;

use super::keys::{motor, programs};
use super::patch::{knob, By, Node, Patch};
use super::Bank;

const OUT: PortId = PortId::AudioOutput0;

/// A tine under a rubber hammer and the pickup it swings in front of. The harder it is
/// struck, the further it swings and the more it barks.
fn tines(p: &mut Patch, name: &str) -> Node {
    let tines = p.add(
        "tines",
        name,
        json!({
            "swing": 0.32, "voicing": 0.95, "hardness": 0.6, "vel_hardness": 1.0,
            "vel_level": 0.0, "bell": 0.62, "knock": 0.45, "tone_bar": 0.5, "decay": 12.0,
            "decay_key": 0.7, "damping": 0.45, "release": 0.16, "tone": 9000.0,
            "variation": 0.5, "gain": 0.5,
        }),
    );
    p.knob(knob::BRIGHTNESS, &tines, PortId::ParamMod1, By::Add, 0.2);
    p.knob(knob::BRIGHTNESS, &tines, PortId::ParamMod4, By::Times, 2.0);
    tines
}

/// The wheel turns up the stereo tremolo of a suitcase piano.
fn suitcase(p: &mut Patch) -> Node {
    let sway = motor(p, "Tremolo", 0.0, 5.2);
    let mixer = p.mixer();
    p.connect((&sway, OUT), (&mixer, PortId::ParamMod1), By::Add, 0.35, 0);
    sway
}

fn tine_piano() -> Patch {
    let mut p = Patch::new("tine_piano");
    let tines = tines(&mut p, "Tines");
    // The low tines swing as far past the pickup as the others do: they growl.
    p.set(&tines, json!({"swing": 0.5, "bass_swing": 0.0}));
    p.out_mono(&tines, 1.0);
    suitcase(&mut p);
    p
}

/// Two of them, one on each side, that are not quite in tune.
fn tine_pair() -> Patch {
    let mut p = Patch::new("tine_pair");
    let mixer = p.mixer();
    for (name, cents, left, right) in [("Tines", -5.0, 0.9, 0.35), ("Second", 6.0, 0.35, 0.9)] {
        let tines = tines(&mut p, name);
        p.set(&tines, json!({"detune_cents": cents, "bell": 0.34}));
        p.wire(&tines, &mixer, PortId::AudioInput0, By::Add, left);
        p.wire(&tines, &mixer, PortId::AudioInput1, By::Add, right);
    }
    suitcase(&mut p);
    p
}

/// Steel reeds under felt, in the slots of a charged plate. Its tremolo is one of loudness.
fn reed_piano() -> Patch {
    let mut p = Patch::new("reed_piano");
    let reeds = p.add(
        "tines",
        "Reeds",
        json!({
            "model": "Reed", "swing": 0.46, "voicing": 0.6, "hardness": 0.5, "vel_hardness": 0.8,
            "vel_level": 0.0, "bell": 0.5, "knock": 0.5, "tone_bar": 0.5, "decay": 8.0,
            "decay_key": 1.0, "damping": 0.45, "release": 0.12, "tone": 5500.0,
            "variation": 0.5, "gain": 0.5,
        }),
    );
    p.knob(knob::BRIGHTNESS, &reeds, PortId::ParamMod1, By::Add, 0.2);
    p.knob(knob::BRIGHTNESS, &reeds, PortId::ParamMod4, By::Times, 2.0);
    p.out_mono(&reeds, 1.0);
    let sway = motor(&mut p, "Tremolo", 0.0, 5.6);
    let mixer = p.mixer();
    p.connect((&sway, OUT), (&mixer, PortId::GainMod), By::Swing, 0.4, 0);
    p
}

/// The FM chip's electric piano, twice over: on each side a body (a sine that bends
/// another at the same pitch) and a bell (one bent fourteen times as fast), and the sides
/// not quite in tune, so that every partial shimmers at its own speed.
fn chip_piano() -> Patch {
    let mut p = Patch::new("fm_piano");
    let fm = p.add(
        "fm6",
        "Tines",
        json!({
            "algorithm": 21, "feedback": 2, "width": 1.0, "gain": 0.5,
        }),
    );
    let body = json!({"level": 99, "vel": 0, "r1": 95, "r2": 20, "r3": 20, "l2": 90, "l3": 0,
        "r4": 50, "key_rate": 3, "key_break": 64, "key_above": 20});
    let bell = json!({"level": 93, "vel": 2, "r1": 96, "r2": 27, "l2": 70, "l3": 0, "r4": 60,
        "key_rate": 4, "key_break": 64, "key_above": 20});
    let operators = [
        (1, body.clone(), json!({"detune": -3.0})),
        (2, body, json!({"detune": 3.0, "level": 96})),
        (
            3,
            json!({"level": 86, "vel": 3, "r1": 95, "r2": 24, "r3": 20, "l2": 88, "l3": 0,
            "r4": 50, "key_rate": 3, "key_break": 60, "key_above": -8}),
            json!({}),
        ),
        (4, bell.clone(), json!({"detune": -2.0, "level": 90})),
        (5, bell, json!({"detune": 2.0})),
        (
            6,
            json!({"ratio": 14, "level": 76, "vel": 4, "r1": 97, "r2": 38, "r3": 30, "l2": 72,
            "l3": 0, "r4": 78, "key_rate": 3, "key_break": 66, "key_above": -40}),
            json!({}),
        ),
    ];
    for (n, settings, more) in &operators {
        for values in [settings, more] {
            for (key, value) in values.as_object().expect("an operator") {
                p.set(&fm, json!({format!("op{n}_{key}"): value}));
            }
        }
    }
    p.knob(knob::BRIGHTNESS, &fm, PortId::ParamMod1, By::Times, 2.0);
    p.out(&fm, 1.0);
    // The chip plays every note alike. A hand does not: each has a value of its own that
    // makes it a little brighter or duller.
    let own = (&suitcase(&mut p), PortId::AudioOutput1);
    p.connect(own, (&fm, PortId::ParamMod1), By::Add, 0.03, 0);
    p.connect(own, (&fm, PortId::GainMod), By::Add, 0.015, 0);
    p
}

/// A rubber tip pins the string to an anvil under a pickup; wool stops it at once.
fn clavinet() -> Patch {
    let mut p = Patch::new("clavinet");
    let string = p.add(
        "string",
        "String",
        json!({
            "exciter": "Strike", "position": 0.03, "hardness": 0.12, "vel_hardness": 0.6,
            "vel_level": 0.0, "stiffness": 0.2, "coupling": 0.14, "decay": 10.0,
            "decay_key": 0.3, "damping": 0.12, "release": 0.04, "release_noise": 0.1,
            "knock": 0.05, "body": 0.0, "pickup": 0.13, "noise": 0.25, "width": 0.0,
            "gain": 0.5,
        }),
    );
    let velocity = p.velocity();
    p.wire(&velocity, &string, PortId::ParamMod3, By::Add, 0.45);
    p.knob(knob::BRIGHTNESS, &string, PortId::ParamMod3, By::Add, 0.5);
    p.knob_down(knob::BRIGHTNESS, &string, PortId::ParamMod2, By::Times, 2.0);
    p.out(&string, 1.0);
    // The coil's own peak, and the treble switch down.
    p.add(
        "equalizer",
        "Pickups",
        json!({
            "low_cut": 70.0, "mid2_freq": 1600.0, "mid2_gain": 6.0, "mid2_q": 0.8,
        }),
    );
    p
}

pub fn add(bank: &mut Bank) {
    let tines = bank.patch(tine_piano());
    let pair = bank.patch(tine_pair());
    let reeds = bank.patch(reed_piano());
    let clavinet = bank.patch(clavinet());
    let chip = bank.patch(chip_piano());
    // The wheel is the tremolo, so it is no vibrato.
    let table = json!([
        {"program": 4, "patch": tines, "polyphony": 16, "gain": 0.725, "vibrato": {"wheel": 0}},
        {"program": 5, "patch": chip, "polyphony": 16, "gain": 1.45, "vibrato": {"wheel": 0}},
        {"program": 4, "bank": 8, "name": "Detuned Electric Piano 1", "patch": pair,
            "polyphony": 16, "gain": 0.97, "vibrato": {"wheel": 0}},
        {"program": 4, "bank": 24, "name": "60s Electric Piano", "patch": reeds,
            "polyphony": 16, "gain": 1.2, "vibrato": {"wheel": 0}},
        {"program": 7, "patch": clavinet, "polyphony": 12, "gain": 0.88, "reverb": 0.7},
    ]);
    programs(bank, table);
}
