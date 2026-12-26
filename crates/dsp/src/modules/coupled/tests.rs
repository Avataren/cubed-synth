use super::bank::{Each, Pair, Rub, GRID};
use super::*;

use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::modules::{ModuleNode, VoiceNode};
use crate::traits::AudioNode;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

/// The settings that make two takes alike.
const PLAIN: [(usize, f32); 5] = [
    (VARIATION, 0.0),
    (NOISE, 0.0),
    (WIDTH, 0.0),
    (VEL_LEVEL, 0.75),
    (GAIN, 1.0),
];

/// The node with a keyboard in front of it.
struct Rig {
    node: VoiceNode<Coupled>,
    rate: f32,
    hz: f32,
    velocity: f32,
    gate: bool,
    /// What moves the place.
    moves: f32,
}

impl Rig {
    fn new(rate: f32, settings: &[(usize, f32)]) -> Rig {
        let ctx = Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed: 5,
        };
        let mut rig = Rig {
            node: VoiceNode::new(&ctx),
            rate,
            hz: 220.0,
            velocity: 0.8,
            gate: false,
            moves: 0.0,
        };
        for (index, value) in PLAIN.iter().chain(settings) {
            rig.set(*index, *value);
        }
        rig
    }

    fn set(&mut self, index: usize, value: f32) {
        ModuleNode::set_param(&mut self.node, index, value);
    }

    /// The left side of the next `seconds`.
    fn play(&mut self, seconds: f32) -> Vec<f32> {
        let blocks = (seconds * self.rate / BLOCK as f32).ceil() as usize;
        let mut out = Vec::new();
        let gate = [self.gate as u8 as f32; BLOCK];
        let (hz, velocity) = ([self.hz; BLOCK], [self.velocity; BLOCK]);
        let moves = [self.moves; BLOCK];
        let source = |buffer| {
            [ModulationSource {
                buffer,
                amount: 1.0,
                mod_type: ModulationType::Additive,
                transformation: ModulationTransformation::None,
            }]
        };
        let sources = [
            (PortId::GlobalFrequency, source(&hz[..])),
            (PortId::CombinedGate, source(&gate[..])),
            (PortId::GlobalVelocity, source(&velocity[..])),
            (PortId::WavetableIndex, source(&moves[..])),
        ];
        let mut inputs = Inputs::new();
        for (port, source) in &sources {
            inputs.insert(*port, source);
        }
        for _ in 0..blocks {
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut left);
            outputs.insert(PortId::AudioOutput1, &mut right);
            self.node.process(&inputs, &mut outputs, BLOCK);
            out.extend_from_slice(&left);
        }
        out
    }

    /// A key from the first frame on, on bodies that are still.
    fn note(&mut self, key: f32, velocity: f32, seconds: f32) -> Vec<f32> {
        self.gate = false;
        AudioNode::reset(&mut self.node);
        self.play(0.01);
        self.hz = hz(key);
        self.velocity = velocity;
        self.gate = true;
        self.play(seconds)
    }
}

fn hz(key: f32) -> f32 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

fn rms(sound: &[f32]) -> f32 {
    (sound.iter().map(|x| x * x).sum::<f32>() / sound.len().max(1) as f32).sqrt()
}

fn db(ratio: f32) -> f32 {
    20.0 * ratio.max(1e-12).log10()
}

fn part(sound: &[f32], rate: f32, from: f32, to: f32) -> &[f32] {
    &sound[(from * rate) as usize..((to * rate) as usize).min(sound.len())]
}

/// How much of `hz` there is, heard through a Hann window.
fn tone(sound: &[f32], rate: f32, hz: f64) -> f64 {
    let (mut re, mut im) = (0.0f64, 0.0f64);
    let step = std::f64::consts::TAU / sound.len() as f64;
    for (i, x) in sound.iter().enumerate() {
        let window = 0.5 - 0.5 * (step * i as f64).cos();
        let angle = std::f64::consts::TAU * hz * i as f64 / rate as f64;
        re += *x as f64 * window * angle.cos();
        im += *x as f64 * window * angle.sin();
    }
    (re * re + im * im).sqrt() / sound.len() as f64 * 4.0
}

/// How far in cents the strongest tone within half a semitone of `hz` is from it.
fn cents_off(sound: &[f32], rate: f32, hz: f32) -> f64 {
    let at = |cents: f64| tone(sound, rate, hz as f64 * (cents / 1200.0).exp2());
    let (mut best, mut step) = (0.0f64, 8.0f64);
    let mut coarse = -48.0;
    while coarse <= 48.0 {
        if at(coarse) > at(best) {
            best = coarse;
        }
        coarse += step;
    }
    while step > 0.1 {
        step *= 0.5;
        for near in [best - step, best + step] {
            if at(near) > at(best) {
                best = near;
            }
        }
    }
    best
}

fn body(name: &str) -> f32 {
    BODIES.iter().position(|b| *b == name).expect(name) as f32
}

fn joined(name: &str) -> f32 {
    JOINED.iter().position(|b| *b == name).expect(name) as f32
}

const NO_NOTE: [&str; 1] = ["Row of notes"];

#[test]
fn every_body_is_in_tune_over_the_keyboard() {
    for name in BODIES.iter().filter(|b| !NO_NOTE.contains(b)) {
        let mut sum = 0.0;
        let keys = [36.0, 48.0, 60.0, 72.0, 84.0, 96.0];
        for key in keys {
            let mut rig = Rig::new(RATE, &[(BODY, body(name)), (JOINED_TO, 0.0), (DECAY, 4.0)]);
            let sound = rig.note(key, 0.8, 0.8);
            let off = cents_off(part(&sound, RATE, 0.03, 0.8), RATE, hz(key));
            assert!(off.abs() < 4.0, "{name} at key {key}: {off:.1} cents off");
            sum += off.abs();
        }
        assert!(
            sum / 6.0 < 2.0,
            "{name}: {:.1} cents off on average",
            sum / 6.0
        );
    }
}

#[test]
fn the_other_body_does_not_pull_the_note() {
    // Joined to things that are not in tune with it: what is heard of the first stays true.
    for (with, tune) in [("Closed tube", 3.0), ("Plate", -5.0), ("Wooden box", -7.0)] {
        for key in [48.0, 60.0, 72.0, 84.0] {
            for joint in [0.2, 0.5, 0.7] {
                let settings = [
                    (BODY, body("Vibraphone bar")),
                    (JOINED_TO, joined(with)),
                    (JOINED_TUNE, tune),
                    (JOINT, joint),
                    (JOINED_DECAY, 4.0),
                    (BALANCE, 0.0),
                ];
                let mut rig = Rig::new(RATE, &settings);
                let sound = rig.note(key, 0.8, 0.8);
                let off = cents_off(part(&sound, RATE, 0.03, 0.8), RATE, hz(key));
                assert!(
                    off.abs() < 6.0,
                    "{with} by {joint} at {key}: {off:.1} cents off"
                );
            }
        }
    }
}

#[test]
fn two_that_are_in_tune_part_when_they_are_joined_hard() {
    // Two alike: joined by nothing they are one tone, joined hard two, as far below the note
    // as above it, and the more so the harder they are joined.
    let split = |joint: f32| {
        let settings = [
            (BODY, body("Free bar")),
            (JOINED_TO, joined("Free bar")),
            (JOINT, joint),
            (DECAY, 4.0),
            (JOINED_DECAY, 4.0),
        ];
        let sound = Rig::new(RATE, &settings).note(60.0, 0.8, 1.5);
        let sound = part(&sound, RATE, 0.05, 1.5);
        let at = |cents: f64| tone(sound, RATE, hz(60.0) as f64 * (cents / 1200.0).exp2());
        let peak = |from: i32, to: i32| {
            (from..=to)
                .map(|c| (at(2.0 * c as f64), 2.0 * c as f64))
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .expect("a peak")
        };
        let middle = at(0.0);
        (peak(-200, -3), middle, peak(3, 200))
    };
    let (low, middle, high) = split(0.75);
    assert!(
        low.0 > 5.0 * middle && high.0 > 5.0 * middle,
        "{low:?} {middle} {high:?}"
    );
    assert!((0.4..2.5).contains(&(low.0 / high.0)), "{low:?} {high:?}");
    assert!((low.1 + high.1).abs() < 0.15 * high.1, "{low:?} {high:?}");
    let (_, _, higher) = split(0.85);
    assert!(higher.1 > 1.4 * high.1, "{high:?} {higher:?}");
    let (low, middle, high) = split(0.0);
    assert!(middle > 5.0 * low.0.max(high.0) * 0.2 && middle > low.0.max(high.0));
}

#[test]
fn joined_softly_they_hand_the_ring_to_and_fro() {
    // The first body falls silent while the second has it all, and gets it back.
    let settings = [
        (BODY, body("Tongue")),
        (JOINED_TO, joined("Tongue")),
        (JOINT, 0.5),
        (DECAY, 10.0),
        (JOINED_DECAY, 10.0),
        (BALANCE, 0.0),
    ];
    let sound = Rig::new(RATE, &settings).note(60.0, 0.8, 2.0);
    let swells: Vec<f32> = sound.chunks(480).map(rms).collect();
    let (least, at) = swells[..150]
        .iter()
        .enumerate()
        .map(|(i, r)| (*r, i))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .expect("a least");
    let after = swells[at..].iter().fold(0.0f32, |m, r| m.max(*r));
    assert!(least < 0.25 * swells[2], "{least} of {}", swells[2]);
    assert!(after > 0.5 * swells[2], "{after} of {}", swells[2]);
}

#[test]
fn twins_beat_but_never_to_nothing() {
    for (name, deepest) in [("Vibraphone bar", 16.0), ("Bowl", 9.0)] {
        let settings = [(BODY, body(name)), (JOINED_TO, 0.0), (UNEVEN, 5.0)];
        let sound = Rig::new(RATE, &settings).note(60.0, 0.8, 0.5);
        let parts = sound.chunks_exact(480).map(rms);
        let (low, high) = parts.fold((f32::MAX, 0.0f32), |(a, b), x| (a.min(x), b.max(x)));
        let dip = db(high / low);
        assert!(dip > 3.0 && dip < deepest, "{name}: {dip:.1} dB");
    }
}

#[test]
fn a_tube_answers_the_bar_and_shortens_it() {
    let sound = |joint: f32, balance: f32| {
        let settings = [
            (BODY, body("Vibraphone bar")),
            (JOINED_TO, joined("Closed tube")),
            (JOINT, joint),
            (BALANCE, balance),
        ];
        Rig::new(RATE, &settings).note(60.0, 0.8, 3.0)
    };
    let (alone, tube) = (sound(0.0, 0.5), sound(0.4, 0.5));
    let late = |x: &[f32]| db(rms(part(x, RATE, 2.5, 3.0)) / rms(part(x, RATE, 0.0, 0.3)));
    assert!(
        late(&tube) < late(&alone) - 10.0,
        "{} {}",
        late(&tube),
        late(&alone)
    );
    // And the tube swells in after the blow.
    let tube = sound(0.3, 1.0);
    let swells: Vec<f32> = tube.chunks(240).map(rms).collect();
    let top = swells.iter().fold(0.0f32, |m, r| m.max(*r));
    let at = swells.iter().position(|r| *r > 0.9 * top).expect("a top");
    assert!(at >= 6, "the tube is there after {at} times 5 ms");
}

#[test]
fn harder_is_louder_and_brighter() {
    for name in ["Marimba bar", "Free bar", "Skin", "Steel pan", "Bowl"] {
        for key in [48.0, 60.0, 72.0] {
            let mut rig = Rig::new(RATE, &[(BODY, body(name)), (JOINED_TO, 0.0)]);
            let (mut last, mut dull) = (None::<(f32, f32)>, f32::MAX);
            for velocity in [0.1, 0.35, 0.65, 1.0] {
                let sound = rig.note(key, velocity, 0.08);
                let steps: Vec<f32> = sound.windows(2).map(|w| w[1] - w[0]).collect();
                let now = (rms(&sound), rms(&steps) / rms(&sound));
                if let Some(last) = last {
                    assert!(
                        now.0 > 1.2 * last.0,
                        "{name} {key} {velocity}: {now:?} {last:?}"
                    );
                    assert!(
                        now.1 > 0.98 * last.1,
                        "{name} {key} {velocity}: {now:?} {last:?}"
                    );
                }
                last = Some(now);
                dull = dull.min(now.1);
            }
            let bright = last.expect("the last").1;
            assert!(
                bright > 1.05 * dull,
                "{name} at key {key}: {dull} to {bright}"
            );
        }
    }
}

#[test]
fn neighbouring_keys_are_as_loud_as_each_other() {
    for name in BODIES {
        let mut rig = Rig::new(
            RATE,
            &[(BODY, body(name)), (JOINED_TO, joined("Closed tube"))],
        );
        let levels: Vec<f32> = (30..100)
            .map(|key| db(rms(&rig.note(key as f32, 0.8, 0.15))))
            .collect();
        for (i, three) in levels.windows(3).enumerate() {
            let off = three[1] - 0.5 * (three[0] + three[2]);
            assert!(off.abs() < 1.5, "{name} at key {}: {off:.1} dB", 31 + i);
        }
        let (low, high) = levels
            .iter()
            .fold((0.0f32, -99.0f32), |(l, h), x| (l.min(*x), h.max(*x)));
        assert!(high - low < 13.0, "{name}: from {low:.1} to {high:.1} dB");
    }
}

#[test]
fn it_is_silent_until_it_is_struck_and_after_it_has_rung_out() {
    let mut rig = Rig::new(RATE, &[(RUB, 0.8), (BUZZ, 1.0), (RELEASE, 0.05)]);
    assert_eq!(rms(&rig.play(0.2)), 0.0);
    assert!(rms(&rig.note(60.0, 0.8, 0.3)) > 0.01);
    rig.gate = false;
    rig.play(1.5);
    let after = rig.play(0.1);
    assert_eq!(rms(&after), 0.0, "it never comes to rest");
}

#[test]
fn a_rubbed_note_speaks_everywhere_holds_its_pitch_and_dies_away() {
    for (with, name) in [
        ("Bow", "Vibraphone bar"),
        ("Bow", "String"),
        ("Bow", "Free bar"),
        ("Wet finger", "Glass"),
        ("Stick", "Bowl"),
        ("Breath", "Glass"),
    ] {
        let spec = &Coupled::SPEC.params[RUB_WITH];
        let with_index = spec.options.iter().position(|o| *o == with).expect(with) as f32;
        for key in [36.0, 48.0, 60.0, 72.0, 84.0, 96.0] {
            for rub in [0.1, 0.5, 0.8] {
                let what = format!("{with} on {name} by {rub} at key {key}");
                let settings = [
                    (BODY, body(name)),
                    (JOINED_TO, 0.0),
                    (STRIKE, 2.0),
                    (RUB_WITH, with_index),
                    (RUB, rub),
                ];
                let mut rig = Rig::new(RATE, &settings);
                let sound = rig.note(key, 0.8, 3.0);
                let held = rms(part(&sound, RATE, 2.0, 3.0));
                assert!((0.04..0.6).contains(&held), "{what}: {held}");
                let early = db(rms(part(&sound, RATE, 0.15, 0.35)) / held);
                assert!(early > -15.0, "{what} is slow: {early:.1} dB");
                let off = cents_off(part(&sound, RATE, 0.8, 3.0), RATE, hz(key));
                // (Pressed hard, a hand takes a while to find its pitch.)
                let most = if rub > 0.6 { 12.0 } else { 5.0 };
                assert!(off.abs() < most, "{what}: {off:.1} cents off");
                rig.gate = false;
                let after = rig.play(1.0);
                assert!(rms(part(&after, RATE, 0.8, 1.0)) < held, "{what} goes on");
            }
        }
    }
}

#[test]
fn a_swinging_pan_gives_its_octave_after_the_stroke() {
    let octave = |swing: f32, from: f32| {
        let settings = [
            (BODY, body("Steel pan")),
            (JOINED_TO, 0.0),
            (SWING, swing),
            (HARDNESS, 0.0),
        ];
        let sound = Rig::new(RATE, &settings).note(60.0, 1.0, 0.6);
        let sound = part(&sound, RATE, from, from + 0.05);
        let first = tone(sound, RATE, hz(60.0) as f64);
        db((tone(sound, RATE, 2.0 * hz(60.0) as f64) / first) as f32)
    };
    // It stays in tune by that.
    for key in [48.0, 60.0, 72.0, 84.0] {
        let settings = [(BODY, body("Steel pan")), (JOINED_TO, 0.0), (SWING, 1.0)];
        let sound = Rig::new(RATE, &settings).note(key, 1.0, 0.6);
        let off = cents_off(part(&sound, RATE, 0.0, 0.6), RATE, hz(key));
        assert!(off.abs() < 10.0, "{off:.1} cents off at key {key}");
    }
    let grows = octave(1.0, 0.15) - octave(1.0, 0.0);
    let plain = octave(0.0, 0.15) - octave(0.0, 0.0);
    assert!(grows > plain + 2.0, "{grows:.1} dB against {plain:.1}");
}

/// Two octaves above the note is hardly struck: the note feeds it, it is loudest after some
/// twenty swings of the note, and it is gone before the note is.
#[test]
fn a_steel_drum_opens_after_the_stroke_and_stays_in_tune() {
    for key in [55.0, 64.0, 74.0] {
        let settings = [
            (BODY, body("Steel drum")),
            (JOINED_TO, 0.0),
            (SWING, 0.72),
            (PLACE, 0.00),
            (HARDNESS, 0.43),
        ];
        let sound = Rig::new(RATE, &settings).note(key, 1.0, 0.6);
        let swing = 1.0 / hz(key);
        let level = |times: f64, from: f32, long: f32| {
            let sound = part(&sound, RATE, from, from + long);
            db(tone(sound, RATE, times * hz(key) as f64) as f32)
        };
        let struck = level(4.0, 0.0, 4.0 * swing);
        let open = level(4.0, 18.0 * swing, 4.0 * swing);
        let late = level(4.0, 0.35, 0.03);
        assert!(
            open > struck + 6.0,
            "key {key}: {struck:.1} dB, then {open:.1}"
        );
        let (note, end) = (
            level(1.0, 18.0 * swing, 4.0 * swing),
            level(1.0, 0.35, 0.03),
        );
        assert!(
            open - late > note - end + 6.0,
            "key {key}: it falls {:.1} dB, the note {:.1}",
            open - late,
            note - end
        );
        // No fifth to be taken for the melody.
        assert!(
            level(1.498, 0.1, 0.05) < level(1.0, 0.1, 0.05) - 15.0,
            "a fifth at key {key}"
        );
        let off = cents_off(part(&sound, RATE, 0.0, 0.6), RATE, hz(key));
        assert!(off.abs() < 10.0, "{off:.1} cents off at key {key}");
    }
}

#[test]
fn it_never_runs_away() {
    // Every kind of body on every other, with the strongest of everything, and what comes in
    // as loud as it gets: no more than a good blow is loud.
    let mut rng = crate::modules::kit::Rng::new(3);
    let spec = Coupled::SPEC.params;
    for take in 0..260 {
        let rate = [8_000.0, 44_100.0, 48_000.0, 192_000.0][take % 4];
        let mut rig = Rig::new(rate, &[]);
        for (index, param) in spec.iter().enumerate().skip(1) {
            let x = rng.unit();
            // At an end of its way as often as between.
            let x = if rng.unit() < 0.4 { x.round() } else { x };
            let (min, max) = (param.min as f32, param.max as f32);
            rig.set(index, min + x * (max - min));
        }
        rig.set(BODY, (take % BODIES.len()) as f32);
        rig.set(GAIN, 1.0);
        for velocity in [1.0, 0.05, 1.0] {
            rig.gate = true;
            rig.hz = hz(127.0 * rng.unit());
            rig.velocity = velocity;
            let mut sound = rig.play(0.15);
            rig.gate = false;
            sound.extend(rig.play(0.05));
            let most = sound.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(
                sound.iter().all(|x| x.is_finite()) && most < 8.0,
                "take {take}: {most}"
            );
        }
    }
}

/// The place a door hangs at moves for as long as it creaks: that does not wind its spring up.
#[test]
fn a_moving_place_does_not_wind_up_the_spring() {
    let swing = |far: f32| {
        let settings = [
            (BODY, body("Tooth of a comb")),
            (JOINED_TO, 0.0),
            (RUB_WITH, 3.0),
            (RUB, 0.2),
            (PLACE, 0.0),
        ];
        let mut rig = Rig::new(192_000.0, &settings);
        rig.note(42.0, 1.0, 0.1);
        let mut most = 0.0f32;
        for step in 0..120 {
            rig.moves = far * (step % 2) as f32;
            assert!(rig.play(0.016).iter().all(|x| x.is_finite()));
            most = most.max(rig.node.module.voice.hand.rub.own.abs());
        }
        most
    };
    let (still, moved) = (swing(0.0), swing(1.0));
    assert!(moved < 30.0 * still, "{still} and {moved}");
}

/// What lies loose under a very low note does not land when all is still.
#[test]
fn a_loose_part_does_not_fly_for_seconds() {
    for name in ["Skin", "Free bar", "Plate"] {
        for key in [-12.0, 0.0, 12.0] {
            let settings = [(BODY, body(name)), (JOINED_TO, 0.0), (BUZZ, 0.6)];
            let mut rig = Rig::new(RATE, &settings);
            rig.note(key, 1.0, 0.3);
            rig.gate = false;
            let after = rig.play(4.0);
            let parts: Vec<f32> = after.chunks_exact(4_800).map(rms).collect();
            let last = parts.windows(2).skip(3).find(|w| w[1] > 3.0 * w[0] + 1e-3);
            assert!(last.is_none(), "{name}, key {key}: {last:?} in {parts:.4?}");
        }
    }
}

/// With nothing joined to it a body is all there is to hear, wherever the balance is.
#[test]
fn a_body_alone_is_always_heard() {
    let level = |balance: f32| {
        let settings = [(JOINED_TO, 0.0), (BALANCE, balance)];
        rms(&Rig::new(RATE, &settings).note(60.0, 0.8, 0.3))
    };
    assert_eq!(level(1.0), level(0.5));
}

#[test]
fn it_sounds_the_same_at_every_rate() {
    let level = |rate: f32| {
        let settings = [
            (BODY, body("Marimba bar")),
            (JOINED_TO, joined("Closed tube")),
        ];
        db(rms(&Rig::new(rate, &settings).note(60.0, 0.8, 0.5)))
    };
    for rate in [22_050.0, 44_100.0, 96_000.0, 192_000.0] {
        let off = level(rate) - level(RATE);
        assert!(off.abs() < 1.0, "{off:.1} dB at {rate} Hz");
    }
}

#[test]
fn a_loose_part_buzzes_as_long_as_the_body_swings_widely() {
    let highs = |buzz: f32, from: f32| {
        let settings = [
            (BODY, body("Marimba bar")),
            (JOINED_TO, 0.0),
            (NOISE, 0.0),
            (BUZZ, buzz),
        ];
        let sound = Rig::new(RATE, &settings).note(48.0, 1.0, 1.0);
        // Where the bar itself has nothing.
        let at = [2_100.0, 2_300.0, 2_500.0, 2_700.0];
        let sound = part(&sound, RATE, from, from + 0.1);
        db(at
            .iter()
            .map(|hz| tone(sound, RATE, *hz))
            .fold(0.0, f64::max) as f32)
    };
    assert!(highs(0.6, 0.1) > highs(0.0, 0.1) + 12.0);
    assert!(highs(1.0, 0.1) > highs(0.3, 0.1) + 3.0);
    // It lies still before the bar does.
    assert!(highs(0.3, 0.9) < highs(0.3, 0.1) - 20.0);
}

#[test]
fn both_ways_through_a_frame_give_the_same() {
    let each = |f: fn(f32) -> f32| -> Each { std::array::from_fn(|k| f(k as f32)) };
    let mut pair = Pair::new();
    (pair.near.used, pair.far.used) = (3, 2);
    for (body, first) in [(&mut pair.near, 1e-4f32), (&mut pair.far, 1.1e-4)] {
        let half2 = std::array::from_fn(|k| first * (1.0 + k as f32).powi(2));
        body.turn(&half2, &each(|k| 0.9999 - 0.0002 * k));
        body.strike(&each(|k| 1.0 / (1.0 + k)));
        body.join(&each(|k| (1.0 + 2.0 * k).cos()));
        body.hear(&each(|k| 1.0 - 0.03 * k), &each(|k| 1.0 + 0.01 * k), 0);
    }
    pair.join(0.02);
    pair.awake(true);
    let mut other = pair.clone();
    for turn in 0..40 {
        let blow: [f32; GRID] = std::array::from_fn(|i| if turn == 0 { i as f32 } else { 0.0 });
        let aside = blow.map(|x| 0.3 * x);
        let (mut one, mut two) = ([[0.0; GRID]; 2], [[0.0; GRID]; 2]);
        let mut rub = Rub::default();
        pair.ring(
            false,
            [&blow, &aside],
            None,
            None,
            &mut [0.0; GRID],
            &mut one,
        );
        let rubbed = &mut [0.0; GRID];
        other.ring(
            false,
            [&blow, &aside],
            Some(&mut rub),
            None,
            rubbed,
            &mut two,
        );
        for (x, y) in one.iter().flatten().zip(two.iter().flatten()) {
            assert!(
                (x - y).abs() < 2e-3 * (1.0 + x.abs()),
                "{x} {y} in turn {turn}"
            );
        }
    }
    assert!(pair.awake(false));
}
