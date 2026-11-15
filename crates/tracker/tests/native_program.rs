//! The native cell grammar, the step builder and the live cell.
//!
//! Three kinds of proof:
//! * the grammar and each rule of the step builder, one test a rule, every one of
//!   them verified against the DAW's own output (the fixtures);
//! * the equality of [`NativeProgram`] with the DAW's `buildPlaybackSong` for every
//!   `<name>.steps.json` fixture, through an adapter from the DAW's step shape;
//! * the live path: a cell as numbers equals the cell of its canonical text, a
//!   run of random edits leaves the program equal to a fresh build of the edited
//!   song, and an edit allocates nothing.
#![cfg(feature = "native")]

use cubed_tracker::native::*;
use serde_json::Value;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

// ------------------------------------------------------------ counting allocator

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

/// Counts the allocations of the thread that switched counting on.
struct Counting;

fn count_one() {
    if COUNTING.with(Cell::get) {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_one();
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_one();
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_one();
        System.realloc(ptr, layout, new_size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The allocations `f` makes on this thread.
fn allocations_in<R>(f: impl FnOnce() -> R) -> (R, u64) {
    ALLOCATIONS.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    let result = f();
    COUNTING.with(|c| c.set(false));
    (result, ALLOCATIONS.with(Cell::get))
}

// ------------------------------------------------------------------- helpers

fn eff(kind: EffectType, x: u8, y: u8) -> Option<ParsedEffect> {
    Some(ParsedEffect::Effect(Effect {
        kind,
        x,
        y,
        sub: None,
    }))
}

fn ext(sub: ExtSub, kind: EffectType, x: u8, y: u8) -> Option<ParsedEffect> {
    Some(ParsedEffect::Effect(Effect {
        kind,
        x,
        y,
        sub: Some(sub),
    }))
}

fn mac(index: u8, raw: u8) -> Option<ParsedEffect> {
    Some(ParsedEffect::Macro {
        index,
        value: raw as f64 / 255.0,
    })
}

/// A pattern of `rows` rows and `tracks` empty tracks.
fn pattern(id: &str, rows: u32, tracks: usize) -> NativePattern {
    NativePattern::new(id, id, rows, tracks)
}

/// Puts a cell (blank text = blank column) on `row` of `track`.
fn put(p: &mut NativePattern, track: usize, row: u32, cols: [&str; 5]) {
    let text = |s: &str| (!s.is_empty()).then(|| s.to_owned());
    let mut e = NativeEntry::new(row);
    e.note = text(cols[0]);
    e.instrument = text(cols[1]);
    e.volume = text(cols[2]);
    e.macro_ = text(cols[3]);
    e.macro2 = text(cols[4]);
    p.tracks[track].entries.push(e);
}

fn song_of(patterns: Vec<NativePattern>, order: &[usize]) -> NativeSong {
    let mut song = NativeSong::empty();
    song.patterns = patterns.into_iter().map(Arc::new).collect();
    song.sequence = order.iter().map(|&i| song.patterns[i].id.clone()).collect();
    song.current_pattern_id = Some(song.patterns[0].id.clone());
    song
}

/// A song of one pattern.
fn one(p: NativePattern) -> NativeProgram {
    NativeProgram::build(&song_of(vec![p], &[0])).unwrap()
}

fn step(p: &NativeProgram, pattern: usize, row: usize, track: usize) -> NStep {
    *p.step(pattern, row, track)
        .unwrap_or_else(|| panic!("a step at pattern {pattern} row {row} track {track}"))
}

fn no_step(p: &NativeProgram, pattern: usize, row: usize, track: usize) {
    assert!(
        p.step(pattern, row, track).is_none(),
        "no step at pattern {pattern} row {row} track {track}, got {:?}",
        p.step(pattern, row, track)
    );
}

/// The slot a DAW instrument id names: `""` none, a canonical 1..=130 that
/// slot, anything else (`00`, `0A`, `131`, `1.5`, `abc`) an id no slot has.
fn instrument_of(id: &str) -> Option<u16> {
    if id.is_empty() {
        return None;
    }
    match id.parse::<u16>() {
        Ok(n) if (1..=130).contains(&n) && format_instrument(n) == id => Some(n),
        _ => Some(0),
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("native")
}

// ---------------------------------------------------------------- the grammar

mod grammar {
    use super::*;

    #[test]
    fn notes() {
        use NativeNote::{None as No, Off, On};
        let cases: &[(&str, NativeNote)] = &[
            ("C-4", On(60)),
            ("C4", On(60)),
            ("c-4", On(60)),
            ("c4", On(60)),
            ("A-4", On(69)),
            ("C#4", On(61)),
            ("c#4", On(61)),
            ("F#3", On(54)),
            ("E#2", On(41)),
            ("B#2", On(48)),
            // the `-` is a natural, never a minus, when a digit follows it
            ("C-1", On(24)),
            ("C-0", On(12)),
            ("C--1", On(0)),
            ("C#-1", On(1)),
            ("B--1", On(11)),
            // not clamped
            ("B-9", On(131)),
            ("G-9", On(127)),
            ("  C-4  ", On(60)),
            ("\u{FEFF}C-4\u{A0}", On(60)),
            // the release: `###` and nothing else
            ("###", Off),
            (" ### ", Off),
            // no note
            ("", No),
            ("---", No),
            ("===", No),
            ("...", No),
            ("##", No),
            ("####", No),
            ("###x", No),
            ("OFF", No),
            ("Db4", No),
            ("Bb3", No),
            ("C", No),
            ("C-", No),
            ("C#", No),
            ("C-22", No),
            ("C-a", No),
            ("H-3", No),
            ("C 4", No),
            ("C4 5", No),
            ("C\u{FF14}", No),
            ("\u{85}C-4", No),
        ];
        for (text, want) in cases {
            assert_eq!(parse_note(text), *want, "note {text:?}");
        }
    }

    #[test]
    fn note_text_round_trips() {
        for midi in 0..=127 {
            let text = format_note(midi);
            assert_eq!(text.len(), if midi < 12 { 4 } else { 3 }, "{text}");
            assert_eq!(parse_note(&text), NativeNote::On(midi), "{text}");
        }
        assert_eq!(format_note(0), "C--1");
        assert_eq!(format_note(60), "C-4");
        assert_eq!(format_note(61), "C#4");
        assert_eq!(format_note(127), "G-9");
        assert_eq!(format_note(-5), "C--1");
        assert_eq!(format_note(200), "G-9");
    }

    #[test]
    fn instrument_ids() {
        let cases: &[(&str, Option<u16>)] = &[
            ("", None),
            ("1", Some(1)),
            ("01", Some(1)),
            ("001", Some(1)),
            ("1e0", Some(1)),
            ("1E0", Some(1)),
            (" 7 ", Some(7)),
            ("0x10", Some(16)),
            ("0b11", Some(3)),
            ("0o17", Some(15)),
            ("+2", Some(2)),
            ("10", Some(10)),
            ("99", Some(99)),
            ("100", Some(100)),
            ("130", Some(130)),
            ("1.0", Some(1)),
            ("0.1e1", Some(1)),
            // an id no slot has, which still counts as one
            ("00", Some(0)),
            ("0", Some(0)),
            ("131", Some(0)),
            ("0A", Some(0)),
            ("1.5", Some(0)),
            ("-1", Some(0)),
            ("-0x10", Some(0)),
            ("abc", Some(0)),
            ("Infinity", Some(0)),
            ("1e400", Some(0)),
            ("1_0", Some(0)),
            ("0x", Some(0)),
            ("\u{FF11}", Some(0)),
            // text of white space only is Number(" ") = 0
            (" ", Some(0)),
        ];
        for (text, want) in cases {
            assert_eq!(parse_instrument(text), *want, "instrument {text:?}");
        }
        assert_eq!(format_instrument(1), "01");
        assert_eq!(format_instrument(9), "09");
        assert_eq!(format_instrument(100), "100");
        assert_eq!(format_instrument(130), "130");
    }

    #[test]
    fn js_numbers() {
        assert_eq!(js_number(""), Some(0.0));
        assert_eq!(js_number("  "), Some(0.0));
        assert_eq!(js_number(" 12 "), Some(12.0));
        assert_eq!(js_number("1e2"), Some(100.0));
        assert_eq!(js_number("1."), Some(1.0));
        assert_eq!(js_number(".5"), Some(0.5));
        assert_eq!(js_number("-.5e-1"), Some(-0.05));
        assert_eq!(js_number("0xFF"), Some(255.0));
        assert_eq!(js_number("0XfF"), Some(255.0));
        assert_eq!(js_number("Infinity"), Some(f64::INFINITY));
        assert_eq!(js_number("-Infinity"), Some(f64::NEG_INFINITY));
        for nan in [
            ".", "+", "-", "e5", "1e", "1e+", "inf", "infinity", "nan", "NaN", "0x", "0xg", "1 2",
            "--1", "+-1", "1,5", "1_000", "0b2", "-0b1", "١",
        ] {
            assert_eq!(js_number(nan), None, "{nan:?}");
        }
    }

    #[test]
    fn volumes() {
        let cases: &[(&str, Option<u8>)] = &[
            ("", None),
            ("00", Some(0)),
            ("0", Some(0)),
            ("FF", Some(255)),
            ("ff", Some(255)),
            ("40", Some(0x40)),
            ("4.", Some(4)),
            ("4z", Some(4)),
            (".8", None),
            ("..", None),
            ("zz", None),
            ("1FF", Some(255)),
            ("0x10", Some(16)),
            ("0X10", Some(16)),
            ("+7", Some(7)),
            ("-5", Some(0)),
            ("-0", Some(0)),
            (" 10 ", Some(16)),
            ("0x", None),
            ("0xg", None),
            ("1 0", Some(1)),
        ];
        for (text, want) in cases {
            assert_eq!(parse_volume(text), *want, "volume {text:?}");
        }
        // JavaScript's parseInt of a long enough string is Infinity: no volume
        assert_eq!(parse_volume(&"F".repeat(200)), Some(255));
        assert_eq!(parse_volume(&"F".repeat(300)), None);
        assert_eq!(format_volume(0), "00");
        assert_eq!(format_volume(10), "0A");
        assert_eq!(format_volume(255), "FF");
    }

    #[test]
    fn macros_and_their_quirks() {
        let cases: &[(&str, Option<ParsedEffect>)] = &[
            // an explicit index 0-3 reads the next two characters, padded
            ("M12", mac(1, 0x20)),
            ("M08", mac(0, 0x80)),
            ("M00", mac(0, 0)),
            ("M3A", mac(3, 0xA0)),
            ("M3AB", mac(3, 0xAB)),
            ("M1", mac(1, 0)),
            ("M0", mac(0, 0)),
            ("mFF", mac(0, 0xFF)),
            ("m12", mac(1, 0x20)),
            // index above 3: the single-letter form, macro 0
            ("MFF", mac(0, 0xFF)),
            ("M40", mac(0, 0x40)),
            ("M5", mac(0, 0x50)),
            // dots are zeros, short text is padded
            ("M..", mac(0, 0)),
            ("M", mac(0, 0)),
            ("N..", mac(1, 0)),
            ("N40", mac(1, 0x40)),
            ("O..", mac(2, 0)),
            ("O20", mac(2, 0x20)),
            ("OFF", mac(2, 0xFF)),
            ("P..", mac(3, 0)),
            ("P12", mac(3, 0x12)),
            ("P5", mac(3, 0x50)),
            ("N.8", mac(1, 0x08)),
            ("M1.", mac(0, 0x10)),
            // the macro branches trim; their two characters do not
            (" M80 ", mac(0, 0x80)),
            ("M 80", mac(0, 0x08)),
            ("M-5", mac(0, 0)),
            // not hex: the effect-letter branch, where only P has a meaning
            ("MZZ", None),
            ("NZZ", None),
            ("OZZ", None),
            ("PZZ", eff(EffectType::PanSlide, 0, 0)),
        ];
        for (text, want) in cases {
            assert_eq!(parse_effect(text), *want, "effect {text:?}");
        }
    }

    #[test]
    fn effects() {
        use EffectType::*;
        let cases: &[(&str, Option<ParsedEffect>)] = &[
            ("A40", eff(VolSlide, 4, 0)),
            ("a40", eff(VolSlide, 4, 0)),
            ("A4", eff(VolSlide, 4, 0)),
            ("A", eff(VolSlide, 0, 0)),
            ("A.4", eff(VolSlide, 0, 4)),
            ("AZZ", eff(VolSlide, 0, 0)),
            ("A40 ", eff(VolSlide, 4, 0)),
            ("A4G", eff(VolSlide, 4, 0)),
            // an effect letter is read from the UNTRIMMED text
            (" A40", None),
            ("\tA40", None),
            ("0A.", eff(Arpeggio, 10, 0)),
            ("047", eff(Arpeggio, 4, 7)),
            ("00A", eff(Arpeggio, 0, 10)),
            ("000", None),
            ("00", None),
            ("0", None),
            ("1FF", eff(PortaUp, 15, 15)),
            ("200", eff(PortaDown, 0, 0)),
            ("312", eff(TonePorta, 1, 2)),
            ("4A8", eff(Vibrato, 10, 8)),
            ("500", eff(TonePortaVol, 0, 0)),
            ("6FF", eff(VibratoVol, 15, 15)),
            ("7A3", eff(Tremolo, 10, 3)),
            ("880", eff(SetPan, 8, 0)),
            ("901", eff(SampleOffset, 0, 1)),
            ("B02", eff(PosJump, 0, 2)),
            ("C40", eff(SetVolume, 4, 0)),
            ("D10", eff(PatBreak, 1, 0)),
            ("G40", eff(SetGlobalVol, 4, 0)),
            ("H04", eff(GlobalVolSlide, 0, 4)),
            ("K00", eff(KeyOff, 0, 0)),
            ("L10", eff(SetEnvelopePos, 1, 0)),
            ("R31", eff(RetrigVol, 3, 1)),
            ("T22", eff(Tremor, 2, 2)),
            ("U44", eff(FineVibrato, 4, 4)),
            ("X12", eff(ExtraFinePorta, 1, 2)),
            // F: speed 01-1F, tempo 20-FF, F00 is speed 0 (a native song: speed 1)
            ("F00", Some(ParsedEffect::Speed(0))),
            ("F01", Some(ParsedEffect::Speed(1))),
            ("F06", Some(ParsedEffect::Speed(6))),
            ("F1F", Some(ParsedEffect::Speed(31))),
            ("F20", Some(ParsedEffect::Tempo(32))),
            ("F7D", Some(ParsedEffect::Tempo(125))),
            ("FFF", Some(ParsedEffect::Tempo(255))),
            ("F", Some(ParsedEffect::Speed(0))),
            ("f06", Some(ParsedEffect::Speed(6))),
            // letters with no meaning
            ("I00", None),
            ("J00", None),
            ("Q00", None),
            ("S00", None),
            ("V00", None),
            ("W00", None),
            ("Y00", None),
            ("Z00", None),
            ("...", None),
            ("", None),
            ("   ", None),
            ("-12", None),
            ("\u{FF21}40", None),
        ];
        for (text, want) in cases {
            assert_eq!(parse_effect(text), *want, "effect {text:?}");
        }
    }

    #[test]
    fn extended_effects() {
        use EffectType as T;
        use ExtSub as S;
        let table = [
            (S::FilterToggle, T::ExtEffect),
            (S::FinePortaUp, T::FinePortaUp),
            (S::FinePortaDown, T::FinePortaDown),
            (S::GlissandoCtrl, T::ExtEffect),
            (S::VibratoWave, T::SetVibratoWave),
            (S::SetFinetune, T::ExtEffect),
            (S::PatLoop, T::ExtEffect),
            (S::TremoloWave, T::SetTremoloWave),
            (S::SetPan, T::SetPan),
            (S::Retrigger, T::RetrigVol),
            (S::FineVolUp, T::VolSlide),
            (S::FineVolDown, T::VolSlide),
            (S::NoteCut, T::NoteCut),
            (S::NoteDelay, T::NoteDelay),
            (S::PatDelay, T::PatDelay),
            (S::InvertLoop, T::ExtEffect),
        ];
        for (x, (sub, kind)) in table.into_iter().enumerate() {
            for y in [0u8, 1, 5, 15] {
                let text = format!("E{x:X}{y:X}");
                assert_eq!(parse_effect(&text), ext(sub, kind, x as u8, y), "{text}");
            }
        }
        // the names are the DAW's
        assert_eq!(ExtSub::PatLoop.daw_name(), "patLoop");
        assert_eq!(EffectType::SetVibratoWave.daw_name(), "setVibratoWave");
    }

    #[test]
    fn unused_letters_are_nothing_in_either_column_and_the_rest_are_effects() {
        let nothing = "IJQSVWYZ";
        for letter in (b'0'..=b'9').chain(b'A'..=b'Z') {
            let text = format!("{}12", letter as char);
            let parsed = parse_effect(&text);
            let macro_letter = matches!(letter, b'M' | b'N' | b'O' | b'P');
            if nothing.contains(letter as char) {
                assert_eq!(parsed, None, "{text}");
            } else if macro_letter {
                assert!(matches!(parsed, Some(ParsedEffect::Macro { .. })), "{text}");
            } else {
                assert!(parsed.is_some(), "{text}");
            }
        }
    }

    fn raw(command: Value, param: Option<Value>) -> Option<ParsedEffect> {
        let mut e = NativeEntry::new(0);
        e.macro_ = Some("A40".into());
        e.macro2 = Some("F06".into());
        e.extras.insert("effectCommand".into(), command);
        if let Some(p) = param {
            e.extras.insert("effectParam".into(), p);
        }
        let cell = e.cell();
        // column 2 is always the text's
        assert_eq!(cell.columns[1], Some(ParsedEffect::Speed(6)));
        cell.columns[0]
    }

    #[test]
    fn raw_effect_bytes_replace_column_one() {
        use serde_json::json;
        use EffectType::*;
        assert_eq!(raw(json!(3), Some(json!(0x12))), eff(TonePorta, 1, 2));
        assert_eq!(raw(json!(0x0A), Some(json!(0x40))), eff(VolSlide, 4, 0));
        assert_eq!(
            raw(json!(0x0F), Some(json!(6))),
            Some(ParsedEffect::Speed(6))
        );
        assert_eq!(
            raw(json!(0x0F), Some(json!(0x7D))),
            Some(ParsedEffect::Tempo(125))
        );
        assert_eq!(
            raw(json!(0x0F), Some(json!(0))),
            Some(ParsedEffect::Speed(0))
        );
        assert_eq!(
            raw(json!(0x0E), Some(json!(0x12))),
            ext(ExtSub::FinePortaUp, FinePortaUp, 1, 2)
        );
        // arpeggio only with a parameter; a missing or null parameter is 0
        assert_eq!(raw(json!(0), Some(json!(0x37))), eff(Arpeggio, 3, 7));
        assert_eq!(raw(json!(0), None), None);
        assert_eq!(raw(json!(0), Some(Value::Null)), None);
        // `command & 0xff`, the parameter held to a byte
        assert_eq!(raw(json!(256 + 3), Some(json!(0x12))), eff(TonePorta, 1, 2));
        assert_eq!(raw(json!(3), Some(json!(999))), eff(TonePorta, 15, 15));
        assert_eq!(raw(json!(3), Some(json!(-4))), eff(TonePorta, 0, 0));
        // a command the profile does not know decodes to nothing: the text is ignored
        assert_eq!(raw(json!(0x7B), Some(json!(1))), None);
        assert_eq!(raw(json!(null), Some(json!(1))), eff(Arpeggio, 0, 1));
        assert_eq!(raw(json!("3"), Some(json!("18"))), eff(TonePorta, 1, 2));
    }

    #[test]
    fn a_text_entry_without_raw_bytes_reads_its_text() {
        let mut e = NativeEntry::new(0);
        e.note = Some("C-4".into());
        e.instrument = Some("07".into());
        e.volume = Some("40".into());
        e.macro_ = Some("A40".into());
        e.macro2 = Some("N10".into());
        assert_eq!(
            e.cell(),
            NativeCell {
                note: NativeNote::On(60),
                instrument: Some(7),
                volume: Some(0x40),
                columns: [eff(EffectType::VolSlide, 4, 0), mac(1, 0x10)],
            }
        );
        assert!(NativeEntry::new(3).cell().is_empty());
    }

    /// The DAW's own parsers (`parseTrackerNoteSymbol`, `normalizeInstrumentId`,
    /// `parseTrackerVolume`, `parseEffectCommand`) run over a corpus of strings,
    /// and what each said: `fixtures/native/cells.json`
    /// (`{notes: [[text, midi | "off" | null]], instruments: [[text, id | null]],
    /// volumes: [[text, n | null]], effects: [[text, null | ["m", index, value] |
    /// ["s", speed] | ["t", bpm] | ["e", type, x, y, sub?]]]}`). The corpus is
    /// every shape the grammar has a rule for, and the cases around them: white
    /// space of every kind, Unicode that upper-cases or reads as a digit, hex and
    /// exponent spellings, short and long texts.
    #[test]
    fn the_parsers_agree_with_the_daw_on_a_corpus() {
        let path = std::env::var_os("CUBED_CELLS_JSON")
            .map(PathBuf::from)
            .unwrap_or_else(|| fixtures().join("cells.json"));
        let corpus: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let rows = |key: &str| corpus[key].as_array().unwrap().clone();
        let mut bad = Vec::new();
        let mut checked = 0;
        for row in rows("notes") {
            let (text, want) = (row[0].as_str().unwrap(), &row[1]);
            let want = match want {
                Value::Null => NativeNote::None,
                Value::String(_) => NativeNote::Off,
                n => NativeNote::On(n.as_i64().unwrap() as i32),
            };
            if parse_note(text) != want {
                bad.push(format!(
                    "note {text:?}: {:?}, the DAW has {want:?}",
                    parse_note(text)
                ));
            }
            checked += 1;
        }
        for row in rows("instruments") {
            let text = row[0].as_str().unwrap();
            let want = row[1].as_str().and_then(instrument_of);
            if parse_instrument(text) != want {
                bad.push(format!(
                    "instrument {text:?}: {:?}, the DAW has {want:?} ({})",
                    parse_instrument(text),
                    row[1]
                ));
            }
            checked += 1;
        }
        for row in rows("volumes") {
            let text = row[0].as_str().unwrap();
            let want = row[1].as_u64().map(|v| v as u8);
            if parse_volume(text) != want {
                bad.push(format!(
                    "volume {text:?}: {:?}, the DAW has {want:?}",
                    parse_volume(text)
                ));
            }
            checked += 1;
        }
        for row in rows("effects") {
            let text = row[0].as_str().unwrap();
            let want = match &row[1] {
                Value::Null => None,
                Value::Array(a) => Some(match a[0].as_str().unwrap() {
                    "m" => ParsedEffect::Macro {
                        index: a[1].as_u64().unwrap() as u8,
                        value: a[2].as_f64().unwrap(),
                    },
                    "s" => ParsedEffect::Speed(a[1].as_u64().unwrap() as u8),
                    "t" => ParsedEffect::Tempo(a[1].as_u64().unwrap() as u8),
                    _ => {
                        let (x, y) = (a[2].as_u64().unwrap() as u8, a[3].as_u64().unwrap() as u8);
                        let name = a[1].as_str().unwrap();
                        let sub = a.get(4).and_then(Value::as_str);
                        // the DAW's names, through the Rust ones, so the comparison is on values
                        let got = parse_effect(text);
                        match got {
                            Some(ParsedEffect::Effect(e))
                                if e.kind.daw_name() == name
                                    && e.x == x
                                    && e.y == y
                                    && e.sub.map(ExtSub::daw_name) == sub =>
                            {
                                got.unwrap()
                            }
                            _ => {
                                bad.push(format!("effect {text:?}: {got:?}, the DAW has {a:?}"));
                                checked += 1;
                                continue;
                            }
                        }
                    }
                }),
                other => panic!("{other}"),
            };
            if parse_effect(text) != want {
                bad.push(format!(
                    "effect {text:?}: {:?}, the DAW has {want:?}",
                    parse_effect(text)
                ));
            }
            checked += 1;
        }
        println!("{checked} strings compared");
        assert!(checked >= 1000, "{checked}");
        assert!(
            bad.is_empty(),
            "{} differences:\n{}",
            bad.len(),
            bad.iter().take(60).cloned().collect::<Vec<_>>().join("\n")
        );
    }

    /// `NativeCell::from_parts` is the cell of the canonical text: every letter
    /// and parameter, in both columns.
    #[test]
    fn from_parts_equals_the_canonical_text_for_every_letter_and_parameter() {
        let letters: Vec<u8> = (b'0'..=b'9').chain(b'A'..=b'Z').collect();
        assert_eq!(letters.len(), 36);
        let mut checked = 0;
        for &letter in &letters {
            for param in 0..=255u8 {
                let text = format_effect(letter, param);
                for column in 0..2 {
                    let mut e = NativeEntry::new(0);
                    let mut parts = [None, None];
                    parts[column] = Some((letter, param));
                    if column == 0 {
                        e.macro_ = Some(text.clone());
                    } else {
                        e.macro2 = Some(text.clone());
                    }
                    let from_text = e.cell();
                    let from_parts =
                        NativeCell::from_parts(NativeNote::None, 0, None, parts[0], parts[1]);
                    assert_eq!(from_parts, from_text, "{text} in column {}", column + 1);
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 36 * 256 * 2);
    }

    #[test]
    fn from_parts_folds_letters_and_refuses_the_rest() {
        let a = NativeCell::from_parts(NativeNote::None, 0, None, Some((b'a', 0x40)), None);
        assert_eq!(a.columns[0], eff(EffectType::VolSlide, 4, 0));
        for bad in [0u8, b'.', b' ', b'-', b'[', 0xC4, 255] {
            let cell = NativeCell::from_parts(NativeNote::None, 0, None, Some((bad, 0x40)), None);
            assert_eq!(cell.columns[0], None, "{bad}");
        }
        // the instrument: 0 blank, 1..=130 a slot, above that no slot (`131`)
        let inst = |n| NativeCell::from_parts(NativeNote::None, n, None, None, None).instrument;
        assert_eq!(inst(0), None);
        assert_eq!(inst(1), Some(1));
        assert_eq!(inst(130), Some(130));
        assert_eq!(inst(131), Some(0));
        assert_eq!(inst(u16::MAX), Some(0));
        assert_eq!(parse_instrument(&format_instrument(131)), Some(0));
        // the volume byte 00 is a volume
        let v = NativeCell::from_parts(NativeNote::None, 0, Some(0), None, None);
        assert_eq!(v.volume, Some(0));
        assert!(!v.is_empty());
    }
}

// ------------------------------------------------------------- the rules of 4.2

mod rules {
    use super::*;

    #[test]
    fn rule_1_the_instrument_is_sticky_down_a_track_within_a_pattern() {
        let mut a = pattern("a", 8, 2);
        put(&mut a, 0, 0, ["C-4", "03", "", "", ""]);
        put(&mut a, 0, 1, ["D-4", "", "", "", ""]);
        put(&mut a, 0, 4, ["E-4", "", "", "", ""]);
        put(&mut a, 0, 5, ["F-4", "05", "", "", ""]);
        put(&mut a, 0, 6, ["G-4", "", "", "", ""]);
        put(&mut a, 1, 1, ["C-4", "", "", "", ""]);
        let mut b = pattern("b", 4, 2);
        put(&mut b, 0, 0, ["C-4", "", "", "", ""]);
        let p = NativeProgram::build(&song_of(vec![a, b], &[0, 1])).unwrap();
        assert_eq!(step(&p, 0, 0, 0).instrument, Some(3));
        assert_eq!(step(&p, 0, 1, 0).instrument, Some(3));
        assert_eq!(step(&p, 0, 4, 0).instrument, Some(3));
        assert_eq!(step(&p, 0, 5, 0).instrument, Some(5));
        assert_eq!(step(&p, 0, 6, 0).instrument, Some(5));
        // another track has its own
        assert_eq!(step(&p, 0, 1, 1).instrument, None);
        // the next pattern starts again: the player's latch carries it, not the step
        assert_eq!(step(&p, 1, 0, 0).instrument, None);
    }

    #[test]
    fn rule_1_an_id_no_slot_has_is_still_sticky() {
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 0, ["C-4", "0A", "", "", ""]);
        put(&mut a, 0, 1, ["D-4", "", "", "", ""]);
        put(&mut a, 0, 2, ["E-4", "131", "", "", ""]);
        put(&mut a, 0, 3, ["F-4", "", "", "", ""]);
        let p = one(a);
        assert_eq!(step(&p, 0, 0, 0).instrument, Some(0));
        assert_eq!(step(&p, 0, 1, 0).instrument, Some(0));
        assert_eq!(step(&p, 0, 2, 0).instrument, Some(0));
        assert_eq!(step(&p, 0, 3, 0).instrument, Some(0));
    }

    #[test]
    fn rule_2_the_last_entry_of_a_row_wins_and_rows_past_the_pattern_never_play() {
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 2, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 2, ["D-4", "01", "", "", ""]);
        put(&mut a, 0, 4, ["E-4", "01", "", "", ""]);
        put(&mut a, 0, 100, ["E-4", "01", "", "", ""]);
        // rows the file spells oddly are kept in the file and never played
        let mut odd = NativeEntry::new(1);
        odd.note = Some("G-4".into());
        for row in [
            serde_json::Number::from_f64(1.5).unwrap(),
            serde_json::Number::from(-1),
        ] {
            let mut e = odd.clone();
            e.row = Some(row);
            a.tracks[0].entries.push(e);
        }
        let mut none = odd.clone();
        none.row = None;
        a.tracks[0].entries.push(none);
        // 3.0 is row 3
        let mut three = odd.clone();
        three.row = Some(serde_json::Number::from_f64(3.0).unwrap());
        a.tracks[0].entries.push(three);
        let p = one(a);
        no_step(&p, 0, 0, 0);
        no_step(&p, 0, 1, 0);
        assert_eq!(step(&p, 0, 2, 0).midi, Some(62));
        assert_eq!(step(&p, 0, 3, 0).midi, Some(67));
        assert_eq!(p.pattern_rows(0), Some(4));
        assert!(p.step(0, 4, 0).is_none());
        assert!(p.step(0, 100, 0).is_none());
    }

    #[test]
    fn rule_3_two_effect_columns() {
        let mut a = pattern("a", 12, 1);
        // both columns hold an effect: column 1 wins
        put(&mut a, 0, 0, ["", "", "", "A40", "B02"]);
        put(&mut a, 0, 1, ["", "", "", "B02", "A40"]);
        // both hold a macro: column 2 wins
        put(&mut a, 0, 2, ["", "", "", "M80", "N40"]);
        put(&mut a, 0, 3, ["", "", "", "N40", "M80"]);
        // a macro and an effect run side by side, in either column
        put(&mut a, 0, 4, ["", "", "", "M80", "A40"]);
        put(&mut a, 0, 5, ["", "", "", "A40", "N10"]);
        // the first speed and the first tempo
        put(&mut a, 0, 6, ["", "", "", "F06", "F03"]);
        put(&mut a, 0, 7, ["", "", "", "F80", "F90"]);
        put(&mut a, 0, 8, ["", "", "", "F06", "F90"]);
        put(&mut a, 0, 9, ["", "", "", "F90", "F06"]);
        // a speed in column 1 does not block an effect in column 2
        put(&mut a, 0, 10, ["", "", "", "F06", "A40"]);
        put(&mut a, 0, 11, ["", "", "", "A40", "F06"]);
        let p = one(a);
        let e = |r| step(&p, 0, r, 0).effect.map(|e| (e.kind, e.x, e.y));
        assert_eq!(e(0), Some((EffectType::VolSlide, 4, 0)));
        assert_eq!(e(1), Some((EffectType::PosJump, 0, 2)));
        let m = |r| step(&p, 0, r, 0).macro_cmd.map(|m| (m.index, m.value));
        assert_eq!(m(2), Some((1, 0x40 as f64 / 255.0)));
        assert_eq!(m(3), Some((0, 0x80 as f64 / 255.0)));
        assert_eq!(m(4), Some((0, 0x80 as f64 / 255.0)));
        assert_eq!(e(4), Some((EffectType::VolSlide, 4, 0)));
        assert_eq!(m(5), Some((1, 0x10 as f64 / 255.0)));
        assert_eq!(e(5), Some((EffectType::VolSlide, 4, 0)));
        assert_eq!(step(&p, 0, 6, 0).speed, Some(6));
        assert_eq!(step(&p, 0, 7, 0).tempo, Some(0x80));
        let s = step(&p, 0, 8, 0);
        assert_eq!((s.speed, s.tempo), (Some(6), Some(0x90)));
        let s = step(&p, 0, 9, 0);
        assert_eq!((s.speed, s.tempo), (Some(6), Some(0x90)));
        let s = step(&p, 0, 10, 0);
        assert_eq!(
            (s.speed, s.effect.map(|e| e.kind)),
            (Some(6), Some(EffectType::VolSlide))
        );
        let s = step(&p, 0, 11, 0);
        assert_eq!(
            (s.speed, s.effect.map(|e| e.kind)),
            (Some(6), Some(EffectType::VolSlide))
        );
        // F00 is a speed command
        let mut b = pattern("b", 1, 1);
        put(&mut b, 0, 0, ["", "", "", "F00", ""]);
        assert_eq!(step(&one(b), 0, 0, 0).speed, Some(0));
    }

    #[test]
    fn rule_3_pan_is_the_first_macro_zero_of_either_column() {
        let mut a = pattern("a", 4, 1);
        // column 2's macro wins the macro, column 1's macro 0 is the pan
        put(&mut a, 0, 0, ["", "", "", "M80", "N40"]);
        put(&mut a, 0, 1, ["", "", "", "N40", "M40"]);
        put(&mut a, 0, 2, ["", "", "", "N40", "O20"]);
        put(&mut a, 0, 3, ["", "", "", "M..", ""]);
        let p = one(a);
        let s = step(&p, 0, 0, 0);
        assert_eq!(s.pan, Some(0x80 as f64 / 255.0));
        assert_eq!(s.macro_cmd.map(|m| m.index), Some(1));
        assert_eq!(step(&p, 0, 1, 0).pan, Some(0x40 as f64 / 255.0));
        assert_eq!(step(&p, 0, 2, 0).pan, None);
        assert_eq!(step(&p, 0, 3, 0).pan, Some(0.0));
    }

    fn with_range(rows: u32, ranges: &[(u32, u32, u8, f64, f64, InterpKind)]) -> NativePattern {
        let mut a = pattern("a", rows, 1);
        for &(s, e, m, sv, ev, k) in ranges {
            a.tracks[0]
                .interpolations
                .as_mut()
                .unwrap()
                .push(Interpolation::new(s, e, m, sv, ev, k));
        }
        a
    }

    #[test]
    fn rule_4_and_8_a_range_synthesizes_its_start_and_end_and_ramps_between() {
        let a = with_range(10, &[(2, 6, 1, 0.25, 1.0, InterpKind::Linear)]);
        let p = one(a);
        for row in [0, 1, 3, 4, 5, 7, 8, 9] {
            no_step(&p, 0, row, 0);
        }
        let start = step(&p, 0, 2, 0);
        assert!(!start.note_off);
        assert_eq!(start.midi, None);
        assert_eq!(start.instrument, None);
        let m = start.macro_cmd.unwrap();
        assert_eq!((m.index, m.value), (1, 0.25));
        assert_eq!(
            m.ramp,
            Some(MacroRamp {
                target_row: 6,
                target_value: 1.0,
                kind: InterpKind::Linear
            })
        );
        let end = step(&p, 0, 6, 0).macro_cmd.unwrap();
        assert_eq!(
            (end.index, end.value, end.ramp),
            (1, 0.25 + (1.0 - 0.25) * 1.0, None)
        );
    }

    #[test]
    fn rule_4_a_range_is_row_exact_exponential_and_single_row() {
        let a = with_range(
            8,
            &[
                (1, 3, 0, 0.0, 1.0, InterpKind::Exponential),
                (5, 5, 2, 0.1, 0.9, InterpKind::Linear),
            ],
        );
        let p = one(a);
        let m = step(&p, 0, 1, 0).macro_cmd.unwrap();
        assert_eq!(m.ramp.unwrap().kind, InterpKind::Exponential);
        // a range of one row: the end value, no ramp
        let single = step(&p, 0, 5, 0).macro_cmd.unwrap();
        assert_eq!((single.index, single.value, single.ramp), (2, 0.9, None));
        no_step(&p, 0, 2, 0);
    }

    #[test]
    fn rule_4_only_the_first_overlapping_range_of_a_row_is_used() {
        let a = with_range(
            10,
            &[
                (1, 6, 0, 0.0, 1.0, InterpKind::Linear),
                (1, 4, 2, 0.5, 0.6, InterpKind::Linear),
                (4, 6, 3, 0.2, 0.3, InterpKind::Linear),
            ],
        );
        let p = one(a);
        // row 1 starts two ranges: the first in file order
        assert_eq!(step(&p, 0, 1, 0).macro_cmd.unwrap().index, 0);
        // row 4 starts the third and ends the second: a start beats an end
        let m = step(&p, 0, 4, 0).macro_cmd.unwrap();
        assert_eq!((m.index, m.value), (3, 0.2));
        // row 6 ends the first and the third: the first
        assert_eq!(step(&p, 0, 6, 0).macro_cmd.unwrap().index, 0);
    }

    #[test]
    fn rule_4_an_explicit_macro_beats_the_synthesized_one_but_the_ramp_still_attaches() {
        let mut a = with_range(
            8,
            &[
                (1, 4, 1, 0.0, 1.0, InterpKind::Linear),
                (5, 7, 2, 0.0, 1.0, InterpKind::Linear),
            ],
        );
        // same macro as the range: explicit value, the range's ramp
        put(&mut a, 0, 1, ["", "", "", "N80", ""]);
        // another macro: explicit value, no ramp
        put(&mut a, 0, 5, ["", "", "", "M40", ""]);
        // an end row with its own macro: nothing synthesized
        put(&mut a, 0, 4, ["", "", "", "N10", ""]);
        let p = one(a);
        let m = step(&p, 0, 1, 0).macro_cmd.unwrap();
        assert_eq!((m.index, m.value), (1, 0x80 as f64 / 255.0));
        assert_eq!(m.ramp.unwrap().target_row, 4);
        let m = step(&p, 0, 5, 0).macro_cmd.unwrap();
        assert_eq!((m.index, m.ramp), (0, None));
        let m = step(&p, 0, 4, 0).macro_cmd.unwrap();
        assert_eq!((m.index, m.value, m.ramp), (1, 0x10 as f64 / 255.0, None));
    }

    #[test]
    fn rule_4_ranges_the_file_spells_oddly_do_nothing() {
        let mut a = with_range(8, &[(2, 4, 1, 0.0, 1.0, InterpKind::Linear)]);
        // a fractional row and a macro that does not exist never match
        let ranges = a.tracks[0].interpolations.as_mut().unwrap();
        let mut frac = ranges[0].clone();
        frac.start_row = serde_json::Number::from_f64(5.5);
        ranges.push(frac);
        let mut bad = ranges[0].clone();
        bad.macro_index = Some(serde_json::Number::from(9));
        bad.start_row = Some(serde_json::Number::from(6));
        bad.end_row = Some(serde_json::Number::from(7));
        ranges.push(bad);
        // a reversed range matches no row
        ranges.push(Interpolation::new(7, 5, 0, 0.0, 1.0, InterpKind::Linear));
        let p = one(a);
        assert!(p.step(0, 2, 0).is_some());
        for row in [5, 6, 7] {
            no_step(&p, 0, row, 0);
        }
    }

    #[test]
    fn rule_5_which_rows_build_a_step() {
        let mut a = pattern("a", 16, 1);
        put(&mut a, 0, 1, ["", "05", "", "", ""]); // instrument only: none
        put(&mut a, 0, 2, ["C-4", "", "", "", ""]);
        put(&mut a, 0, 3, ["###", "", "", "", ""]);
        put(&mut a, 0, 4, ["", "", "00", "", ""]);
        put(&mut a, 0, 5, ["", "", "", "M..", ""]);
        put(&mut a, 0, 6, ["", "", "", "F06", ""]);
        put(&mut a, 0, 7, ["", "", "", "F80", ""]);
        put(&mut a, 0, 8, ["", "", "", "A40", ""]);
        put(&mut a, 0, 9, ["", "", "", "", "A40"]);
        put(&mut a, 0, 10, ["---", "", "", "", ""]); // text that is no note: none
        put(&mut a, 0, 11, ["", "", ".8", "", ""]); // no volume: none
        put(&mut a, 0, 12, ["", "", "", "000", ""]); // a no-op: none
        put(&mut a, 0, 13, ["", "", "", "I00", ""]); // unknown letter: none
        put(&mut a, 0, 14, ["", "", "", "", ""]); // an empty entry: none
        let p = one(a);
        for row in [0, 1, 10, 11, 12, 13, 14, 15] {
            no_step(&p, 0, row, 0);
        }
        for row in [2, 3, 4, 5, 6, 7, 8, 9] {
            assert!(p.step(0, row, 0).is_some(), "row {row}");
        }
        assert_eq!(step(&p, 0, 4, 0).velocity, Some(0));
    }

    #[test]
    fn rule_5_an_instrument_only_row_does_not_make_the_instrument_sticky() {
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 0, ["", "05", "", "", ""]);
        put(&mut a, 0, 1, ["C-4", "", "", "", ""]);
        put(&mut a, 0, 2, ["", "06", "", "", ""]);
        put(&mut a, 0, 3, ["", "", "40", "", ""]);
        let p = one(a);
        assert_eq!(step(&p, 0, 1, 0).instrument, None);
        assert_eq!(step(&p, 0, 3, 0).instrument, None);
    }

    #[test]
    fn rule_6_a_note_off_carries_the_last_note_of_its_pattern_and_track() {
        let mut a = pattern("a", 6, 2);
        put(&mut a, 0, 0, ["###", "", "", "", ""]); // before any note
        put(&mut a, 0, 1, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 2, ["###", "", "", "", ""]);
        put(&mut a, 0, 3, ["E-4", "01", "", "", ""]);
        put(&mut a, 0, 4, ["###", "", "", "", ""]);
        put(&mut a, 1, 1, ["###", "", "", "", ""]);
        let mut b = pattern("b", 2, 2);
        put(&mut b, 0, 0, ["###", "", "", "", ""]);
        let p = NativeProgram::build(&song_of(vec![a, b], &[0, 1])).unwrap();
        let off = |pat, row, track| {
            let s = step(&p, pat, row, track);
            assert!(s.note_off);
            assert_eq!(s.velocity, None);
            s.midi
        };
        assert_eq!(off(0, 0, 0), None);
        assert_eq!(off(0, 2, 0), Some(60));
        assert_eq!(off(0, 4, 0), Some(64));
        assert_eq!(off(0, 1, 1), None);
        assert_eq!(off(1, 0, 0), None);
    }

    #[test]
    fn rule_7_velocity() {
        let mut a = pattern("a", 12, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]); // note + instrument: 255
        put(&mut a, 0, 1, ["C-4", "", "", "", ""]); // no instrument: the running volume
        put(&mut a, 0, 2, ["C-4", "01", "40", "", ""]); // the volume column
        put(&mut a, 0, 3, ["C-4", "00", "", "", ""]); // "00" is an instrument column
        put(&mut a, 0, 4, ["", "", "20", "", ""]); // a volume alone
        put(&mut a, 0, 5, ["", "01", "", "A40", ""]); // no note: no reset
        put(&mut a, 0, 6, ["###", "01", "", "", ""]); // a release does not reset
        put(&mut a, 0, 7, ["C-4", "01", ".8", "", ""]); // an unreadable volume is none
        put(&mut a, 0, 8, ["C-4", "01", "00", "", ""]); // a volume of 00 is silence
        put(&mut a, 0, 9, ["C-4", "01", "FF", "", ""]);
        put(&mut a, 0, 10, ["C-4", "abc", "", "", ""]);
        put(&mut a, 0, 11, ["C-4", " ", "", "", ""]);
        let p = one(a);
        let v = |row| step(&p, 0, row, 0).velocity;
        assert_eq!(v(0), Some(255));
        assert_eq!(v(1), None);
        assert_eq!(v(2), Some(0x40));
        assert_eq!(v(3), Some(255));
        assert_eq!(v(4), Some(0x20));
        assert_eq!(v(5), None);
        assert_eq!(v(6), None);
        assert_eq!(v(7), Some(255));
        assert_eq!(v(8), Some(0));
        assert_eq!(v(9), Some(255));
        assert_eq!(v(10), Some(255));
        assert_eq!(v(11), Some(255));
    }

    #[test]
    fn tone_porta_targets_follow_the_last_note_and_cross_patterns() {
        let mut a = pattern("a", 4, 2);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        put(&mut a, 0, 1, ["", "", "", "310", ""]); // aims at C-4
        put(&mut a, 0, 2, ["E-4", "", "", "310", ""]); // has its own note
        put(&mut a, 0, 3, ["", "", "", "510", ""]); // 5xy too: aims at E-4
        put(&mut a, 1, 1, ["", "", "", "310", ""]); // nothing before it on track 1
        let mut b = pattern("b", 3, 2);
        put(&mut b, 0, 0, ["", "", "", "320", ""]); // from the earlier pattern
        put(&mut b, 0, 1, ["###", "", "", "", ""]);
        put(&mut b, 0, 2, ["", "", "", "320", ""]); // a release states no note
        put(&mut b, 1, 1, ["G-4", "01", "", "", ""]);
        put(&mut b, 1, 2, ["", "", "", "310", ""]); // track 1's own target
        let p = NativeProgram::build(&song_of(vec![a, b], &[0, 1])).unwrap();
        let tp = |pat, row, track| {
            let s = step(&p, pat, row, track);
            (s.midi, s.tp_midi, s.target_midi())
        };
        assert_eq!(tp(0, 1, 0), (None, Some(60), Some(60)));
        assert_eq!(tp(0, 2, 0), (Some(64), None, Some(64)));
        assert_eq!(tp(0, 3, 0), (None, Some(64), Some(64)));
        assert_eq!(tp(0, 1, 1), (None, None, None));
        assert_eq!(tp(1, 0, 0), (None, Some(64), Some(64)));
        assert_eq!(tp(1, 2, 0), (None, Some(64), Some(64)));
        assert_eq!(tp(1, 2, 1), (None, Some(67), Some(67)));
    }

    /// The DAW writes a target into the shared step, so a pattern visited twice
    /// keeps what its first visit filled and, on the second visit, takes it as a
    /// note the row stated (the engine's `precomputeTonePortaTargets`).
    #[test]
    fn a_revisited_pattern_keeps_the_target_its_first_visit_filled() {
        let mut a = pattern("a", 2, 1); // a note
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        let mut b = pattern("b", 2, 1); // a tone porta with no note
        put(&mut b, 0, 0, ["", "", "", "310", ""]);
        let mut c = pattern("c", 2, 1); // another note
        put(&mut c, 0, 0, ["G-4", "01", "", "", ""]);
        let mut d = pattern("d", 2, 1); // another tone porta
        put(&mut d, 0, 0, ["", "", "", "310", ""]);
        // a b c b d: b is filled with C-4 the first time; the second time that fill
        // counts as stated, so d aims at C-4 as well and not at G-4
        let song = song_of(vec![a, b, c, d], &[0, 1, 2, 1, 3]);
        let p = NativeProgram::build(&song).unwrap();
        assert_eq!(step(&p, 1, 0, 0).tp_midi, Some(60));
        assert_eq!(step(&p, 3, 0, 0).tp_midi, Some(60));
        // played once only, d aims at G-4
        let song = song_of(
            song.patterns.iter().map(|p| (**p).clone()).collect(),
            &[0, 1, 2, 3],
        );
        let p = NativeProgram::build(&song).unwrap();
        assert_eq!(step(&p, 1, 0, 0).tp_midi, Some(60));
        assert_eq!(step(&p, 3, 0, 0).tp_midi, Some(67));
    }

    #[test]
    fn set_cell_rebuilds_one_track_and_refreshes_the_targets_of_every_pattern() {
        let mut a = pattern("a", 4, 1);
        put(&mut a, 0, 0, ["C-4", "01", "", "", ""]);
        let mut b = pattern("b", 4, 1);
        put(&mut b, 0, 1, ["", "", "", "310", ""]);
        let mut p = NativeProgram::build(&song_of(vec![a, b], &[0, 1, 0, 1])).unwrap();
        assert_eq!(step(&p, 1, 1, 0).tp_midi, Some(60));
        // the note moves: the target in the OTHER pattern follows
        let note = |n: i32| NativeCell {
            note: NativeNote::On(n),
            instrument: Some(1),
            ..NativeCell::default()
        };
        assert!(p.set_cell(0, 0, 0, note(72)));
        assert_eq!(step(&p, 1, 1, 0).tp_midi, Some(72));
        assert_eq!(step(&p, 0, 0, 0).midi, Some(72));
        // the note goes: nothing to aim at (the fills are cleared first, so the
        // second visit of pattern b does not keep a target of the old note)
        assert!(p.set_cell(0, 0, 0, NativeCell::default()));
        assert_eq!(step(&p, 1, 1, 0).tp_midi, None);
        assert!(p.cell(0, 0, 0).unwrap().is_empty());
        // out of range: refused, nothing changes
        let before = p.clone();
        assert!(!p.set_cell(2, 0, 0, note(1)));
        assert!(!p.set_cell(0, 1, 0, note(1)));
        assert!(!p.set_cell(0, 0, 4, note(1)));
        assert_eq!(p, before);
    }

    #[test]
    fn summaries() {
        let mut a = pattern("a", 6, 3);
        put(&mut a, 0, 0, ["C-4", "02", "", "F06", ""]);
        put(&mut a, 1, 0, ["C-4", "03", "", "", ""]);
        put(&mut a, 2, 1, ["", "", "", "F80", ""]);
        put(&mut a, 1, 2, ["", "", "", "F04", "F90"]);
        put(&mut a, 0, 3, ["D-4", "", "", "F05", ""]);
        put(&mut a, 0, 5, ["E-4", "07", "", "", ""]);
        put(&mut a, 2, 5, ["", "", "40", "", ""]);
        let mut p = one(a);
        let s = p.summary(0).unwrap();
        // the last speed in row order, tracks ascending in a row
        assert_eq!(s.last_speed, Some((3, 0, 5)));
        assert_eq!(s.last_tempo, Some((2, 1, 0x90)));
        assert_eq!(s.track_instrument, vec![Some((5, 7)), Some((2, 3)), None]);
        // an edit refreshes it
        let cell = NativeCell {
            note: NativeNote::On(50),
            instrument: Some(9),
            columns: [Some(ParsedEffect::Speed(3)), None],
            ..NativeCell::default()
        };
        assert!(p.set_cell(0, 2, 4, cell));
        let s = p.summary(0).unwrap();
        assert_eq!(s.last_speed, Some((4, 2, 3)));
        // the volume-only step on row 5 takes the new instrument as its sticky one
        assert_eq!(s.track_instrument[2], Some((5, 9)));
        assert!(p.summary(1).is_none());
    }

    #[test]
    fn patterns_with_different_track_counts() {
        let mut a = pattern("a", 4, 3);
        put(&mut a, 2, 0, ["C-4", "01", "", "", ""]);
        let mut b = pattern("b", 3, 1);
        put(&mut b, 0, 2, ["C-4", "01", "", "", ""]);
        let p = NativeProgram::build(&song_of(vec![a, b], &[0, 1])).unwrap();
        assert_eq!(p.tracks(), 3);
        assert_eq!(p.pattern_tracks(0), Some(3));
        assert_eq!(p.pattern_tracks(1), Some(1));
        assert_eq!(p.pattern_rows(1), Some(3));
        assert!(p.step(0, 0, 2).is_some());
        assert!(p.step(1, 2, 0).is_some());
        // a track the pattern lacks has no steps and takes no edits
        assert!(p.step(1, 0, 2).is_none());
        let mut q = p.clone();
        assert!(!q.set_cell(1, 2, 0, NativeCell::default()));
        assert_eq!(p.cell_count(), 4 * 3 + 3);
    }

    #[test]
    fn the_order_list_and_the_header() {
        let mut song = song_of(vec![pattern("a", 4, 1), pattern("b", 6, 1)], &[1, 0, 1]);
        song.bpm = serde_json::Number::from_f64(133.5).unwrap();
        song.initial_speed = 9;
        let p = NativeProgram::build(&song).unwrap();
        assert_eq!(p.order_count(), 3);
        assert_eq!(
            [
                p.pattern_at(0),
                p.pattern_at(1),
                p.pattern_at(2),
                p.pattern_at(3)
            ],
            [Some(1), Some(0), Some(1), None]
        );
        assert_eq!((p.bpm(), p.speed()), (133.5, 9));
        assert_eq!(p.pattern_count(), 2);
        assert_eq!(p.order_rows(), 6 + 4 + 6);
        // the speed is held to 1..=31, a whole-number bpm stays whole
        song.initial_speed = 99;
        song.bpm = serde_json::Number::from(120);
        let p = NativeProgram::build(&song).unwrap();
        assert_eq!((p.bpm(), p.speed()), (120.0, 31));
        song.initial_speed = 0;
        assert_eq!(NativeProgram::build(&song).unwrap().speed(), 1);
        // ids that name no pattern are dropped; none left: the current pattern, else the first
        song.sequence = vec!["nope".into(), "b".into()];
        assert_eq!(NativeProgram::build(&song).unwrap().pattern_at(0), Some(1));
        song.sequence = vec!["nope".into()];
        song.current_pattern_id = Some("b".into());
        assert_eq!(NativeProgram::build(&song).unwrap().pattern_at(0), Some(1));
        song.current_pattern_id = None;
        let p = NativeProgram::build(&song).unwrap();
        assert_eq!((p.order_count(), p.pattern_at(0)), (1, Some(0)));
        // a pattern of rows 0 takes the song's
        let mut song = song_of(vec![pattern("a", 4, 1)], &[0]);
        Arc::make_mut(&mut song.patterns[0]).rows = 0;
        song.pattern_rows = 12;
        assert_eq!(
            NativeProgram::build(&song).unwrap().pattern_rows(0),
            Some(12)
        );
    }

    #[test]
    fn building_refuses_a_song_with_no_pattern_or_too_many_cells() {
        let mut song = NativeSong::empty();
        song.patterns.clear();
        assert_eq!(
            NativeProgram::build(&song).unwrap_err(),
            "The song has no patterns"
        );
        // 513 patterns of 256 rows and 32 tracks: one pattern over the limit
        let big = Arc::new(pattern("big", 256, 32));
        let mut song = NativeSong::empty();
        song.patterns = (0..=MAX_CELLS / (256 * 32)).map(|_| big.clone()).collect();
        let err = NativeProgram::build(&song).unwrap_err();
        assert!(err.starts_with("The song is too big to play"), "{err}");
        // more than 32 tracks are cut at 32
        let mut song = song_of(vec![pattern("wide", 2, 40)], &[0]);
        let mut e = NativeEntry::new(0);
        e.note = Some("C-4".into());
        Arc::make_mut(&mut song.patterns[0]).tracks[35]
            .entries
            .push(e);
        let p = NativeProgram::build(&song).unwrap();
        assert_eq!(p.tracks(), MAX_TRACKS);
        assert_eq!(p.pattern_tracks(0), Some(MAX_TRACKS));
    }

    #[test]
    fn the_step_is_small() {
        let size = std::mem::size_of::<Option<NStep>>();
        assert!(size <= 128, "Option<NStep> is {size} bytes");
        let cell = std::mem::size_of::<NativeCell>();
        println!("Option<NStep> {size} bytes, NativeCell {cell} bytes");
    }
}

// --------------------------------------------------- the DAW's steps, fixture by fixture

mod fixtures {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
    }

    fn num(v: &Value, key: &str) -> Option<f64> {
        v.get(key).map(|n| n.as_f64().unwrap_or(f64::NAN))
    }

    /// Every difference between the program's step and the DAW's.
    fn compare_step(at: &str, got: &NStep, row: usize, want: &Value, out: &mut Vec<String>) {
        let mut diff = |what: &str, got: String, want: String| {
            if got != want {
                out.push(format!(
                    "{at} row {row} {what}: got {got}, the DAW has {want}"
                ));
            }
        };
        let w_instrument = want["instrumentId"].as_str().unwrap_or("?");
        diff(
            "instrument",
            format!("{:?}", got.instrument),
            format!("{:?}", instrument_of(w_instrument).map(|i| i as u8)),
        );
        diff(
            "isNoteOff",
            got.note_off.to_string(),
            want["isNoteOff"].as_bool().unwrap().to_string(),
        );
        // The DAW's dump is taken after the engine's tone-portamento pass, which
        // writes a target into `midi`; the program keeps it in `tp_midi`.
        diff(
            "midi",
            format!("{:?}", got.target_midi()),
            format!("{:?}", want.get("midi").map(|m| m.as_i64().unwrap() as i32)),
        );
        diff(
            "velocity",
            format!("{:?}", got.velocity),
            format!(
                "{:?}",
                want.get("velocity").map(|m| m.as_u64().unwrap() as u8)
            ),
        );
        diff(
            "speed",
            format!("{:?}", got.speed),
            format!(
                "{:?}",
                want.get("speedCommand").map(|m| m.as_u64().unwrap() as u8)
            ),
        );
        diff(
            "tempo",
            format!("{:?}", got.tempo),
            format!(
                "{:?}",
                want.get("tempoCommand").map(|m| m.as_u64().unwrap() as u8)
            ),
        );
        let effect = |e: &Effect| {
            format!(
                "{} {} {} {:?}",
                e.kind.daw_name(),
                e.x,
                e.y,
                e.sub.map(ExtSub::daw_name)
            )
        };
        diff(
            "effect",
            format!("{:?}", got.effect.as_ref().map(effect)),
            format!(
                "{:?}",
                want.get("effect").map(|e| {
                    format!(
                        "{} {} {} {:?}",
                        e["type"].as_str().unwrap(),
                        e["paramX"],
                        e["paramY"],
                        e.get("extSubtype").and_then(Value::as_str)
                    )
                })
            ),
        );
        // floats: to 1e-9 relative
        let mut float = |what: &str, got: Option<f64>, want: Option<f64>| match (got, want) {
            (None, None) => {}
            (Some(g), Some(w)) if close(g, w) => {}
            _ => out.push(format!(
                "{at} row {row} {what}: got {got:?}, the DAW has {want:?}"
            )),
        };
        float("pan", got.pan, num(want, "pan"));
        float(
            "macroValue",
            got.macro_cmd.map(|m| m.value),
            num(want, "macroValue"),
        );
        float(
            "macroIndex",
            got.macro_cmd.map(|m| m.index as f64),
            num(want, "macroIndex"),
        );
        let w_ramp = want.get("macroRamp");
        let g_ramp = got.macro_cmd.and_then(|m| m.ramp);
        match (g_ramp, w_ramp) {
            (None, None) => {}
            (Some(g), Some(w)) => {
                let kind = match g.kind {
                    InterpKind::Linear => "linear",
                    InterpKind::Exponential => "exponential",
                };
                if w["interpolation"].as_str() != Some(kind) {
                    out.push(format!(
                        "{at} row {row} ramp kind: got {kind}, the DAW has {}",
                        w["interpolation"]
                    ));
                }
                if w["targetRow"].as_u64() != Some(g.target_row as u64) {
                    out.push(format!(
                        "{at} row {row} ramp row: got {}, the DAW has {}",
                        g.target_row, w["targetRow"]
                    ));
                }
                if !close(g.target_value, w["targetValue"].as_f64().unwrap()) {
                    out.push(format!(
                        "{at} row {row} ramp value: got {}, the DAW has {}",
                        g.target_value, w["targetValue"]
                    ));
                }
            }
            (g, w) => out.push(format!("{at} row {row} ramp: got {g:?}, the DAW has {w:?}")),
        }
        // the program has no tone-porta fill of the DAW's steps (the DAW fills in the engine)
        if got.tp_midi.is_some()
            && !(got.effect.is_some_and(|e| {
                matches!(e.kind, EffectType::TonePorta | EffectType::TonePortaVol)
            }))
        {
            out.push(format!(
                "{at} row {row}: a target on a row with no tone portamento"
            ));
        }
    }

    /// The program against the DAW's `buildPlaybackSong` of the same song.
    fn compare(name: &str, program: &NativeProgram, daw: &Value) -> Vec<String> {
        let mut out = Vec::new();
        let patterns = daw["patterns"].as_array().unwrap();
        if patterns.len() != program.pattern_count() {
            out.push(format!(
                "{name}: {} patterns, the DAW has {}",
                program.pattern_count(),
                patterns.len()
            ));
            return out;
        }
        if !close(program.bpm(), daw["bpm"].as_f64().unwrap()) {
            out.push(format!(
                "{name}: bpm {}, the DAW has {}",
                program.bpm(),
                daw["bpm"]
            ));
        }
        if let Some(speed) = daw["initialSpeed"].as_u64() {
            if speed != program.speed() as u64 {
                out.push(format!(
                    "{name}: speed {}, the DAW has {speed}",
                    program.speed()
                ));
            }
        }
        // the order list, by pattern index (the first pattern with an id)
        let ids: Vec<&str> = patterns.iter().map(|p| p["id"].as_str().unwrap()).collect();
        let want_order: Vec<usize> = daw["sequence"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| ids.iter().position(|x| Some(*x) == id.as_str()).unwrap())
            .collect();
        let got_order: Vec<usize> = (0..program.order_count())
            .map(|o| program.pattern_at(o).unwrap())
            .collect();
        if want_order != got_order {
            out.push(format!(
                "{name}: order {got_order:?}, the DAW has {want_order:?}"
            ));
        }
        for (pi, p) in patterns.iter().enumerate() {
            if p["length"].as_u64() != Some(program.pattern_rows(pi).unwrap() as u64) {
                out.push(format!(
                    "{name} pattern {pi}: {:?} rows, the DAW has {}",
                    program.pattern_rows(pi),
                    p["length"]
                ));
            }
            let tracks = p["tracks"].as_array().unwrap();
            if tracks.len() != program.pattern_tracks(pi).unwrap() {
                out.push(format!(
                    "{name} pattern {pi}: {:?} tracks, the DAW has {}",
                    program.pattern_tracks(pi),
                    tracks.len()
                ));
                continue;
            }
            for (ti, t) in tracks.iter().enumerate() {
                let at = format!("{name} pattern {pi} track {ti}");
                let steps = t["steps"].as_array().unwrap();
                let rows: Vec<usize> = steps
                    .iter()
                    .map(|s| s["row"].as_u64().unwrap() as usize)
                    .collect();
                let mine: Vec<usize> = (0..program.pattern_rows(pi).unwrap())
                    .filter(|&r| program.step(pi, r, ti).is_some())
                    .collect();
                if rows != mine {
                    out.push(format!(
                        "{at}: steps on rows {mine:?}, the DAW has {rows:?}"
                    ));
                    continue;
                }
                for (s, &row) in steps.iter().zip(&rows) {
                    compare_step(&at, program.step(pi, row, ti).unwrap(), row, s, &mut out);
                }
            }
        }
        out
    }

    /// Every `<name>.steps.json` of the fixtures (the songs, `negative/` and `extra/`)
    /// and the `.cmod` beside it.
    fn all() -> Vec<(String, PathBuf, PathBuf)> {
        let mut found = Vec::new();
        for dir in [
            fixtures(),
            fixtures().join("negative"),
            fixtures().join("extra"),
        ] {
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .unwrap()
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".steps.json"))
                .collect();
            names.sort();
            for n in names {
                let stem = n.trim_end_matches(".steps.json").to_owned();
                let label = match dir.file_name().unwrap().to_str() {
                    Some(sub @ ("negative" | "extra")) => format!("{sub}/{stem}"),
                    _ => stem.clone(),
                };
                found.push((label, dir.join(format!("{stem}.cmod")), dir.join(n)));
            }
        }
        found
    }

    #[test]
    fn the_program_equals_the_daw_for_every_fixture() {
        let all = all();
        assert!(
            all.len() >= 80,
            "76 songs, 3 follow-the-DAW files, 1 extra: {}",
            all.len()
        );
        let mut failures = Vec::new();
        let mut steps = 0;
        for (name, cmod, json) in &all {
            let song =
                read_cmod(&std::fs::read(cmod).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
            let program = NativeProgram::build(&song).unwrap_or_else(|e| panic!("{name}: {e}"));
            let daw: Value = serde_json::from_slice(&std::fs::read(json).unwrap()).unwrap();
            steps += daw["patterns"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|p| p["tracks"].as_array().unwrap())
                .map(|t| t["steps"].as_array().unwrap().len())
                .sum::<usize>();
            failures.extend(compare(name, &program, &daw));
        }
        println!("{} fixtures, {steps} steps compared", all.len());
        assert!(steps >= 1000, "{steps}");
        assert!(
            failures.is_empty(),
            "{} differences:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// Real songs, when `CUBED_DAW_CMODS` (a directory, walked recursively) and
    /// `CUBED_DAW_STEPS` (a directory of `<name>.steps.json`, from the DAW harness's
    /// `dump_events.sh --song --out DIR song.cmod...`) are set: the program of each
    /// equals what the DAW builds, step for step. Skipped when unset.
    #[test]
    fn real_songs_equal_the_daw() {
        let (Some(songs), Some(steps)) = (
            std::env::var_os("CUBED_DAW_CMODS").map(PathBuf::from),
            std::env::var_os("CUBED_DAW_STEPS").map(PathBuf::from),
        ) else {
            eprintln!("CUBED_DAW_CMODS and CUBED_DAW_STEPS are not set: skipped");
            return;
        };
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
                .unwrap()
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|e| e == "cmod") {
                    out.push(path);
                }
            }
        }
        let mut files = Vec::new();
        walk(&songs, &mut files);
        let (mut compared, mut cells, mut failures) = (0, 0, Vec::new());
        for path in files {
            let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
            let target = steps.join(format!("{stem}.steps.json"));
            if !target.exists() {
                eprintln!("{stem}: no steps file, skipped");
                continue;
            }
            let song = match read_cmod(&std::fs::read(&path).unwrap()) {
                Ok(song) => song,
                Err(e)
                    if e.contains("only native synth songs")
                        || e.contains("only synth instruments") =>
                {
                    eprintln!("{stem}: {e}");
                    continue;
                }
                Err(e) => panic!("{stem}: {e}"),
            };
            let program = NativeProgram::build(&song).unwrap();
            let daw: Value = serde_json::from_slice(&std::fs::read(&target).unwrap()).unwrap();
            failures.extend(compare(&stem, &program, &daw));
            cells += program.cell_count();
            compared += 1;
        }
        println!("{compared} real songs, {cells} cells compared");
        assert!(
            failures.is_empty(),
            "{} differences:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }

    /// The fixtures that carry the cases the grammar tests list, so a change of
    /// the fixture set cannot silently empty the comparison above.
    #[test]
    fn the_comparison_covers_the_rules_it_claims() {
        let mut kinds = std::collections::BTreeSet::new();
        let (mut ramps, mut pans, mut offs, mut speeds, mut tempos, mut macros) =
            (0, 0, 0, 0, 0, 0);
        for (_, _, json) in all() {
            let daw: Value = serde_json::from_slice(&std::fs::read(json).unwrap()).unwrap();
            for p in daw["patterns"].as_array().unwrap() {
                for t in p["tracks"].as_array().unwrap() {
                    for s in t["steps"].as_array().unwrap() {
                        if let Some(e) = s.get("effect") {
                            kinds.insert(e["type"].as_str().unwrap().to_owned());
                        }
                        ramps += s.get("macroRamp").is_some() as u32;
                        pans += s.get("pan").is_some() as u32;
                        offs += s["isNoteOff"].as_bool().unwrap() as u32;
                        speeds += s.get("speedCommand").is_some() as u32;
                        tempos += s.get("tempoCommand").is_some() as u32;
                        macros += s.get("macroIndex").is_some() as u32;
                    }
                }
            }
        }
        assert!(kinds.len() >= 30, "{} effect kinds: {kinds:?}", kinds.len());
        assert!(
            ramps >= 5 && pans >= 10 && offs >= 10 && speeds >= 10 && tempos >= 10 && macros >= 50
        );
    }
}

// ------------------------------------------------------------------- live cells

mod live {
    use super::*;

    #[test]
    fn pack_and_unpack_round_trip_every_extreme() {
        let notes = [0u8, 1, 60, 127, 128, 129, 254, 255];
        let instruments = [0u8, 1, 130, 255];
        let volumes = [None, Some(0u8), Some(1), Some(0x7F), Some(0x80), Some(255)];
        let letters = [0u8, b'0', b'9', b'A', b'M', b'Z'];
        let params = [0u8, 1, 0x7F, 0x80, 0xFF];
        let mut count = 0;
        for &note in &notes {
            for &instrument in &instruments {
                for &volume in &volumes {
                    for &effect in &letters {
                        for &param in &params {
                            for &effect2 in &letters {
                                for &param2 in &params {
                                    let cell = LiveCell {
                                        note,
                                        instrument,
                                        volume,
                                        effect,
                                        param,
                                        effect2,
                                        param2,
                                    };
                                    let packed = pack(&cell);
                                    assert_eq!(unpack(&packed), cell, "{cell:?}");
                                    assert_eq!(cell.pack(), packed);
                                    assert_eq!(LiveCell::unpack(&packed), cell);
                                    // the layout the wire documents
                                    assert_eq!(packed.note, note);
                                    assert_eq!(packed.instrument, instrument);
                                    assert_eq!(packed.volume, volume.unwrap_or(0));
                                    assert_eq!(packed.effect, effect);
                                    assert_eq!(packed.param, param);
                                    assert_eq!(
                                        packed.period,
                                        param2 as u16
                                            | (effect2 as u16) << 8
                                            | (volume.is_some() as u16) << 15
                                    );
                                    count += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(count, 8 * 4 * 6 * 6 * 5 * 6 * 5);
    }

    #[test]
    fn the_volume_flag_tells_00_from_blank() {
        let blank = LiveCell::default();
        let zero = LiveCell {
            volume: Some(0),
            ..LiveCell::default()
        };
        assert_eq!(pack(&blank).period, 0);
        assert_eq!(pack(&zero).period, 1 << 15);
        assert_ne!(pack(&blank), pack(&zero));
        assert_eq!(unpack(&pack(&zero)).volume, Some(0));
        assert_eq!(unpack(&pack(&blank)).volume, None);
        // a letter keeps to 7 bits, so it cannot reach the flag
        let wild = LiveCell {
            effect2: 0xFF,
            ..LiveCell::default()
        };
        assert_eq!(pack(&wild).period & (1 << 15), 0);
    }

    #[test]
    fn a_live_cell_is_the_cell_of_its_text() {
        let mut rng = Rng(0x1234_5678_9ABC_DEF1);
        for _ in 0..5000 {
            let l = random_live(&mut rng);
            assert_eq!(entry_of(0, &l).cell(), l.to_cell(), "{l:?}");
        }
        assert_eq!(
            LiveCell {
                note: 128,
                instrument: 3,
                volume: Some(0),
                effect: b'M',
                param: 0x12,
                ..LiveCell::default()
            }
            .to_cell(),
            NativeCell {
                note: NativeNote::On(0),
                instrument: Some(3),
                volume: Some(0),
                columns: [mac(1, 0x20), None],
            }
        );
        for (byte, note) in [
            (0, NativeNote::None),
            (1, NativeNote::On(1)),
            (127, NativeNote::On(127)),
            (128, NativeNote::On(0)),
            (129, NativeNote::None),
            (254, NativeNote::None),
            (255, NativeNote::Off),
        ] {
            assert_eq!(
                LiveCell {
                    note: byte,
                    ..LiveCell::default()
                }
                .note_value(),
                note,
                "{byte}"
            );
        }
    }

    // ------------------------------------------------ random edits (the property)

    pub struct Rng(pub u64);

    impl Rng {
        pub fn next(&mut self) -> u64 {
            // xorshift64*
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        pub fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    pub fn random_live(rng: &mut Rng) -> LiveCell {
        const LETTERS: &[u8] = b"3355AFF0MNE1B7HK";
        let letter = |rng: &mut Rng| match rng.below(4) {
            0 => 0,
            _ => LETTERS[rng.below(LETTERS.len())],
        };
        LiveCell {
            note: match rng.below(8) {
                0..=2 => 0,
                3 => 255,
                4 => 128,
                _ => 24 + rng.below(48) as u8,
            },
            instrument: match rng.below(6) {
                0..=2 => 0,
                3 => 1 + rng.below(3) as u8,
                4 => 130,
                _ => 131 + rng.below(100) as u8,
            },
            volume: (rng.below(3) == 0).then(|| match rng.below(3) {
                0 => 0,
                1 => 255,
                _ => rng.below(256) as u8,
            }),
            effect: letter(rng),
            param: if rng.below(4) == 0 {
                0
            } else {
                rng.below(256) as u8
            },
            effect2: letter(rng),
            param2: if rng.below(4) == 0 {
                0
            } else {
                rng.below(256) as u8
            },
        }
    }

    /// The entry holding the canonical text of a live cell.
    pub fn entry_of(row: u32, l: &LiveCell) -> NativeEntry {
        let mut e = NativeEntry::new(row);
        e.note = match l.note {
            0 | 129..=254 => None,
            255 => Some("###".to_owned()),
            128 => Some(format_note(0)),
            n => Some(format_note(n as i32)),
        };
        e.instrument = (l.instrument != 0).then(|| format_instrument(l.instrument as u16));
        e.volume = l.volume.map(format_volume);
        e.macro_ = (l.effect != 0).then(|| format_effect(l.effect, l.param));
        e.macro2 = (l.effect2 != 0).then(|| format_effect(l.effect2, l.param2));
        e
    }

    /// A song of three patterns (6 and 5 rows, 3 and 2 tracks) played in an order
    /// that revisits them, so a target can come from a note several patterns back
    /// and a pattern can be visited twice.
    fn property_song(rng: &mut Rng) -> NativeSong {
        let dims = [(6u32, 3usize), (5, 2), (6, 3)];
        let mut patterns = Vec::new();
        for (i, &(rows, tracks)) in dims.iter().enumerate() {
            let mut p = pattern(&format!("p{i}"), rows, tracks);
            for t in 0..tracks {
                for row in 0..rows {
                    if rng.below(2) == 0 {
                        p.tracks[t].entries.push(entry_of(row, &random_live(rng)));
                    }
                }
                // a range on some tracks, so macro steps appear and move
                if rng.below(3) == 0 {
                    let start = rng.below(rows as usize - 1) as u32;
                    p.tracks[t]
                        .interpolations
                        .as_mut()
                        .unwrap()
                        .push(Interpolation::new(
                            start,
                            start + 1 + rng.below((rows - start) as usize) as u32,
                            rng.below(4) as u8,
                            0.0,
                            1.0,
                            InterpKind::Linear,
                        ));
                }
            }
            patterns.push(p);
        }
        song_of(patterns, &[0, 1, 0, 2, 1, 0, 2, 2])
    }

    /// Applies a live edit to the song, as the document would: the entry of the
    /// row is replaced.
    fn edit_song(song: &mut NativeSong, pattern: usize, track: usize, row: usize, l: &LiveCell) {
        let p = Arc::make_mut(&mut song.patterns[pattern]);
        p.tracks[track]
            .entries
            .retain(|e| e.row_index() != Some(row as u32));
        if *l != LiveCell::default() {
            p.tracks[track].entries.push(entry_of(row as u32, l));
        }
    }

    /// After any sequence of `set_cell`, the program equals the program built
    /// from the song with the same edits: steps, summaries and the tone-portamento
    /// targets, across patterns that are revisited.
    #[test]
    fn after_any_edits_the_program_equals_a_fresh_build() {
        let mut edits = 0;
        let mut targets_seen = 0;
        for seed in 1..=60u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let mut song = property_song(&mut rng);
            let mut program = NativeProgram::build(&song).unwrap();
            for edit in 0..40 {
                let pattern = rng.below(3);
                let tracks = program.pattern_tracks(pattern).unwrap();
                let rows = program.pattern_rows(pattern).unwrap();
                let (track, row) = (rng.below(tracks), rng.below(rows));
                let live = if rng.below(6) == 0 {
                    LiveCell::default()
                } else {
                    random_live(&mut rng)
                };
                assert!(program.set_cell(pattern, track, row, live.to_cell()));
                edit_song(&mut song, pattern, track, row, &live);
                let fresh = NativeProgram::build(&song).unwrap();
                assert_eq!(
                    program, fresh,
                    "seed {seed} edit {edit}: pattern {pattern} track {track} row {row} {live:?}"
                );
                edits += 1;
            }
            for p in 0..program.pattern_count() {
                for r in 0..program.pattern_rows(p).unwrap() {
                    for t in 0..program.pattern_tracks(p).unwrap() {
                        targets_seen +=
                            program.step(p, r, t).is_some_and(|s| s.tp_midi.is_some()) as usize;
                    }
                }
            }
        }
        assert_eq!(edits, 60 * 40);
        // the walk really exercised tone portamento targets
        assert!(targets_seen > 100, "{targets_seen}");
    }

    /// What a build and an edit cost on a big song (numbers for the record: run
    /// with `--release --nocapture`; the test asserts only that an edit is cheaper
    /// than a rebuild).
    #[test]
    fn what_a_build_and_an_edit_cost() {
        use std::time::Instant;
        let mut rng = Rng(99);
        let mut patterns = Vec::new();
        for i in 0..16 {
            let mut p = pattern(&format!("p{i}"), 256, 32);
            for t in 0..32 {
                for row in 0..256 {
                    if rng.below(3) == 0 {
                        p.tracks[t]
                            .entries
                            .push(entry_of(row, &random_live(&mut rng)));
                    }
                }
            }
            patterns.push(p);
        }
        // 64 order positions over the 16 patterns
        let order: Vec<usize> = (0..64).map(|i| i % 16).collect();
        let song = song_of(patterns, &order);
        let started = Instant::now();
        let mut program = NativeProgram::build(&song).unwrap();
        let build = started.elapsed();
        let mut worst = std::time::Duration::ZERO;
        let mut total = std::time::Duration::ZERO;
        for _ in 0..200 {
            let (pattern, track, row) = (rng.below(16), rng.below(32), rng.below(256));
            let cell = random_live(&mut rng).to_cell();
            let started = Instant::now();
            program.set_cell(pattern, track, row, cell);
            let took = started.elapsed();
            worst = worst.max(took);
            total += took;
        }
        println!(
            "{} cells, {} order rows: build {build:?}; set_cell mean {:?}, worst {worst:?}",
            program.cell_count(),
            program.order_rows(),
            total / 200
        );
        assert!(total / 200 < build);
    }

    #[test]
    fn setting_a_cell_to_itself_changes_nothing() {
        let mut rng = Rng(77);
        let song = property_song(&mut rng);
        let mut program = NativeProgram::build(&song).unwrap();
        let before = program.clone();
        let cell = *program.cell(0, 1, 1).unwrap();
        assert!(program.set_cell(0, 1, 1, cell));
        assert_eq!(program, before);
    }

    /// `set_cell` does not allocate once the program is built (it runs on the
    /// audio thread).
    #[test]
    fn set_cell_allocates_nothing_after_build() {
        let mut rng = Rng(4242);
        let song = property_song(&mut rng);
        let mut program = NativeProgram::build(&song).unwrap();
        let edits: Vec<(usize, usize, usize, NativeCell)> = (0..500)
            .map(|_| {
                let pattern = rng.below(3);
                let track = rng.below(program.pattern_tracks(pattern).unwrap());
                let row = rng.below(program.pattern_rows(pattern).unwrap());
                (pattern, track, row, random_live(&mut rng).to_cell())
            })
            .collect();
        let (changed, allocations) = allocations_in(|| {
            let mut changed = 0;
            for &(pattern, track, row, cell) in &edits {
                changed += program.set_cell(pattern, track, row, cell) as u32;
            }
            changed
        });
        assert_eq!(changed, 500);
        assert_eq!(allocations, 0, "set_cell allocated");
        // and the counter does count: a build allocates
        let (_, built) = allocations_in(|| NativeProgram::build(&song).unwrap());
        assert!(built > 10, "the counting allocator counts: {built}");
        // converting a live cell allocates nothing either
        let live = random_live(&mut rng);
        let (_, a) = allocations_in(|| live.to_cell());
        assert_eq!(a, 0);
    }
}
