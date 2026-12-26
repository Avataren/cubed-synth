use std::sync::Arc;

use cubed_dsp::live::ParamEdit;
use cubed_midi::{Message, MidiFile, Sequence, Sequencer, Track};

use crate::midi::{MidiBank, MidiSynth, SynthOptions, BLOCK};

const RATE: f32 = 48_000.0;
const QUARTER: u16 = 480;

struct Round {
    sequencer: Sequencer,
    synth: MidiSynth,
}

impl Round {
    /// An ocarina that plays a quarter on every beat of a bar, two a second.
    fn new() -> Round {
        let mut track = Track::new();
        for beat in 0..4 {
            let at = beat * QUARTER as u64;
            track.note(at, QUARTER as u64 / 2, 0, 72, 100);
        }
        track.add(
            0,
            Message::ProgramChange {
                channel: 0,
                program: 79,
            },
        );
        track.end = 4 * QUARTER as u64;
        let sequence = Arc::new(Sequence::new(&MidiFile::single(QUARTER, track)));
        let options = SynthOptions::default();
        let bank = MidiBank::general_midi();
        let mut synth = MidiSynth::new(bank, sequence.patches(), RATE, &options).unwrap();
        synth.rehearse(&sequence, 8);
        let mut sequencer = Sequencer::new(sequence, RATE as f64);
        sequencer.set_looped(true);
        sequencer.play();
        Round { sequencer, synth }
    }

    fn render(&mut self, blocks: usize) -> Vec<f32> {
        let mut out = Vec::new();
        for _ in 0..blocks {
            let synth = &mut self.synth;
            (self.sequencer).advance_numbered(BLOCK, |frame, number, event| {
                synth.song_event(frame, number, event);
            });
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            synth.render(&mut left, &mut right);
            out.extend(left);
        }
        out
    }

    fn played(&self) -> u64 {
        self.synth.recordings().unwrap().played
    }
}

fn peak(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0, |a, x| a.max(x.abs()))
}

#[test]
fn a_synth_is_as_new_after_the_song_was_gone_through() {
    let mut round = Round::new();
    assert!(round.synth.is_silent());
    assert_eq!(round.synth.notes_started, 0);
    assert!(round.synth.missing().list().is_empty());
    assert_eq!(peak(&round.render(1)[..0]), 0.0);
}

/// One edit, and nothing that was kept is heard again on that part: the note that sounds goes over
/// to its patch, and the next ones are made.
#[test]
fn an_edit_drops_the_recordings_of_its_part() {
    let mut round = Round::new();
    // Into the first note of the second round.
    round.render(750 + 40);
    let played = round.played();
    assert!(played >= 3, "{played}");
    assert!(round.synth.parts[0].is_awake());
    let before = peak(&round.render(4));
    let engine = round.synth.parts[0].engine();
    let _ = engine.edit_param(ParamEdit::gain(0.5));
    round.render(8);
    let after = peak(&round.render(12));
    assert!((after / before - 0.5).abs() < 0.1, "{before} {after}");
    round.render(1_500);
    assert_eq!(round.played(), played, "from now on it is live");
    assert!(peak(&round.render(190)) > before * 0.3);
}

/// A controller moved by hand: the held note follows it, and is as recorded when it is back.
#[test]
fn a_recorded_note_goes_over_to_its_patch_when_a_controller_is_moved() {
    let mut round = Round::new();
    round.render(750 + 40);
    let played = round.played();
    let before = peak(&round.render(4));
    let bright = |value| Message::ControlChange {
        channel: 0,
        controller: 74,
        value,
    };
    round.synth.message(0, bright(127));
    round.render(8);
    let after = peak(&round.render(12));
    assert!(after > before * 0.5, "{before} {after}");
    // (Not over the end of the bar, where the song puts its controllers back.)
    round.render(600);
    assert_eq!(round.played(), played, "live while it is moved");
    round.synth.message(0, bright(64));
    round.render(750);
    assert_eq!(round.played(), played + 4);
}

/// The wheel moved by hand while a note of the song sounds from memory: it goes there too.
#[test]
fn a_recorded_note_follows_the_pitch_wheel() {
    let pitch = |sound: &[f32]| {
        let up = |i: &usize| sound[*i] <= 0.0 && sound[*i + 1] > 0.0;
        let up: Vec<usize> = (0..sound.len() - 1).filter(up).collect();
        (up.len() - 1) as f32 * RATE / (up[up.len() - 1] - up[0]) as f32
    };
    let mut round = Round::new();
    round.render(750 + 20);
    let still = pitch(&round.render(25));
    let bend = Message::PitchBend {
        channel: 0,
        value: 8191,
    };
    round.synth.message(0, bend);
    round.render(5);
    let bent = pitch(&round.render(25));
    let ratio = 2f32.powf(2.0 / 12.0);
    assert!((bent / still / ratio - 1.0).abs() < 0.02, "{still} {bent}");
}
