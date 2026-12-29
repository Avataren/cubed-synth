//! The two chip nodes, `sid` and `opl`, played as a keyboard plays them: MIDI in, wave out.

#![cfg(feature = "songs")]

#[path = "common/midi_bank.rs"]
mod midi_bank;

use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::PortId;
use cubed_midi::Message;
use cubed_mixer::midi::{MidiBank, MidiSynth, SynthOptions};
use cubed_mixer::songs::Pool;
use cubed_tracker::native::PatchInfo;
use midi_bank::{cc, cents, frequency, play, synth, LEVEL, RATE};
use serde_json::{json, Value};

/// Next to a sine on both chips, at its full level at once and gone soon after the key. (An 8580: a
/// 6581's notes begin with a thump, which moves the zero crossings.)
const PURE: [(&str, &str); 2] = [
    (
        "sid",
        "chip=1 w1_wave=17 attack=0 decay=0 sustain=15 release=0",
    ),
    (
        "opl",
        "op1_level=0 op2_attack=15 op2_sustain=15 op2_release=11",
    ),
];

/// A patch of this node alone, with the wires to it that a patch makes by itself.
fn patch(node: &str) -> Value {
    let mut patch = midi_bank::Patch::new(node);
    let (osc, env, mixer) = (patch.osc.clone(), patch.env.clone(), patch.mixer.clone());
    patch.doc.remove_node(&osc).unwrap();
    patch.doc.remove_node(&env).unwrap();
    let chip = patch.doc.add_node(node).unwrap();
    patch.doc.rename_node(&chip, "Chip").unwrap();
    // (Of the AdLib chip's two sides the left one: both are in the middle.)
    patch.connect(&chip, &mixer, PortId::AudioInput0, 1.0, 2);
    patch.json()
}

/// A synth that plays a chip node with these settings on the first channel.
fn chip(node: &str, settings: &str, playing: Value) -> MidiSynth {
    play_patch(patch(node), node, settings, playing)
}

fn play_patch(patch: Value, node: &str, settings: &str, playing: Value) -> MidiSynth {
    let set = settings.split_whitespace().map(|setting| {
        let (key, value) = setting.split_once('=').unwrap();
        json!(["Chip", key, value.parse::<f64>().unwrap()])
    });
    let mut program = json!({"program": 0, "name": "chip", "patch": node, "reverb": 0.0,
        "chorus": 0.0, "dynamics": 0.0, "set": set.collect::<Vec<_>>()});
    for (key, value) in playing.as_object().unwrap() {
        program[key] = value.clone();
    }
    let kit = json!({"program": 0, "name": "kit",
        "keys": [{"key": 35, "name": "drum", "patch": node, "reverb": 0.0}]});
    let bank = json!({"name": "test", "level": LEVEL, "patches": {node: patch},
        "programs": [program], "kits": [kit]});
    let bank = MidiBank::parse(&bank.to_string()).unwrap();
    synth(&bank, 1, &SynthOptions::default())
}

fn on(key: u8) -> Message {
    Message::NoteOn {
        channel: 0,
        key,
        velocity: 100,
    }
}

fn off(key: u8) -> Message {
    Message::NoteOff {
        channel: 0,
        key,
        velocity: 0,
    }
}

fn at(seconds: f32) -> usize {
    (seconds * RATE) as usize
}

fn part(sound: &[f32], from: f32, until: f32) -> &[f32] {
    &sound[at(from)..at(until)]
}

fn loudest(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |most, x| most.max(x.abs()))
}

/// Every key has its pitch from its first frame on, and held. (To 2.5 cents: that is how finely an
/// F-number of the AdLib chip has them.)
#[test]
fn every_key_is_in_tune_from_its_start() {
    for (node, pure) in PURE {
        for key in (36..=100).step_by(8) {
            let mut synth = chip(node, pure, json!({}));
            let x = play(&mut synth, at(1.1), &[(at(0.1), on(key))]);
            // (Four periods and more of the lowest.)
            for (from, until, most) in [(0.103, 0.17, 6.0), (0.17, 0.25, 4.0), (0.5, 1.1, 2.6)] {
                let off = cents(frequency(part(&x, from, until), RATE), f64::from(key));
                assert!(
                    off.abs() < most,
                    "{node}, key {key}, {from} s: {off:.1} cents"
                );
            }
        }
    }
}

/// The pitch wheel moves a note that is held, two semitones at its ends.
#[test]
fn the_pitch_wheel_bends() {
    for (node, pure) in PURE {
        let mut synth = chip(node, pure, json!({}));
        let bend = |value| Message::PitchBend { channel: 0, value };
        let song = [(0, on(69)), (at(0.3), bend(8191)), (at(0.6), bend(-8192))];
        let x = play(&mut synth, at(0.9), &song);
        for (from, semitones) in [(0.05, 0.0), (0.4, 2.0), (0.7, -2.0)] {
            let off = cents(
                frequency(part(&x, from, from + 0.2), RATE),
                69.0 + semitones,
            );
            assert!(
                off.abs() < 4.0,
                "{node}, {semitones} semitones: {off:.1} cents"
            );
        }
    }
}

/// One note at a time, tied, struck again and with a glide, whatever `restart` says: the note that
/// follows is heard, at its own pitch.
#[test]
fn one_voice_goes_from_note_to_note() {
    for (node, pure) in PURE {
        for restart in 0..if node == "sid" { 3 } else { 1 } {
            let mut set = pure.to_string();
            if node == "sid" {
                set += &format!(" restart={restart}");
            }
            for legato in [false, true] {
                for glide in [0.0, 0.05] {
                    let what = format!("{node} restart {restart} legato {legato} glide {glide}");
                    let playing = json!({"mono": true, "legato": legato, "glide": glide});
                    let mut synth = chip(node, &set, playing);
                    let song = [
                        (0, on(60)),
                        (at(0.3), on(67)),
                        (at(0.31), off(60)),
                        (at(0.6), on(72)),
                        (at(0.8), off(72)),
                        (at(1.0), off(67)),
                    ];
                    let x = play(&mut synth, at(1.5), &song);
                    for (from, key) in [(0.05, 60), (0.45, 67), (0.7, 72), (0.9, 67)] {
                        let off =
                            cents(frequency(part(&x, from, from + 0.09), RATE), f64::from(key));
                        assert!(off.abs() < 6.0, "{what}, {key}: {off:.1} cents");
                    }
                    let gone = loudest(part(&x, 1.3, 1.5));
                    assert!(gone < 1e-4, "{what}: {gone} is left");
                }
            }
        }
    }
}

/// One note at a time is one chip: the next note is struck on it as the last has left it, held or
/// let go, and `restart` says how. From nothing the slow attack begins at zero, as the chip does it
/// begins where the envelope stands. A hard restart has two frames first in which the old sound goes
/// (the chip's envelope may wait 33 of the 40 ms before it falls), and then begins at zero.
#[test]
fn a_new_note_begins_as_restart_says() {
    let set = "chip=1 w1_wave=17 attack=9 decay=0 sustain=15 release=9 restart=";
    for playing in [
        json!({"mono": true, "legato": false}),
        json!({"polyphony": 1}),
    ] {
        for held in [true, false] {
            let early = |restart: u8| {
                let mut synth = chip("sid", &format!("{set}{restart}"), playing.clone());
                let mut song = vec![(0, on(60)), (at(0.6), on(67))];
                if !held {
                    song.insert(1, (at(0.55), off(60)));
                }
                let x = play(&mut synth, at(1.0), &song);
                let from = if restart == 2 { 0.642 } else { 0.615 };
                (
                    loudest(part(&x, from, from + 0.012)),
                    loudest(part(&x, 0.95, 1.0)),
                )
            };
            let what = format!("{playing}, held {held}");
            let [nothing, chip, hard] = [0, 1, 2].map(early);
            assert!(chip.0 > 0.4 * chip.1, "{what}: {chip:?} as the chip does");
            assert!(
                nothing.0 < 0.3 * nothing.1,
                "{what}: {nothing:?} from nothing"
            );
            assert!(
                hard.0 < 0.15 * hard.1,
                "{what}: {hard:?} after a hard restart"
            );
        }
    }
}

/// Both chips in one patch, and two of a kind. (The patch wires pitch and gate by itself.)
#[test]
fn two_chips_play_in_one_patch() {
    for (node, pure) in PURE {
        for other in ["sid", "opl"] {
            let mut doc = PatchDoc::from_json(&patch(node).to_string()).unwrap();
            let nodes = doc.nodes();
            let mixer = &nodes.iter().find(|n| n.type_name == "mixer").unwrap().id;
            let second = doc.add_node(other).unwrap();
            let settings = PURE.iter().find(|p| p.0 == other).unwrap().1;
            for setting in settings.split_whitespace() {
                let (key, value) = setting.split_once('=').unwrap();
                let value = json!(value.parse::<f64>().unwrap());
                doc.set_param(&second, key, &value).unwrap();
            }
            doc.set_param(&second, "detune_semi", &json!(7)).unwrap();
            let (from, to) = (PortId::AudioOutput0, PortId::AudioInput0);
            doc.connect(&second, from, mixer, to, 1.0, 2, 0).unwrap();
            let mut synth = play_patch(doc.into_value(), node, pure, json!({}));
            let x = play(&mut synth, at(1.5), &[(0, on(57)), (at(1.0), off(57))]);
            let strong = |hz: f32| {
                let (mut re, mut im) = (0.0, 0.0);
                for (i, x) in part(&x, 0.5, 1.0).iter().enumerate() {
                    let (sin, cos) = (i as f32 / RATE * hz * std::f32::consts::TAU).sin_cos();
                    (re, im) = (re + x * cos, im + x * sin);
                }
                re.hypot(im)
            };
            let (one, two) = (strong(220.0), strong(329.63));
            let what = format!("{node} and {other}: {one} and {two}");
            assert!(one > 100.0 && two > 100.0, "{what}");
            assert!(loudest(part(&x, 1.4, 1.5)) < 1e-4, "{what}: it hangs");
        }
    }
}

/// Struck sixteen times a second, a key sounds as loud each time.
#[test]
fn a_note_repeated_quickly_is_heard_every_time() {
    for (node, pure) in PURE {
        for restart in 0..if node == "sid" { 3 } else { 1 } {
            for mono in [false, true] {
                let mut set = pure.to_string();
                if node == "sid" {
                    set += &format!(" restart={restart}");
                }
                let mut synth = chip(node, &set, json!({"mono": mono, "legato": false}));
                let song: Vec<_> = (0..32)
                    .flat_map(|i| {
                        let from = i as f32 / 16.0;
                        [(at(from), on(60)), (at(from + 0.045), off(60))]
                    })
                    .collect();
                let x = play(&mut synth, at(2.5), &song);
                let loud: Vec<f32> = (0..32)
                    .map(|i| loudest(part(&x, i as f32 / 16.0, i as f32 / 16.0 + 0.06)))
                    .collect();
                let (low, high) = loud.iter().fold((f32::MAX, 0.0f32), |(low, high), x| {
                    (low.min(*x), high.max(*x))
                });
                let what = format!("{node} restart {restart} mono {mono}: {low} to {high}");
                assert!(low > 0.8 * high && high > 0.05, "{what}");
                assert!(loudest(part(&x, 2.3, 2.5)) < 1e-4, "{what}: it hangs");
            }
        }
    }
}

/// A song gives a note a voice that has rung out before it takes one whose key is down: a held note
/// stays while others come and go.
#[test]
fn a_song_does_not_take_a_held_note_for_one_that_has_rung_out() {
    // (As a node has them that was added in an editor: all of its settings are in the patch.)
    for (node, set) in [
        ("sid", ["decay", "release"]),
        ("opl", ["op1_decay", "op2_release"]),
    ] {
        let mut doc = PatchDoc::from_json(&patch(node).to_string()).unwrap();
        let nodes = doc.nodes();
        let id = &nodes.iter().find(|n| n.type_name == node).unwrap().id;
        for key in set {
            doc.set_param(id, key, &json!(8)).unwrap();
        }
        let info = PatchInfo::parse(&doc.into_value().to_string()).unwrap();
        let frames = f64::from(RATE) * info.max_release_ms / 1000.0;
        let mut pool = Pool::new(info.daw_voices, frames as u64);
        let held = pool.allocate(0).voice;
        pool.mark_active(held, 0);
        for note in 1..40 {
            let now = at(0.2 * note as f32) as u64;
            let taken = pool.allocate(now);
            assert!(!taken.stolen_held, "{node}: note {note} takes the held one");
            pool.mark_active(taken.voice, now);
            pool.release(taken.voice, now + 4_800);
        }
    }
}

/// Keys, sustain pedal and more notes than there are voices, at random: in the end no voice is left.
#[test]
fn no_voice_hangs() {
    let sets = [
        ("sid", "restart=2 release=3"),
        (
            "sid",
            "restart=1 attack=6 release=9 wave_rows=3 wave_loop=1 w2_note=4 w3_note=7",
        ),
        ("opl", "op1_release=0 op2_release=0"),
        (
            "opl",
            "mode=2 op1_release=6 op4_release=5 rows=3 loop=1 a2_note=4 a3_note=7",
        ),
    ];
    for (node, set) in sets {
        for mono in [false, true] {
            let mut synth = chip(node, set, json!({"mono": mono, "polyphony": 4}));
            let mut dice = 0x2545_f491u32;
            let mut next = |below: u32| {
                dice ^= dice << 13;
                dice ^= dice >> 17;
                dice ^= dice << 5;
                dice % below
            };
            let mut song = Vec::new();
            let mut now = 0;
            for _ in 0..400 {
                now += next(3_000) as usize;
                song.push((
                    now,
                    match next(9) {
                        0 => cc(0, 64, 127),
                        1 => cc(0, 64, 0),
                        2..=5 => on(48 + next(24) as u8),
                        _ => off(48 + next(24) as u8),
                    },
                ));
            }
            now += 1;
            song.push((now, cc(0, 64, 0)));
            song.extend((48..72).map(|key| (now, off(key))));
            let x = play(&mut synth, now + at(3.0), &song);
            assert!(
                x.iter().all(|x| x.abs() < 4.0),
                "{node} {set}: {}",
                loudest(&x)
            );
            assert_eq!(synth.voices(), 0, "{node} {set}, mono {mono}");
            assert!(
                loudest(&x[now + at(2.8)..]) < 1e-5,
                "{node} {set}, mono {mono}"
            );
        }
    }
}
