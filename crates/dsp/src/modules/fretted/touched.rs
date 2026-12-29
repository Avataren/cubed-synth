//! What a [`Touch`] makes of the settings, for one note: the hands that a tab asks for, on the
//! string that the patch has.

use super::neck::Settings;
use super::string::Now;
use crate::modules::kit::exp2;
use crate::touch::{Blow, Damped, Node};
use crate::Touch;

/// The palm of somebody who chugs, on the scale of the "Palm mute" knob, for the G on the lowest
/// string of a guitar: the note is there, and gone in some tenths of a second. It takes a part of
/// every trip along the string, and a hand is laid on lighter where there are more of them.
const PALM: f32 = 0.14;
const PALM_HZ: f32 = 98.0;

/// The least of the "Tone" of a string that is slapped, in Hz, and the most its highs are damped.
const OPEN: f32 = 4_200.0;
const FRESH: f32 = 0.25;

/// The knobs that stand still while a note sounds.
pub fn settings(set: &Settings, touch: &Touch) -> Settings {
    let mut set = Settings {
        dead: touch.damped == Damped::Dead,
        palm: touch.damped == Damped::Palm,
        fingered: touch.fingered,
        force: touch.force as f32 / 127.0,
        louder: exp2(touch.louder),
        ..*set
    };
    // (The frets that it hits take more of a thick string's swing.)
    let bass = if set.low < 35.0 { 1.0 } else { 0.0 };
    if matches!(touch.blow, Blow::Slap | Blow::Pop) {
        (set.humbucker, set.damping) = (0.0, set.damping.min(FRESH));
    }
    match touch.blow {
        Blow::Own => {}
        Blow::Tap => {
            (set.tap, set.scratch) = (true, 0.0);
        }
        // (The thumb and the finger of the two basses that are made for it.)
        Blow::Slap => {
            (set.strike, set.angle, set.impact) = (0.75, 0.95, 0.055);
            (set.rasp, set.rasp_time) = (0.6, 0.02);
            if set.each {
                (set.impact, set.rasp) = (1.0, 0.32);
            }
        }
        Blow::Pop => {
            (set.strike, set.angle, set.impact) = (0.0, 0.6, 0.016);
            (set.rasp, set.rasp_time, set.blow) = (0.3, 0.017, -0.2 * bass);
            if set.each {
                (set.impact, set.rasp) = (1.0, 0.0);
            }
        }
    }
    if set.dead {
        // (More of what is left is the plectrum on the winding.)
        set.scratch = 1.5 * set.scratch + 0.02;
        set.blow = 0.5;
    }
    if touch.partial > 1 {
        set.harmonic = touch.partial as usize;
        set.touch = match touch.node {
            Node::Light => 1.0,
            Node::Pinched => 0.75,
            Node::Tapped => 0.85,
        };
        if touch.node == Node::Tapped {
            set.strike = set.strike.max(0.5);
        }
    }
    set
}

/// Those that move.
pub fn now(now: Now, touch: &Touch, each: bool) -> Now {
    let mut now = now;
    match touch.damped {
        Damped::Open => {}
        // (No amplifier holds a string against a hand.)
        Damped::Palm => {
            let palm = PALM * (PALM_HZ / now.hz.max(20.0)).powf(0.45);
            (now.mute, now.feed) = (now.mute.max(palm), 0.0);
        }
        Damped::Dead => now.feed = 0.0,
    }
    if matches!(touch.blow, Blow::Slap | Blow::Pop) {
        // (It is all in the crack: who slaps has the tone open.)
        now.tone = now.tone.max(OPEN);
    }
    match touch.blow {
        Blow::Own => {}
        Blow::Tap => now.hardness = now.hardness.max(0.6),
        Blow::Slap => {
            (now.position, now.hardness) = (0.353, 0.3);
            (now.action, now.clatter) = (if each { 0.111 } else { 0.048 }, 0.005);
        }
        Blow::Pop => {
            (now.position, now.hardness) = (0.105, now.hardness.max(0.826));
            (now.action, now.clatter) = (if each { 0.087 } else { 0.005 }, 0.048);
        }
    }
    if touch.partial > 1 && touch.node == Node::Pinched {
        now.hardness = (now.hardness + 0.2).min(1.0);
    }
    now
}
