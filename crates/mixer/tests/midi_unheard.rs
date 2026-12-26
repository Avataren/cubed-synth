//! What a MIDI synth that is told to gives up because nobody hears it: notes that die away far
//! under the rest of the music ([`SynthOptions::unheard_db`]). Every test plays the same messages
//! to a synth that lets each voice ring to its end, and looks at what is missing.

#![cfg(feature = "songs")]

#[path = "common/midi_bank.rs"]
mod midi_bank;

use cubed_midi::Message;
use cubed_mixer::midi::{LiveSounds, MidiBank, MidiSynth, MidiSynthSource, SynthOptions, BLOCK};
use cubed_mixer::{Source, SourceEvent};
use midi_bank::{bank, cc, synth, RATE};
use serde_json::json;

const SECOND: usize = RATE as usize;

fn options(unheard_db: Option<f32>) -> SynthOptions {
    SynthOptions {
        unheard_db,
        ..SynthOptions::default()
    }
}

fn on(channel: u8, key: u8, velocity: u8) -> Message {
    Message::NoteOn {
        channel,
        key,
        velocity,
    }
}

fn off(channel: u8, key: u8) -> Message {
    Message::NoteOff {
        channel,
        key,
        velocity: 64,
    }
}

/// What a synth put out, the louder side of each block, and how many voices it had.
struct Heard {
    sound: Vec<[f32; 2]>,
    voices: Vec<usize>,
}

impl Heard {
    fn peak(&self, from: usize, to: usize) -> f32 {
        let span = &self.sound[from.min(self.sound.len())..to.min(self.sound.len())];
        span.iter().flatten().fold(0.0, |m, x| m.max(x.abs()))
    }
}

/// Plays `frames`, each message at the block its frame is in; `at` may do more to the synth.
fn play(
    synth: &mut MidiSynth,
    frames: usize,
    messages: &[(usize, Message)],
    at: impl Fn(&mut MidiSynth, usize),
) -> Heard {
    let mut heard = Heard {
        sound: Vec::new(),
        voices: Vec::new(),
    };
    let mut messages = messages.to_vec();
    messages.sort_by_key(|(frame, _)| *frame);
    let mut messages = messages.into_iter().peekable();
    while heard.sound.len() < frames {
        let block = heard.sound.len();
        while let Some((frame, message)) = messages.next_if(|(at, _)| *at < block + BLOCK) {
            synth.message(frame.saturating_sub(block), message);
        }
        at(synth, block);
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        synth.render(&mut left, &mut right);
        let frames = left.into_iter().zip(right);
        heard.sound.extend(frames.map(|(l, r)| [l, r]));
        heard.voices.push(synth.voices());
    }
    heard
}

/// The same music with every voice to its end, and with those given up that are 66 dB under.
fn both(
    build: impl Fn(&SynthOptions) -> MidiSynth,
    frames: usize,
    messages: &[(usize, Message)],
    at: impl Fn(&mut MidiSynth, usize),
) -> [Heard; 2] {
    [None, Some(66.0)].map(|db| play(&mut build(&options(db)), frames, messages, &at))
}

/// The nearest that what is missing comes to the mix of its moment and the tenth of a second
/// before, in dB; and when that is.
fn nearest([whole, cut]: &[Heard; 2]) -> (f32, f32) {
    let window = SECOND / 10;
    let mut nearest = (f32::NEG_INFINITY, 0.0);
    for from in (0..whole.sound.len()).step_by(BLOCK) {
        let to = (from + BLOCK).min(whole.sound.len());
        let pairs = whole.sound[from..to].iter().zip(&cut.sound[from..to]);
        let lost = pairs.fold(0.0f32, |m, (a, b)| {
            m.max((a[0] - b[0]).abs()).max((a[1] - b[1]).abs())
        });
        if lost > 0.0 {
            let mix = whole.peak(from.saturating_sub(window), to).max(1e-9);
            let db = 20.0 * (lost / mix).log10();
            if db > nearest.0 {
                nearest = (db, from as f32 / RATE);
            }
        }
    }
    nearest
}

fn is_same([whole, cut]: &[Heard; 2]) -> bool {
    whole.sound == cut.sound
}

/// A loud note on channel 0 and, on channel 1, one that takes seconds to die away.
fn loud_and_long() -> MidiBank {
    bank(
        json!([
            {"program": 0, "patch": "tone"},
            {"program": 1, "patch": "tone", "set": [["Env", "release", 4.0], ["Env", "shape", 1]]},
        ]),
        json!([]),
    )
}

fn pair(options: &SynthOptions) -> MidiSynth {
    let mut synth = synth(&loud_and_long(), 2, options);
    synth.message(
        0,
        Message::ProgramChange {
            channel: 1,
            program: 1,
        },
    );
    synth
}

#[test]
fn a_tail_is_given_up_once_it_is_lost_under_the_rest() {
    let tail = [(0, cc(1, 7, 64)), (4800, on(1, 72, 40)), (9600, off(1, 72))];
    let over = [(0, on(0, 48, 127))].into_iter().chain(tail);
    let heard = both(pair, 8 * SECOND, &over.collect::<Vec<_>>(), |_, _| {});
    let blocks = |heard: &Heard| heard.voices.iter().filter(|n| **n == 2).count();
    let [whole, cut] = [blocks(&heard[0]), blocks(&heard[1])];
    assert!(cut * 10 < whole * 9, "{cut} blocks of {whole}");
    assert!(nearest(&heard).0 < -60.0, "{:?}", nearest(&heard));
    // Alone, nothing hides it.
    assert!(is_same(&both(pair, 8 * SECOND, &tail, |_, _| {})));
}

#[test]
fn a_note_that_a_key_or_a_pedal_holds_is_never_given_up() {
    // Far under the loud one.
    let quiet = [
        (0, cc(1, 7, 6)),
        (0, cc(1, 64, 127)),
        (0, on(0, 48, 127)),
        (4800, on(1, 72, 10)),
        (9600, on(1, 76, 10)),
        (14400, off(1, 76)),
    ];
    let heard = both(pair, 2 * SECOND, &quiet, |_, _| {});
    assert!(is_same(&heard));
    assert_eq!(heard[1].voices.last(), Some(&3));
}

#[test]
fn a_channel_turned_down_or_muted_for_a_while_comes_back_with_its_tails() {
    let struck = [
        (0, on(0, 48, 127)),
        (4800, on(1, 72, 127)),
        (9600, off(1, 72)),
    ];
    let half = SECOND / 2;
    let turned = [(half, cc(1, 11, 0)), (half + SECOND, cc(1, 11, 127))];
    let messages: Vec<_> = struck.into_iter().chain(turned).collect();
    let until = 2 * SECOND;
    assert!(is_same(&both(pair, until, &messages, |_, _| {})));
    let mute = |synth: &mut MidiSynth, frame: usize| {
        let muted = (half..half + SECOND).contains(&frame);
        synth.set_audible(if muted { !0b10 } else { !0 });
    };
    let heard = both(pair, until, &struck, mute);
    assert!(is_same(&heard));
    assert_eq!(heard[1].voices.last(), Some(&2));
}

/// Who plays by hand hears each note die away, whatever the options say.
#[test]
fn a_synth_played_by_hand_lets_every_voice_ring() {
    let bank = loud_and_long();
    let sounds = LiveSounds::new()
        .program(0, (0, 0), 0)
        .program(1, (0, 0), 1);
    let messages = [
        (0, [0xB1, 7, 30]),
        (0, [0x90, 48, 127]),
        (4800, [0x91, 72, 100]),
        (9600, [0x81, 72, 64]),
    ];
    let played = |unheard_db| {
        let options = options(unheard_db);
        let mut source = MidiSynthSource::build(&bank, &sounds, RATE, &options).unwrap();
        let mut sound = Vec::new();
        for block in (0..6 * SECOND).step_by(BLOCK) {
            for (at, message) in messages {
                if (block..block + BLOCK).contains(&at) {
                    source.event(SourceEvent::Midi(message));
                }
            }
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            source.render(&mut left, &mut right);
            sound.extend(left);
        }
        sound
    };
    assert!(played(None).iter().any(|x| x.abs() > 0.01));
    assert!(played(None) == played(Some(66.0)));
    // In a song the same tail is given up, so this could have been heard.
    let tail = [
        (0, cc(1, 7, 30)),
        (0, on(0, 48, 127)),
        (4800, on(1, 72, 100)),
        (9600, off(1, 72)),
    ];
    assert!(!is_same(&both(pair, 6 * SECOND, &tail, |_, _| {})));
}

/// A note, its bank and program on a channel of its own, struck at half a second and let go after
/// `gate` seconds. No reverb and no chorus.
fn note(channel: u8, bank: (u8, u8), program: u8, key: u8, gate: f32) -> Vec<(usize, Message)> {
    let at = SECOND / 2;
    vec![
        (0, cc(channel, 0, bank.0)),
        (0, cc(channel, 32, bank.1)),
        (0, Message::ProgramChange { channel, program }),
        (0, cc(channel, 91, 0)),
        (0, cc(channel, 93, 0)),
        (at, on(channel, key, 100)),
        (at + (gate * RATE) as usize, off(channel, key)),
    ]
}

/// The bank everybody hears, with sounds that swell, pause, ring for long or go through an
/// amplifier, alone and over a loud organ chord.
#[test]
fn what_is_given_up_of_real_sounds_is_far_under_the_music() {
    let chord = [36, 43, 48, 52, 55, 60];
    let mut organ = note(0, (0, 0), 16, chord[0], 9.0);
    organ.retain(|(_, m)| !matches!(m, Message::NoteOn { .. } | Message::NoteOff { .. }));
    organ.extend(chord.map(|key| (0, on(0, key, 127))));
    let crash = note(9, (0, 0), 0, 49, 0.1);
    let mut swelled = crash.clone();
    swelled.push((0, cc(9, 11, 0)));
    swelled.extend((0..64).map(|i| (SECOND / 2 + i * SECOND / 50, cc(9, 11, 2 * i as u8))));
    let mut dipped = crash.clone();
    dipped.extend([(33600, cc(9, 11, 0)), (36480, cc(9, 11, 127))]);
    let scenes = [
        ("scratch", note(1, (4, 0), 124, 60, 0.1)),
        ("car passing", note(1, (3, 0), 125, 60, 2.0)),
        ("wind chimes", note(1, (5, 0), 124, 60, 0.1)),
        ("bell tree", note(9, (0, 0), 0, 84, 0.1)),
        ("vibraslap", note(9, (0, 0), 0, 58, 0.1)),
        ("cymbal of kit 24", note(9, (0, 0), 24, 52, 0.1)),
        ("crash", crash),
        ("a crash that is swelled in", swelled),
        ("a crash with a dip", dipped),
        ("piano", note(2, (0, 0), 0, 60, 0.05)),
        ("harp", note(2, (0, 0), 46, 60, 0.05)),
        ("tubular bells", note(2, (0, 0), 14, 60, 0.05)),
        ("vibraphone", note(2, (0, 0), 11, 60, 0.05)),
        ("distorted guitar", note(3, (0, 0), 30, 52, 0.3)),
        ("sitar", note(3, (0, 0), 104, 60, 0.1)),
    ];
    for (name, scene) in scenes {
        for over in [false, true] {
            let mut messages = scene.clone();
            if over {
                messages.extend(organ.iter().copied());
            }
            let mut sounds = LiveSounds::new();
            for (_, message) in &messages {
                if let Message::ProgramChange { channel, program } = *message {
                    let bank = [0, 32].map(|which| {
                        let set = messages.iter().find_map(|(_, m)| match *m {
                            Message::ControlChange {
                                channel: c,
                                controller,
                                value,
                            } if c == channel && controller == which => Some(value),
                            _ => None,
                        });
                        set.unwrap_or(0)
                    });
                    sounds = match channel {
                        9 => sounds.kit(9, program, !0),
                        _ => sounds.program(channel, (bank[0], bank[1]), program),
                    };
                }
            }
            let build = |options: &SynthOptions| {
                MidiSynth::new(MidiBank::general_midi(), sounds.uses(), RATE, options).unwrap()
            };
            let heard = both(build, 6 * SECOND, &messages, |_, _| {});
            let (nearest, when) = nearest(&heard);
            let voices = heard.each_ref().map(|h| h.voices.iter().sum::<usize>());
            println!("{name:30} over {over:5} {nearest:7.1} dB at {when:.2} s, voices {voices:?}");
            assert!(
                nearest < -50.0,
                "{name}, over {over}: {nearest} dB at {when} s"
            );
        }
    }
}

/// What starts softly and swells, by its patch or by its channel, is not over because its first
/// moments are lost under the music: it would be missing as a whole.
#[test]
fn what_has_yet_to_swell_is_not_given_up() {
    let mut organ = note(0, (0, 0), 16, 36, 9.0);
    organ.truncate(5);
    organ.extend([36, 43, 48, 52, 55, 60].map(|key| (0, on(0, key, 110))));
    let sounds = LiveSounds::new()
        .kit(9, 0, !0)
        .kit(9, 24, !0)
        .program(0, (0, 0), 16)
        .program(1, (3, 0), 125)
        .program(2, (0, 0), 14)
        .program(3, (0, 0), 46);
    let struck = SECOND / 2;
    let mut scenes = Vec::new();
    for volume in [127, 110, 90, 80, 64, 50, 40] {
        for (name, channel, mut scene) in [
            ("reversed cymbal", 9, note(9, (0, 0), 24, 52, 0.1)),
            ("car passing", 1, note(1, (3, 0), 125, 60, 0.1)),
        ] {
            scene.push((0, cc(channel, 7, volume)));
            scenes.push((format!("{name}, volume {volume}"), scene));
        }
    }
    for low in [2, 5, 10] {
        for (name, channel, scene) in [
            ("crash", 9, note(9, (0, 0), 0, 49, 0.1)),
            ("bells let go", 2, note(2, (0, 0), 14, 60, 0.1)),
            ("a harp let go", 3, note(3, (0, 0), 46, 60, 0.1)),
        ] {
            // By the expression pedal and by the volume.
            for (by, full) in [(11, 127), (7, 100)] {
                let mut scene = scene.clone();
                scene.push((0, cc(channel, by, low)));
                let rise = (1..=16).map(|i| {
                    let value = (low + i as u8 * 8).min(full);
                    (struck * 2 + i * 960, cc(channel, by, value))
                });
                scene.extend(rise);
                scenes.push((format!("{name}, swelled in by {by} from {low}"), scene));
            }
        }
    }
    let mut missing = Vec::new();
    for (name, mut messages) in scenes {
        messages.extend(organ.iter().copied());
        let build = |options: &SynthOptions| {
            MidiSynth::new(MidiBank::general_midi(), sounds.uses(), RATE, options).unwrap()
        };
        let (nearest, when) = nearest(&both(build, 4 * SECOND, &messages, |_, _| {}));
        println!("{name:40} {nearest:7.1} dB at {when:.2} s");
        if nearest > -50.0 {
            missing.push(format!("{name}: {nearest:.1} dB of the mix at {when:.2} s"));
        }
    }
    assert!(missing.is_empty(), "{missing:#?}");
}
