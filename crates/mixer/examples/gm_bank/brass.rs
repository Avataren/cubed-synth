//! Brass: programs 56 to 61, their variations, and instruments that General MIDI has no
//! number for. All of them are players of the `brass` node, whose lips, tube and bell are
//! set to what the instrument measures; how it blares when it is blown hard comes from
//! there. The synths that stand in for brass (62 and 63) are in `brass_reed.rs`.

use super::patch::{knob, By, Node, Patch};
use super::Bank;
use cubed_dsp::PortId;
use serde_json::{json, Value};

/// One instrument, or as many as the settings have players. `edge` is how much tighter the lips
/// and the air get for the hardest notes, and how far the bell comes up: that and the wave that
/// steepens is what blazes in the last third of the way, and leaves soft notes round.
fn horn(name: &str, edge: f32, settings: Value) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let horn = p.add("brass", "Horn", json!({"pressure": 0.96}));
    p.set(&horn, settings);
    // Nobody blows two notes with quite the same force.
    let velocity = p.velocity();
    p.set(&velocity, json!({"randomize": 0.05}));
    let cubed = 3;
    let (from, to) = (PortId::AudioOutput0, PortId::ParamMod2);
    p.connect((&velocity, from), (&horn, to), By::Add, edge, cubed);
    p.knob(knob::BRIGHTNESS, &horn, PortId::ParamMod2, By::Times, 2.0);
    p.knob(knob::BREATH, &horn, PortId::ParamMod1, By::Add, 0.2);
    p.out(&horn, 1.0);
    (p, horn)
}

fn plain(bank: &mut Bank, name: &str, edge: f32, settings: Value) {
    bank.patch(horn(name, edge, settings).0);
}

/// Adds a program, with the settings it changes in its patch's horn. In one that joins its notes
/// (`line`) the lips are quick from one to the next.
fn program(bank: &mut Bank, mut entry: Value, mut changes: Value) {
    if entry.get("line").is_some() {
        changes["slur"] = json!(0.018);
    }
    let changes = changes.as_object().expect("settings and their values");
    entry["set"] = changes.iter().map(|(k, v)| json!(["Horn", k, v])).collect();
    bank.program(entry);
}

pub fn add(bank: &mut Bank) {
    patches(bank);
    programs(bank);
    variations(bank);
    slides_and_mutes(bank);
    calls(bank);
}

fn patches(bank: &mut Bank) {
    plain(
        bank,
        "brass_trumpet",
        0.5,
        json!({"tube": 1.48, "bore": 0.5, "bell": 0.8, "cup": 0.42, "lips": 0.27, "brightness": 0.48,
            "breath": 0.12, "attack": 0.03, "tongue": 0.85, "search": 0.3, "release": 0.09}),
    );
    plain(
        bank,
        "brass_trombone",
        0.5,
        json!({"tube": 2.9, "bore": 0.6, "bell": 0.88, "cup": 0.4, "lips": 0.31, "brightness": 0.34,
            "breath": 0.12, "attack": 0.03, "tongue": 0.7, "search": 0.3, "release": 0.1}),
    );
    plain(
        bank,
        "brass_tuba",
        0.35,
        json!({"tube": 5.9, "bore": 0.45, "bell": 1.9, "cup": 0.36, "lips": 0.45, "brightness": 0.52,
            "breath": 0.1, "attack": 0.025, "tongue": 0.8, "search": 0.2, "release": 0.1}),
    );
    plain(
        bank,
        "brass_horn",
        0.5,
        json!({"tube": 3.9, "bore": 0.4, "bell": 1.7, "cup": 0.4, "lips": 0.2, "brightness": 0.22,
            "breath": 0.12, "attack": 0.04, "tongue": 0.55, "search": 0.4, "release": 0.14}),
    );
    plain(
        bank,
        "brass_muted",
        0.3,
        json!({"tube": 1.48, "bore": 0.6, "bell": 0.75, "cup": 0.5, "lips": 0.75, "brightness": 0.82,
            "breath": 0.12, "attack": 0.03, "tongue": 0.7, "search": 0.3, "release": 0.09,
            "mute": "Harmon", "gain": 1.0}),
    );
    let section = json!({"tube": 1.48, "bore": 0.6, "bell": 0.72, "cup": 0.04, "lips": 0.24,
        "brightness": 0.28, "vel_pressure": 0.6, "breath": 0.12, "attack": 0.022, "tongue": 0.65,
        "search": 0.4, "release": 0.1, "players": 4, "spread": 0.55, "parts": "Two sizes",
        "width": 0.8});
    plain(bank, "brass_section", 0.95, section.clone());
    // The section that songs are written for: it is bright when it comes in, however softly,
    // rather than when it is told to be loud.
    plain(bank, "brass_tutti", 0.46, section);
}

fn programs(bank: &mut Bank) {
    program(
        bank,
        json!({"program": 56, "patch": "brass_trumpet", "gain": 0.536, "dynamics": 0.39, "line": 13,
            "polyphony": 8, "chorus": 0.5, "vibrato": {"depth": 7, "delay": 0.5}}),
        json!({"accent": 0.11, "settle": 0.085, "release": 0.07, "brightness": 0.455, "attack": 0.033}),
    );
    program(
        bank,
        json!({"program": 57, "patch": "brass_trombone", "gain": 0.45, "dynamics": 0.24, "line": 13,
            "polyphony": 8, "chorus": 0.5, "vibrato": {"depth": 5, "delay": 0.6}}),
        json!({"brightness": 0.47, "attack": 0.026, "accent": 0.08, "settle": 0.085, "release": 0.13}),
    );
    program(
        bank,
        json!({"program": 58, "patch": "brass_tuba", "gain": 0.645, "dynamics": 0.88,
            "polyphony": 8, "chorus": 0.3, "reverb": 0.7}),
        json!({"brightness": 0.55, "tongue": 0.86, "attack": 0.014, "accent": 0.26,
            "settle": 0.13, "release": 0.18}),
    );
    program(
        bank,
        json!({"program": 59, "patch": "brass_muted", "gain": 0.745, "dynamics": 0.55, "line": 13,
            "polyphony": 8, "chorus": 0.5, "vibrato": {"depth": 8, "delay": 0.4}}),
        json!({}),
    );
    program(
        bank,
        json!({"program": 60, "patch": "brass_horn", "gain": 0.475, "dynamics": 0.44, "line": 11,
            "polyphony": 8, "chorus": 0.5, "reverb": 1.2}),
        json!({"brightness": 0.115, "cup": 0.54, "bore": 0.33, "attack": 0.044,
            "accent": 0.08, "settle": 0.15, "release": 0.255}),
    );
    program(
        bank,
        json!({"program": 61, "patch": "brass_tutti", "gain": 1.54, "dynamics": 0.67}),
        // They come in together with a push, bright at once, and settle. The low ones have
        // larger instruments, so a chord is as loud at the bottom as at the top.
        json!({"pressure": 0.46, "vel_pressure": 0.56, "bore": 0.8, "bell": 0.38, "cup": 0.89,
            "lips": 0.73, "brightness": 0.18, "breath": 0.14, "attack": 0.0045, "tongue": 0.16,
            "search": 0.039, "spread": 0.95, "accent": 0.32, "settle": 0.24, "release": 0.024,
            "key_level": -2.1}),
    );
}

/// What General Standard and General MIDI 2 have more of these, and relatives of them that
/// neither has.
fn variations(bank: &mut Bank) {
    let other = |number: u32, gs: u32, gm2: u32, name: &str, patch: &str, gain: f64, cents: f64| {
        json!({"program": number, "bank": gs, "also": [[121, gm2]], "name": name, "patch": patch,
            "gain": gain, "dynamics": 0.5, "polyphony": 8, "chorus": 0.5,
            "vibrato": {"depth": cents, "delay": 0.5}})
    };
    // Somebody blows a line of notes in one breath, which gives way so many dB between them.
    let blown = |mut entry: Value, line: f64| {
        entry["line"] = json!(line);
        entry
    };
    program(
        bank,
        blown(
            other(56, 8, 1, "Flugelhorn", "brass_trumpet", 0.61, 6.0),
            13.0,
        ),
        // The tube of a trumpet, but nearly all of it a cone, and a deep cup.
        json!({"bore": 0.12, "bell": 1.4, "cup": 0.85, "lips": 0.25, "brightness": 0.42,
            "attack": 0.045, "tongue": 0.5}),
    );
    let mut bright = other(57, 8, 2, "Bright Trombone", "brass_trombone", 0.51, 5.0);
    bright["dynamics"] = json!(0.8);
    bright["line"] = json!(13.0);
    program(
        bank,
        bright,
        json!({"bore": 1.0, "bell": 0.95, "cup": 0.2, "brightness": 0.65}),
    );
    program(
        bank,
        blown(
            other(60, 8, 1, "Warm French Horn", "brass_horn", 0.53, 0.0),
            11.0,
        ),
        json!({"bore": 0.25, "bell": 2.1, "cup": 0.8, "brightness": 0.14, "attack": 0.07,
            "tongue": 0.35}),
    );
    let mut octaves = other(61, 8, 1, "Brass in Octaves", "brass_section", 0.38, 0.0);
    octaves["dynamics"] = json!(0.0);
    program(bank, octaves, json!({"parts": 2, "bell": 0.72}));
    let own = |number: u32, n: u32, name: &str, patch: &str, gain: f64, vibrato: Value| {
        json!({"program": number, "bank": n, "name": name, "patch": patch, "gain": gain,
            "dynamics": 0.5, "polyphony": 8, "chorus": 0.5, "vibrato": vibrato})
    };
    program(
        bank,
        blown(
            own(
                56,
                64,
                "Cornet",
                "brass_trumpet",
                0.65,
                json!({"depth": 11, "delay": 0.3, "rate": 5.9}),
            ),
            13.0,
        ),
        json!({"tube": 1.4, "bore": 0.3, "bell": 1.0, "cup": 0.75, "brightness": 0.36, "tongue": 0.7}),
    );
    program(
        bank,
        own(
            58,
            64,
            "Euphonium",
            "brass_tuba",
            0.63,
            json!({"depth": 9, "delay": 0.35, "rate": 5.6}),
        ),
        // As long as a trombone and twice as wide.
        json!({"tube": 2.9, "bore": 0.12, "bell": 2.0, "cup": 0.7, "lips": 0.25, "brightness": 0.38,
            "attack": 0.045, "tongue": 0.55}),
    );
    // The number that later Sound Canvases have for an orchestra's horns.
    let mut horns = own(60, 16, "Horn Section", "brass_horn", 0.5, json!({}));
    horns["polyphony"] = json!(6);
    program(
        bank,
        horns,
        json!({"players": 4, "spread": 0.75, "width": 0.9, "bore": 0.55, "brightness": 0.3,
            "tongue": 0.6}),
    );
}

/// Those that slide, and those with something in the bell. They play one line: a note that
/// is struck while another is held is a slur.
fn slides_and_mutes(bank: &mut Bank) {
    let line = |number: u32, n: u32, name: &str, patch: &str, gain: f64, glide: f64| {
        json!({"program": number, "bank": n, "name": name, "patch": patch, "gain": gain,
            "dynamics": 0.5, "mono": true, "legato": true, "glide": glide, "chorus": 0.4})
    };
    let mut bass = line(57, 64, "Bass Trombone", "brass_trombone", 0.43, 0.07);
    bass["vibrato"] = json!({"depth": 4, "delay": 0.6});
    program(
        bank,
        bass,
        // The thumb's valve is always down: a fourth longer.
        json!({"tube": 3.9, "bore": 0.9, "bell": 1.5, "cup": 0.55, "brightness": 0.5, "slur": 0.0,
            "release": 0.13}),
    );

    // Close to the microphone, soft and with air in it.
    let mut ballad = line(59, 8, "Harmon Ballad Trumpet", "brass_muted", 1.33, 0.0);
    ballad["also"] = json!([[121, 1]]);
    ballad["vibrato"] = json!({"depth": 14, "delay": 0.55, "rate": 4.9});
    program(
        bank,
        ballad,
        json!({"pressure": 0.75, "breath": 0.28, "attack": 0.08, "tongue": 0.25, "search": 0.5,
            "slur": 0.09, "release": 0.2, "brightness": 0.75}),
    );

    // Every note says "wah"; the wheel takes the plunger away, and force adds a growl.
    let (mut p, blow) = horn(
        "brass_plunger",
        0.3,
        json!({"tube": 1.48, "bore": 0.6, "bell": 0.9, "cup": 0.35, "lips": 0.3, "brightness": 0.7,
            "breath": 0.15, "attack": 0.04, "tongue": 0.6, "search": 0.6, "slur": 0.07,
            "release": 0.1, "mute": "Plunger", "closed": 0.2, "voice": -5.0, "gain": 1.0}),
    );
    let wah = p.add(
        "envelope",
        "Wah",
        json!({"attack": 0.14, "attackCurve": 3.0, "decay": 0.35, "sustain": 0.55, "release": 0.12}),
    );
    p.wire(&wah, &blow, PortId::ParamMod4, By::Add, -0.8);
    p.knob_down(knob::WHEEL, &blow, PortId::ParamMod4, By::Add, 0.8);
    let velocity = p.velocity();
    let cubed = 3;
    let (from, to) = (PortId::AudioOutput0, PortId::FeedbackMod);
    p.connect((&velocity, from), (&blow, to), By::Add, 0.55, cubed);
    bank.patch(p);
    let mut plunger = line(59, 64, "Plunger Trumpet", "brass_plunger", 0.47, 0.0);
    plunger["vibrato"] = json!({"depth": 12, "delay": 0.4, "rate": 5.4, "wheel": 0.0});
    program(bank, plunger, json!({}));

    // The hand right in: a buzz from far away. The wheel takes it out, but not all the way: the
    // bell stands open to be three times as loud.
    let (mut p, blow) = horn(
        "brass_stopped",
        0.3,
        json!({"tube": 3.9, "bore": 0.8, "bell": 1.5, "cup": 0.35, "lips": 0.5, "brightness": 0.65,
            "breath": 0.12, "attack": 0.03, "tongue": 0.75, "search": 0.4, "release": 0.1,
            "mute": "Hand", "closed": 0.35, "gain": 1.0}),
    );
    p.knob_down(knob::WHEEL, &blow, PortId::ParamMod4, By::Add, 0.65);
    bank.patch(p);
    program(
        bank,
        json!({"program": 60, "bank": 64, "name": "Stopped Horn", "patch": "brass_stopped",
            "gain": 0.5, "dynamics": 0.5, "polyphony": 8, "chorus": 0.4, "line": 11,
            "vibrato": {"wheel": 0.0}}),
        json!({}),
    );
}

/// Horns to be heard across a valley, and what a game may want to frighten with.
fn calls(bank: &mut Bank) {
    // The wheel makes the player shout into it.
    let shouted = |bank: &mut Bank, name: &str, edge: f32, settings: Value| {
        let (mut p, blow) = horn(name, edge, settings);
        p.knob(knob::WHEEL, &blow, PortId::FeedbackMod, By::Add, 0.8);
        bank.patch(p);
    };
    let call = |number: u32, n: u32, name: &str, patch: &str, gain: f64, polyphony: u32| {
        json!({"program": number, "bank": n, "name": name, "patch": patch, "gain": gain,
            "dynamics": 0.5, "polyphony": polyphony, "chorus": 0.4, "vibrato": {"wheel": 0.0}})
    };
    shouted(
        bank,
        "brass_hunt",
        0.4,
        // Without valves, long and narrow, blown until they rattle.
        json!({"tube": 4.5, "bore": 1.0, "bell": 1.25, "cup": 0.35, "lips": 0.35, "brightness": 0.74,
            "breath": 0.15, "attack": 0.03, "tongue": 0.9, "search": 0.8, "release": 0.12,
            "players": 3, "spread": 0.9, "width": 0.9}),
    );
    program(
        bank,
        call(60, 65, "Hunting Horns", "brass_hunt", 0.4, 6),
        json!({}),
    );

    // A spruce, hollowed out and wound with bark: no metal in it, and no hurry.
    plain(
        bank,
        "brass_alphorn",
        0.3,
        json!({"tube": 3.4, "bore": 0.1, "bell": 1.5, "cup": 0.9, "lips": 0.15, "brightness": 0.24,
            "breath": 0.3, "attack": 0.1, "tongue": 0.3, "search": 0.7, "slur": 0.12,
            "release": 0.25}),
    );
    let mut alphorn = call(60, 66, "Alphorn", "brass_alphorn", 0.72, 6);
    alphorn["vibrato"] = json!({"depth": 5, "delay": 0.8, "rate": 4.6});
    program(bank, alphorn, json!({}));

    // A shell with its tip cut off: a short wide cone, a lot of air, and a pitch to be found.
    plain(
        bank,
        "brass_conch",
        0.2,
        json!({"tube": 0.6, "bore": 0.0, "bell": 0.8, "cup": 1.0, "lips": 0.1, "brightness": 0.2,
            "breath": 0.35, "attack": 0.16, "tongue": 0.1, "search": 1.0, "slur": 0.15,
            "release": 0.3}),
    );
    let mut conch = call(60, 67, "Conch", "brass_conch", 0.95, 4);
    conch["vibrato"] = json!({"depth": 8, "delay": 0.6, "rate": 4.2});
    program(bank, conch, json!({}));

    // Two of them, one larger, neither sure of the pitch.
    shouted(
        bank,
        "brass_war_horn",
        0.4,
        json!({"tube": 3.0, "bore": 0.8, "bell": 1.3, "cup": 0.6, "lips": 0.75, "brightness": 0.7,
            "breath": 0.2, "attack": 0.2, "tongue": 0.15, "search": 1.0, "release": 0.4,
            "growl": 0.12, "voice": -12.0, "players": 2, "parts": "Two sizes", "spread": 1.0,
            "width": 0.8}),
    );
    program(
        bank,
        call(60, 68, "War Horn", "brass_war_horn", 0.45, 4),
        json!({}),
    );

    // Low brass that hits together and is held until it hurts.
    let (mut p, blow) = horn(
        "brass_braam",
        0.3,
        json!({"tube": 5.9, "bore": 1.0, "bell": 1.2, "cup": 0.1, "lips": 0.5, "brightness": 0.85,
            "pressure": 0.45, "vel_pressure": 0.5, "breath": 0.15, "attack": 0.02, "tongue": 1.0,
            "search": 0.6, "release": 0.6, "growl": 0.15, "voice": -12.0, "players": 4,
            "parts": "Octaves", "spread": 1.0, "width": 1.0}),
    );
    let swell = p.add(
        "stages",
        "Swell",
        json!({"count": 4, "sustain": 4, "level1": 1.0, "time1": 0.02, "level2": 0.35, "time2": 0.35,
            "level3": 1.0, "time3": 1.6, "level4": 0.8, "time4": 1.5}),
    );
    p.wire(&swell, &blow, PortId::ParamMod1, By::Add, 0.6);
    p.knob(knob::WHEEL, &blow, PortId::FeedbackMod, By::Add, 0.6);
    bank.patch(p);
    program(
        bank,
        call(61, 64, "Braam", "brass_braam", 0.4, 4),
        json!({}),
    );

    // Lips, and a mouth that never stands still, at the end of a hollow trunk; the wheel is
    // the voice of the player in it.
    let (mut p, blow) = horn(
        "brass_didgeridoo",
        0.2,
        json!({"tube": 2.6, "bore": 0.5, "bell": 2.2, "cup": 0.6, "lips": 0.7, "brightness": 0.85,
            "breath": 0.25, "attack": 0.05, "tongue": 0.5, "search": 0.5, "slur": 0.12,
            "release": 0.15, "growl": 0.1, "voice": 7.0, "mute": "Mouth", "closed": 0.45,
            "gain": 1.0}),
    );
    // Breathing in through the nose while the cheeks go on, twice in a bar or so.
    let mouth = p.add(
        "stages",
        "Mouth",
        json!({"mode": "Steps", "count": 8, "rate": 4.4, "glide": 0.65, "level1": 0.9, "level2": -0.7,
            "level3": 0.1, "level4": -0.9, "level5": 0.6, "level6": -0.2, "level7": 1.0, "level8": -0.8}),
    );
    p.wire(&mouth, &blow, PortId::ParamMod4, By::Add, 0.42);
    p.wire(&mouth, &blow, PortId::ParamMod1, By::Add, -0.12);
    p.knob(knob::WHEEL, &blow, PortId::FeedbackMod, By::Add, 0.8);
    bank.patch(p);
    let mut didgeridoo = call(58, 65, "Didgeridoo", "brass_didgeridoo", 0.66, 2);
    didgeridoo["mono"] = json!(true);
    didgeridoo["legato"] = json!(true);
    program(bank, didgeridoo, json!({}));

    // Eighteen metres of tube: the first echo comes back after a tenth of a second, and the
    // note grows with every one after it.
    shouted(
        bank,
        "brass_leviathan",
        0.2,
        json!({"tube": 18.0, "bore": 0.9, "bell": 3.2, "cup": 0.25, "lips": 0.55, "brightness": 0.95,
            "breath": 0.3, "attack": 0.12, "tongue": 0.5, "search": 0.5, "slur": 0.2, "release": 0.6,
            "voice": -12.0, "players": 2, "parts": "Octaves", "spread": 0.7, "width": 0.8}),
    );
    program(
        bank,
        call(58, 66, "Ship's Tuba", "brass_leviathan", 0.37, 4),
        json!({}),
    );
}
