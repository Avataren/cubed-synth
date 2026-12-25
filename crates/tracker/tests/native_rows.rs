//! What the native sequencer says of the rows it starts, for a player of what lies between
//! them: which rows a loop went back to (`RowInfo::wrap`), and which hold the row before
//! (`RowInfo::repeat`).
#![cfg(feature = "native")]

use std::sync::Arc;

use cubed_tracker::native::*;
use cubed_tracker::Loop;

const RATE: f32 = 48_000.0;

#[derive(Default)]
struct Rows(Vec<RowInfo>);

impl NativeObserver for Rows {
    fn row(&mut self, info: &RowInfo) {
        self.0.push(*info);
    }
}

/// Patterns of four rows; `commands` are `(order, row, effect)`.
fn song(patterns: usize, commands: &[(usize, u32, &str)]) -> NativeSong {
    let mut song = NativeSong::empty();
    song.sequence = (0..patterns).map(|i| format!("p{i}")).collect();
    song.patterns = (0..patterns)
        .map(|i| {
            let mut pattern = NativePattern::new(format!("p{i}"), "P", 4, 1);
            for &(order, row, effect) in commands {
                if order == i {
                    let mut entry = NativeEntry::new(row);
                    entry.macro_ = Some(effect.into());
                    pattern.tracks[0].entries.push(entry);
                }
            }
            Arc::new(pattern)
        })
        .collect();
    song.current_pattern_id = song.sequence.first().cloned();
    song
}

fn rows(song: &NativeSong, repeat: Loop, count: usize) -> Vec<RowInfo> {
    let options = NativeOptions {
        looped: true,
        daw_pitch: false,
    };
    let mut player = NativePlayer::new(NativeProgram::build(song).unwrap(), RATE, options);
    player.set_loop(repeat);
    player.play(0);
    let mut rows = Rows::default();
    let mut until = 0;
    while rows.0.len() < count {
        until += 128;
        player.advance_to(until, &mut rows);
        assert!(until < 48_000 * 60, "only {} rows", rows.0.len());
    }
    rows.0.truncate(count);
    rows.0
}

/// `order.row`, with `<` for a row a loop went back to and `=` for one that is held.
fn text(rows: &[RowInfo]) -> String {
    let one = |r: &RowInfo| {
        let mark = match (r.wrap, r.repeat) {
            (true, _) => "<",
            (_, true) => "=",
            _ => "",
        };
        format!("{mark}{}.{}", r.order, r.row)
    };
    rows.iter().map(one).collect::<Vec<_>>().join(" ")
}

#[test]
fn a_loop_says_where_it_goes_back_to() {
    let two = song(2, &[]);
    for (repeat, expected) in [
        (Loop::None, "0.0 0.1 0.2 0.3 1.0 1.1 1.2 1.3 <0.0 0.1"),
        (
            Loop::Pattern(0),
            "0.0 0.1 0.2 0.3 <0.0 0.1 0.2 0.3 <0.0 0.1",
        ),
        (
            Loop::Range {
                order: 0,
                row0: 1,
                row1: 2,
            },
            "0.0 0.1 0.2 <0.1 0.2 <0.1 0.2",
        ),
    ] {
        let count = expected.split(' ').count();
        assert_eq!(text(&rows(&two, repeat, count)), expected, "{repeat:?}");
    }
}

#[test]
fn the_songs_own_jumps_are_no_loop() {
    for (what, commands, repeat, expected) in [
        (
            "a jump back",
            &[(1, 1, "B00")][..],
            Loop::None,
            "0.0 0.1 0.2 0.3 1.0 1.1 0.0 0.1",
        ),
        (
            "a break",
            &[(0, 1, "D02")],
            Loop::None,
            "0.0 0.1 1.2 1.3 <0.0",
        ),
        (
            "a break out of the last pattern",
            &[(1, 1, "D00")],
            Loop::None,
            "0.0 0.1 0.2 0.3 1.0 1.1 <0.0 0.1",
        ),
        (
            "a break in a looped pattern",
            &[(0, 1, "D00")],
            Loop::Pattern(0),
            "0.0 0.1 <0.0 0.1 <0.0",
        ),
        (
            "a jump in a looped pattern, which it ignores",
            &[(0, 1, "B01")],
            Loop::Pattern(0),
            "0.0 0.1 0.2 0.3 <0.0",
        ),
        (
            "a pattern loop",
            &[(0, 1, "E61")],
            Loop::None,
            "0.0 0.1 0.0 0.1 0.2 0.3 1.0",
        ),
        (
            "a pattern delay",
            &[(0, 1, "EE2")],
            Loop::None,
            "0.0 0.1 =0.1 =0.1 0.2 0.3",
        ),
        (
            "a delay on the row a loop goes back to",
            &[(0, 0, "EE1")],
            Loop::Pattern(0),
            "0.0 =0.0 0.1 0.2 0.3 <0.0 =0.0 0.1",
        ),
    ] {
        let count = expected.split(' ').count();
        assert_eq!(
            text(&rows(&song(2, commands), repeat, count)),
            expected,
            "{what}"
        );
    }
}

#[test]
fn a_seek_is_no_loop() {
    let options = NativeOptions {
        looped: true,
        daw_pitch: false,
    };
    let program = NativeProgram::build(&song(1, &[])).unwrap();
    let mut player = NativePlayer::new(program, RATE, options);
    player.play(0);
    let mut rows = Rows::default();
    // Up to the last tick of the last row, then somewhere else.
    player.advance_to(23_900, &mut rows);
    assert_eq!(text(&rows.0), "0.0 0.1 0.2 0.3");
    player.seek(0, 2, 23_900);
    player.advance_to(24_100, &mut rows);
    assert_eq!(text(&rows.0[4..]), "0.2");
}
