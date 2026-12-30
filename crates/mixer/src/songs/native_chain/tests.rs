use cubed_dsp::Beat;

use super::plan::{ChainPlan, ChainsGiven, EffectPlan, KeyOf};
use super::rack::{Around, ChainBox, Keys, Rack};
use super::unit::Sound;
use super::Place;
use crate::effects::{Effect, EffectKind};
use crate::midi::BLOCK;

const RATE: f32 = 48_000.0;

struct Nobody;

impl Keys for Nobody {
    fn key(&self, _: u8) -> Option<(&Sound, f32)> {
        None
    }
}

fn effect(id: u32, kind: EffectKind) -> EffectPlan {
    EffectPlan {
        id,
        set: Effect::new(kind),
        off: false,
        key: KeyOf::Own,
    }
}

fn plan(effects: &[EffectPlan]) -> ChainPlan {
    ChainPlan {
        effects: effects.to_vec(),
        ..ChainPlan::default()
    }
}

fn built(given: &mut ChainsGiven, plan: &ChainPlan) -> Box<ChainBox> {
    given.step(Place::Song, plan).build(RATE)
}

/// A block of a sine that goes on from block to block.
fn sine(block: usize) -> Sound {
    let left = std::array::from_fn(|i| 0.4 * ((block * BLOCK + i) as f32 * 0.03).sin());
    (left, left)
}

fn run(chain: &mut ChainBox, sound: &mut Sound) -> f32 {
    let beat = Beat::default();
    let around = Around {
        rate: RATE,
        beat: &beat,
        lets_go: false,
    };
    let input = sound.0.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let level = chain.rack.run(sound, input, &around, &Nobody, None, |_| {});
    chain.tidy();
    level
}

fn ids(rack: &Rack) -> Vec<(u32, bool, bool)> {
    let entries = rack.entries.iter().flatten();
    entries
        .map(|e| (e.plan.id, e.unit.is_some(), e.is_leaving()))
        .collect()
}

fn units_in(chain: &ChainBox) -> usize {
    let bin = chain.bin().map_or(0, units_in);
    chain.rack.units().count() + bin
}

/// Something that is no random number, but looks like one.
struct Dice(u32);

impl Dice {
    fn roll(&mut self, below: usize) -> usize {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 16) as usize % below
    }
}

#[test]
fn whatever_order_comes_when_the_chain_ends_as_it_is_to_be_and_loses_nothing() {
    let kinds = [
        EffectKind::Compressor,
        EffectKind::LowPass,
        EffectKind::Delay,
        EffectKind::Saturation,
    ];
    let mut dice = Dice(7);
    let mut given = ChainsGiven::default();
    let mut chain = built(&mut given, &plan(&[]));
    let (mut made, mut freed, mut block) = (0, 0, 0);
    for round in 0..400 {
        // Eight effects of twelve, in any order.
        let mut list = Vec::new();
        for _ in 0..dice.roll(9) {
            let id = 1 + dice.roll(12) as u32;
            if list.iter().all(|e: &EffectPlan| e.id != id) {
                list.push(effect(id, kinds[id as usize % kinds.len()]));
            }
        }
        let wanted = plan(&list);
        let new = built(&mut given, &wanted);
        made += units_in(&new);
        let old = std::mem::replace(&mut chain, new);
        let done = chain.take_over(old);
        freed += done.map_or(0, |done| units_in(&done));
        assert_eq!(units_in(&chain) + freed, made, "round {round}");
        // Now and then the next one comes before this one is done.
        let blocks = [1, 2, 3, 30][dice.roll(4)];
        for _ in 0..blocks {
            run(&mut chain, &mut sine(block));
            block += 1;
        }
        assert_eq!(units_in(&chain) + freed, made, "round {round}");
        if blocks < 30 {
            continue;
        }
        let there: Vec<_> = ids(&chain.rack);
        let expected: Vec<_> = list.iter().map(|e| (e.id, true, false)).collect();
        assert_eq!(there, expected, "round {round}");
        freed += chain.spent().map_or(0, |done| units_in(&done));
        assert_eq!(units_in(&chain), list.len(), "round {round}");
    }
}

#[test]
fn an_edit_makes_no_step_in_the_sound() {
    let mut a = effect(1, EffectKind::Compressor);
    a.set.set("mode", 1.0);
    let b = effect(2, EffectKind::Space);
    let c = effect(3, EffectKind::LowPass);
    let d = effect(4, EffectKind::Reverb);
    let plans = [
        plan(&[]),
        plan(&[a]),
        plan(&[a, b]),
        plan(&[b, a]),
        plan(&[c, b, a]),
        plan(&[a, b, c, d]),
        plan(&[d, c, b, a]),
        ChainPlan {
            input_db: 12.0,
            ..plan(&[d, c, b, a])
        },
        ChainPlan {
            input_db: 12.0,
            off: true,
            ..plan(&[d, a])
        },
        plan(&[d, a]),
        plan(&[]),
    ];
    let mut given = ChainsGiven::default();
    let mut chain = built(&mut given, &plans[0]);
    let mut before = [0.0f32; 2];
    let mut block = 0;
    let mut bend = |chain: &mut ChainBox, blocks: usize| {
        let mut most = 0.0f32;
        for _ in 0..blocks {
            let mut sound = sine(block);

            run(chain, &mut sound);
            block += 1;
            for x in sound.0 {
                most = most.max((x - 2.0 * before[1] + before[0]).abs());
                before = [before[1], x];
            }
        }
        most
    };
    bend(&mut chain, 4);
    let still = bend(&mut chain, 40);
    for (i, to) in plans.iter().enumerate() {
        let next = built(&mut given, to);
        let old = std::mem::replace(&mut chain, next);
        chain.take_over(old);
        let most = bend(&mut chain, 60);
        assert!(most < 1.2 * still, "edit {i}: {most}, and {still} without");
    }
}

#[test]
fn an_effect_that_stays_keeps_its_echo() {
    let mut echo = effect(1, EffectKind::Delay);
    echo.set.set("time_ms", 100.0);
    let other = effect(2, EffectKind::Compressor);
    let mut given = ChainsGiven::default();
    let mut chain = built(&mut given, &plan(&[echo]));
    chain.rack.settle();
    run(&mut chain, &mut sine(0));
    for block in 0..60 {
        if block == 10 {
            let next = built(&mut given, &plan(&[other, echo]));
            assert_eq!(next.rack.units().count(), 1, "one is built");
            let old = std::mem::replace(&mut chain, next);
            chain.take_over(old);
        }
        let level = run(&mut chain, &mut ([0.0; BLOCK], [0.0; BLOCK]));
        // The echo comes 4800 frames after the sound.
        let echo = (36..=37).contains(&block);
        assert_eq!(echo, level > 0.05, "block {block}: {level}");
    }
}

#[test]
fn a_chain_that_is_off_is_not_there() {
    let mut given = ChainsGiven::default();
    let mut off = plan(&[effect(1, EffectKind::Space), effect(2, EffectKind::Amp)]);
    (off.input_db, off.off) = (9.0, true);
    let mut chain = built(&mut given, &off);
    chain.rack.settle();
    for block in 0..20 {
        let mut sound = sine(block);
        run(&mut chain, &mut sound);
        assert_eq!(sound, sine(block));
    }
}

#[test]
fn garbage_comes_to_nothing() {
    let mut given = ChainsGiven::default();
    let effects = [
        effect(1, EffectKind::Reverb),
        effect(2, EffectKind::Compressor),
    ];
    let mut chain = built(&mut given, &plan(&effects));
    chain.rack.settle();
    let mut bad = sine(0);
    bad.0[17] = f32::NAN;
    // (What comes in is cleaned before; this is as if the first effect had made it.)
    chain.rack.run(
        &mut bad,
        0.4,
        &around(&Beat::default()),
        &Nobody,
        None,
        |_| {},
    );
    assert!(bad.0.iter().all(|x| x.is_finite()));
    for block in 1..200 {
        let mut sound = sine(block);
        run(&mut chain, &mut sound);
        assert!(sound.0.iter().chain(&sound.1).all(|x| x.is_finite()));
    }
}

fn around(beat: &Beat) -> Around<'_> {
    Around {
        rate: RATE,
        beat,
        lets_go: true,
    }
}

#[test]
fn a_sound_without_end_is_let_go_of_after_some_seconds_and_only_then() {
    let hall = effect(1, EffectKind::Space);
    let freeze = hall.set.kind.param("freeze").expect("it can be held");
    let mut given = ChainsGiven::default();
    let mut chain = built(&mut given, &plan(&[hall]));
    chain.rack.settle();
    for block in 0..200 {
        run(&mut chain, &mut sine(block));
    }
    chain.rack.set_param(1, freeze as u8, 1.0);
    let seconds = |s: f32| (s * RATE) as usize / BLOCK;
    let quiet = |chain: &mut ChainBox, lets_go: bool, blocks: usize| {
        let beat = Beat::default();
        let mut level = 0.0;
        for _ in 0..blocks {
            let mut sound = ([0.0; BLOCK], [0.0; BLOCK]);
            let around = Around {
                rate: RATE,
                beat: &beat,
                lets_go,
            };
            level = chain
                .rack
                .run(&mut sound, 0.0, &around, &Nobody, None, |_| {});
        }
        level
    };
    assert!(quiet(&mut chain, false, seconds(8.0)) > 1e-4, "it is held");
    assert!(
        quiet(&mut chain, true, seconds(0.5)) > 1e-5,
        "it is let go of"
    );
    assert_eq!(quiet(&mut chain, true, seconds(1.0)), 0.0, "it is gone");
    assert!(!chain.rack.is_awake());
}

#[test]
fn numbers_and_switches_need_no_block() {
    use super::plan::ChainWay;
    use crate::songs::LiveControl;
    let place = Place::Track(3);
    let was = plan(&[effect(1, EffectKind::Reverb), effect(2, EffectKind::Delay)]);
    let mut now = was.clone();
    now.effects[1].set.set("mix", 0.9);
    now.effects[0].off = true;
    now.input_db = 3.0;
    let ChainWay::Controls(controls) = now.way_from(&was, place) else {
        panic!("a block is asked for");
    };
    assert_eq!(controls.len(), 3);
    assert!(controls.contains(&LiveControl::Effect {
        place,
        id: 2,
        param: 2,
        value: 0.9
    }));
    now.effects[1].key = KeyOf::Track(1);
    assert_eq!(now.way_from(&was, place), ChainWay::Chain);
    now = was.clone();
    now.effects.swap(0, 1);
    assert_eq!(now.way_from(&was, place), ChainWay::Chain);
}

#[test]
fn new_effects_come_one_at_a_time() {
    let effects: Vec<_> = (1..=4).map(|id| effect(id, EffectKind::LowPass)).collect();
    let mut given = ChainsGiven::default();
    given.step(Place::Song, &plan(&[effects[0], effects[2]]));
    let to = plan(&[effects[3], effects[2], effects[1]]);
    let steps = given.steps(Place::Song, &to);
    let ids = |plan: &ChainPlan| plan.effects.iter().map(|e| e.id).collect::<Vec<_>>();
    assert_eq!(
        steps.iter().map(|step| ids(&step.plan)).collect::<Vec<_>>(),
        [vec![4, 3], vec![4, 3, 2]]
    );
    assert_eq!(steps[1].plan, to);
    let leaves: Vec<_> = steps.iter().map(|step| step.leaves()).collect();
    assert_eq!(leaves, [true, false], "the first one is gone");
    let gone = given.steps(Place::Song, &plan(&[]));
    assert_eq!(
        (gone.len(), gone[0].leaves(), gone[0].builds()),
        (1, true, false)
    );
}

#[test]
fn every_effect_fades_in_and_out_without_a_step() {
    for kind in EffectKind::ALL {
        let mut new = effect(1, kind);
        // (The classic one has a corner of its own where the sound crosses its threshold.)
        if kind == EffectKind::Compressor {
            new.set.set("mode", 1.0);
        }
        let mut given = ChainsGiven::default();
        let mut chain = built(&mut given, &plan(&[]));
        let mut sound = Vec::new();
        for block in 0..240 {
            let to = match block {
                10 => plan(&[new]),
                150 => plan(&[]),
                _ => ChainPlan::default(),
            };
            if block == 10 || block == 150 {
                let next = built(&mut given, &to);
                let old = std::mem::replace(&mut chain, next);
                chain.take_over(old);
            }
            let mut s = sine(block);
            run(&mut chain, &mut s);
            sound.extend(s.0);
        }
        let bend = |from: usize, to: usize| {
            let part = &sound[from * BLOCK..to * BLOCK];
            let bends = part.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs());
            bends.fold(0.0, f32::max)
        };
        let still = bend(1, 10).max(bend(100, 149));
        let most = bend(9, 30).max(bend(149, 170));
        // The amplifier's own attack is brighter than what it holds.
        let room = if kind == EffectKind::Amp { 4.0 } else { 1.1 };
        assert!(most < room * still, "{}: {most}, and {still}", kind.name());
    }
}
