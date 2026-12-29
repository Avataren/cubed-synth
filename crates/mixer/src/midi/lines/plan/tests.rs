use cubed_midi::message::cc;
use cubed_midi::{Message, MidiFile, Sequence, Track};

use super::*;

/// Ticks of a quarter, two a second: a tick is a millisecond.
const QUARTER: u16 = 500;

/// A song of notes: when they begin and end, in ms, key and velocity.
fn song(notes: &[(u64, u64, u8, u8)], more: &[(u64, Message)]) -> Lines {
    let mut track = Track::new();
    for &(at, to, key, velocity) in notes {
        track.note(at, to - at, 0, key, velocity);
    }
    for (at, message) in more {
        track.add(*at, *message);
    }
    track.end = 10_000;
    Lines::of(&Sequence::new(&MidiFile::single(QUARTER, track)))
}

/// How every note but the first is joined, by the notes that say so.
fn joins(lines: &Lines) -> Vec<(u8, Join)> {
    let tie = |(_, step): &(u32, Step)| match step {
        Step::Starts { joins, .. } => joins.map(|tie| (tie.from, tie.join)),
        Step::Ends { .. } => None,
    };
    lines.steps.iter().filter_map(tie).collect()
}

fn control(controller: u8, value: u8) -> Message {
    Message::ControlChange {
        channel: 0,
        controller,
        value,
    }
}

#[test]
fn notes_that_touch_are_slurred_and_repeated_ones_tongued() {
    use Join::{Slurred, Tongued};
    let line = song(
        &[
            // A little over each other, as fingers play.
            (0, 420, 60, 90),
            (400, 800, 62, 90),
            // End to end.
            (800, 1200, 62, 90),
            (1200, 1590, 64, 90),
            // Ten milliseconds between them, of four hundred.
            (1600, 2000, 65, 90),
            // An accent.
            (2000, 2400, 67, 120),
            // A grace note and what it is for.
            (2400, 2450, 65, 60),
            (2440, 2900, 67, 100),
        ],
        &[],
    );
    let expected = [
        (60, Slurred),
        (62, Tongued),
        (62, Slurred),
        (64, Slurred),
        (65, Tongued),
        (67, Slurred),
        (65, Slurred),
    ];
    assert_eq!(joins(&line), expected);
}

#[test]
fn a_note_knows_when_the_next_one_comes_and_does_not_end_before() {
    let line = song(&[(0, 385, 60, 90), (400, 800, 62, 90)], &[]);
    let (first, second) = (line.steps[0].1, line.steps[2].1);
    let Step::Starts {
        joins: None,
        next: Some((seconds, tie)),
    } = first
    else {
        panic!("{first:?}");
    };
    assert!((seconds - 0.4).abs() < 1e-5);
    assert_eq!((tie.from, tie.join), (60, Join::Slurred));
    let Step::Ends { key: 60, until } = line.steps[1].1 else {
        panic!("{:?}", line.steps[1]);
    };
    assert!((until - 0.015).abs() < 1e-5);
    let last = Step::Starts {
        joins: Some(tie),
        next: None,
    };
    assert_eq!(second, last);
    // By the event's number alone.
    let event = line.steps[1].0;
    assert_eq!(line.at(event).count(), 1);
    assert_eq!(line.at(1000).count(), 0);
}

#[test]
fn what_is_played_detached_stays_detached() {
    // Half of every step is silence.
    let short: Vec<_> = (0..8)
        .map(|i| (i * 120, i * 120 + 60, 60 + i as u8, 90))
        .collect();
    assert!(joins(&song(&short, &[])).is_empty());
    // A gap that would be nothing in a slow line is a fifth of a fast one.
    let light: Vec<_> = (0..8)
        .map(|i| (i * 120, i * 120 + 95, 60 + i as u8, 90))
        .collect();
    assert!(joins(&song(&light, &[])).is_empty());
}

#[test]
fn chords_and_second_voices_are_left_alone() {
    // A chord after a chord.
    let chords = [
        (0, 400, 60, 90),
        (0, 400, 64, 90),
        (400, 800, 62, 90),
        (405, 800, 65, 90),
    ];
    assert!(joins(&song(&chords, &[])).is_empty());
    // A note that is held under two others.
    let held = [(0, 1000, 48, 90), (200, 400, 60, 90), (400, 600, 62, 90)];
    assert!(joins(&song(&held, &[])).is_empty());
    // One that ends inside the other, and one that stays for half of it.
    assert!(joins(&song(&[(0, 500, 60, 90), (450, 480, 62, 90)], &[])).is_empty());
    assert!(joins(&song(&[(0, 500, 60, 90), (300, 900, 62, 90)], &[])).is_empty());
    // A leap of more than an octave.
    assert!(joins(&song(&[(0, 400, 60, 90), (400, 800, 73, 90)], &[])).is_empty());
}

#[test]
fn a_pedal_and_another_program_end_a_line() {
    let two = [(100, 500, 60, 90), (500, 900, 62, 90)];
    assert_eq!(joins(&song(&two, &[])).len(), 1);
    let pedal = [(50, control(cc::SUSTAIN, 127))];
    assert!(joins(&song(&two, &pedal)).is_empty());
    let change = Message::ProgramChange {
        channel: 0,
        program: 71,
    };
    assert!(joins(&song(&two, &[(300, change)])).is_empty());
    assert!(joins(&song(&two, &[(480, control(cc::ALL_SOUND_OFF, 0))])).is_empty());
}

#[test]
fn a_channel_in_mono_mode_joins_what_it_carries_over() {
    let mono = [(0, control(cc::MONO, 1))];
    // Even far over each other: it can only be a line.
    let line = song(&[(10, 900, 60, 90), (400, 1200, 62, 90)], &mono);
    assert_eq!(joins(&line), [(60, Join::Slurred)]);
}

#[test]
fn a_drum_channel_has_no_lines() {
    let mut track = Track::new();
    track.note(0, 400, 9, 40, 90);
    track.note(400, 400, 9, 41, 90);
    let lines = Lines::of(&Sequence::new(&MidiFile::single(QUARTER, track)));
    assert!(lines.steps.is_empty());
}
