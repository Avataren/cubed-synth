//! Throats: the birds, the dog, the laugh and the scream of General MIDI, and a few to play.

use cubed_dsp::PortId::{self, *};
use serde_json::{json, Value};

use super::patch::{knob, By, Node, Patch};
use super::Bank;

pub fn add(bank: &mut Bank) {
    beasts(bank);
    played(bank);
}

/// One throat, whose mouth, rasp and breath the player's controllers move.
fn throat(name: &str, settings: Value) -> (Patch, Node) {
    let mut p = Patch::new(name);
    let throat = p.add("throat", "Throat", settings);
    // (The bank's voices are as they were liked: rough by chance, and squeezed.)
    p.set(&throat, json!({"order": 0, "squeeze": true}));
    p.out_mono(&throat, 1.0);
    p.knob(knob::BRIGHTNESS, &throat, ParamMod1, By::Swing, 0.3);
    p.knob(knob::BREATH, &throat, ParamMod4, By::Add, 0.2);
    (p, throat)
}

fn beasts(bank: &mut Bank) {
    let body = json!({"size": 17, "push": 0.6, "breath": 0.25, "chance": 0.4, "close": 0.6});
    let (mut p, beast) = throat("creature", body.clone());
    p.knob(knob::WHEEL, &beast, ParamMod3, By::Add, 0.4);
    let key = p.add("performance", "Key", json!({}));
    softer(&mut p, &key, &beast, 0.14);
    let beast = bank.patch(p);
    let (mut p, human) = throat("person", body);
    p.knob(knob::WHEEL, &human, ParamMod3, By::Add, 0.4);
    let person = bank.patch(p);
    let mut sound = |number: u8, at: Option<(u8, &str)>, gain: f64, set: Value| {
        let set = set.as_object().expect("settings").iter();
        let set: Vec<_> = set
            .map(|(key, value)| json!(["Throat", key, value]))
            .collect();
        let patch = if number == 126 { &person } else { &beast };
        let mut entry = json!({"program": number, "patch": patch, "gain": gain, "polyphony": 3,
            "dynamics": 0.6, "chorus": 0.5, "set": set});
        if let Some((bank, name)) = at {
            entry["bank"] = json!(bank);
            entry["name"] = json!(name);
        }
        bank.program(entry);
    };
    // Rows of whistled notes, of which each bird has a few and sings each several times. It is
    // three octaves over the key, as it was on the machines the songs were written for.
    let bird = json!({"kind": "Syrinx", "call": "Bird song", "size": 4, "track": 0.5,
        "repeats": 0, "chance": 0.55, "mood": 0.6, "tune": 38,
        "push": 0.5, "breath": 0.08, "falsetto": 0.35});
    sound(123, None, 0.78, bird);
    // One bark a key.
    let dog = json!({"call": "Bark", "size": 9, "track": 0.7, "whole": true, "push": 0.72,
        "rasp": 0.45, "breath": 0.35, "mouth": 0.9, "lips": 0.8, "tongue": 0.35, "ring": 0.5,
        "tune": 7, "chance": 0.35});
    sound(123, Some((1, "Dog")), 0.37, dog);
    // Another kind: long notes with a second voice of its own beside them.
    let other = json!({"kind": "Syrinx", "call": "Bird song", "size": 4, "track": 0.5,
        "repeats": 0, "chance": 0.7, "mood": 0.3, "second": 0.5, "interval": -5, "tune": 34,
        "push": 0.55, "breath": 0.1, "falsetto": 0.2, "pace": 0.7, "reach": 1.5});
    sound(123, Some((3, "Bird 2")), 0.97, other);
    let laugh = json!({"call": "Laugh", "size": 12.7, "track": 0.35, "tune": 5, "repeats": 0, "push": 0.7,
        "breath": 0.3, "mouth": 0.7, "tongue": 0.3, "ring": 0.5, "mood": 0.6, "chance": 0.45});
    sound(126, Some((1, "Laughing")), 4.2, laugh);
    let scream = json!({"call": "Scream", "size": 7.9, "track": 0.35, "push": 0.6, "breath": 0.2,
        "ring": 0.2, "falsetto": 0.35, "tune": 24, "mouth": 0.75, "tongue": 0.35, "lips": 0.6,
        "chance": 0.4, "mood": 0.55});
    sound(126, Some((2, "Screaming")), 2.7, scream);
}

fn vibrato(p: &mut Patch, to: &Node, port: PortId, settings: Value) -> Node {
    let hand = p.add("performance", "Vibrato", settings);
    p.wire(&hand, to, port, By::Add, 1.0);
    hand
}

/// High notes carry farther: softer by so much for every octave up. `hand` knows the key.
fn softer(p: &mut Patch, hand: &Node, to: &Node, much: f32) {
    p.connect((hand, AudioOutput2), (to, GainMod), By::Swing, -much, 0);
}

/// For the keyboard. Where there is no number for such a thing in GS or General MIDI 2 the
/// banks from 66 on are ours. (The wheel has something else to do in each than the vibrato
/// it makes by itself.)
fn played(bank: &mut Bank) {
    // A drone out of a pressed throat, over which the mouth picks single overtones: the wheel
    // goes from the sixth to the tenth. (The two tones of the mouth that fall together for
    // that are narrower than a tube of sixteen pieces has them: a filter helps, which must
    // not ring by itself, or it whistles beside the overtones.)
    let (mut p, monk) = throat(
        "overtone_monk",
        json!({"size": 17.5, "push": 0.8, "close": 1, "breath": 0.01, "ring": 0.9,
            "walls": 0.8, "arch": 0.7, "tongue": 0.35, "mouth": 0.6, "lips": 0.3, "chance": 0.1,
            "nose": 0.1, "growl": 0.2, "track": 0.3, "gain": 0.6}),
    );
    let whistle = p.add(
        "zdf_filter",
        "Whistle",
        json!({"mode": "Band", "cutoff": 1_320, "key_track": 1, "resonance": 0.82, "gain": 2}),
    );
    p.wire(&monk, &whistle, AudioInput0, By::Add, 1.0);
    p.out_mono(&whistle, 0.6);
    p.knob(knob::WHEEL, &whistle, CutoffMod, By::Add, 0.1143);
    p.knob(knob::WHEEL, &monk, ParamMod2, By::Add, 0.45);
    let hand = vibrato(
        &mut p,
        &monk,
        DetuneMod,
        json!({"rate": 5.1, "depth": 0.1, "delay": 0.8, "fade": 1.2,
        "human": 0.5}),
    );
    softer(&mut p, &hand, &monk, 0.25);
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 52, "bank": 66, "name": "Overtone Monk", "patch": patch,
        "gain": 0.55, "dynamics": 0.8, "polyphony": 6, "vibrato": {"wheel": 0}, "reverb": 1.2}),
    );

    // A saw blown into a mouth through a hose: the wheel says wah, and each note says a
    // little of it by itself.
    let (mut p, mouth) = throat(
        "talking_lead",
        json!({"push": 0, "size": 16, "mouth": 0.3, "tongue": 0.15, "arch": 0.65, "lips": 0.3,
            "walls": 0.75, "chance": 0.1, "breath": 0, "gain": 0.8}),
    );
    let saw = p.add(
        "va_oscillator",
        "Saw",
        json!({"saw": 1, "gain": 0.55, "drift": 0.3}),
    );
    p.wire(&saw, &mouth, AudioInput0, By::Add, 1.0);
    let word = p.add(
        "stages",
        "Word",
        json!({"count": 3, "level1": 1, "time1": 0.09, "level2": 0.45, "time2": 0.25,
            "level3": 0.0, "time3": 0.2, "sustain": 2}),
    );
    for (port, much) in [(ParamMod1, 0.45), (ParamMod2, 0.4)] {
        p.wire(&word, &mouth, port, By::Add, much);
        p.knob(knob::WHEEL, &mouth, port, By::Add, 0.5);
    }
    let hand = vibrato(
        &mut p,
        &saw,
        DetuneMod,
        json!({"rate": 5.6, "depth": 0.18, "delay": 0.35, "fade": 0.5,
        "human": 0.3}),
    );
    softer(&mut p, &hand, &mouth, 0.2);
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 85, "bank": 66, "name": "Talking Lead", "patch": patch,
        "gain": 0.88, "dynamics": 0.7, "polyphony": 6, "vibrato": {"wheel": 0}}),
    );

    // Somebody who mumbles along: a syllable or more a note, on the note.
    let (mut p, mumbler) = throat(
        "mumbling_voice",
        json!({"call": "Talk", "size": 15, "track": 0.3, "repeats": 0, "push": 0.55,
            "breath": 0.18, "reach": 0.15, "chance": 0.12, "mood": 0.5, "clicks": 0.4, "ring": 0.6,
            "pace": 0.8, "tune": -0.23}),
    );
    p.knob(knob::WHEEL, &mumbler, ModIndex, By::Add, 0.5);
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 85, "bank": 67, "name": "Mumbling Voice", "patch": patch,
        "gain": 0.85, "dynamics": 0.7, "polyphony": 6, "vibrato": {"wheel": 0}}),
    );

    // A bird that has learned the keys: a whistle with a flick at its start; the wheel trills.
    let (mut p, bird) = throat(
        "bird_on_the_keys",
        json!({"kind": "Syrinx", "size": 4, "track": 0.5, "push": 0.5, "breath": 0.07,
            "falsetto": 0.4, "tune": 12, "chance": 0.2,
            "mouth": 0.7, "lips": 0.8}),
    );
    let flick = p.add(
        "stages",
        "Flick",
        json!({"count": 3, "level1": 1, "time1": 0.0005, "level2": -0.4, "time2": 0.035,
            "level3": 0.0, "time3": 0.05, "sustain": 0}),
    );
    p.wire(&flick, &bird, DetuneMod, By::Add, 7.0);
    let trill = vibrato(
        &mut p,
        &bird,
        DetuneMod,
        json!({"rate": 13, "depth": 0, "human": 0.4}),
    );
    p.knob(knob::WHEEL, &trill, ParamMod1, By::Add, 1.0);
    softer(&mut p, &trill, &bird, 0.15);
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 123, "bank": 66, "name": "Bird on the Keys", "patch": patch,
        "gain": 2.8, "dynamics": 0.65, "polyphony": 6, "vibrato": {"wheel": 0}}),
    );

    // One key a wolf, a chord a pack.
    let (mut p, wolf) = throat(
        "howling",
        json!({"call": "Howl", "size": 17, "track": 0.4, "push": 0.55, "breath": 0.2,
            "mouth": 0.55, "lips": 0.4, "ring": 0.5, "walls": 0.7, "chance": 0.25}),
    );
    p.knob(knob::WHEEL, &wolf, ParamMod3, By::Add, 0.4);
    let patch = bank.patch(p);
    bank.program(
        json!({"program": 123, "bank": 67, "name": "Wolves", "patch": patch,
        "gain": 1.15, "dynamics": 0.65, "polyphony": 6, "vibrato": {"wheel": 0}, "reverb": 1.3}),
    );
}
