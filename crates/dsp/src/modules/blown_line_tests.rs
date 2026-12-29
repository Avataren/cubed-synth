//! What everything that is blown has to do with a breath that gives way, and with a note that goes
//! on from the one before it.

use super::blow_rig::{center, energy, over, part, Rig};
use super::blown_bowed::BlownBowed;
use super::brass::Brass;
use super::flute::Flute;
use super::reed::Reed;
use super::VoiceModule;

const RATE: f32 = 48_000.0;

/// Calls `f` for a flute, a reed, a horn and the recorder's jet.
macro_rules! each {
    ($f:ident) => {
        $f::<Flute>("flute", &[("waver", 0.0), ("follow", 1.0)]);
        $f::<Reed>("reed", &[("waver", 0.0)]);
        $f::<Brass>("horn", &[("search", 0.0)]);
        $f::<BlownBowed>("jet", &[("model", 2.0), ("noise", 0.0), ("position", 0.05)]);
    };
}

/// A key held until it stands.
fn held<M: VoiceModule>(set: &[(&str, f32)], velocity: f32) -> Rig<M> {
    let mut rig = Rig::new(RATE, set);
    rig.hz = 330.0;
    rig.blow(velocity, 0.6);
    rig
}

fn softer_and_darker<M: VoiceModule>(name: &str, set: &[(&str, f32)]) {
    let mut rig = held::<M>(set, 0.8);
    let before = rig.hold(0.2);
    rig.breathe(10.0);
    rig.hold(0.15);
    let low = rig.hold(0.2);
    rig.breathe(0.0);
    rig.hold(0.3);
    let after = rig.hold(0.2);
    let down = over(energy(&before), energy(&low));
    assert!((6.0..14.0).contains(&down), "{name}: {down} dB");
    let (bright, dark) = (center(&before, RATE), center(&low, RATE));
    assert!(dark < 0.97 * bright, "{name}: {bright} Hz to {dark} Hz");
    let back = over(energy(&after), energy(&before));
    assert!(back.abs() < 0.7, "{name}: {back} dB off afterwards");
}

#[test]
fn a_breath_that_gives_way_is_softer_and_darker() {
    each!(softer_and_darker);
}

fn like_one_struck<M: VoiceModule>(name: &str, set: &[(&str, f32)]) {
    let mut struck = held::<M>(set, 0.4);
    struck.hold(0.3);
    let struck = struck.hold(0.3);
    let mut rig = held::<M>(set, 1.0);
    rig.join(0.4);
    rig.hold(0.9);
    let joined = rig.hold(0.3);
    let off = over(energy(&joined), energy(&struck));
    assert!(off.abs() < 1.0, "{name}: {off} dB");
    let colour = center(&joined, RATE) / center(&struck, RATE);
    assert!((0.95..1.05).contains(&colour), "{name}: {colour}");
}

#[test]
fn a_joined_note_is_as_loud_and_bright_as_its_own_velocity() {
    each!(like_one_struck);
}

/// Nothing is told to most notes, and then nothing changes.
fn as_ever<M: VoiceModule>(name: &str, set: &[(&str, f32)]) {
    let mut told = held::<M>(set, 0.8);
    told.breathe(0.0);
    let (told, untold) = (told.hold(0.2), held::<M>(set, 0.8).hold(0.2));
    assert_eq!(told, untold, "{name}");
}

#[test]
fn a_breath_that_does_not_give_way_changes_nothing() {
    each!(as_ever);
}

/// The second partial of a soft and of a strong note against the first, in dB.
#[test]
fn a_flute_that_follows_the_breath_is_pure_when_soft() {
    let octave = |follow: f32, velocity: f32| {
        let mut rig = held::<Flute>(
            &[("waver", 0.0), ("air", 0.0), ("follow", follow)],
            velocity,
        );
        let x = rig.hold(0.3);
        over(part(&x, 660.0, RATE), part(&x, 330.0, RATE))
    };
    let opens = |follow| octave(follow, 1.0) - octave(follow, 0.3);
    assert!(opens(0.0) < 4.0, "{}", opens(0.0));
    assert!(opens(1.0) > 7.0, "{}", opens(1.0));
}
