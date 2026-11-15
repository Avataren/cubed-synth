//! A cell as numbers and as text.

use super::*;
use cubed_tracker::native::edit::{
    effect_text, effect_view, note_number, note_text, numbers_of, VOLUME_SILENT,
};

const NAMES: [&str; 12] = [
    "C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-",
];

#[test]
fn every_note_round_trips_through_number_and_text() {
    let mut d = doc();
    for n in (1..=131u32).chain([255, 256]) {
        let (numbers, _) = d
            .set_cell(
                0,
                0,
                0,
                &CellUpdate {
                    note: Some(n),
                    ..CellUpdate::default()
                },
            )
            .unwrap();
        assert_eq!(numbers[0], n);
        let stored = text(&d, 0, 0, 0).note.unwrap();
        // The text an independent formula gives: C-4 is MIDI 60.
        let expected = match n {
            255 => "###".to_owned(),
            _ => {
                let m = if n == 256 { 0 } else { n as usize };
                format!("{}{}", NAMES[m % 12], m as i32 / 12 - 1)
            }
        };
        assert_eq!(stored, expected, "note {n}");
        assert_eq!(note_number(&stored), n, "text {stored}");
        assert_eq!(note_text(n).as_deref(), Some(stored.as_str()));
    }
    // The anchors.
    assert_eq!(note_text(60).as_deref(), Some("C-4"));
    assert_eq!(note_text(61).as_deref(), Some("C#4"));
    assert_eq!(note_text(256).as_deref(), Some("C--1"));
    assert_eq!(note_text(131).as_deref(), Some("B-9"));
    assert_eq!(note_text(128).as_deref(), Some("G#9"));
    assert_eq!(note_text(0), None);
}

#[test]
fn note_text_that_is_no_note_reads_zero_and_flats_do_not_parse() {
    for t in ["Db4", "---", "", "xyz", "H-3", "C-", "C", "###x"] {
        assert_eq!(note_number(t), 0, "{t:?}");
    }
    // The DAW is lenient about case and the placeholder.
    assert_eq!(note_number("c-4"), 60);
    assert_eq!(note_number("C4"), 60);
    assert_eq!(note_number("c#4"), 61);
    assert_eq!(note_number("###"), 255);
    assert_eq!(note_number("C--1"), 256);
    assert_eq!(note_number("B-9"), 131);
    assert_eq!(note_number("G#9"), 128);
    // Past what a cell can show: no number.
    assert_eq!(note_number("B#9"), 0);
}

fn entry(note: &str, inst: &str, vol: &str, m1: &str, m2: &str) -> NativeEntry {
    let s = |x: &str| (!x.is_empty()).then(|| x.to_owned());
    let mut e = NativeEntry::new(0);
    e.note = s(note);
    e.instrument = s(inst);
    e.volume = s(vol);
    e.macro_ = s(m1);
    e.macro2 = s(m2);
    e
}

#[test]
fn volume_instrument_and_effect_text_read_as_the_daw_reads_it() {
    for (t, n) in [
        ("00", VOLUME_SILENT),
        ("FF", 255),
        ("ff", 255),
        ("..", 0),
        ("40", 0x40),
        ("4.", 4),
        (".8", 0),
        ("1", 1),
        ("zz", 0),
    ] {
        let e = entry("", "", t, "", "");
        assert_eq!(numbers_of(Some(&e))[2], n, "volume {t:?}");
    }
    for (t, n) in [
        ("00", 0),
        ("0", 0),
        ("1", 1),
        ("01", 1),
        ("001", 1),
        ("130", 130),
        ("131", 0),
        ("0A", 0),
        ("abc", 0),
        (" 7 ", 7),
    ] {
        let e = entry("", t, "", "", "");
        assert_eq!(numbers_of(Some(&e))[1], n, "instrument {t:?}");
    }
    // (effect text, (letter number, param)); M N O P are letters 22 23 24 25.
    for (t, want) in [
        ("M12", (22, 0x12)),
        ("M.5", (22, 0x05)),
        ("M05", (22, 0x05)),
        ("0..", (0, 0)),
        ("00.", (0, 0)),
        ("000", (0, 0)),
        ("0A.", (0, 0xA0)),
        ("A40", (10, 0x40)),
        ("a40", (10, 0x40)),
        ("F06", (15, 0x06)),
        ("Z7F", (35, 0x7F)),
        ("###", (0, 0)),
        ("...", (0, 0)),
        ("", (0, 0)),
        ("E52", (14, 0x52)),
        ("N80", (23, 0x80)),
    ] {
        assert_eq!(effect_view(Some(t)), want, "effect {t:?}");
    }
    assert_eq!(effect_view(None), (0, 0));
    // Writing: the letter and two hex digits, nothing for (0, 0).
    assert_eq!(effect_text(22, 0x12).as_deref(), Some("M12"));
    assert_eq!(effect_text(0, 0), None);
    assert_eq!(effect_text(0, 0xA0).as_deref(), Some("0A0"));
    assert_eq!(effect_text(35, 255).as_deref(), Some("ZFF"));
}

#[test]
fn a_whole_cell_reads_in_seven_numbers() {
    let d = song_with(&[(3, "F#4", "07", "40", "A40", "M80")]);
    assert_eq!(cell(&d, 0, 3, 0), [66, 7, 0x40, 10, 0x40, 22, 0x80]);
    assert_eq!(cell(&d, 0, 0, 0), [0; 7]);
    // The rows read: the same numbers, flat or nested, and short windows clip.
    let rows = d.rows(0, 3, 1, false).unwrap();
    assert_eq!(rows["cells"][0][0], json!([66, 7, 64, 10, 64, 22, 128]));
    assert_eq!(rows["channels"], 8);
    assert_eq!(rows["rows"], 64);
    let flat = d.rows(0, 3, 2, true).unwrap();
    assert_eq!(flat["cells"].as_array().unwrap().len(), 2 * 8 * 7);
    assert_eq!(flat["cells"][0], 66);
    let clipped = d.rows(0, 62, 10, false).unwrap();
    assert_eq!(clipped["count"], 2);
    assert!(d.rows(9, 0, 1, false).is_err());
}

#[test]
fn the_last_entry_of_a_row_wins_when_a_file_has_two() {
    let d = song_with(&[(2, "C-4", "01", "", "", ""), (2, "D-4", "02", "", "", "")]);
    assert_eq!(cell(&d, 0, 2, 0)[..2], [62, 2]);
    // They are both still in the model: nothing was sorted or merged on load.
    assert_eq!(d.model().patterns[0].tracks[0].entries.len(), 2);
}

#[test]
fn a_short_pattern_reads_empty_cells_and_is_padded_by_a_write() {
    let mut song = NativeSong::empty();
    let mut second = NativePattern::new("second", "Second", 16, 2);
    second.tracks[0].entries.push({
        let mut e = NativeEntry::new(0);
        e.note = Some("C-4".into());
        e
    });
    song.patterns.push(Arc::new(second));
    let mut d = NativeDoc::from_song(song).unwrap();
    assert_eq!(d.tracks(), 8);
    // Track 5 of the 2-track pattern reads as empty; the grid never meets a nil.
    assert_eq!(cell(&d, 1, 0, 5), [0; 7]);
    let rows = d.rows(1, 0, 1, false).unwrap();
    assert_eq!(rows["cells"][0].as_array().unwrap().len(), 8);
    // An untouched song is not padded...
    assert_eq!(d.model().patterns[1].tracks.len(), 2);
    // ... a write to a track it lacks pads it.
    set(&mut d, 1, 3, 5, [64, 1, 0, 0, 0, 0, 0]);
    assert_eq!(d.model().patterns[1].tracks.len(), 6);
    assert_eq!(cell(&d, 1, 3, 5)[0], 64);
    ok(&mut d, json!({"op": "undo"}));
    assert_eq!(d.model().patterns[1].tracks.len(), 2);
}
