//! What a [`Touch`] makes of the settings, for one note: the hands that a tab asks for, on the
//! strings that the patch has.

use super::player::{Settings, FRET, HAMMER, WIND};
use crate::modules::kit::exp2;
use crate::touch::{Blow, Damped, Node};
use crate::Touch;

/// The palm of somebody who damps the strings as they play, on the scale of the "Mute" knob, and
/// the fretting hand flat on them.
const PALM: f32 = 0.3;
const FLAT: f32 = 0.9;

pub fn settings(set: &Settings, touch: &Touch) -> Settings {
    let mut set = *set;
    set.fingered = touch.fingered;
    set.finger = touch.force as f32 / 127.0;
    set.louder = exp2(touch.louder);
    set.palm = match touch.damped {
        Damped::Open => 0.0,
        Damped::Palm => PALM,
        Damped::Dead => FLAT,
    };
    if touch.damped == Damped::Dead {
        // (What is left is mostly the hand on the strings.)
        set.noise = (set.noise + 0.3).min(1.6);
    }
    if touch.partial > 1 {
        // (The note is what sounds: the string is that much lower.)
        set.part = set.harmonic as f32 / touch.partial as f32;
        set.harmonic = touch.partial as usize;
    }
    if set.exciter == WIND {
        return set;
    }
    match touch.blow {
        Blow::Own => {}
        // A finger comes down on the neck: what it sets off starts at the string's end.
        Blow::Tap => {
            (set.exciter, set.place, set.hard) = (HAMMER, Some(0.05), FRET.0);
            (set.force, set.noise) = (0.4 * set.force, 0.4 * set.noise);
        }
        Blow::Slap => {
            (set.exciter, set.place, set.hard) = (HAMMER, Some(0.3), FRET.0);
            (set.angle, set.knock) = (1.0, 1.6 * set.knock);
            set.force *= 0.75;
        }
        // (It snaps back on the wood: a crack over a hard, thin pluck.)
        Blow::Pop => {
            (set.place, set.harder) = (Some(0.09), 0.5);
            (set.angle, set.noise) = (0.9, (set.noise + 0.8).min(1.6));
            set.force *= 0.8;
        }
    }
    if touch.partial > 1 {
        match touch.node {
            Node::Light => {}
            Node::Pinched => set.harder += 0.3,
            Node::Tapped => set.force *= 0.8,
        }
    }
    set
}
