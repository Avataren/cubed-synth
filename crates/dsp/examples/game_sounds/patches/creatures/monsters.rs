//! What there is only in stories, and people by the dozen.

use serde_json::json;

use super::super::{luck, velocity_is_level, Maker};
use super::{afar, grows, mood, throat};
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
            "call": "Grunt", "size": 18, "push": 0.65, "rasp": 0.25, "breath": 0.35, "growl": 0.3,
            "mouth": 0.65, "lips": 0.7, "close": 0.7, "whole": true, "chance": 0.6, "mood": 0.35,
        }),
    );
    grows(p, 0, &[&ogre], 0.9, 9.0);
    mood(
        p,
        1,
        0.5,
        &[(&ogre, port::PUSH, 0.35), (&ogre, port::MOUTH, 0.3)],
    );
    let pain = [
        (&ogre, port::MOOD, 0.6),
        (&ogre, port::RASP, 0.4),
        (&ogre, port::FALSETTO, 0.35),
    ];
    mood(p, 2, 0.1, &pain);
    p.out_mono(&ogre, 0.55);
}

fn goblin_chatter(p: &mut Patch) {
    p.voices(2);
    let goblin = throat(
        p,
        "Goblin",
        json!({
            "call": "Talk", "size": 7, "push": 0.5, "rasp": 0.05, "breath": 0.3, "ring": 0.85,
            "pace": 1.3, "repeats": 0, "chance": 0.6, "mood": 0.1, "close": 0.65, "nose": 0.2,
            "clicks": 0.6,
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
    p.out_mono(&goblin, 0.46);
}

fn zombie_moan(p: &mut Patch) {
    p.voices(1);
    let zombie = throat(
        p,
        "Zombie",
        json!({
            "call": "Moan", "size": 14, "push": 0.4, "rasp": 0.08, "breath": 0.35, "nose": 0.3,
            "flutter": 0.35, "flutter_rate": 27, "mouth": 0.5, "whole": true, "chance": 0.5,
            "mood": 0.3, "close": 0.6,
        }),
    );
    grows(p, 0, &[&zombie], 0.7, 7.0);
    mood(
        p,
        1,
        0.4,
        &[(&zombie, port::RASP, 0.45), (&zombie, port::BREATH, 0.4)],
    );
    let hunger = [
        (&zombie, port::PUSH, 0.4),
        (&zombie, port::MOUTH, 0.4),
        (&zombie, port::MOOD, 0.35),
    ];
    mood(p, 2, 0.3, &hunger);
    p.out_mono(&zombie, 0.5);
}

fn dragon_roar(p: &mut Patch) {
    p.voices(1);
    velocity_is_level(p);
    let dragon = throat(
        p,
        "Dragon",
        json!({
            "call": "Roar", "size": 33, "push": 0.6, "rasp": 0.25, "breath": 0.4, "growl": 0.4,
            "second": 0.6, "interval": -5, "mouth": 1, "lips": 1, "close": 0.75, "pace": 0.65,
            "whole": true, "chance": 0.4, "tongue": 0.35,
        }),
    );
    grows(p, 0, &[&dragon], 1.2, 9.0);
    mood(
        p,
        1,
        0.5,
        &[(&dragon, port::RASP, 0.45), (&dragon, port::PUSH, 0.3)],
    );
    p.out_mono(&dragon, 0.31);
    // What comes along with the voice: a second, wider throat that only blows.
    let fire = throat(
        p,
        "Fire",
        json!({
            "call": "Roar", "size": 12, "push": 0.6, "breath": 1, "close": 0, "mouth": 0.6,
            "flutter": 0.4, "flutter_rate": 34, "pace": 0.55, "whole": true, "chance": 1,
            "gain": 0.03,
        }),
    );
    mood(p, 2, 0.3, &[(&fire, port::GAIN, 0.25)]);
    p.out_mono(&fire, 0.27);
}

fn giant_asleep(p: &mut Patch) {
    p.voices(1);
    let giant = throat(
        p,
        "Giant",
        json!({
            "call": "Breathing", "size": 20, "push": 0.4, "breath": 0.2, "close": 0.5,
            "flutter": 0.7, "flutter_rate": 27, "repeats": 0, "mouth": 0.6, "chance": 0.5,
            "pace": 0.7, "nose": 0.2,
        }),
    );
    grows(p, 0, &[&giant], 1.0, 9.0);
    let deep = [
        (&giant, port::RASP, 0.35),
        (&giant, port::PUSH, 0.35),
        (&giant, port::BREATH, 0.2),
    ];
    mood(p, 1, 0.5, &deep);
    p.out_mono(&giant, 0.58);
}

fn crowd_murmur(p: &mut Patch) {
    p.voices(1);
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
                "interval": interval, "push": 0.42, "breath": 0.35, "repeats": 0, "chance": 1,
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
        &[(a, 0.32, 0.13), (b, 0.13, 0.32), (c, 0.24, 0.24)],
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
            "call": "Cry", "size": 5.5, "push": 0.45, "breath": 0.25, "falsetto": 0.15,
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
