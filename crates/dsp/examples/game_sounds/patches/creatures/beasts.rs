//! Four legs, fins, scales and none.

use serde_json::json;

use super::super::{luck, Maker};
use super::{afar, grows, mood, throat};
use crate::patch::{port, By, Patch};

pub const SOUNDS: &[Maker] = &[
    ("wolf_howl", wolf_howl),
    ("dog_bark", dog_bark),
    ("lion_roar", lion_roar),
    ("bear_growl", bear_growl),
    ("horse_neigh", horse_neigh),
    ("frog_croak", frog_croak),
    ("snake_hiss", snake_hiss),
    ("rat_squeak", rat_squeak),
    ("whale_song", whale_song),
];

fn wolf_howl(p: &mut Patch) {
    p.voices(3);
    let wolf = throat(
        p,
        "Wolf",
        json!({
            "call": "Howl", "size": 13, "push": 0.5, "breath": 0.25, "mouth": 0.55, "lips": 0.4,
            "ring": 0.5, "walls": 0.7, "whole": true, "chance": 0.45, "mood": 0.2, "close": 0.55,
        }),
    );
    grows(p, 0, &[&wolf], 0.8, 9.0);
    mood(
        p,
        1,
        0.3,
        &[(&wolf, port::MOOD, 0.7), (&wolf, port::RASP, 0.12)],
    );
    afar(p, 2, &[(&wolf, 0.68, 0.68)], 900.0, 0.8);
}

fn dog_bark(p: &mut Patch) {
    p.voices(2);
    let dog = throat(
        p,
        "Dog",
        json!({
            "call": "Bark", "size": 8.5, "push": 0.62, "rasp": 0.25, "breath": 0.35, "mouth": 0.85,
            "lips": 0.8, "tongue": 0.35, "close": 0.62, "ring": 0.5, "whole": true, "chance": 0.5,
        }),
    );
    grows(p, 0, &[&dog], 1.3, 12.0);
    mood(
        p,
        1,
        0.4,
        &[(&dog, port::RASP, 0.5), (&dog, port::PUSH, 0.25)],
    );
    p.out_mono(&dog, 0.42);
}

fn lion_roar(p: &mut Patch) {
    p.voices(1);
    let lion = throat(
        p,
        "Lion",
        json!({
            "call": "Roar", "size": 19, "push": 0.6, "rasp": 0.15, "breath": 0.4, "growl": 0.35,
            "mouth": 0.95, "lips": 0.9, "tongue": 0.3, "close": 0.7, "whole": true, "chance": 0.4,
        }),
    );
    grows(p, 0, &[&lion], 0.9, 9.0);
    mood(
        p,
        1,
        0.5,
        &[(&lion, port::RASP, 0.45), (&lion, port::PUSH, 0.3)],
    );
    afar(p, 2, &[(&lion, 0.38, 0.38)], 500.0, 0.75);
}

fn bear_growl(p: &mut Patch) {
    p.voices(1);
    let bear = throat(
        p,
        "Bear",
        json!({
            "call": "Growl", "size": 19, "push": 0.55, "rasp": 0.15, "breath": 0.4, "growl": 0.35,
            "flutter": 0.5, "flutter_rate": 31, "mouth": 0.6, "lips": 0.7, "close": 0.7,
            "chance": 0.5,
        }),
    );
    grows(p, 0, &[&bear], 0.9, 9.0);
    let rage = [
        (&bear, port::RASP, 0.5),
        (&bear, port::PUSH, 0.3),
        (&bear, port::MOUTH, 0.35),
    ];
    mood(p, 1, 0.4, &rage);
    p.out_mono(&bear, 0.55);
}

fn horse_neigh(p: &mut Patch) {
    p.voices(1);
    // Its two notes at once are what tells how it feels (Briefer and others, 2015).
    let horse = throat(
        p,
        "Horse",
        json!({
            "call": "Whinny", "size": 20, "push": 0.55, "rasp": 0.08, "breath": 0.45,
            "second": 0.45, "interval": 16, "mouth": 0.8, "lips": 0.8, "whole": true,
            "chance": 0.45, "mood": 0.35, "close": 0.6,
        }),
    );
    grows(p, 0, &[&horse], 0.8, 7.0);
    let fear = [
        (&horse, port::MOOD, 0.35),
        (&horse, port::PUSH, 0.25),
        (&horse, port::RASP, 0.35),
    ];
    mood(p, 1, 0.35, &fear);
    p.out_mono(&horse, 0.27);
}

fn frog_croak(p: &mut Patch) {
    p.voices(2);
    let frog = throat(
        p,
        "Frog",
        json!({
            "call": "Croak", "size": 2, "push": 0.95, "rasp": 0.08, "breath": 0.1, "flutter": 0.5,
            "flutter_rate": 42, "mouth": 0.75, "close": 0.8, "whole": true, "chance": 0.4,
            "clicks": 0.5,
        }),
    );
    grows(p, 0, &[&frog], 1.6, 16.0);
    mood(
        p,
        1,
        0.4,
        &[(&frog, port::BREATH, 0.25), (&frog, port::TONGUE, 0.5)],
    );
    p.out_mono(&frog, 0.55);
}

fn snake_hiss(p: &mut Patch) {
    p.voices(1);
    // Folds wide open: nothing swings, and the air hisses where the mouth is narrow.
    let snake = throat(
        p,
        "Snake",
        json!({
            "size": 4, "push": 0.45, "breath": 0.5, "close": 0, "mouth": 0.05, "tongue": 0.9,
            "arch": 1, "lips": 0.9, "walls": 0.75, "flutter": 0.35, "flutter_rate": 19,
            "chance": 1,
        }),
    );
    grows(p, 0, &[&snake], 1.4, 1.0);
    let anger = [(&snake, port::PUSH, 0.5), (&snake, port::MOUTH, 0.2)];
    mood(p, 1, 0.4, &anger);
    p.out_mono(&snake, 0.17);
}

fn rat_squeak(p: &mut Patch) {
    p.voices(2);
    let rat = throat(
        p,
        "Rat",
        json!({
            "call": "Squeak", "size": 1.8, "push": 0.42, "falsetto": 0.3, "breath": 0.25,
            "repeats": 3, "whole": true, "chance": 0.8, "mood": 0.6, "close": 0.6,
        }),
    );
    grows(p, 0, &[&rat], 1.2, 12.0);
    let fear = [
        (&rat, port::RASP, 0.35),
        (&rat, port::PUSH, 0.3),
        (&rat, port::MOUTH, 0.3),
    ];
    mood(p, 1, 0.3, &fear);
    p.out_mono(&rat, 0.5);
}

fn whale_song(p: &mut Patch) {
    p.voices(1);
    let whale = throat(
        p,
        "Whale",
        json!({
            "call": "Whale", "size": 90, "push": 0.55, "breath": 0.08, "walls": 0.8,
            "whole": true, "chance": 0.6, "mood": 0.15, "second": 0.25, "interval": 12,
            "pace": 0.85, "tongue": 0.35,
        }),
    );
    grows(p, 0, &[&whale], 1.2, 12.0);
    let own = luck(p);
    p.wire(&own, &whale, port::TONGUE, By::Add, 0.15);
    mood(
        p,
        1,
        0.4,
        &[(&whale, port::MOOD, 0.7), (&whale, port::TONGUE, 0.25)],
    );
    afar(p, 2, &[(&whale, 0.38, 0.38)], 350.0, 0.65);
    // The sea carries it round.
    let sea = json!({"style": "Hall", "decay": 4, "high_decay": 0.3, "low_cut": 60, "mix": 0.3});
    p.add("space", "", sea);
}
