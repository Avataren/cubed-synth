//! Undo: labels, groups, and long sessions back and forth to the same bytes.

use cubed_dsp::chain_effects::{ChainCurve, ChainKind};

use super::*;

#[test]
fn each_operation_is_a_step_with_a_name() {
    let mut d = full();
    for (op, label) in [
        (
            json!({"op": "add_effect", "channel": 0, "kind": "delay"}),
            "Add effect",
        ),
        (
            json!({"op": "set_effect", "id": 2, "off": true}),
            "Change effect",
        ),
        (
            json!({"op": "move_effect", "id": 3, "at": 0}),
            "Move effect",
        ),
        (
            json!({"op": "move_effect", "id": 3, "channel": 2, "copy": true}),
            "Copy effect",
        ),
        (json!({"op": "remove_effect", "id": 3}), "Remove effect"),
        (
            json!({"op": "edit_chain", "channel": 1, "input_db": 2}),
            "Change effects",
        ),
        (
            json!({"op": "set_chain", "channel": 1, "effects": []}),
            "Change effects",
        ),
        (
            json!({"op": "set_effect", "id": 4, "off": true, "label": "Mute it"}),
            "Mute it",
        ),
    ] {
        let before = text(d.model());
        ok(&mut d, op.clone());
        let after = text(d.model());
        assert_ne!(before, after, "{op}");
        assert_eq!(d.undo_label(), Some(label), "{op}");
        d.undo().unwrap();
        assert_eq!(text(d.model()), before, "{op}");
        d.redo().unwrap();
        assert_eq!(text(d.model()), after, "{op}");
    }
}

#[test]
fn a_drag_of_a_knob_is_one_step() {
    let mut d = full();
    let was = text(d.model());
    for i in 1..200 {
        ok(
            &mut d,
            json!({"op": "set_effect", "id": 2, "params": {"mid1_gain": i as f32 / 20.0}, "group": "drag"}),
        );
    }
    ok(&mut d, json!({"op": "set_effect", "id": 2, "off": true}));
    d.undo().unwrap();
    assert_eq!(effects(&d, Some(3))[0]["params"]["mid1_gain"], 9.95);
    d.undo().unwrap();
    assert_eq!(text(d.model()), was);
    assert!(!d.can_undo());
}

/// What changes nothing is no step.
#[test]
fn a_value_that_is_there_already_is_no_step() {
    let mut d = full();
    for op in [
        json!({"op": "set_effect", "id": 2, "params": {"mid1_gain": -3}}),
        json!({"op": "set_effect", "id": 3, "off": true, "key": 0}),
        json!({"op": "edit_chain", "channel": 3, "off": true, "input_db": -6.5}),
        json!({"op": "set_chain", "channel": 0, "effects": []}),
    ] {
        let was = d.revision();
        ok(&mut d, op.clone());
        assert_eq!((d.revision(), d.can_undo()), (was, false), "{op}");
    }
}

pub struct Rng(pub u64);

impl Rng {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize) % n
    }
}

fn an_op(d: &NativeDoc, rng: &mut Rng) -> Value {
    let tracks = d.tracks();
    let place = |rng: &mut Rng, mut o: Value| {
        match rng.below(5) {
            0 => o["song"] = json!(true),
            _ => o["channel"] = json!(rng.below(tracks)),
        }
        o
    };
    let effect = |rng: &mut Rng| {
        let kind = ChainKind::ALL[rng.below(ChainKind::ALL.len())];
        let p = &kind.params()[rng.below(kind.params().len())];
        let v = p.min + (p.max - p.min) * rng.below(101) as f32 / 100.0;
        let v = if p.curve == ChainCurve::Step {
            v.round()
        } else {
            v
        };
        let mut o = json!({"kind": kind.name(), "params": {p.key: v}});
        if kind.takes_key() {
            o["key"] = json!(rng.below(tracks));
        }
        o
    };
    let all: Vec<u64> = (0..tracks)
        .map(Some)
        .chain([None])
        .flat_map(|t| ids(d, t))
        .collect();
    let id = if all.is_empty() {
        1
    } else {
        all[rng.below(all.len())]
    };
    match rng.below(12) {
        0..=2 => {
            let mut o = effect(rng);
            o["op"] = json!("add_effect");
            place(rng, o)
        }
        3 | 4 => json!({"op": "set_effect", "id": id, "off": rng.below(2) == 0}),
        5 => {
            let o = json!({"op": "move_effect", "id": id, "copy": rng.below(2) == 0});
            place(rng, o)
        }
        6 => json!({"op": "remove_effect", "id": id}),
        7 => {
            let list: Vec<Value> = (0..rng.below(5)).map(|_| effect(rng)).collect();
            place(rng, json!({"op": "set_chain", "effects": list}))
        }
        8 => {
            let o = json!({"op": "edit_chain", "input_db": rng.below(60) as f32 / 2.0 - 24.0});
            place(rng, o)
        }
        9 => json!({"op": "move_track", "channel": rng.below(tracks), "to": rng.below(tracks)}),
        10 if tracks < 9 => json!({"op": "duplicate_track", "channel": rng.below(tracks)}),
        10 => json!({"op": "remove_track", "channel": rng.below(tracks), "force": true}),
        _ => {
            json!({"op": "set_strip", "channel": rng.below(tracks), "volume": rng.below(20) as f32 / 10.0})
        }
    }
}

/// The bytes of the song after every step are the bytes on the way back and forth, and those of
/// the song read again; no id is ever given twice.
#[test]
fn long_sessions_go_back_and_forth_to_the_same_bytes() {
    let mut steps = 0;
    for seed in 1..40u64 {
        let mut rng = Rng(seed * 0x9E37_79B9);
        let mut d = if seed % 2 == 0 { full() } else { doc() };
        let mut states = vec![text(d.model())];
        let mut newest = 0;
        for i in 0..60 {
            let op = an_op(&d, &mut rng);
            let was = d.revision();
            let Ok(r) = d.apply(&op) else {
                assert_eq!(
                    &text(d.model()),
                    states.last().unwrap(),
                    "seed {seed}, {i}: {op}"
                );
                continue;
            };
            if let Some(id) = r["id"]
                .as_u64()
                .filter(|_| op["copy"] == true || op["op"] == "add_effect")
            {
                assert!(id > newest, "seed {seed}, {i}: {op}");
                newest = id;
            }
            if d.revision() == was {
                continue;
            }
            let now = text(d.model());
            assert_eq!(
                text(open(&json_of(d.model())).model()),
                now,
                "seed {seed}, {i}: {op}"
            );
            let problems = d.validate();
            assert!(problems.is_empty(), "seed {seed}, {i}: {op}: {problems:?}");
            states.push(now);
        }
        steps += states.len() - 1;
        for i in (0..states.len() - 1).rev() {
            d.undo()
                .unwrap_or_else(|| panic!("seed {seed}: no step {i}"));
            assert!(text(d.model()) == states[i], "seed {seed}: undone to {i}");
        }
        assert!(!d.can_undo());
        for (i, state) in states.iter().enumerate().skip(1) {
            d.redo().unwrap();
            assert!(text(d.model()) == *state, "seed {seed}: done again to {i}");
        }
        assert!(!d.can_redo());
    }
    assert!(steps > 1200, "only {steps} steps");
}
