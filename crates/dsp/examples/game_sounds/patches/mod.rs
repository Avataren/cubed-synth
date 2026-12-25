//! The sounds, a file for each group. Levels: about -14 LUFS (loudest 0.4 s) for
//! what is loud in the world, less for what is not, peaks under 0.95.

mod creatures;
mod footsteps;
mod impacts;
mod interface;
mod magic;
mod magic_arcane;
mod magic_dark;
mod magic_fire_ice;
mod magic_holy;
mod magic_items;
mod magic_storm;
mod nature;
mod signals;
mod vehicles;
mod weapons;

use cubed_dsp::game_sounds::{self, GameSound, GAME_SOUNDS};
use cubed_dsp::traits::PortId;
use serde_json::json;

use crate::patch::{bend, port, By, Node, Patch};

/// Every sound of the table with its patch as the crate ships it.
pub fn all() -> Vec<(&'static str, String)> {
    let sounds = GAME_SOUNDS.iter();
    sounds.map(|s| (s.name, build(s))).collect()
}

fn build(sound: &GameSound) -> String {
    let mut makers = MAKERS.iter().flat_map(|group| group.iter());
    let maker = makers.find(|(name, _)| *name == sound.name);
    let (_, make) = maker.unwrap_or_else(|| panic!("nothing makes {}", sound.name));
    let mut patch = Patch::new(sound.title);
    make(&mut patch);
    patch.into_json(sound.name)
}

/// One of them.
#[allow(dead_code)]
pub fn one(name: &str) -> String {
    build(game_sounds::find(name).expect("a sound of the table"))
}

type Maker = (&'static str, fn(&mut Patch));

const MAKERS: &[&[Maker]] = &[
    vehicles::SOUNDS,
    creatures::beasts::SOUNDS,
    creatures::birds::SOUNDS,
    creatures::monsters::SOUNDS,
    weapons::SOUNDS,
    impacts::SOUNDS,
    footsteps::SOUNDS,
    nature::SOUNDS,
    signals::SOUNDS,
    interface::SOUNDS,
    magic::SOUNDS,
    magic_fire_ice::SOUNDS,
    magic_storm::SOUNDS,
    magic_holy::SOUNDS,
    magic_dark::SOUNDS,
    magic_arcane::SOUNDS,
    magic_items::SOUNDS,
];

/// A machine has no velocity of its own: a softer note is a quieter one.
fn velocity_is_level(p: &mut Patch) {
    let (velocity, mixer) = (p.velocity(), p.mixer());
    p.wire(&velocity, &mixer, port::GAIN, By::Times, 1.0);
}

/// What a note as soft as can be adds to an input: a soft one is duller.
fn softer(p: &mut Patch, to: &Node, input: PortId, amount: f32) {
    let velocity = p.velocity();
    p.connect(
        (&velocity, port::OUT),
        (to, input),
        By::Add,
        amount,
        bend::INVERT,
    );
}

/// The air between the sound and the ear, over macro `index`: at 1 the highs above
/// `far_hz` are gone and `quieter` of the level (0 to 1) with them.
fn distance(p: &mut Patch, index: usize, from: &[(&Node, f32)], far_hz: f64, quieter: f32) -> Node {
    let octaves = (20_480.0 / far_hz).log2() as f32;
    let left = 1.0 - quieter;
    let air = p.add(
        "zdf_filter",
        "Air",
        json!({"model": "Clean 12 dB", "cutoff": far_hz, "gain": left}),
    );
    // A tenth of the cutoff's range is an octave, half of the gain's is 1.
    p.turn_bent(
        index,
        &air,
        port::CUTOFF,
        By::Add,
        0.1 * octaves,
        bend::INVERT,
    );
    p.turn_bent(
        index,
        &air,
        port::GAIN,
        By::Add,
        0.5 * quieter,
        bend::INVERT,
    );
    for (node, amount) in from {
        p.pair(node, &air, *amount);
    }
    softer(p, &air, port::CUTOFF, -0.35);
    p.out(&air, 1.0);
    air
}

/// Rounds off the first millisecond of a hard blow, which is all peak and no
/// loudness, and to the voice's output. The harder it is struck, the more.
fn rounded(p: &mut Patch, from: &[(&Node, f32)], drive: f64, amount: f32) -> Node {
    let soft = p.add("shaper", "Contact", json!({"drive": drive}));
    for (node, amount) in from {
        p.pair(node, &soft, *amount);
    }
    p.out(&soft, amount);
    soft
}

/// A macro called "size": from `semitones` up at 0 down to the note's pitch at 1.
fn size(p: &mut Patch, index: usize, semitones: f32) {
    let pitch = p.pitch();
    p.turn_bent(
        index,
        &pitch,
        port::DETUNE,
        By::Add,
        semitones,
        bend::INVERT,
    );
    p.start(index, 0.5);
}

/// A value of the note's own, -1 to 1, so that no two are alike.
fn luck(p: &mut Patch) -> Node {
    p.add(
        "performance",
        "Luck",
        json!({"depth": 0, "drift_amount": 0}),
    )
}
