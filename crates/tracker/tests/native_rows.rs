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

/// The ticks before a row are a matter of its place: the same played from the top as looked up,
/// and as sought.
#[test]
fn the_ticks_of_a_row_are_those_of_its_place() {
    let six = song(3, &[]);
    let ticks: Vec<u64> = rows(&six, Loop::None, 14).iter().map(|r| r.ticks).collect();
    assert_eq!(
        ticks[..12],
        std::array::from_fn::<u64, 12, _>(|i| 6 * i as u64)
    );
    // The song came back to its top.
    assert_eq!(ticks[12..], [0, 6]);

    let commands = [
        (0, 1, "F03"),
        (0, 2, "EE2"),
        (1, 0, "E60"),
        (1, 1, "E62"),
        (1, 2, "D02"),
        (2, 3, "F08"),
        (3, 1, "B00"),
    ];
    let odd = song(4, &commands);
    let program = NativeProgram::build(&odd).unwrap();
    // 6, 3, three times 3, 3; twice 3 and the row that breaks off; the last two rows; two more.
    let places = [
        ((0, 0), 0),
        ((0, 1), 6),
        ((0, 2), 9),
        ((0, 3), 18),
        ((1, 0), 21),
        ((1, 1), 24),
        ((1, 2), 27),
        ((2, 2), 30),
        ((2, 3), 33),
        ((3, 0), 41),
        ((3, 1), 49),
    ];
    for ((order, row), ticks) in places {
        assert_eq!(program.ticks_to(order, row), ticks, "{order}.{row}");
    }
    // (Once through: the second round starts with the speed the first one ended with.)
    let mut played = rows(&odd, Loop::None, 40);
    let round = played.iter().skip(1).position(|r| r.ticks == 0);
    played.truncate(1 + round.expect("it comes back"));
    assert_eq!(played.len(), 17);
    for row in played.iter().filter(|r| !r.repeat) {
        let place = program.ticks_to(row.order, row.row);
        assert_eq!(row.ticks, place, "{}.{}", row.order, row.row);
    }
    // A row that is held goes on.
    let held: Vec<u64> = played
        .iter()
        .filter(|r| r.repeat)
        .map(|r| r.ticks)
        .collect();
    assert_eq!(held[..2], [12, 15]);

    let mut player = NativePlayer::new(program, RATE, NativeOptions::default());
    for ((order, row), ticks) in places {
        player.seek(order, row, 0);
        player.play(0);
        let mut rows = Rows::default();
        player.advance_to(1, &mut rows);
        assert_eq!(rows.0[0].ticks, ticks, "sought to {order}.{row}");
    }
}

/// A looped pattern goes back in time too, and a cell that is put in while the song plays counts
/// from then on.
#[test]
fn the_ticks_follow_a_loop_and_an_edit() {
    let two = song(2, &[]);
    let looped = rows(&two, Loop::Pattern(1), 14);
    let ticks: Vec<u64> = looped.iter().map(|r| r.ticks).collect();
    assert_eq!(ticks[4..], [24, 30, 36, 42, 24, 30, 36, 42, 24, 30]);

    let mut program = NativeProgram::build(&two).unwrap();
    assert_eq!(program.ticks_to(1, 2), 36);
    let mut entry = NativeEntry::new(2);
    entry.macro_ = Some("F0C".into());
    assert!(program.set_cell(0, 0, 2, entry.cell()));
    assert_eq!(program.ticks_to(1, 2), 6 * 2 + 12 * 4);
}
