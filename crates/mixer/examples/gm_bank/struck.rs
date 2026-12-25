//! Bars over their tubes, tongues on their boxes, pans, bowls, glasses and gongs: two bodies
//! that ring together ("coupled"), struck, plucked or rubbed.

use cubed_dsp::{catalog, PortId};
use serde_json::{json, Value};

use super::keys::motor;
use super::patch::{knob, By, Node, Patch};
use super::Bank;

const OUT: PortId = PortId::AudioOutput0;

/// The node, with what every one of these answers to: the brightness and the resonance
/// controllers, the second as how firmly the two are joined. Small bodies lose their ring
/// soonest: with every kilohertz of the note they get `longer` more of it, and are joined so
/// much `looser`.
fn bodies(name: &str, longer: f32, looser: f32) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let both = p.add(
        "coupled",
        "Bodies",
        json!({"vel_level": 0.0, "vel_hardness": 0.8, "gain": 0.5}),
    );
    p.knob(knob::BRIGHTNESS, &both, PortId::ParamMod4, By::Times, 2.0);
    p.knob(knob::RESONANCE, &both, PortId::ParamMod3, By::Times, 2.0);
    for (port, amount) in [(PortId::EnvelopeMod, longer), (PortId::ParamMod3, -looser)] {
        if amount != 0.0 {
            let hz = p.pitch();
            let from = (&hz, PortId::GlobalFrequency);
            p.connect(from, (&both, port), By::Add, 1e-3 * amount, 0);
        }
    }
    p.out(&both, 1.0);
    (p, both)
}

pub fn add(bank: &mut Bank) {
    let (p, _) = bodies("struck", 0.0, 0.0);
    let struck = bank.patch(p);
    // Wood is a poor friend of high notes.
    let (p, _) = bodies("struck_wood", 0.25, 0.04);
    let wood = bank.patch(p);
    let (p, _) = bodies("struck_steel", 0.12, 0.0);
    let steel = bank.patch(p);
    // A nail that pulls a tongue further lets go with more of a snap.
    let (mut p, tongue) = bodies("struck_plucked", 0.0, 0.0);
    let velocity = p.velocity();
    p.wire(&velocity, &tongue, PortId::ParamMod4, By::Add, 0.2);
    let plucked = bank.patch(p);
    let (mut p, bar) = bodies("vibraphone", 0.0, 0.0);
    let lids = motor(&mut p, "Motor", 0.15, 5.0);
    p.connect((&lids, OUT), (&bar, PortId::GainMod), By::Swing, 0.5, 0);
    let vibraphone = bank.patch(p);

    // Steel plates over boxes of air, under a small felt hammer; a damper falls on them.
    bank.program(on(
        &struck,
        8,
        1.38,
        json!({
            "body": "Tongue", "material": "Steel", "stretch": 0.73,
            "joined": "Air in a vessel", "joint": 0.3, "joined_decay": 0.5, "balance": 0.42,
            "place": 0.7, "hardness": 0.6, "vel_hardness": 0.6, "noise": 0.2,
            "brightness": 0.58, "decay": 0.28, "damping": 0.05, "release": 2.0,
        }),
        json!({"reverb": 1.2}),
    ));
    // The teeth of a comb screwed to a box of wood.
    bank.program(on(
        &plucked,
        10,
        0.72,
        json!({
            "body": "Tooth of a comb", "strike": "Finger that plucks",
            "joined": "Wooden box", "joint": 0.2, "joined_follow": 0.0, "joined_decay": 0.4,
            "balance": 0.4, "place": 0.54, "hardness": 0.9, "noise": 0.1, "brightness": 0.62,
            "decay": 0.6, "damping": 0.3,
        }),
        json!({"reverb": 1.2}),
    ));
    // Aluminium over its tubes, which open and shut as the wheel starts the motor.
    bank.program(on(
        &vibraphone,
        11,
        1.04,
        json!({
            "body": "Vibraphone bar", "joined": "Closed tube", "joint": 0.13,
            "joined_decay": 1.2, "balance": 0.74, "place": 0.5, "hardness": 0.78,
            "noise": 0.2, "brightness": 0.62, "decay": 1.25, "damping": 0.36, "release": 0.7,
        }),
        json!({"vibrato": {"wheel": 0}}),
    ));
    // Rosewood under a mallet of yarn; its tube takes the ring and gives it out at once.
    bank.program(on(
        &wood,
        12,
        1.65,
        json!({
            "body": "Marimba bar", "joined": "Closed tube", "joint": 0.36, "joined_decay": 1.3,
            "balance": 0.58, "place": 0.12, "hardness": 0.95, "vel_hardness": 0.6,
            "noise": 0.45, "brightness": 0.62, "decay": 0.75, "damping": 0.48,
        }),
        json!({"dynamics": 1.1}),
    ));
    // Tongues of steel over a small box, under a thumb nail.
    bank.program(on(
        &plucked,
        108,
        1.12,
        json!({
            "body": "Tongue", "strike": "Finger that plucks", "joined": "Wooden box",
            "joint": 0.4, "joined_follow": 0.0, "joined_decay": 0.4, "balance": 0.47,
            "place": 0.23, "hardness": 0.95, "noise": 0.4, "brightness": 0.66, "decay": 0.7,
            "damping": 0.55,
        }),
        json!({}),
    ));
    // A field of a pan among its neighbours, its octave and twelfth swelling in.
    bank.program(on(
        &steel,
        114,
        1.1,
        json!({
            "body": "Steel pan", "joined": "Row of notes", "joint": 0.06, "joined_decay": 0.52,
            "balance": 0.3, "swing": 0.8, "place": 0.61, "hardness": 1.0, "noise": 0.02,
            "brightness": 0.75, "decay": 0.7, "damping": 0.0,
        }),
        json!({"one_shot": true}),
    ));
    let metal = [struck.as_str(), wood.as_str()];
    own(bank, metal);
}

/// Instruments that General MIDI has no number for, in the banks of the programs that they
/// are nearest to; those that the GS standard has a bank for are there.
fn own(bank: &mut Bank, [struck, wood]: [&str; 2]) {
    let (mut p, both) = bodies("rubbed", 0.0, 0.0);
    // The breath controller presses harder; who has none finds the wheel on the vibrato.
    p.knob(knob::BREATH, &both, PortId::ParamMod2, By::Add, 0.4);
    let rubbed = bank.patch(p);
    let rubbed = rubbed.as_str();
    // A door moves as it likes: the swing of its weight speeds the hinge up and slows it down.
    let (mut p, both) = bodies("hinge", 0.0, 0.0);
    p.knob(knob::BREATH, &both, PortId::ParamMod2, By::Add, 0.4);
    p.knob(knob::WHEEL, &both, PortId::ParamMod2, By::Add, 0.3);
    let swings = json!({"shape": "Random curve", "rate": 1.1, "delay": 0.0, "fade": 0.0});
    let weight = p.add("performance", "Weight", swings);
    p.connect((&weight, OUT), (&both, PortId::ParamMod2), By::Add, 0.3, 0);
    // Half as large a door for two octaves up: they are all doors.
    let key = (&weight, PortId::AudioOutput2);
    p.connect(key, (&both, PortId::DetuneMod), By::Add, -6.0, 0);
    let hinge = bank.patch(p);
    let hinge = hinge.as_str();
    // The water in the bowl runs to and fro and bends the tones of its rods.
    let (mut p, both) = bodies("waterphone", 0.0, 0.0);
    p.knob(knob::BREATH, &both, PortId::ParamMod2, By::Add, 0.4);
    let runs = json!({"shape": "Random curve", "rate": 0.7, "delay": 0.0, "fade": 0.0});
    let water = p.add("performance", "Water", runs);
    p.connect((&water, OUT), (&both, PortId::DetuneMod), By::Add, 0.5, 0);
    p.connect((&water, OUT), (&both, PortId::ParamMod4), By::Add, 0.15, 0);
    let waterphone = bank.patch(p);
    let waterphone = waterphone.as_str();
    let mut more =
        |patch: &str, number: u8, lies: u8, name: &str, gain: f32, set: Value, how: Value| {
            let mut entry = on(patch, number, gain, set, how);
            entry["bank"] = json!(lies);
            entry["name"] = json!(name);
            bank.program(entry);
        };
    let rings = || json!({"one_shot": true, "polyphony": 8});

    more(
        struck,
        8,
        64,
        "Toy Piano",
        0.75,
        json!({
            "body": "Tooth of a comb", "joined": "Wooden box", "joint": 0.35, "joined_follow": 0.0,
            "joined_tune": 5.0, "joined_decay": 0.5, "balance": 0.55, "place": 0.35,
            "hardness": 0.95, "noise": 0.4, "brightness": 0.5, "decay": 0.22, "damping": 0.4,
            "stretch": -0.35, "uneven": 0.8, "release": 1.0,
        }),
        json!({}),
    );
    more(
        struck,
        9,
        64,
        "Crotales",
        1.0,
        json!({
            "body": "Bowl", "material": "Bronze", "joined": "Nothing", "place": 0.5,
            "hardness": 0.95, "noise": 0.15, "brightness": 0.6, "decay": 1.4, "damping": 0.2,
            "stretch": 0.1, "uneven": 0.6, "width": 0.6,
        }),
        rings(),
    );
    more(
        rubbed,
        11,
        64,
        "Bowed Vibraphone",
        0.9,
        json!({
            "body": "Vibraphone bar", "joined": "Closed tube", "joint": 0.13, "joined_decay": 1.2,
            "balance": 0.6, "strike": "Nothing", "rub_with": "Bow", "rub": 0.5, "place": 1.0,
            "noise": 0.1, "brightness": 0.6, "decay": 0.8, "damping": 0.4, "release": 4.0,
        }),
        json!({"polyphony": 6}),
    );
    more(
        wood,
        12,
        8,
        "Balafon",
        1.3,
        json!({
            "body": "Free bar", "material": "Wood", "joined": "Air in a vessel", "joint": 0.36,
            "joined_decay": 0.8, "balance": 0.6, "buzz": 0.8, "place": 0.2, "hardness": 0.8,
            "noise": 0.4, "brightness": 0.6, "decay": 0.7, "damping": 0.6,
        }),
        json!({}),
    );
    more(
        struck,
        12,
        16,
        "Log Drum",
        1.0,
        json!({
            "body": "Tongue", "material": "Wood", "joined": "Air in a vessel", "joint": 0.5,
            "joined_follow": 0.5, "joined_tune": -5.0, "joined_decay": 0.6, "balance": 0.5,
            "place": 0.9, "hardness": 0.5, "noise": 0.3, "brightness": 0.6, "decay": 0.45,
            "damping": 0.6,
        }),
        json!({}),
    );
    more(
        struck,
        12,
        64,
        "Stone Marimba",
        1.7,
        json!({
            "body": "Free bar", "material": "Stone", "joined": "Open tube", "joint": 0.15,
            "joined_decay": 0.8, "balance": 0.35, "place": 0.1, "hardness": 0.95, "noise": 0.25,
            "brightness": 0.6, "decay": 1.5, "damping": 0.4,
        }),
        json!({}),
    );
    more(
        struck,
        12,
        65,
        "Boomwhackers",
        1.8,
        json!({
            "body": "Open tube", "joined": "Nothing", "place": 0.9, "hardness": 0.6, "noise": 0.6,
            "brightness": 0.5, "decay": 1.3, "damping": 0.5,
        }),
        json!({}),
    );
    more(
        rubbed,
        40,
        64,
        "Musical Saw",
        0.75,
        json!({
            "body": "Free bar", "material": "Steel", "joined": "Nothing", "strike": "Nothing",
            "rub_with": "Bow", "rub": 0.4, "place": 1.0, "noise": 0.1, "brightness": 0.35, "decay": 0.5,
            "damping": 0.6, "release": 1.2,
        }),
        json!({"mono": true, "legato": true, "glide": 0.09, "vibrato": {"rate": 5.6, "depth": 28.0, "delay": 0.15}}),
    );
    more(
        rubbed,
        92,
        64,
        "Glass Harmonica",
        1.0,
        json!({
            "body": "Glass", "joined": "Nothing", "strike": "Nothing", "rub_with": "Wet finger",
            "rub": 0.45, "noise": 0.1, "brightness": 0.6, "decay": 0.5, "damping": 0.4, "release": 1.5,
            "width": 0.5,
        }),
        json!({"polyphony": 8}),
    );
    more(
        struck,
        98,
        64,
        "Bell of Ice",
        0.65,
        json!({
            "body": "Bowl", "material": "Ice", "joined": "Plate", "joined_material": "Ice",
            "joint": 0.5, "joined_tune": 7.0, "balance": 0.4, "place": 0.5, "hardness": 0.95,
            "noise": 0.4, "brightness": 0.7, "decay": 2.5, "damping": 0.2, "uneven": 1.5,
            "width": 0.8,
        }),
        rings(),
    );
    more(
        waterphone,
        101,
        64,
        "Waterphone",
        0.3,
        json!({
            "body": "Tooth of a comb", "material": "Bronze", "joined": "Gong", "joined_follow": 0.4,
            "joined_tune": -7.0, "joint": 0.6, "joined_decay": 1.5, "balance": 0.6,
            "strike": "Nothing", "rub_with": "Bow", "rub": 0.6, "place": 0.9, "brightness": 0.55,
            "decay": 1.5, "damping": 0.2, "stretch": 0.3, "uneven": 3.0, "width": 0.9,
            "release": 8.0, "variation": 0.8,
        }),
        json!({"polyphony": 4}),
    );
    more(
        struck,
        112,
        9,
        "Gender",
        0.2,
        json!({
            "body": "Vibraphone bar", "material": "Bronze", "joined": "Closed tube", "joint": 0.3,
            "joined_decay": 1.2, "balance": 0.6, "uneven": 6.5, "place": 0.35, "hardness": 0.6,
            "noise": 0.3, "brightness": 0.6, "decay": 0.35, "damping": 0.4, "width": 0.8,
            "release": 3.0,
        }),
        json!({"polyphony": 8}),
    );
    more(
        struck,
        112,
        10,
        "Gong Ageng",
        0.25,
        json!({
            "body": "Gong", "material": "Bronze", "joined": "Nothing", "uneven": 1.4, "swing": 0.1,
            "place": 0.12, "hardness": 0.35, "noise": 0.2, "brightness": 0.38, "decay": 0.55,
            "damping": 0.75, "width": 0.7, "detune_oct": -1,
        }),
        rings(),
    );
    more(
        rubbed,
        112,
        64,
        "Singing Bowl",
        0.27,
        json!({
            "body": "Bowl", "material": "Bronze", "joined": "Nothing", "rub_with": "Stick",
            "rub": 0.3, "place": 0.5, "hardness": 0.5, "noise": 0.06, "brightness": 0.5,
            "decay": 1.6, "damping": 0.4, "uneven": 0.7, "width": 0.8, "detune_oct": -1,
        }),
        json!({"polyphony": 6}),
    );
    more(
        struck,
        114,
        64,
        "Handpan",
        1.0,
        json!({
            "body": "Steel pan", "joined": "Row of notes", "joint": 0.2, "joined_decay": 1.0,
            "balance": 0.45, "swing": 0.5, "place": 0.3, "hardness": 0.55, "noise": 0.35,
            "brightness": 0.32, "decay": 1.6, "damping": 0.2, "width": 0.8,
        }),
        rings(),
    );
    more(
        struck,
        114,
        65,
        "Tongue Drum",
        0.6,
        json!({
            "body": "Tongue", "material": "Steel", "joined": "Air in a vessel", "joint": 0.35,
            "joined_follow": 0.3, "joined_tune": -7.0, "joined_decay": 1.0, "balance": 0.5,
            "place": 0.8, "hardness": 0.45, "noise": 0.3, "brightness": 0.5, "decay": 0.45,
            "damping": 0.3, "width": 0.6,
        }),
        rings(),
    );
    more(
        hinge,
        124,
        64,
        "Creaking Hinge",
        2.0,
        json!({
            "body": "Wooden box", "joined": "Plate", "joined_material": "Wood", "joint": 0.6,
            "joined_follow": 0.0, "joined_tune": -5.0, "balance": 0.5, "strike": "Nothing",
            "rub_with": "Hinge", "rub": 0.35, "place": 0.6, "brightness": 0.6, "decay": 0.6,
            "damping": 0.5, "release": 0.2, "variation": 1.0,
        }),
        json!({"polyphony": 3}),
    );
}

/// A program on a patch of [`bodies`]: what differs is what the two are, and how they are
/// joined and played. `more` has whatever else the program's entry says.
fn on(patch: &str, number: u8, gain: f32, settings: Value, more: Value) -> Value {
    let spec = catalog::node_spec("coupled").expect("the node");
    let mut set = Vec::new();
    for (key, value) in settings.as_object().expect("settings are an object") {
        let param = spec
            .param(key)
            .unwrap_or_else(|| panic!("no setting {key}"));
        let value = match value.as_str() {
            Some(name) => {
                let index = param.options.iter().position(|o| *o == name);
                json!(index.unwrap_or_else(|| panic!("{key} is one of {:?}", param.options)))
            }
            None => value.clone(),
        };
        set.push(json!(["Bodies", key, value]));
    }
    let mut entry =
        json!({"program": number, "patch": patch, "gain": gain, "polyphony": 10, "set": set});
    for (key, value) in more.as_object().expect("an object") {
        entry[key] = value.clone();
    }
    entry
}
