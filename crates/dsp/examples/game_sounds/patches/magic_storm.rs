//! Storm, water, earth and what grows.

use cubed_dsp::PortId;
use serde_json::{json, Value};

use super::{luck, softer, velocity_is_level, Maker};
use crate::patch::{bend, port, By, Node, Patch};

pub const SOUNDS: &[Maker] = &[
    ("lightning_strike", lightning_strike),
    ("chain_lightning", chain_lightning),
    ("wind_blast", wind_blast),
    ("stone_spikes", stone_spikes),
    ("water_surge", water_surge),
    ("poison_cloud", poison_cloud),
    ("vines", vines),
];

/// How long it plays on after its note, at most: noise by itself never ends.
fn lasts(p: &mut Patch, seconds: f64) {
    p.amp(json!({
        "attack": 0, "decay": 0, "sustain": 1, "release": seconds, "releaseCurve": 6,
        "shape": "Exponential",
    }));
}

/// Both sides of a sound to another, more to one of them (-1 to 1).
fn aside(p: &mut Patch, from: &Node, to: &Node, amount: f32, place: f32) {
    for (output, input, side) in [(port::OUT, port::IN, -1.0), (port::OUT2, port::IN2, 1.0)] {
        let level = amount * (1.0 + side * place).min(1.0);
        link(p, (from, output), (to, input), level);
    }
}

/// Said shorter.
trait Short {
    /// `Patch::add` with the kind of node and its name among the settings.
    fn node(&mut self, settings: Value) -> Node;
    /// Levels it goes through by itself: "goes" has a [level, seconds, curve] for each.
    fn course(&mut self, settings: Value) -> Node;
}

impl Short for Patch {
    fn node(&mut self, mut settings: Value) -> Node {
        let map = settings.as_object_mut().expect("settings");
        let mut take = |key| map.remove(key).unwrap_or(json!(""));
        let (kind, name) = (take("node"), take("name"));
        let text = |value: &Value| value.as_str().unwrap_or("").to_string();
        self.add(&text(&kind), &text(&name), settings)
    }

    fn course(&mut self, settings: Value) -> Node {
        let goes = settings["goes"].as_array().expect("where it goes");
        let mut stages = json!({"node": "stages", "name": settings["name"], "sustain": 0});
        stages["count"] = json!(goes.len());
        for (i, stage) in goes.iter().enumerate() {
            for (k, what) in ["level", "time", "curve"].iter().enumerate() {
                stages[format!("{what}{}", i + 1)] = stage[k].clone();
            }
        }
        self.node(stages)
    }
}

fn white(p: &mut Patch) -> Node {
    p.node(json!({
        "node": "noise", "name": "Noise", "noiseType": "White", "is_enabled": true, "gain": 1,
        "quality": "Clean"
    }))
}

/// Any output to any input, added.
fn link(p: &mut Patch, from: (&Node, PortId), to: (&Node, PortId), amount: f32) {
    p.connect(from, to, By::Add, amount, bend::NONE);
}

/// Two signals made one.
fn both(p: &mut Patch, name: &str, a: (&Node, PortId), b: (&Node, PortId), how: Value) -> Node {
    let node = p.add("combine", name, how);
    link(p, a, (&node, port::IN), 1.0);
    link(p, b, (&node, port::IN2), 1.0);
    node
}

/// Noise through a filter that `level` opens by `octaves`, and shuts to nothing.
fn gust(p: &mut Patch, (noise, level): (&Node, &Node), filter: &Node, octaves: f32) {
    p.pair(noise, filter, 1.0);
    p.wire(level, filter, port::CUTOFF, By::Add, 0.1 * octaves);
    p.wire(level, filter, port::GAIN, By::Times, 1.0);
}

/// A low push of air: a sine that `level` opens and lifts by `semitones`.
fn push(p: &mut Patch, level: &Node, semitones: f32, down: i32) -> Node {
    let node = p.node(json!({
        "node": "va_oscillator", "name": "Push", "saw": 0, "triangle": 1, "drift": 0,
        "velocity": 0, "phase_reset": true, "detune_oct": -2, "detune_semi": down
    }));
    p.wire(level, &node, port::DETUNE, By::Add, semitones);
    p.wire(level, &node, port::GAIN, By::Times, 1.0);
    node
}

fn lightning_strike(p: &mut Patch) {
    p.level(1.1);
    p.voices(2);
    velocity_is_level(p);
    lasts(p, 2.2);
    // It feels its way down, stops for a moment, and strikes: three times down the
    // same path, too fast to count.
    let leader = p.course(json!({
        "name": "Leader", "goes": [[0.35, 0.004, 0], [1, 0.16, -2], [0, 0.015, 3]]
    }));
    let bolt = p.course(json!({
        "name": "Bolt",
        "goes": [[0, 0.18, 0], [1, 0.0008, 0], [0.35, 0.03, 4], [0.7, 0.001, 0], [0.2, 0.06, 4],
            [0.5, 0.001, 0], [0, 0.4, 6]]
    }));
    let after = p.course(json!({
        "name": "After", "goes": [[0, 0.18, 0], [1, 0.002, 0], [0.5, 0.4, 2], [0, 1.6, 2]]
    }));
    let fall = p.course(json!({"name": "Fall", "goes": [[1, 0.0005, 0], [0, 0.18, -1]]}));
    // How it jumps about, and a time of its own for every bolt.
    let flicker = p.node(json!({
        "node": "performance", "name": "Flicker", "shape": "Random steps", "rate": 20, "delay": 0,
        "fade": 0, "human": 1
    }));
    for node in [&leader, &bolt, &after, &fall] {
        link(p, (&flicker, port::OUT2), (node, port::M1), 0.03);
    }
    let noise = white(p);
    let (l, b, a) = (
        (&leader, port::OUT),
        (&bolt, port::OUT),
        (&after, port::OUT),
    );
    // It tears the air, and what is left of it runs about on the ground.
    let sparks = p.node(json!({
        "node": "particles", "name": "Sparks", "mode": "Burst", "density": 160, "cluster": 0.7,
        "pitch": 5000, "spread": 2.5, "ring": 0.9, "tone": 0.1, "range": 0.25, "time": 2.2,
        "width": 0.9
    }));
    p.wire(&leader, &sparks, port::M1, By::Add, 0.32);
    p.wire(&fall, &sparks, port::M2, By::Add, -0.12);
    let how = json!({"op": "Add", "a_amount": 0.55, "b_amount": 0.16});
    let left = both(p, "What is left", l, a, how);
    p.wire(&left, &sparks, port::GAIN, By::Times, 1.0);
    p.out(&sparks, 0.65);
    // The current: a buzz that comes down out of the sky, broken by noise.
    let buzz = p.node(json!({
        "node": "va_oscillator", "name": "Current", "saw": 1, "pulse": 0.7, "pulse_width": 0.1,
        "drift": 1, "velocity": 0, "fm": 0.3, "detune_oct": -1
    }));
    p.wire(&noise, &buzz, port::IN, By::Add, 1.0);
    p.wire(&fall, &buzz, port::DETUNE, By::Add, 34.0);
    p.wire(&flicker, &buzz, port::DETUNE, By::Add, 10.0);
    let how = json!({"op": "Add", "a_amount": 0.3, "b_amount": 0.8});
    let current = both(p, "Current", l, b, how);
    p.wire(&current, &buzz, port::GAIN, By::Times, 1.0);
    // The crack, too loud for whatever hears it.
    let crack = p.node(json!({
        "node": "zdf_filter", "name": "Crack", "model": "Clean 24 dB", "cutoff": 700,
        "resonance": 0.3, "drive": 0.4, "gain": 1.5
    }));
    gust(p, (&noise, &bolt), &crack, 4.5);
    softer(p, &crack, port::CUTOFF, -0.2);
    let boom = push(p, &bolt, 22.0, -5);
    let hard = p.node(json!({
        "node": "shaper", "name": "Overload", "shape": "Soft", "drive": 0.42, "bias": 0.1,
        "gain": 0.55
    }));
    for (node, amount) in [(&crack, 2.2), (&boom, 0.5), (&buzz, 0.5)] {
        p.pair(node, &hard, amount);
    }
    p.out(&hard, 1.2);
    let thunder = p.node(json!({
        "node": "blast", "name": "Thunder", "blast": 0, "body": 1, "bright": 5000, "fall": 0.25,
        "decay": 0.85, "boil": 1, "rumble": 1, "rumble_hz": 55, "roll": 0.8, "echoes": 0.9,
        "distance": 0.1, "drive": 0.2, "width": 1, "size": 0.25,
        "gain": 0.7
    }));
    p.wire(&after, &thunder, port::GAIN, By::Times, 1.0);
    p.pair(&thunder, &hard, 0.6);
    // A mightier one is louder, lower and rolls longer.
    p.turn(0, &hard, port::GAIN, By::Add, 0.17);
    p.turn(0, &thunder, port::GAIN, By::Add, 0.2);
    p.turn(0, &thunder, port::M1, By::Add, 0.12);
    let pitch = p.pitch();
    p.turn_bent(0, &pitch, port::DETUNE, By::Add, 9.0, bend::INVERT);
    p.start(0, 0.5);
    p.turn(1, &left, port::M2, By::Add, 0.2);
    p.turn(1, &sparks, port::M1, By::Add, 0.16);
    p.start(1, 0.4);
    p.node(json!({
        "node": "space", "style": "Vast", "decay": 1.6, "high_decay": 0.35, "predelay": 25,
        "shimmer": 0.45, "mix": 0.18
    }));
}

fn chain_lightning(p: &mut Patch) {
    p.level(0.8);
    p.voices(2);
    velocity_is_level(p);
    lasts(p, 2.5);
    // Each step is a jump, its level the place it goes to.
    let jumps = p.node(json!({
        "node": "stages", "name": "Jumps", "mode": "Steps", "count": 6, "order": "Random",
        "rate": 4.4, "glide": 0.02, "on_release": "Play on", "level1": -1, "level2": -0.6,
        "level3": -0.2, "level4": 0.25, "level5": 0.6, "level6": 1
    }));
    let hurry = p.node(json!({
        "node": "performance", "name": "Hurry", "shape": "Random steps", "rate": 5.5, "delay": 0,
        "fade": 0, "human": 1
    }));
    p.wire(&hurry, &jumps, port::M2, By::Add, 0.17);
    let mixer = p.mixer();
    p.wire(&jumps, &mixer, port::M1, By::Add, 0.36);
    // What the chain has spent when it jumps.
    let spent = p.node(json!({
        "node": "stages", "name": "Spent", "count": 3, "sustain": 0, "on_release": "Play on",
        "level1": 0, "time1": 0.0005, "level2": 0.55, "time2": 0.5, "curve2": 0, "level3": 1,
        "time3": 0.05, "curve3": 0
    }));
    let pulse = p.add("combine", "Pulse", json!({"rise": 0.001}));
    link(p, (&jumps, port::OUT2), (&pulse, port::IN), 1.0);
    let at = (&pulse, port::OUT);
    let held = json!({"op": "Sample and hold"});
    let gone = both(p, "Gone", (&spent, port::OUT), at, held.clone());
    let force = p.add("combine", "Force", json!({"offset": 1, "low": 0}));
    p.wire(&gone, &force, port::IN, By::Add, -1.0);
    let settings = json!({"b_amount": 1.6, "fall": 0.055});
    let zap = both(p, "Zap", (&force, port::OUT), at, settings);
    let noise = white(p);
    let any = both(p, "Any", (&noise, port::OUT), at, held);
    let pitch = p.pitch();
    p.wire(&gone, &pitch, port::DETUNE, By::Add, -14.0);
    p.wire(&any, &pitch, port::DETUNE, By::Add, 4.0);
    // The arc goes out and strikes again two hundred times a second.
    let mains = p.node(json!({
        "node": "va_oscillator", "name": "Mains", "saw": 0, "pulse": 1, "pulse_width": 0.09,
        "drift": 1, "velocity": 0, "fm": 0.12, "detune_semi": -2, "gain": 1
    }));
    p.wire(&noise, &mains, port::IN, By::Add, 1.0);
    p.wire(&zap, &mains, port::DETUNE, By::Add, 9.0);
    let arcs = p.add("ring_mod", "Arcs", json!({"mode": "Ring", "gain": 2}));
    p.wire(&noise, &arcs, port::IN, By::Add, 1.0);
    p.wire(&mains, &arcs, port::IN2, By::Add, 1.0);
    let bright = p.node(json!({
        "node": "zdf_filter", "name": "Bright", "model": "Clean 12 dB", "mode": "Band",
        "cutoff": 2600, "resonance": 0.05
    }));
    p.wire(&arcs, &bright, port::IN, By::Add, 1.0);
    p.wire(&arcs, &bright, port::IN2, By::Add, 1.0);
    p.wire(&mains, &bright, port::IN, By::Add, 0.25);
    p.wire(&mains, &bright, port::IN2, By::Add, 0.25);
    p.wire(&zap, &bright, port::CUTOFF, By::Add, 0.16);
    softer(p, &bright, port::CUTOFF, -0.2);
    p.wire(&gone, &bright, port::CUTOFF, By::Add, -0.12);
    p.wire(&zap, &bright, port::GAIN, By::Times, 1.0);
    let thump = push(p, &zap, 13.0, -6);
    let hard = p.add(
        "shaper",
        "Overload",
        json!({"shape": "Soft", "drive": 0.4, "gain": 0.6}),
    );
    p.pair(&bright, &hard, 1.8);
    p.pair(&thump, &hard, 0.6);
    p.out(&hard, 1.2);
    let sparks = p.node(json!({
        "node": "particles", "name": "Sparks", "mode": "Burst", "density": 120, "cluster": 0.85,
        "pitch": 4600, "spread": 2.5, "ring": 1, "tone": 0.15, "range": 0.6, "time": 1.7,
        "width": 0.5, "gain": 0.6
    }));
    p.connect(
        (&force, port::OUT),
        (&sparks, port::GAIN),
        By::Times,
        1.0,
        bend::SQUARE,
    );
    p.wire(&zap, &sparks, port::M1, By::Add, 0.25);
    p.out(&sparks, 0.8);
    p.turn(0, &spent, port::M1, By::Add, 0.15);
    p.start(0, 0.3);
    p.turn(1, &thump, port::GAIN, By::Add, 0.5);
    p.turn(1, &hard, port::GAIN, By::Add, 0.4);
    p.turn(1, &bright, port::CUTOFF, By::Add, 0.1);
    p.start(1, 0.5);
    p.node(json!({
        "node": "space", "style": "Hall", "decay": 1.3, "mix": 0.16
    }));
}

fn wind_blast(p: &mut Patch) {
    p.level(0.66);
    p.voices(2);
    velocity_is_level(p);
    lasts(p, 4.5);
    let noise = white(p);
    let suck = p.course(json!({
        "name": "Suck",
        "goes": [[1, 0.42, -1.5], [0, 0.025, 2]]
    }));
    let gone = p.course(json!({
        "name": "Gone",
        "goes": [[0, 0.46, 0], [1, 0.008, 0], [0.4, 0.16, 2], [0, 0.9, 3]]
    }));
    let tail = p.course(json!({
        "name": "Tail",
        "goes": [[0, 0.46, 0], [0.9, 0.25, 1], [0.55, 0.6, 0], [0, 2.2, 2]]
    }));
    // Drawn in from both sides, higher and higher.
    let inward = p.node(json!({
        "node": "rotor", "name": "Suck", "speed": 0.1, "load": 1, "tone": 0, "jet": 1,
        "jet_hz": 3200, "whistle": 0.15, "boil": 0.7, "inertia": 0, "stop": 5, "width": 1
    }));
    p.wire(&suck, &inward, port::M1, By::Add, 0.6);
    p.wire(&suck, &inward, port::GAIN, By::Times, 1.0);
    p.out(&inward, 1.2);
    // The wall itself, which flutters as it goes by.
    let flutter = p.node(json!({
        "node": "performance", "name": "Flutter", "shape": "Random curve", "rate": 13, "delay": 0,
        "fade": 0, "human": 1
    }));
    let wall = p.node(json!({
        "node": "zdf_filter", "name": "Wall", "model": "Clean 24 dB", "cutoff": 90, "resonance": 0.15, "drive": 0.3, "gain": 0.4
    }));
    gust(p, (&noise, &gone), &wall, 5.0);
    softer(p, &wall, port::CUTOFF, -0.15);
    p.wire(&flutter, &wall, port::GAIN, By::Swing, 0.35);
    p.wire(&flutter, &wall, port::CUTOFF, By::Add, 0.05);
    let deep = push(p, &gone, 17.0, -9);
    let weight = p.add("shaper", "Weight", json!({"shape": "Soft", "drive": 0.15}));
    p.pair(&wall, &weight, 1.8);
    p.pair(&deep, &weight, 0.65);
    p.out(&weight, 1.5);
    let rush = p.node(json!({
        "node": "rotor", "name": "Rush", "speed": 0, "load": 1, "tone": 0, "jet": 1,
        "jet_hz": 2400, "whistle": 0.35, "boil": 0.9, "inertia": 0.05, "stop": 5, "width": 1, "gain": 0.8
    }));
    p.wire(&tail, &rush, port::M1, By::Add, 0.5);
    p.wire(&flutter, &rush, port::M1, By::Add, 0.07);
    p.wire(&tail, &rush, port::GAIN, By::Times, 1.0);
    p.out(&rush, 0.8);
    let howl = p.node(json!({
        "node": "nature", "name": "Howl", "model": "Wind", "amount": 0.15, "detail": 0.8,
        "character": 0.6, "width": 1
    }));
    p.wire(&tail, &howl, port::M1, By::Add, 0.6);
    p.wire(&tail, &howl, port::GAIN, By::Times, 1.0);
    p.turn(0, &howl, port::M1, By::Add, 0.3);
    p.out(&howl, 0.65);
    let leaves = p.node(json!({
        "node": "particles", "name": "Leaves", "mode": "Burst", "density": 420, "cluster": 0.8,
        "pitch": 3600, "spread": 2.2, "ring": 3.5, "tone": 0.08, "range": 0.5, "delay": 0.45,
        "build": 0.4, "time": 2.8, "width": 1, "gain": 0.04
    }));
    p.wire(&tail, &leaves, port::GAIN, By::Times, 1.0);
    p.turn(1, &leaves, port::GAIN, By::Add, 0.25);
    p.start(1, 0.5);
    p.out(&leaves, 2.1);
    p.turn(0, &deep, port::GAIN, By::Add, 0.6);
    p.turn(0, &wall, port::GAIN, By::Add, 0.3);
    p.turn(0, &rush, port::M1, By::Add, 0.25);
    p.turn(0, &rush, port::GAIN, By::Add, 0.3);
    p.turn(0, &wall, port::CUTOFF, By::Add, 0.1);
    p.start(0, 0.5);
}

fn stone_spikes(p: &mut Patch) {
    p.level(0.46);
    p.voices(2);
    velocity_is_level(p);
    lasts(p, 4.0);
    let noise = white(p);
    // It grinds, then they come: each stage is as strong as the one before it says.
    let row = p.course(json!({
        "name": "Row",
        "goes": [[0.65, 0.34, -1], [0.85, 0.15, 0], [0.6, 0.11, 0], [0.9, 0.18, 0], [0.7, 0.09, 0],
        [1, 0.16, 0], [0, 0.2, 2]]
    }));
    let luck = luck(p);
    link(p, (&luck, port::OUT2), (&row, port::M1), 0.02);
    let hits = both(p, "Hits", (&row, port::OUT), (&row, port::OUT2), json!({}));
    let burst = p.node(json!({
        "node": "combine", "name": "Burst", "b_amount": 1.5, "rise": 0.001, "fall": 0.065
    }));
    p.wire(&hits, &burst, port::IN, By::Add, 1.0);
    let held = json!({"op": "Sample and hold"});
    let any = both(p, "Any", (&noise, port::OUT), (&row, port::OUT2), held);
    // Rock on rock: it gives, holds, gives.
    let grind = p.node(json!({
        "node": "particles", "name": "Grind", "mode": "Burst", "density": 420, "cluster": 0.6,
        "pitch": 260, "spread": 3, "ring": 7, "tone": 0.25, "range": 0.4, "time": 2.5,
        "width": 0.6
    }));
    p.wire(&row, &grind, port::M2, By::Add, 0.06);
    p.wire(&burst, &grind, port::M2, By::Add, 0.2);
    p.wire(&burst, &grind, port::M1, By::Add, 0.2);
    p.wire(&row, &grind, port::GAIN, By::Times, 1.0);
    p.out(&grind, 1.5);
    let crunch = p.node(json!({
        "node": "zdf_filter", "name": "Crunch", "model": "Clean 24 dB", "cutoff": 130, "drive": 0.3, "gain": 1.5
    }));
    gust(p, (&noise, &burst), &crunch, 5.0);
    let thump = push(p, &burst, 16.0, -7);
    let hard = p.add("shaper", "Break", json!({"shape": "Hard", "drive": 0.5}));
    p.pair(&crunch, &hard, 2.0);
    p.pair(&thump, &hard, 0.7);
    p.out(&hard, 0.8);
    let chip = p.node(json!({
        "node": "combine", "name": "Chip", "b_amount": 1.5, "rise": 0.0006, "fall": 0.002
    }));
    p.wire(&hits, &chip, port::IN, By::Add, 1.0);
    let blow = p.add("ring_mod", "Blow", json!({"mode": "Ring"}));
    p.wire(&noise, &blow, port::IN, By::Add, 1.0);
    p.wire(&chip, &blow, port::IN2, By::Add, 1.0);
    for (name, model, semi, level) in [("Spike", "Plate", -5, 2.0), ("Edge", "Bar", 10, 1.4)] {
        let stone = p.node(json!({
            "node": "modal", "name": name, "model": model, "material": "Stone", "strike": 0,
            "input": 2, "decay": 0.6, "brightness": 0.6, "detune_semi": semi
        }));
        p.wire(&blow, &stone, port::IN, By::Add, 1.0);
        p.wire(&any, &stone, port::DETUNE, By::Add, 5.0);
        p.turn_bent(0, &stone, port::DETUNE, By::Add, 12.0, bend::INVERT);
        p.out(&stone, level);
    }
    p.start(0, 0.5);
    p.turn(0, &thump, port::GAIN, By::Add, 0.5);
    p.turn_bent(0, &crunch, port::CUTOFF, By::Add, 0.1, bend::INVERT);
    p.turn_bent(0, &grind, port::M2, By::Add, 0.12, bend::INVERT);
    for (name, settings) in [
        (
            "Rubble",
            json!({
                "density": 45, "pitch": 800, "spread": 2.2, "ring": 8, "tone": 0.6,
                "range": 0.35, "bounce": 0.6, "delay": 0.55, "build": 0.6, "time": 1.8,
            }),
        ),
        (
            "Gravel",
            json!({
                "density": 320, "cluster": 0.5, "pitch": 2700, "spread": 2.5, "ring": 2.5,
                "tone": 0.3, "range": 0.4, "bounce": 0.3, "delay": 0.5, "build": 0.6,
                "time": 2.0,
            }),
        ),
    ] {
        let fall = p.node(json!({
            "node": "particles", "name": name, "mode": "Burst", "width": 0.9, "gain": 0.08
        }));
        p.set(&fall, settings);
        p.turn(1, &fall, port::GAIN, By::Add, 0.32);
        p.turn(1, &fall, port::M1, By::Add, 0.1);
        p.out(&fall, 1.9);
    }
    p.start(1, 0.4);
}

fn water_surge(p: &mut Patch) {
    p.level(0.265);
    p.voices(2);
    velocity_is_level(p);
    lasts(p, 4.0);
    let noise = white(p);
    let rise = p.course(json!({
        "name": "Rise",
        "goes": [[0.3, 0.45, -2], [1, 0.1, -1], [0.25, 0.3, 1], [0, 1.2, 3]]
    }));
    let run = p.course(json!({
        "name": "Run",
        "goes": [[0.5, 0.4, -2], [0.4, 0.3, 0], [1, 0.5, 0], [0, 2.3, 0]]
    }));
    let sea = p.node(json!({
        "node": "nature", "name": "Wave", "model": "Sea", "amount": 0.8, "detail": 0.9,
        "character": 0, "width": 1
    }));
    p.wire(&rise, &sea, port::GAIN, By::Times, 1.0);
    p.out(&sea, 1.6);
    // The body of water comes down: the low first.
    let crash = p.course(json!({
        "name": "Crash",
        "goes": [[0.15, 0.45, -3], [1, 0.11, -2], [0.5, 0.25, 0.5], [0, 0.8, 2]]
    }));
    let mass = p.node(json!({
        "node": "zdf_filter", "name": "Mass", "model": "Clean 24 dB", "cutoff": 110, "resonance": 0.1, "gain": 0.65
    }));
    gust(p, (&noise, &crash), &mass, 5.0);
    softer(p, &mass, port::CUTOFF, -0.12);
    p.out(&mass, 4.5);
    let deep = push(p, &crash, 12.0, -8);
    p.out(&deep, 0.6);
    let brook = p.node(json!({
        "node": "nature", "name": "Bubbles", "model": "Brook", "amount": 0.2, "detail": 1,
        "character": 0.2, "width": 1
    }));
    p.wire(&run, &brook, port::M1, By::Add, 0.8);
    p.wire(&crash, &brook, port::M3, By::Add, 0.6);
    p.wire(&run, &brook, port::GAIN, By::Times, 1.0);
    p.out(&brook, 1.4);
    let gulps = p.node(json!({
        "node": "particles", "name": "Gulps", "mode": "Burst", "density": 70, "cluster": 0.6,
        "pitch": 240, "spread": 2.2, "ring": 24, "tone": 0.95, "glide": 0.3, "range": 0.6,
        "delay": 0.5, "build": 0.2, "time": 1.5, "width": 0.8
    }));
    p.out(&gulps, 1.8);
    let spray = p.node(json!({
        "node": "particles", "name": "Spray", "mode": "Burst", "density": 2000, "cluster": 0.4,
        "pitch": 4200, "spread": 2.2, "ring": 1.5, "tone": 0.5, "range": 0.3,
        "delay": 0.48, "build": 0.4, "time": 1.5, "width": 1, "gain": 0.05
    }));
    p.out(&spray, 3.4);
    p.turn(0, &deep, port::GAIN, By::Add, 0.5);
    p.turn(0, &brook, port::M3, By::Add, 0.6);
    p.turn(0, &mass, port::GAIN, By::Add, 0.1);
    p.turn_bent(0, &mass, port::CUTOFF, By::Add, 0.07, bend::INVERT);
    p.turn_bent(0, &gulps, port::M2, By::Add, 0.1, bend::INVERT);
    // A larger one takes longer.
    for goes in [&rise, &run, &crash] {
        p.turn(0, goes, port::M1, By::Add, 0.05);
    }
    p.start(0, 0.5);
    p.turn(1, &spray, port::GAIN, By::Add, 0.35);
    p.turn(1, &spray, port::M1, By::Add, 0.08);
    p.start(1, 0.4);
}

fn poison_cloud(p: &mut Patch) {
    p.level(0.62);
    p.voices(1);
    velocity_is_level(p);
    p.amp(json!({"attack": 0.35, "decay": 0, "sustain": 1, "release": 1.2}));
    let swell = p.node(json!({
        "node": "performance", "name": "Swell", "shape": "Random curve", "rate": 0.4, "delay": 0,
        "fade": 0, "human": 1, "drift_rate": 0.9
    }));
    // Slime that boils: many of a size, and now and then a big one.
    let bubbles = p.node(json!({
        "node": "particles", "name": "Bubbles", "density": 30, "cluster": 0.7, "pitch": 380,
        "spread": 2.2, "ring": 30, "tone": 0.94, "glide": 0.25, "range": 0.6, "width": 0.9
    }));
    p.wire(&swell, &bubbles, port::M1, By::Add, 0.12);
    p.out(&bubbles, 0.7);
    let gulps = p.node(json!({
        "node": "particles", "name": "Gulps", "density": 2.2, "cluster": 0.6, "pitch": 140,
        "spread": 1, "ring": 80, "tone": 0.85, "glide": 0.5, "range": 0.3, "width": 0.3
    }));
    let noise = white(p);
    let breath = p.node(json!({
        "node": "zdf_filter", "name": "Breath", "model": "Clean 12 dB", "mode": "Band",
        "cutoff": 700, "resonance": 0.1, "gain": 0.35
    }));
    p.pair(&noise, &breath, 0.5);
    p.connect(
        (&swell, port::OUT4),
        (&breath, port::GAIN),
        By::Swing,
        0.9,
        bend::NONE,
    );
    let throat = p.node(json!({
        "node": "formant", "name": "Throat", "model": "Vowel", "vowel": 3, "shift": -4,
        "resonance": 1.6, "width": 1
    }));
    p.pair(&gulps, &throat, 1.0);
    p.pair(&breath, &throat, 0.9);
    link(p, (&swell, port::OUT4), (&throat, port::M1), 0.25);
    p.out(&throat, 0.8);
    // It eats: a fizz of small ones, and a hiss that comes and goes.
    let fizz = p.node(json!({
        "node": "particles", "name": "Fizz", "density": 260, "cluster": 0.9, "pitch": 5200,
        "spread": 2, "ring": 0.8, "tone": 0.25, "range": 0.7, "wash": 0.5, "width": 1,
        "gain": 0.12
    }));
    p.wire(&swell, &fizz, port::M2, By::Add, 0.06);
    p.wire(&swell, &fizz, port::GAIN, By::Swing, 0.7);
    p.out(&fizz, 0.55);
    // Two notes that make one ill.
    let sick = p.node(json!({
        "node": "harmonic", "name": "Sick", "mode": "Spectrum", "partials": 9, "tilt": 9,
        "stretch": -0.5, "shimmer": 1, "shimmer_rate": 0.7, "gated": false, "width": 1,
        "detune_semi": -7, "gain": 0.02
    }));
    link(p, (&swell, port::OUT4), (&sick, port::DETUNE), 5.0);
    p.wire(&swell, &sick, port::GAIN, By::Swing, 0.8);
    p.out(&sick, 0.4);
    p.turn(0, &bubbles, port::M1, By::Add, 0.25);
    p.turn(0, &gulps, port::M1, By::Add, 0.2);
    p.start(0, 0.4);
    p.turn(1, &fizz, port::GAIN, By::Add, 0.2);
    p.turn(1, &fizz, port::M1, By::Add, 0.2);
    p.start(1, 0.4);
    p.turn(2, &sick, port::GAIN, By::Add, 0.4);
    p.turn(2, &breath, port::GAIN, By::Add, 0.6);
    p.start(2, 0.3);
    p.node(json!({
        "node": "space", "style": "Chamber", "decay": 1.4, "mix": 0.15
    }));
}

fn vines(p: &mut Patch) {
    p.level(0.74);
    p.voices(2);
    velocity_is_level(p);
    lasts(p, 3.5);
    // Three pulls, the last the hardest.
    let root = p.course(json!({
        "name": "Root pulls",
        "goes": [[0.6, 0.38, -1], [0, 0.1, 2], [0, 0.48, 0], [0.5, 0.05, 0], [1, 0.42, -3],
            [0, 0.012, 0]]
    }));
    let stem = p.course(json!({
        "name": "Stem pulls",
        "goes": [[0, 0.26, 0], [0.4, 0.05, 0], [0.8, 0.5, 0], [0, 0.08, 2], [0, 0.17, 0],
            [1, 0.35, -2], [0, 0.03, 0]]
    }));
    let luck = luck(p);
    for pull in [&root, &stem] {
        link(p, (&luck, port::OUT2), (pull, port::M1), 0.02);
    }
    // Wood that sticks and slips: a click at a time, faster as it is pulled, and
    // never two at the same distance.
    let slips = p.node(json!({
        "node": "noise", "name": "Slips", "noiseType": "Brownian", "is_enabled": true, "gain": 1,
        "quality": "Clean"
    }));
    let tight = p.add("shaper", "Tight", json!({"shape": "Soft", "drive": 0.4}));
    p.out(&tight, 1.5);
    for (pull, side, semi, place) in [(&root, port::OUT, -9, -0.4), (&stem, port::OUT2, 5, 0.4)] {
        let clicks = p.node(json!({
            "node": "va_oscillator", "name": "Slip", "saw": 0, "pulse": 1, "pulse_width": 0.04,
            "drift": 1, "velocity": 0, "detune_oct": -4, "gain": 1
        }));
        p.wire(pull, &clicks, port::DETUNE, By::Add, 34.0);
        link(p, (&slips, side), (&clicks, port::DETUNE), 14.0);
        p.wire(pull, &clicks, port::GAIN, By::Times, 1.0);
        let wood = p.node(json!({
            "node": "modal", "name": "Wood", "model": "Plate", "material": "Wood", "strike": 0,
            "input": 1, "decay": 0.1, "damping": 0.8, "position": 0.8, "brightness": 0.8,
            "detune_oct": -1, "detune_semi": semi, "gain": 0.7
        }));
        p.wire(&clicks, &wood, port::IN, By::Add, 0.7);
        p.wire(pull, &wood, port::DETUNE, By::Add, 7.0);
        p.turn_bent(0, &wood, port::GAIN, By::Add, 0.4, bend::INVERT);
        aside(p, &wood, &tight, 1.4, place);
    }
    // From tendrils to the roots of a tree.
    let pitch = p.pitch();
    p.turn_bent(0, &pitch, port::DETUNE, By::Add, 14.0, bend::INVERT);
    p.start(0, 0.5);
    // Where a pull ends it has hold of something.
    let holds = both(
        p,
        "Holds",
        (&root, port::OUT),
        (&root, port::OUT2),
        json!({}),
    );
    let grip = p.node(json!({
        "node": "modal", "name": "Grip", "model": "Bar", "material": "Wood", "strike": 0,
        "input": 2, "decay": 0.3, "detune_oct": -2, "detune_semi": -2, "gain": 0.3
    }));
    p.turn(0, &grip, port::GAIN, By::Add, 0.2);
    p.wire(&holds, &grip, port::IN, By::Add, 1.0);
    p.out(&grip, 1.4);
    let moves = p.add("combine", "Moves", json!({"op": "Higher of", "fall": 0.12}));
    link(p, (&root, port::OUT), (&moves, port::IN), 1.0);
    link(p, (&stem, port::OUT), (&moves, port::IN2), 1.0);
    let leaves = p.node(json!({
        "node": "particles", "name": "Leaves", "mode": "Burst", "density": 1500, "cluster": 0.85,
        "pitch": 4600, "spread": 2, "ring": 2.5, "tone": 0.06, "range": 0.45, "time": 2.4,
        "width": 1, "gain": 0.05
    }));
    p.wire(&moves, &leaves, port::GAIN, By::Times, 1.0);
    p.turn(1, &leaves, port::GAIN, By::Add, 0.2);
    p.start(1, 0.5);
    p.out(&leaves, 3.2);
    // First the soil gives, then fibres do.
    let earth = p.node(json!({
        "node": "particles", "name": "Earth", "mode": "Burst", "density": 160, "cluster": 0.7,
        "pitch": 400, "spread": 2.5, "ring": 6, "tone": 0.25, "range": 0.5, "time": 2.4,
        "width": 0.7, "gain": 0.8
    }));
    p.wire(&stem, &earth, port::M2, By::Add, 0.2);
    p.wire(&moves, &earth, port::M1, By::Add, 0.1);
    p.turn_bent(0, &earth, port::M2, By::Add, 0.15, bend::INVERT);
    p.wire(&moves, &earth, port::GAIN, By::Times, 1.0);
    p.out(&earth, 1.0);
}
