//! Where the places of a song are in time (`SongTimes`), against what the sequencer does.
#![cfg(feature = "native")]

use std::sync::Arc;

use cubed_tracker::native::*;

/// A song of patterns of `rows` with one track of effect cells each: `(pattern, row, effect)`.
fn song(rows: &[u32], order: &[usize], cells: &[(usize, u32, &str)]) -> NativeSong {
    let mut song = NativeSong::empty();
    song.patterns = rows
        .iter()
        .enumerate()
        .map(|(i, &rows)| {
            let mut p = NativePattern::new(format!("p{i}"), "P", rows, 2);
            for (n, (_, row, text)) in cells.iter().filter(|c| c.0 == i).enumerate() {
                let mut e = NativeEntry::new(*row);
                e.macro_ = Some((*text).to_owned());
                p.tracks[n % 2].entries.push(e);
            }
            Arc::new(p)
        })
        .collect();
    song.sequence = order.iter().map(|i| format!("p{i}")).collect();
    song.normalize();
    song
}

/// Every row the sequencer starts within `seconds`, and when the song ends.
fn played(song: &NativeSong, seconds: u64) -> (Vec<RowInfo>, Option<f64>) {
    #[derive(Default)]
    struct Rows(Vec<RowInfo>);
    impl NativeObserver for Rows {
        fn row(&mut self, info: &RowInfo) {
            self.0.push(*info);
        }
    }
    let program = NativeProgram::build(song).unwrap();
    let options = NativeOptions {
        looped: false,
        ..NativeOptions::default()
    };
    let mut player = NativePlayer::new(program, 48_000.0, options);
    let mut rows = Rows::default();
    player.play(0);
    player.advance_to(seconds * 48_000, &mut rows);
    (rows.0, player.finish_time())
}

/// The times agree with the sequencer's for each row it plays, there and back.
fn agrees(song: &NativeSong, what: &str) -> SongTimes {
    let times = SongTimes::new(song);
    let (rows, end) = played(song, 4000);
    let mut seen = std::collections::HashSet::new();
    let mut checked = 0;
    for (i, r) in rows.iter().enumerate() {
        if r.time >= times.end() - 1e-9 {
            break;
        }
        let place = (r.order as u16, r.row as u32 * TICKS_PER_ROW);
        if r.repeat {
            // The ticks stand while a row is held: the next place.
            let next = rows[i..].iter().find(|r| !r.repeat);
            if let Some(next) = next.filter(|n| n.time < times.end() - 1e-9) {
                let at = times.place(r.time + 0.5 * r.sec_per_row);
                assert_eq!(at, (next.order as u16, next.row as f64 * 240.0), "{what}");
            }
            continue;
        }
        let (order, tick) = times.place(r.time + 0.25 * r.sec_per_row);
        assert_eq!(order, place.0, "{what}: {r:?}");
        assert!(
            (tick - place.1 as f64 - 60.0).abs() < 1e-5,
            "{what}: {tick} {r:?}"
        );
        let near = times.nearest(r.time + 1e-7);
        assert_eq!(near, place, "{what}");
        assert!(times.is_played(place.0, place.1 + 239), "{what}: {r:?}");
        if seen.insert(place) {
            let at = times.seconds(place.0, place.1);
            assert!((at - r.time).abs() < 1e-9, "{what}: {at} {r:?}");
            let half = times.seconds(place.0, place.1 + 120);
            assert!((half - r.time - 0.5 * r.sec_per_row).abs() < 1e-9, "{what}");
        }
        checked += 1;
    }
    assert!(checked > 0, "{what}");
    if let Some(end) = end {
        // (A song that jumps back into what it played ends there, whatever the player does.)
        assert!(times.end() <= end + 1e-9, "{what}: {} {end}", times.end());
        if rows.iter().all(|r| r.repeat) || checked == rows.iter().filter(|r| !r.repeat).count() {
            assert!(
                (times.end() - end).abs() < 1e-9,
                "{what}: {} {end}",
                times.end()
            );
        }
    }
    // Nothing that was not played is said to be, and it has the time of what comes next.
    for order in 0..times.orders() as u16 {
        for row in 0..times.ticks_at(order) / TICKS_PER_ROW {
            let there = seen.contains(&(order, row * TICKS_PER_ROW));
            assert_eq!(
                times.is_played(order, row * TICKS_PER_ROW),
                there,
                "{what}: {order} {row}"
            );
            let at = times.seconds(order, row * TICKS_PER_ROW);
            assert!((0.0..=times.end() + 1e-9).contains(&at), "{what}");
        }
    }
    first_ticks(&times, what);
    times
}

/// The first tick from a time on is the one that comes next of all that are played.
fn first_ticks(times: &SongTimes, what: &str) {
    let mut all = Vec::new();
    for order in 0..times.orders() as u16 {
        let played = (0..times.ticks_at(order)).filter(|t| times.is_played(order, *t));
        all.extend(played.map(|t| times.seconds(order, t)));
    }
    all.sort_by(f64::total_cmp);
    for i in 0..60 {
        let mut at = times.end() * i as f64 / 58.7;
        if i % 3 == 0 {
            // A tick's own time gives the tick, whatever the last digit is.
            at = all[(i * 7919) % all.len()] + [0.0, 1e-13, -1e-13][i % 9 / 3];
        }
        let found = times.first_from(at);
        let next = all.get(all.partition_point(|t| *t < at - 1e-12));
        match (found, next) {
            (Some((order, tick)), Some(next)) => {
                assert!(times.is_played(order, tick), "{what}: {at}");
                let is = times.seconds(order, tick);
                assert!(
                    (is - next).abs() < 1e-7,
                    "{what}: {at} gives {is}, not {next}"
                );
            }
            (None, None) => {}
            // (At the end itself.)
            (None, Some(_)) => assert!(at >= times.end() - 1e-9, "{what}: {at}"),
            (found, next) => panic!("{what}: {at} gives {found:?}, not {next:?}"),
        }
    }
}

#[test]
fn a_song_without_time_effects_is_a_straight_line() {
    let mut s = song(&[64, 16, 1], &[0, 1, 0, 2], &[(0, 3, "A40"), (1, 2, "M80")]);
    s.bpm = 125.into();
    let times = agrees(&s, "steady");
    let row = 60.0 / 125.0 / 4.0;
    assert_eq!(times.seconds(0, 0), 0.0);
    assert!((times.seconds(1, 240) - 65.0 * row).abs() < 1e-12);
    assert!((times.end() - 145.0 * row).abs() < 1e-9);
    // Past the end of a pattern is its end, past the list the end of the song.
    assert_eq!(times.seconds(1, 16 * 240 + 77), times.seconds(2, 0));
    assert_eq!(times.seconds(9, 0), times.end());
    assert_eq!(times.seconds(3, 999), times.end());
    assert!(!times.is_played(1, 16 * 240) && !times.is_played(4, 0));

    // The ticks of the whole song, there and back.
    assert_eq!(times.ticks(), 145 * 240);
    assert_eq!(times.song_tick(2, 7), 80 * 240 + 7);
    assert_eq!(times.song_tick(1, 99_999), 80 * 240);
    for tick in [0, 1, 64 * 240 - 1, 64 * 240, 80 * 240 + 5, 145 * 240 - 1] {
        let (order, at) = times.at_song_tick(tick);
        assert_eq!(times.song_tick(order, at), tick);
        assert!(at < times.ticks_at(order));
    }
    assert_eq!(times.at_song_tick(145 * 240), (3, 240));
    assert_eq!(times.at_song_tick(u64::MAX), (3, 240));

    // Outside of the song.
    assert_eq!(times.place(-1.0), (0, 0.0));
    assert_eq!(times.place(1e9), (3, 240.0));
    assert_eq!(times.nearest(1e9), (3, 240));
    // The last moment of a pattern belongs to the next: nothing begins past an end.
    assert_eq!(times.nearest(64.0 * row - 1e-9), (1, 0));
    // How long something is on a view.
    assert_eq!(times.ticks_of(0, 240, 2.0 * row), 480);
    assert_eq!(times.ticks_of(3, 0, 5.0 * row), 5 * 240);
    assert_eq!(times.ticks_of(0, 63 * 240, 3.0 * row), 3 * 240);
}

#[test]
fn tempo_speed_breaks_loops_and_delays_are_the_sequencers() {
    let t = agrees(
        &song(
            &[16, 16],
            &[0, 1],
            &[(0, 4, "F03"), (0, 8, "F80"), (1, 2, "F06")],
        ),
        "tempo",
    );
    assert!((t.seconds(0, 4 * 240) - 0.5).abs() < 1e-12);
    // A break leaves rows out: they have the time of the next pattern.
    let t = agrees(&song(&[16, 16], &[0, 1], &[(0, 7, "D04")]), "break");
    assert_eq!(t.seconds(0, 12 * 240), t.seconds(1, 4 * 240));
    assert_eq!(t.seconds(1, 240), t.seconds(1, 4 * 240));
    assert_eq!(t.nearest(t.seconds(1, 4 * 240) - 1e-6), (1, 4 * 240));
    // A pattern loop: the first round counts, the end is after the last.
    let t = agrees(&song(&[16], &[0], &[(0, 2, "E60"), (0, 5, "E62")]), "loop");
    assert!((t.seconds(0, 6 * 240) - (6.0 + 8.0) * 0.125).abs() < 1e-9);
    // A held row.
    let t = agrees(&song(&[16], &[0], &[(0, 5, "EE3")]), "held");
    assert!((t.seconds(0, 6 * 240) - 9.0 * 0.125).abs() < 1e-9);
    assert!((t.seconds(0, 6 * 240 - 1) - 6.0 * 0.125).abs() < 1e-3);
    // Held at the very end.
    let t = agrees(&song(&[4, 4], &[0, 1], &[(1, 3, "EE2")]), "held at the end");
    assert!((t.end() - 10.0 * 0.125).abs() < 1e-9);
    assert_eq!(t.place(t.end() - 0.01), (1, 960.0));
    // Forward over patterns.
    let t = agrees(&song(&[8, 8, 8], &[0, 1, 2], &[(0, 3, "B02")]), "jump");
    assert_eq!(t.seconds(1, 0), t.seconds(2, 0));
    assert!(!t.is_played(1, 0));
}

#[test]
fn songs_that_never_end_end_the_walk() {
    // Back to the start from the middle: once through is the song.
    let t = agrees(&song(&[8, 8, 8], &[0, 1, 2], &[(1, 7, "B00")]), "round");
    assert!((t.end() - 16.0 * 0.125).abs() < 1e-9);
    // Two pattern loops that wind each other up.
    agrees(&song(&[16], &[0], &[(0, 4, "E62"), (0, 8, "E62")]), "wound");
    // A jump out of a loop to its own pattern.
    let t = agrees(
        &song(
            &[16, 4],
            &[0, 1],
            &[(0, 4, "E63"), (0, 4, "B00"), (1, 0, "F20")],
        ),
        "out of a loop",
    );
    assert!(t.end() < 1000.0);
    // To itself, at every row.
    let t = SongTimes::new(&song(&[1, 1], &[0, 1], &[(0, 0, "B00")]));
    assert!((t.end() - 0.125).abs() < 1e-9);
}

#[test]
fn random_songs_agree_with_the_sequencer() {
    let mut x = 0x1234_5678_9ABC_DEF1u64;
    let mut below = |n: usize| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        ((x >> 20) as usize) % n
    };
    for round in 0..400 {
        let rows: Vec<u32> = (0..1 + below(4)).map(|_| 1 + below(20) as u32).collect();
        let order: Vec<usize> = (0..1 + below(6)).map(|_| below(rows.len())).collect();
        let texts: Vec<(usize, u32, String)> = (0..below(7))
            .map(|_| {
                let p = below(rows.len());
                let text = match below(8) {
                    0 => format!("F{:02X}", 1 + below(31)),
                    1 => format!("F{:02X}", 32 + below(224)),
                    2 => format!("B{:02X}", below(order.len() + 1)),
                    3 => format!("D{:02}", below(24)),
                    4 => "E60".into(),
                    5 => format!("E6{}", 1 + below(4)),
                    6 => format!("EE{}", below(5)),
                    _ => "104".into(),
                };
                (p, below(rows[p] as usize) as u32, text)
            })
            .collect();
        let cells: Vec<_> = texts.iter().map(|(p, r, t)| (*p, *r, &t[..])).collect();
        let what = format!("round {round}: {rows:?} {order:?} {cells:?}");
        let times = agrees(&song(&rows, &order, &cells), &what);
        // The nearest tick of the time of a place that is played is that place.
        for order in 0..times.orders() as u16 {
            for tick in (0..times.ticks_at(order)).step_by(97) {
                if times.is_played(order, tick) {
                    assert_eq!(
                        times.nearest(times.seconds(order, tick)),
                        (order, tick),
                        "{what}"
                    );
                }
            }
        }
    }
}
