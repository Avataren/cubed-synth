//! What there is only in stories, and people by the dozen.

use serde_json::json;

use super::super::{luck, Maker};
use super::{afar, flesh, grows, mood, throat};
use crate::patch::{port, By, Patch};

pub const SOUNDS: &[Maker] = &[
    ("ogre_grunt", ogre_grunt),
    ("goblin_chatter", goblin_chatter),
    ("zombie_moan", zombie_moan),
    ("dragon_roar", dragon_roar),
    ("giant_asleep", giant_asleep),
    ("crowd_murmur", crowd_murmur),
    ("creature_baby", creature_baby),
];

fn ogre_grunt(p: &mut Patch) {
    p.voices(2);
    let ogre = throat(
        p,
        "Ogre",
        json!({
            "call": "Grunt", "size": 20, "tune": 12, "push": 0.68, "rasp": 0.2, "breath": 0.1,
            "growl": 0.1, "second": 0.8, "interval": -12, "mouth": 0.8, "lips": 0.85,
            "close": 0.6, "whole": true, "chance": 0.6, "mood": 0.35, "walls": 0.2,
            "chest": 0.9, "order": 1, "edge": 0.4,
        }),
    );
    grows(p, 0, &[&ogre], 0.9, 9.0);
    mood(
        p,
        1,
        0.5,
        &[
            (&ogre, port::PUSH, 0.4),
            (&ogre, port::MOUTH, 0.75),
            (&ogre, port::RASP, 0.3),
        ],
    );
    let pain = [
        (&ogre, port::MOOD, 0.6),
        (&ogre, port::RASP, 0.4),
        (&ogre, port::FALSETTO, 0.35),
    ];
    mood(p, 2, 0.1, &pain);
    let hide = flesh(p, &[(&ogre, 0.46, 0.46)], 1.5, 14_000.0, 0.51);
    // The harder it is, the more comes over its voice.
    mood(p, 1, 0.5, &[(&hide, port::CUTOFF, 0.35)]);
}

fn goblin_chatter(p: &mut Patch) {
    p.voices(2);
    let goblin = throat(
        p,
        "Goblin",
        json!({
            "call": "Talk", "size": 7, "push": 0.5, "rasp": 0.05, "breath": 0.12, "ring": 0.7,
            "pace": 1.3, "repeats": 0, "chance": 0.6, "mood": 0.1, "close": 0.65, "nose": 0.2,
            "clicks": 0.6, "order": 1, "walls": 0.4,
        }),
    );
    grows(p, 0, &[&goblin], 1.0, 9.0);
    mood(p, 1, 0.55, &[(&goblin, port::MOOD, 0.85)]);
    let malice = [
        (&goblin, port::RASP, 0.55),
        (&goblin, port::PUSH, 0.2),
        (&goblin, port::BREATH, 0.2),
    ];
    mood(p, 2, 0.3, &malice);
    p.out_mono(&goblin, 0.49);
}

fn zombie_moan(p: &mut Patch) {
    p.voices(1);
    let zombie = throat(
        p,
        "Zombie",
        json!({
            "call": "Moan", "size": 15, "tune": 9, "push": 0.55, "rasp": 0.08, "breath": 0.05, "nose": 0.25,
            "flutter": 0.08, "flutter_rate": 24, "mouth": 0.75, "whole": true, "chance": 0.5,
            "mood": 0.3, "close": 0.58, "walls": 0.3, "chest": 0.35, "order": 1, "edge": 0.3,
            "second": 0.7, "interval": -12,
        }),
    );
    // Dry folds that hardly close any more, a little out of tune with the others.
    let dry = throat(
        p,
        "Dry folds",
        json!({
            "call": "Moan", "size": 12, "tune": -4.7, "push": 0.45, "rasp": 0.1, "breath": 0.03,
            "mouth": 0.6, "whole": true, "chance": 0.3, "mood": 0.3, "close": 0.7,
            "walls": 0.35, "order": 1, "edge": 0.35,
        }),
    );
    grows(p, 0, &[&zombie, &dry], 0.7, 7.0);
    let rot = [
        (&zombie, port::RASP, 0.65),
        (&zombie, port::BREATH, 0.3),
        (&zombie, port::GAIN, -0.35),
        (&dry, port::RASP, 0.65),
        (&dry, port::GAIN, 0.7),
    ];
    mood(p, 1, 0.4, &rot);
    let hunger = [
        (&zombie, port::PUSH, 0.4),
        (&zombie, port::MOUTH, 0.4),
        (&zombie, port::MOOD, 0.35),
        (&dry, port::PUSH, 0.3),
        (&dry, port::MOOD, 0.35),
    ];
    mood(p, 2, 0.3, &hunger);
    let voices = [(&zombie, 0.44, 0.44), (&dry, 0.24, 0.14)];
    flesh(p, &voices, 1.1, 14_000.0, 0.53);
}

fn dragon_roar(p: &mut Patch) {
    p.voices(1);
    // The folds swing on two notes an octave apart, in step with each other: the lower one is
    // slow enough to hear its strokes, and is heard through the chest.
    let dragon = throat(
        p,
        "Dragon",
        json!({
            "call": "Roar", "size": 30, "tune": 12, "push": 0.6, "rasp": 0.25, "breath": 0.05, "growl": 0.1,
            "second": 0.8, "interval": -12, "mouth": 0.9, "lips": 1, "close": 0.68, "pace": 0.65,
            "whole": true, "chance": 0.3, "tongue": 0.3, "walls": 0.2, "chest": 1,
            "order": 1, "edge": 0.45,
        }),
    );
    // A smaller throat shrieks over it.
    let shriek = throat(
        p,
        "Shriek",
        json!({
            "call": "Roar", "size": 14, "tune": 17, "push": 0.55, "rasp": 0, "breath": 0.06,
            "falsetto": 0.25, "second": 0.3, "interval": 3.3, "mouth": 0.9, "lips": 1,
            "close": 0.6, "pace": 0.66, "whole": true, "chance": 0.25, "walls": 0.35,
            "order": 1, "edge": 0.3, "gain": 0.42,
        }),
    );
    grows(p, 0, &[&dragon, &shriek], 1.2, 9.0);
    let rage = [
        (&dragon, port::RASP, 0.35),
        (&dragon, port::PUSH, 0.3),
        (&shriek, port::GAIN, 0.3),
        (&shriek, port::PUSH, 0.3),
    ];
    mood(p, 1, 0.5, &rage);
    let voices = [(&dragon, 0.34, 0.34), (&shriek, 0.12, 0.2)];
    flesh(p, &voices, 2.0, 14_000.0, 0.43);
    // Fire comes along with it: a wide throat that only blows, dull as a flame is.
    let fire = throat(
        p,
        "Fire",
        json!({
            "call": "Roar", "size": 60, "push": 0.6, "breath": 1, "close": 0, "mouth": 0.6,
            "flutter": 0.6, "flutter_rate": 19, "pace": 0.55, "whole": true, "chance": 1,
            "order": 1, "gain": 0.01,
        }),
    );
    let flame = p.add(
        "zdf_filter",
        "Flame",
        json!({"model": "Clean 12 dB", "cutoff": 800}),
    );
    p.pair_mono(&fire, &flame, 0.45);
    let burns = [(&fire, port::GAIN, 0.4), (&flame, port::CUTOFF, 0.15)];
    mood(p, 2, 0.08, &burns);
    p.out(&flame, 1.0);
}

fn giant_asleep(p: &mut Patch) {
    p.voices(1);
    let giant = throat(
        p,
        "Giant",
        json!({
            "call": "Breathing", "size": 24, "push": 0.5, "breath": 0.085, "close": 0.54,
            "flutter": 0.5, "flutter_rate": 22, "repeats": 0, "mouth": 0.5, "chance": 0.25,
            "pace": 1, "nose": 0.2, "walls": 0.25, "chest": 0.3, "order": 1, "edge": 0.3,
        }),
    );
    grows(p, 0, &[&giant], 1.0, 9.0);
    let deep = [
        (&giant, port::RASP, 0.35),
        (&giant, port::PUSH, 0.2),
        (&giant, port::BREATH, 0.12),
    ];
    mood(p, 1, 0.5, &deep);
    // (Its breath is a wind far down in it: what is bright of that is hiss.)
    flesh(p, &[(&giant, 0.6, 0.6)], 0.35, 5_000.0, 1.2);
}

fn crowd_murmur(p: &mut Patch) {
    p.voices(1);
    p.level(0.85);
    let mut heads = Vec::new();
    for (name, size, tune, pace, second, interval) in [
        ("A man", 17.5, -5.0, 0.9, 0.7, 4.3),
        ("A woman", 14.3, 6.0, 1.1, 0.6, -3.4),
        ("Another", 16.4, 0.0, 0.75, 0.7, 8.6),
    ] {
        let head = throat(
            p,
            name,
            json!({
                "call": "Talk", "size": size, "tune": tune, "pace": pace, "second": second,
                "interval": interval, "push": 0.42, "breath": 0.1, "repeats": 0, "chance": 1,
                "mood": 0.2,
            }),
        );
        let own = luck(p);
        p.wire(&own, &head, port::DETUNE, By::Add, 1.0);
        heads.push(head);
    }
    let ways: Vec<_> = heads
        .iter()
        .flat_map(|head| {
            [
                (head, port::MOOD, 0.8),
                (head, port::PUSH, 0.45),
                (head, port::RASP, 0.12),
            ]
        })
        .collect();
    mood(p, 0, 0.3, &ways);
    let [a, b, c] = &heads[..] else { return };
    afar(
        p,
        1,
        &[(a, 0.46, 0.19), (b, 0.19, 0.46), (c, 0.35, 0.35)],
        900.0,
        0.6,
    );
    p.start(1, 0.45);
    // The others: what was said a while ago comes back from round the square.
    let others = json!({
        "mode": "Digital", "time": 1370, "right_time": 0.79, "feedback": 0.5, "ping_pong": 0.6,
        "high_cut": 3000, "drive": 0, "mix": 0.45,
    });
    p.add("tape_delay", "", others);
    let square = json!({"style": "Room", "decay": 1.1, "high_decay": 0.4, "mix": 0.35});
    p.add("space", "", square);
}

fn creature_baby(p: &mut Patch) {
    p.voices(2);
    // The same cry is a wail that sinks or a coo that jumps, by its mood alone.
    let baby = throat(
        p,
        "Baby",
        json!({
            "call": "Cry", "size": 5.5, "push": 0.45, "breath": 0.12, "falsetto": 0.15,
            "repeats": 2, "whole": true, "chance": 0.5, "mood": 0, "close": 0.55, "ring": 0.5,
        }),
    );
    mood(
        p,
        0,
        0.8,
        &[(&baby, port::MOOD, 1.0), (&baby, port::TONGUE, 0.3)],
    );
    grows(p, 1, &[&baby], 1.0, 10.0);
    p.out_mono(&baby, 0.82);
}
