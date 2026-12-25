//! Another program under a running sequencer (`NativePlayer::swap_program`), and slots that
//! keep what a note is struck with apart from its level (`NativePlayer::set_apart`).
#![cfg(feature = "native")]

use std::sync::Arc;

use cubed_tracker::native::*;
use cubed_tracker::Loop;

const RATE: f32 = 48_000.0;

#[derive(Default)]
struct Seen {
    rows: Vec<RowInfo>,
    said: Vec<(usize, String)>,
}

impl NativeObserver for Seen {
    fn row(&mut self, info: &RowInfo) {
        self.rows.push(*info);
    }

    fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
        let text = match command {
            NativeCommand::NoteOn { midi, velocity, .. } => format!("on {midi} {velocity}"),
            NativeCommand::Retrigger { velocity, .. } => format!("again {velocity}"),
            NativeCommand::Volume { volume, .. } => format!("level {volume:.2}"),
            _ => return,
        };
        self.said.push((ctx.row, text));
    }

    fn velocity(&mut self, ctx: &NativeCtx, velocity: f64) {
        self.said.push((ctx.row, format!("struck {velocity:.2}")));
    }
}

/// Patterns by name and length, each in its place of the order list.
fn song(patterns: &[(&str, u32)], order: &str, tracks: usize) -> NativeSong {
    let mut song = NativeSong::empty();
    song.patterns = patterns
        .iter()
        .map(|(id, rows)| Arc::new(NativePattern::new(id.to_string(), "P", *rows, tracks)))
        .collect();
    song.sequence = order.chars().map(String::from).collect();
    song.current_pattern_id = song.sequence.first().cloned();
    song
}

fn program(song: &NativeSong) -> NativeProgram {
    NativeProgram::build(song).unwrap()
}

/// Plays until `count` rows have started.
fn run(player: &mut NativePlayer, seen: &mut Seen, count: usize) {
    let mut until = player.status().frame;
    while seen.rows.len() < count && !player.finished() {
        until += 32;
        player.advance_to(until, seen);
    }
}

/// The rows after a swap that comes when `at` rows have started, as `pattern.row`.
fn swapped(
    (from, to): (&NativeSong, &NativeSong),
    looped: bool,
    repeat: Loop,
    at: usize,
    count: usize,
) -> String {
    let options = NativeOptions {
        looped,
        daw_pitch: false,
    };
    let mut player = NativePlayer::new(program(from), RATE, options);
    player.set_loop(repeat);
    player.play(0);
    let mut seen = Seen::default();
    run(&mut player, &mut seen, at);
    let mut other = program(to);
    player.swap_program(&mut other);
    assert_eq!(other, program(from));
    run(&mut player, &mut seen, at + count);
    let mut end = 0.0;
    let mut text = Vec::new();
    for (i, row) in seen.rows.iter().enumerate() {
        assert!(
            i == 0 || (row.time - end).abs() < 1e-9,
            "a gap before row {i}"
        );
        end = row.time + row.sec_per_row;
        if i >= at {
            let id = &to.patterns[row.pattern].id;
            assert_eq!(*id, to.sequence[row.order]);
            text.push(format!("{id}{}", row.row));
        }
    }
    text.join(" ")
}

#[test]
fn the_playhead_stays_with_its_pattern() {
    let from = song(&[("a", 4), ("b", 4), ("c", 4)], "abc", 1);
    // In `b`, at its second row.
    let cases = [
        // A pattern before it, and one after it.
        (
            song(&[("x", 8), ("a", 4), ("b", 4), ("c", 4)], "xabc", 1),
            "b2 b3 c0 c1",
        ),
        (
            song(&[("a", 4), ("b", 4), ("c", 4), ("x", 8)], "abxc", 1),
            "b2 b3 x0 x1",
        ),
        // The list turned round.
        (
            song(&[("a", 4), ("b", 4), ("c", 4)], "cba", 1),
            "b2 b3 a0 a1",
        ),
        // Another length: longer, and shorter than where it is.
        (
            song(&[("a", 4), ("b", 6), ("c", 4)], "abc", 1),
            "b2 b3 b4 b5",
        ),
        (
            song(&[("a", 4), ("b", 1), ("c", 4)], "abc", 1),
            "c0 c1 c2 c3",
        ),
        // It is gone: what is now in its place goes on.
        (song(&[("a", 4), ("c", 4)], "ac", 1), "c2 c3 a0 a1"),
        // More tracks and fewer.
        (
            song(&[("a", 4), ("b", 4), ("c", 4)], "abc", 5),
            "b2 b3 c0 c1",
        ),
    ];
    for (to, expected) in &cases {
        assert_eq!(swapped((&from, to), true, Loop::None, 6, 4), *expected);
    }
}

#[test]
fn a_looped_pattern_stays_looped_and_an_end_moves_on() {
    let from = song(&[("a", 2), ("b", 2)], "ab", 1);
    let to = song(&[("x", 2), ("a", 2), ("b", 2)], "xab", 1);
    assert_eq!(
        swapped((&from, &to), true, Loop::Pattern(1), 3, 5),
        "b1 b0 b1 b0 b1"
    );
    // The last row has started: the song would end behind it.
    let longer = song(&[("a", 2), ("b", 2), ("c", 2)], "abc", 1);
    assert_eq!(swapped((&from, &longer), false, Loop::None, 4, 9), "c0 c1");
    let shorter = song(&[("a", 2)], "a", 1);
    assert_eq!(swapped((&from, &shorter), false, Loop::None, 1, 9), "a1");
}

#[test]
fn a_new_start_tempo_counts_from_the_next_row_and_no_other_change_does() {
    let mut from = song(&[("a", 8)], "a", 1);
    let mut entry = NativeEntry::new(1);
    entry.macro_ = Some("F64".into());
    Arc::make_mut(&mut from.patterns[0]).tracks[0]
        .entries
        .push(entry);
    let tempo = |player: &NativePlayer| player.timing().0;
    let mut player = NativePlayer::new(program(&from), RATE, NativeOptions::default());
    player.play(0);
    let mut seen = Seen::default();
    run(&mut player, &mut seen, 1);
    let mut faster = from.clone();
    faster.bpm = 200.into();
    player.swap_program(&mut program(&faster));
    assert_eq!(tempo(&player), 200.0);
    run(&mut player, &mut seen, 3);
    // (0x64 is a hundred beats a minute.)
    assert_eq!(tempo(&player), 100.0);
    player.set_timing(77.0, 6);
    let mut wider = faster.clone();
    Arc::make_mut(&mut wider.patterns[0]).rows = 16;
    player.swap_program(&mut program(&wider));
    assert_eq!(tempo(&player), 77.0);
}

/// One track: `(row, note, instrument, volume, effect)`.
fn said(cells: &[(u32, &str, Option<u8>, Option<&str>, &str)], apart: bool) -> Vec<String> {
    let mut song = song(&[("a", 8)], "a", 1);
    let track = &mut Arc::make_mut(&mut song.patterns[0]).tracks[0];
    for &(row, note, instrument, volume, effect) in cells {
        let mut entry = NativeEntry::new(row);
        entry.note = (!note.is_empty()).then(|| note.into());
        entry.instrument = instrument.map(|i| format!("{i:02}"));
        entry.volume = volume.map(Into::into);
        entry.macro_ = (!effect.is_empty()).then(|| effect.into());
        track.entries.push(entry);
    }
    let mut player = NativePlayer::new(program(&song), RATE, NativeOptions::default());
    player.set_apart(1, apart);
    player.play(0);
    let mut seen = Seen::default();
    run(&mut player, &mut seen, 8);
    let said = seen.said.into_iter();
    said.map(|(row, text)| format!("{row}: {text}")).collect()
}

#[test]
fn the_volume_column_strikes_and_the_effects_are_a_level() {
    let cells = [
        (0, "C-4", Some(1), Some("80"), "C20"),
        (1, "", None, Some("40"), ""),
        (2, "D-4", None, None, ""),
        (3, "", None, None, "A01"),
        (4, "E-4", Some(1), None, ""),
    ];
    assert_eq!(
        said(&cells, true),
        [
            "0: on 60 64",
            "0: level 1.00",
            "0: level 0.50",
            "1: struck 0.25",
            "1: level 1.00",
            "2: on 62 32",
            "2: level 1.00",
            "3: level 1.00",
            "3: level 0.92",
            "4: on 64 127",
            "4: level 1.00",
        ]
    );
    // Without it both are one volume, as ever.
    let one = said(&cells, false);
    assert_eq!(&one[..3], ["0: on 60 64", "0: level 0.50", "0: level 0.50"]);
    assert!(!one.iter().any(|s| s.contains("struck")));
}

#[test]
fn a_note_struck_again_keeps_its_strike_and_its_level() {
    let cells = [
        (0, "C-4", Some(1), Some("80"), "C20"),
        (1, "", None, None, "E93"),
    ];
    let said = said(&cells, true);
    let again: Vec<_> = said.iter().filter(|s| s.starts_with("1:")).collect();
    assert!(!again.is_empty());
    for pair in again.chunks(2) {
        assert_eq!(pair, ["1: again 64", "1: level 0.50"]);
    }
}
