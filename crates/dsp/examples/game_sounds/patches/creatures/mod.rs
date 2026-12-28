//! Beasts, birds and what else has a voice: each is a `throat` with a call of its own.
//! Size is the length of the throat and, by less, the pitch.

pub mod beasts;
pub mod birds;
pub mod monsters;

use cubed_dsp::traits::PortId;
use serde_json::{json, Value};

use crate::patch::{bend, port, By, Node, Patch};

/// The part of the size's range that is an octave.
const OCTAVE: f32 = 0.1066;

fn throat(p: &mut Patch, name: &str, settings: Value) -> Node {
    p.add("throat", name, settings)
}

/// Voices, with a level for each side, on their way out of a big animal: `bite` is how much of
/// what is over 900 Hz comes in once more, for a mouth's first tone is so strong that a roar
/// without it comes out of a box, and `dull` Hz is where flesh and fur end it. At an `amount` of
/// 0 it is not heard until it is wired on. (Nothing here is pressed against a limit: a roar
/// that is clipped at every stroke has a crackle in it that never stops.)
fn flesh(p: &mut Patch, from: &[(&Node, f32, f32)], bite: f32, dull: f64, amount: f32) -> Node {
    let teeth = p.add(
        "zdf_filter",
        "Teeth",
        json!({"model": "Clean 12 dB", "mode": "High", "cutoff": 900}),
    );
    let hide = p.add(
        "zdf_filter",
        "Hide",
        json!({"model": "Clean 12 dB", "cutoff": dull}),
    );
    for (node, left, right) in from {
        for to in [&teeth, &hide] {
            p.wire(node, to, port::IN, By::Add, *left);
            p.wire(node, to, port::IN2, By::Add, *right);
        }
    }
    p.pair(&teeth, &hide, bite);
    if amount > 0.0 {
        p.out(&hide, amount);
    }
    hide
}

/// Macro `index` is how big it is: from the length its throat has to one `octaves` longer,
/// from `semitones` above the note down to it. It stands in the middle.
fn grows(p: &mut Patch, index: usize, throats: &[&Node], octaves: f32, semitones: f32) {
    for throat in throats {
        p.turn(index, throat, port::SIZE, By::Add, octaves * OCTAVE);
    }
    super::size(p, index, semitones);
}

/// Macro `index` from one way to be to another: it starts at `at`, and each input goes by so
/// much on the way.
fn mood(p: &mut Patch, index: usize, at: f64, ways: &[(&Node, PortId, f32)]) {
    p.start(index, at);
    for (node, input, much) in ways {
        let way = if *much > 0.0 {
            bend::NONE
        } else {
            bend::INVERT
        };
        p.turn_bent(index, node, *input, By::Add, much.abs(), way);
    }
}

/// Throats (of two sides, if they have them) to the ear, through the air that is between:
/// macro `index` takes the highs above `far` Hz and `quieter` of the level.
fn afar(p: &mut Patch, index: usize, from: &[(&Node, f32, f32)], far: f64, quieter: f32) {
    let air = p.add(
        "zdf_filter",
        "Air",
        json!({"model": "Clean 12 dB", "cutoff": far, "gain": 1.0 - quieter}),
    );
    let octaves = (20_480.0 / far).log2() as f32;
    for (input, much) in [(port::CUTOFF, 0.1 * octaves), (port::GAIN, 0.5 * quieter)] {
        p.turn_bent(index, &air, input, By::Add, much, bend::INVERT);
    }
    for (node, left, right) in from {
        p.wire(node, &air, port::IN, By::Add, *left);
        p.wire(node, &air, port::IN2, By::Add, *right);
    }
    p.out(&air, 1.0);
}
