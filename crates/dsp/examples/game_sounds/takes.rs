//! How each sound is played for the ear, and for the ruler.

use cubed_dsp::game_sounds::{self, GameSound};

use crate::player::{Course, Hit};

pub struct Take {
    pub seconds: f32,
    pub hits: Vec<Hit>,
    pub courses: Vec<Course>,
}

fn sound(name: &str) -> &'static GameSound {
    game_sounds::find(name).expect("a sound of the table")
}

fn hit(sound: &GameSound, at: f32, held: f32, velocity: f32) -> Hit {
    let note = sound.note;
    Hit {
        at,
        held,
        velocity,
        note,
    }
}

/// Where the patch has its macros until the game turns them.
fn at_rest(name: &str) -> [f32; 4] {
    let patch = cubed_dsp::patch_edit::PatchDoc::from_json(&crate::patches::one(name));
    patch.expect("a patch").macro_values()
}

fn used(sound: &GameSound) -> Vec<usize> {
    let named = |m: &usize| !sound.macros[*m].is_empty();
    (0..4).filter(named).collect()
}

/// Plays the sound as a game would.
pub fn take(name: &str) -> Take {
    let sound = sound(name);
    match (name, sound.group) {
        ("v8_muscle" | "motorbike_vtwin", _) => drive(sound, 1.0),
        ("diesel_truck", _) => drive(sound, 1.6),
        ("electric_car", _) => electric(sound),
        ("chainsaw", _) => chainsaw(sound),
        ("propeller_plane" | "helicopter" | "jet_turbine" | "rocket", _) => fly(sound),
        ("machine_gun", _) => bursts(sound, &[0.35, 0.25, 1.2, 0.5, 2.0, 1.5, 1.5]),
        ("plasma_cannon" | "arcane_charge", _) => bursts(sound, &[1.8, 0.4, 0.9, 1.8, 1.8, 1.8]),
        ("car_horn", _) => bursts(sound, &[0.15, 0.12, 0.8, 1.2, 0.5]),
        ("ship_horn", _) => bursts(sound, &[3.0, 1.0, 3.0]),
        ("siren", _) => siren(sound),
        ("coin", _) => coins(sound),
        (_, "footsteps") => walk(sound),
        _ if sound.held => surroundings(sound),
        _ => strikes(sound),
    }
}

/// Hits of different strength, then the macros one after the other at each end.
fn strikes(sound: &GameSound) -> Take {
    let gap = match sound.name {
        "thunder" => 9.0,
        "explosion" => 5.0,
        "sonar" => 4.0,
        "slow_time" | "blessing" | "resurrection" => 5.5,
        "magic_spell" | "fire_burst" | "frost_nova" | "spell_fizzle" | "enchant"
        | "rune_activate" | "level_up" | "secret_found" => 3.0,
        "heal" | "holy_smite" | "shield_raise" | "shield_hit" | "shield_break" => 2.5,
        "lightning_strike" | "wind_blast" | "stone_spikes" => 3.0,
        "water_surge" => 3.8,
        "chain_lightning" | "vines" => 2.2,
        "curse" | "shadow_bolt" => 3.0,
        "summon_demon" | "ghost_wail" | "raise_dead" => 6.0,
        "whale_song" => 9.0,
        "wolf_howl" | "lion_roar" | "dragon_roar" | "zombie_moan" => 5.0,
        "horse_neigh" | "owl_hoot" | "creature_baby" => 3.6,
        "crow_caw" => 1.8,
        "potion" => 2.6,
        "fireball" | "ice_spear" | "ice_shatter" => 2.2,
        "teleport" | "dispel" => 2.0,
        "menu_click" | "menu_confirm" => 0.6,
        "gunshot" | "impact_metal" | "glass_break" | "sword_clash" | "power_up"
        | "magic_pickup" => 1.8,
        _ => 1.0,
    };
    let rest = at_rest(sound.name);
    let mut parts = [1.0, 0.6, 0.3, 1.0, 1.0].map(|v| (v, rest)).to_vec();
    if sound.name == "thunder" {
        parts.truncate(2);
    }
    for m in used(sound) {
        for end in [0.0, 1.0] {
            let mut macros = rest;
            macros[m] = end;
            parts.extend([(1.0, macros), (0.8, macros)]);
        }
    }
    if gap > 3.0 {
        parts.dedup_by(|b, a| b.1 == a.1 && a.0 == 1.0 && b.0 == 0.8);
    }
    let mut take = Take {
        seconds: 0.0,
        hits: vec![],
        courses: vec![Course::new(); 4],
    };
    let mut t = 0.1;
    for (velocity, macros) in parts {
        take.hits.push(hit(sound, t, 0.1, velocity));
        for (course, value) in take.courses.iter_mut().zip(macros) {
            course.extend([(t - 0.02, value), (t + gap - 0.03, value)]);
        }
        t += gap;
    }
    take.seconds = t + sound.seconds.min(6.0) - gap.min(1.0);
    take
}

/// Eight steps, and eight more with each macro going from 0 to 1.
fn walk(sound: &GameSound) -> Take {
    const STEP: f32 = 0.55;
    let rest = at_rest(sound.name);
    let mut courses: Vec<Course> = rest.iter().map(|x| vec![(0.0, *x)]).collect();
    let mut hits = Vec::new();
    let macros = used(sound);
    for i in 0..8 * (macros.len() + 1) {
        let velocity = [0.8, 0.7, 0.85, 0.65, 1.0, 0.7, 0.5, 0.35][i % 8];
        let velocity = if i < 8 { velocity } else { 0.8 };
        hits.push(hit(sound, 0.1 + i as f32 * STEP, 0.1, velocity));
    }
    for (i, m) in macros.iter().enumerate() {
        let from = 8.0 * (i + 1) as f32 * STEP;
        let to = from + 7.5 * STEP;
        courses[*m].extend([(from, rest[*m]), (from, 0.0), (to, 1.0), (to, rest[*m])]);
    }
    let seconds = hits.len() as f32 * STEP + 1.0;
    Take {
        seconds,
        hits,
        courses,
    }
}

/// Held, each macro to 0, up to 1 and back where it was, and let go.
fn surroundings(sound: &GameSound) -> Take {
    const SWEEP: f32 = 6.0;
    let rest = at_rest(sound.name);
    let mut courses: Vec<Course> = rest.iter().map(|x| vec![(0.0, *x)]).collect();
    let mut t = 5.0;
    for m in used(sound) {
        let x = rest[m];
        courses[m].extend([
            (t, x),
            (t + 1.0, 0.0),
            (t + SWEEP - 1.0, 1.0),
            (t + SWEEP, x),
        ]);
        t += SWEEP;
    }
    let hits = vec![hit(sound, 0.1, t + 1.0, 1.0)];
    Take {
        seconds: t + 1.5 + sound.seconds,
        hits,
        courses,
    }
}

/// Bursts of these lengths, the last ones with the macros at 1, one each.
fn bursts(sound: &GameSound, held: &[f32]) -> Take {
    let rest = at_rest(sound.name);
    let macros = used(sound);
    let plain = held.len() - macros.len();
    let mut take = Take {
        seconds: 0.0,
        hits: vec![],
        courses: vec![Course::new(); 4],
    };
    let mut t = 0.1;
    for (i, held) in held.iter().enumerate() {
        let gap = match sound.name {
            "car_horn" => 0.15 + 0.3 * i as f32,
            _ => sound.seconds.min(2.5),
        };
        let mut values = rest;
        if let Some(m) = i.checked_sub(plain).map(|k| macros[k]) {
            values[m] = 1.0;
        }
        let velocity = if i == 1 { 0.7 } else { 1.0 };
        take.hits.push(hit(sound, t, *held, velocity));
        for (course, value) in take.courses.iter_mut().zip(values) {
            course.extend([(t - 0.02, value), (t + held + gap - 0.03, value)]);
        }
        t += held + gap;
    }
    take.seconds = t + sound.seconds.min(5.0);
    take
}

/// Started, revved twice, through three gears, overrun and off. The last seconds
/// again with the third macro at 1: from indoors.
fn drive(sound: &GameSound, slow: f32) -> Take {
    let revs = [
        (0.0, 0.0),
        (2.0, 0.0),
        (2.4, 0.6),
        (3.0, 0.05),
        (3.6, 0.05),
        (4.0, 0.8),
        (4.7, 0.05),
        (6.0, 0.05),
        (8.2, 0.85),
        (8.5, 0.45),
        (10.8, 0.9),
        (11.1, 0.55),
        (14.0, 1.0),
        (14.4, 1.0),
        (17.5, 0.15),
        (18.5, 0.0),
    ];
    let load = [
        (0.0, 0.0),
        (2.0, 0.1),
        (2.1, 0.9),
        (2.4, 0.9),
        (2.5, 0.0),
        (3.6, 0.0),
        (3.7, 1.0),
        (4.0, 1.0),
        (4.1, 0.0),
        (6.0, 0.1),
        (6.1, 1.0),
        (8.2, 1.0),
        (8.25, 0.0),
        (8.5, 0.0),
        (8.55, 1.0),
        (10.8, 1.0),
        (10.85, 0.0),
        (11.1, 0.0),
        (11.15, 1.0),
        (14.2, 1.0),
        (14.3, 0.0),
    ];
    let scaled = |course: &[(f32, f32)]| course.iter().map(|p| (p.0 * slow, p.1)).collect();
    let rest = at_rest(sound.name);
    let muffled = vec![(0.0, 0.0), (15.5 * slow, 0.0), (17.0 * slow, 1.0)];
    let courses = vec![scaled(&revs), scaled(&load), muffled, vec![(0.0, rest[3])]];
    let hits = vec![hit(sound, 0.2, 19.5 * slow, 1.0)];
    Take {
        seconds: 20.0 * slow + sound.seconds,
        hits,
        courses,
    }
}

fn electric(sound: &GameSound) -> Take {
    let speed = vec![(0.0, 0.0), (1.0, 0.0), (7.0, 0.9), (9.0, 0.9), (13.0, 0.0)];
    let load = vec![
        (0.0, 0.0),
        (1.0, 0.0),
        (1.2, 1.0),
        (7.0, 0.8),
        (7.3, 0.2),
        (9.0, 0.2),
        (9.3, 0.9),
        (12.5, 0.9),
        (13.0, 0.0),
    ];
    let road = vec![(0.0, 0.4), (7.5, 0.4), (8.0, 1.0), (9.0, 1.0)];
    let hits = vec![hit(sound, 0.1, 13.5, 1.0)];
    Take {
        seconds: 15.0,
        hits,
        courses: vec![speed, load, road],
    }
}

fn chainsaw(sound: &GameSound) -> Take {
    let revs = vec![
        (0.0, 0.0),
        (2.0, 0.0),
        (2.2, 0.9),
        (2.9, 0.9),
        (3.2, 0.0),
        (4.0, 0.0),
        (4.2, 1.0),
        (5.0, 1.0),
        (5.6, 0.7),
        (9.0, 0.65),
        (9.2, 1.0),
        (9.6, 1.0),
        (10.2, 0.0),
    ];
    let bite = vec![
        (0.0, 0.0),
        (2.0, 0.0),
        (2.1, 0.4),
        (3.0, 0.0),
        (4.0, 0.0),
        (4.1, 0.4),
        (5.0, 0.4),
        (5.3, 1.0),
        (9.0, 0.9),
        (9.1, 0.2),
        (9.6, 0.0),
    ];
    let hits = vec![hit(sound, 0.1, 11.4, 1.0)];
    Take {
        seconds: 13.0,
        hits,
        courses: vec![revs, bite],
    }
}

/// Runs up, works, comes by if it has a macro for that, and stops.
fn fly(sound: &GameSound) -> Take {
    let mut courses = vec![
        vec![(0.0, 0.2), (2.0, 0.2), (6.0, 0.9), (13.0, 0.9), (17.0, 0.3)],
        vec![
            (0.0, 0.1),
            (3.0, 0.1),
            (5.0, 0.9),
            (7.0, 0.9),
            (8.0, 0.4),
            (17.0, 0.4),
        ],
    ];
    courses.resize(4, Course::new());
    let away = sound.macros.iter().position(|m| *m == "Distance");
    let away = away.expect("what flies has a distance");
    courses[away] = vec![
        (0.0, 0.0),
        (7.0, 0.0),
        (9.0, 1.0),
        (11.0, 0.6),
        (12.5, 0.0),
        (17.0, 0.2),
    ];
    if sound.name == "jet_turbine" {
        courses[2] = vec![(0.0, 0.0), (11.0, 0.0), (13.5, 1.0)];
    }
    let hits = vec![hit(sound, 0.1, 17.0, 1.0)];
    Take {
        seconds: 17.0 + sound.seconds,
        hits,
        courses,
    }
}

/// Up, a wail, down.
fn siren(sound: &GameSound) -> Take {
    let mut speed = vec![(0.0, 1.0), (6.0, 1.0)];
    for i in 0..3 {
        let t = 6.0 + 4.0 * i as f32;
        speed.extend([
            (t + 0.1, 0.55),
            (t + 2.0, 0.55),
            (t + 2.1, 1.0),
            (t + 4.0, 1.0),
        ]);
    }
    let away = vec![(0.0, 0.0), (14.0, 0.0), (18.0, 1.0)];
    let hits = vec![hit(sound, 0.1, 18.0, 1.0)];
    Take {
        seconds: 18.0 + sound.seconds,
        hits,
        courses: vec![speed, away],
    }
}

/// One, one, and a row of eight that climbs a scale.
fn coins(sound: &GameSound) -> Take {
    let mut hits = vec![hit(sound, 0.1, 0.1, 1.0), hit(sound, 1.0, 0.1, 0.5)];
    let mut pitch = vec![(0.0, 0.0), (1.9, 0.0)];
    for (i, up) in [0.0, 2.0, 4.0, 5.0, 7.0, 9.0, 11.0, 12.0]
        .into_iter()
        .enumerate()
    {
        let t = 2.0 + 0.16 * i as f32;
        hits.push(hit(sound, t, 0.1, 0.9));
        pitch.extend([(t - 0.02, up / 12.0), (t + 0.13, up / 12.0)]);
    }
    hits.push(hit(sound, 4.5, 0.1, 1.0));
    pitch.extend([(4.4, 0.0)]);
    let sparkle = vec![(0.0, 0.3), (4.0, 0.3), (4.4, 1.0)];
    Take {
        seconds: 6.0,
        hits,
        courses: vec![pitch, sparkle],
    }
}

/// One full hit, and the time to look at: at most 3 s, and no more than it sounds.
pub fn one(name: &str) -> (Vec<Hit>, f32) {
    let sound = sound(name);
    let seconds = if sound.held {
        3.0
    } else {
        0.4 * sound.seconds.min(5.0)
    };
    (vec![hit(sound, 0.0, 3.0, 1.0)], seconds)
}

/// The time a hit is given in a probe, and how long a held sound is held in it.
pub fn period(sound: &GameSound) -> (f32, f32) {
    if sound.held {
        (4.0 + sound.seconds.min(4.0), 4.0)
    } else {
        (sound.seconds.clamp(1.0, 8.0), 0.1)
    }
}

/// Three full hits, one at half and one at a quarter, then every macro at 0 and at 1
/// with the others where the patch has them, and the first two at 1 together: one
/// after the other, `period` apart, each a moment into its time.
pub fn probe(name: &str) -> Take {
    const LATE: f32 = 0.02;
    let sound = sound(name);
    let (period, held) = period(sound);
    let macros = used(sound);
    let rest = at_rest(name);
    let mut parts: Vec<(f32, [f32; 4])> = Vec::new();
    parts.extend([1.0, 1.0, 1.0, 0.5, 0.25].map(|velocity| (velocity, rest)));
    for m in &macros {
        for end in [0.0, 1.0] {
            let mut at = rest;
            at[*m] = end;
            parts.push((1.0, at));
        }
    }
    let [_, _, c, d] = rest;
    parts.push((1.0, [1.0, 1.0, c, d]));
    let mut hits = Vec::new();
    let mut courses = vec![Course::new(); 4];
    for (i, (velocity, values)) in parts.iter().enumerate() {
        let at = i as f32 * period;
        hits.push(hit(sound, at + LATE, held, *velocity));
        for (course, value) in courses.iter_mut().zip(values) {
            course.extend([(at - LATE, *value), (at + period - 2.0 * LATE, *value)]);
        }
    }
    let seconds = hits.len() as f32 * period;
    println!("PROBE {name} {period} {held} {}", hits.len());
    Take {
        seconds,
        hits,
        courses,
    }
}
