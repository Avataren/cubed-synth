//! Every file here is made up: its registers are a counted row or a plain voice of our own.

use cubed_opl::a2::{aplib, lzh};
use serde_json::{json, Value};

use super::super::super::{of, voice_bank, Classic, FileSound, VoiceFile};
use super::super::voice::{settings, Registers};
use super::*;
use crate::midi::presets::PresetSource;

/// A plain voice, and one that differs in every byte.
const PLAIN: Registers = [
    0x21, 0x22, 0x1a, 0x03, 0xf3, 0xd4, 0x45, 0x36, 0x01, 0x02, 0x0a,
];
const OTHER: Registers = [
    0x32, 0xe1, 0x9b, 0x44, 0xc5, 0xb2, 0x27, 0x18, 0x03, 0x00, 0x05,
];

/// The settings of a voice, with a default for what it does not say.
fn says(voice: &Voice, key: &str) -> Value {
    let set = settings(&voice.voice).unwrap();
    set.get(key).cloned().unwrap_or(json!("not said"))
}

fn holds(voice: &Voice, all: &[(&str, Value)]) {
    for (key, value) in all {
        assert_eq!(says(voice, key), *value, "{}: {key}", voice.name);
    }
}

fn registers(voice: &Voice) -> &str {
    voice.voice["registers"].as_str().unwrap()
}

fn hex(all: &[&[u8]]) -> String {
    all.concat().iter().map(|b| format!("{b:02x}")).collect()
}

/// A name in a room of so many bytes.
fn room(name: &str, size: usize) -> Vec<u8> {
    let mut room = name.as_bytes().to_vec();
    room.resize(size, 0);
    room
}

/// The same with its length before it.
fn pascal(name: &str, size: usize) -> Vec<u8> {
    [&[name.len() as u8][..], &room(name, size - 1)].concat()
}

// ----- the files ----------------------------------------------------------------------------

fn sbi(mark: &[u8], name: &str, rest: &[u8]) -> Vec<u8> {
    [mark, &room(name, 32), rest].concat()
}

/// A voice as DMX has it, and its offset.
fn dmx(r: &Registers, offset: i16) -> Vec<u8> {
    let mut v = vec![
        r[0],
        r[4],
        r[6],
        r[8],
        r[2] & 0xc0,
        r[2] & 63,
        r[10],
        r[1],
        r[5],
        r[7],
        r[9],
        r[3] & 0xc0,
        r[3] & 63,
        0,
    ];
    v.extend(offset.to_le_bytes());
    v
}

fn op2() -> Vec<u8> {
    let mut file = b"#OPL_II#".to_vec();
    for i in 0..175 {
        let (flags, tune, key) = match i {
            0 => (4u16, 128 + 6, 0),
            128 => (1, 128, 24),
            _ => (0, 128, 0),
        };
        file.extend(flags.to_le_bytes());
        file.extend([tune, key]);
        // Program 3 is empty.
        let first = if i == 3 { [0; 11] } else { PLAIN };
        file.extend(dmx(&first, if i == 5 { 0 } else { -12 }));
        file.extend(dmx(&OTHER, -5));
    }
    for i in 0..175 {
        file.extend(room(&format!("Number {i}"), 32));
    }
    file
}

/// An instrument of the OPL3 bank editor.
fn wohl(name: &str, offsets: [i16; 2], tune: i8, key: u8, flags: u8) -> Vec<u8> {
    let mut r = room(name, 32);
    offsets.iter().for_each(|o| r.extend(o.to_be_bytes()));
    r.extend([0, tune as u8, key, flags, PLAIN[10], OTHER[10]]);
    for v in [PLAIN, OTHER] {
        // The carrier, then the modulator.
        for i in [1, 0] {
            r.extend([v[i], v[2 + i], v[4 + i], v[6 + i], v[8 + i]]);
        }
    }
    r
}

fn wopl(version: u16) -> Vec<u8> {
    let mut file = b"WOPL3-BANK\0".to_vec();
    file.extend(version.to_le_bytes());
    file.extend([0, 2, 0, 1, 0b01, 0]);
    if version >= 2 {
        for (name, low, high) in [("One", 0, 0), ("Eight", 0, 8), ("Kit", 0, 0)] {
            file.extend(room(name, 32));
            file.extend([low, high]);
        }
    }
    for i in 0..3 * 128 {
        let one = match i {
            0 => wohl("Double", [-12, 7], -4, 0, 3),
            1 => wohl("Four", [0, 0], 0, 0, 1),
            2 => wohl("Nothing", [0, 0], 0, 0, 4),
            130 => wohl("Varied", [5, 0], 0, 0, 0),
            294 => wohl("Snare", [12, 0], 0, 38, 0x10),
            295 => wohl("Clap", [0, 0], 0, 0, 0),
            _ => vec![0; 62],
        };
        file.extend(one);
        if version >= 3 {
            file.extend([0; 4]);
        }
    }
    file
}

/// An instrument of Adlib Tracker II, of 47 bytes.
fn tracked(name: &str, r: &Registers, side: u8, tune: i8, drum: u8) -> Vec<u8> {
    [&r[..], &[side, tune as u8, drum], &pascal(name, 33)].concat()
}

/// A table of registers: its head, then rows of registers, slide and duration.
fn table(head: [u8; 6], rows: &[(Registers, i16, u8)]) -> Vec<u8> {
    let mut t = head.to_vec();
    for (r, slide, duration) in rows {
        t.extend(r);
        t.extend(slide.to_le_bytes());
        t.extend([0, *duration]);
    }
    t.resize(6 + 255 * 15, 0);
    t
}

fn a2(mark: &[u8], check: usize, version: u8, lengths: &[u8], data: &[&[u8]]) -> Vec<u8> {
    let data = data.concat();
    [mark, &vec![7; check], &[version], lengths, &data].concat()
}

/// A bank of Adlib Tracker II with tables: the third instrument has all three.
fn a2w() -> Vec<u8> {
    let mut names = Vec::new();
    let mut instruments = Vec::new();
    let mut tables = Vec::new();
    for i in 0..255 {
        names.extend(pascal(&format!("Own {i}"), 33));
        let r = if i < 4 { PLAIN } else { [0; 11] };
        instruments.extend(&tracked("", &r, 0, 0, 0)[..14]);
        let louder = {
            let mut r = PLAIN;
            // 63 less the attenuation, and two steps louder.
            (r[2], r[3]) = (63 - 0x1a, 63 - 3);
            r
        };
        let mut softer = louder;
        softer[2] -= 9;
        let head = if i == 2 { [2, 1, 2, 0, 1, 2] } else { [0; 6] };
        tables.extend(table(head, &[(louder, 0, 2), (softer, 0, 2)]));
    }
    let mut moves = vec![0; 255 * 521];
    // Three notes of a chord, each for two ticks, round and round.
    moves[..8].copy_from_slice(&[3, 2, 1, 3, 0, 0, 4, 7]);
    // The second table of pitch: up and down after ten ticks.
    let pitch = 521 + 260;
    moves[pitch..pitch + 10].copy_from_slice(&[4, 1, 10, 1, 4, 0, 0, 5, 0, 251]);
    let mut pairs = vec![0; 129];
    (pairs[0], pairs[1]) = (1, 1);
    let blocks = [
        lzh::pack(&[names, instruments, tables, pairs].concat()),
        lzh::pack(&moves),
        lzh::pack(&[0; 255 * 28]),
    ];
    let lengths: Vec<u8> = blocks
        .iter()
        .flat_map(|b| (b.len() as u32).to_le_bytes())
        .collect();
    let blocks = [&blocks[0][..], &blocks[1], &blocks[2]];
    a2(b"_A2insbank_w/macros_", 4, 3, &lengths, &blocks)
}

/// The numbers of an operator as AdLib's files have them.
fn parts(r: &Registers, i: usize) -> [u8; 13] {
    let flag = |bit: u8| (r[i] & bit != 0) as u8;
    [
        r[2 + i] >> 6,
        r[i] & 15,
        r[10] >> 1 & 7,
        r[4 + i] >> 4,
        r[6 + i] >> 4,
        flag(0x20),
        r[4 + i] & 15,
        r[6 + i] & 15,
        r[2 + i] & 63,
        flag(0x80),
        flag(0x40),
        flag(0x10),
        (r[10] & 1 == 0) as u8,
    ]
}

fn bnk() -> Vec<u8> {
    let mut file = b"\x01\x00ADLIB-".to_vec();
    file.extend([2, 0, 3, 0]);
    file.extend(28u32.to_le_bytes());
    file.extend((28 + 3 * 12u32).to_le_bytes());
    file.extend([0; 8]);
    for (nth, used, name) in [(1u16, 1, "BELL"), (0, 1, "DRUM"), (2, 0, "UNUSED")] {
        file.extend(nth.to_le_bytes());
        file.push(used);
        file.extend(room(name, 9));
    }
    for (drum, r) in [([1, 7], OTHER), ([0, 0], PLAIN), ([0, 0], PLAIN)] {
        file.extend(drum);
        file.extend(parts(&r, 0));
        file.extend(parts(&r, 1));
        file.extend([r[8], r[9]]);
    }
    file
}

fn ins(r: &Registers) -> Vec<u8> {
    let numbers = [
        &[0][..],
        &parts(r, 0),
        &parts(r, 1),
        &[r[8], r[9]],
        &[0; 11],
    ];
    numbers.concat().iter().flat_map(|n| [*n, 0]).collect()
}

/// A song of Scream Tracker 3 with one AdLib instrument.
fn s3m(rate: u32, volume: u8) -> Vec<u8> {
    let mut file = room("Made up", 28);
    file.extend([0x1a, 16, 0, 0, 2, 0, 1, 0, 1, 0, 0, 0, 0x20, 0x13, 2, 0]);
    file.extend(b"SCRM");
    file.extend([64, 6, 125, 0x30, 0, 0]);
    file.resize(64, 0);
    file.extend([16; 1]);
    file.resize(96, 255);
    // Its orders, then where the instrument and the pattern are.
    file.extend([0, 255, 8, 0, 14, 0]);
    file.resize(128, 0);
    let mut own = vec![2];
    own.extend(room("SOUND", 12));
    own.extend([0; 3]);
    own.extend(PLAIN);
    own.extend([0, volume, 0, 0, 0]);
    own.extend(rate.to_le_bytes());
    own.resize(48, 0);
    own.extend(room("Tin whistle", 28));
    own.extend(b"SCRI");
    file.extend(own);
    file.resize(14 * 16, 0);
    file.extend([66, 0]);
    file.extend([0; 64]);
    file
}

fn all() -> Vec<(&'static str, Vec<u8>)> {
    let tail = [&PLAIN[..], &[7, 5, 50, 0, 0]].concat();
    let ibk: Vec<u8> = [&PLAIN[..], &[0; 5]].concat().repeat(128);
    let one = [
        tracked("Pair", &PLAIN, 1, -5, 0),
        tracked("Of it", &OTHER, 2, 0, 0),
    ]
    .concat();
    let packed = aplib::pack(&one[..47]);
    let long = lzh::pack(&one);
    let old = [&PLAIN[..], &[0, 9], &pascal("Old one", 23)].concat();
    let own = tracked("Kick", &PLAIN, 0, 0, 0);
    let mut row = PLAIN;
    (row[2], row[3]) = (10, 60);
    let falls = [
        &own[..],
        &table(
            [3, 0, 0, 0, 0, 0],
            &[(row, 0, 1), (row, -171, 1), (row, -342, 1)],
        ),
        &[0; 28],
    ];
    let falls = aplib::pack(&falls.concat());
    let len = |n: usize| (n as u16).to_le_bytes();
    let mut names = pascal("First", 33).repeat(250);
    names.extend([&PLAIN[..], &[0, 0]].concat().repeat(250));
    vec![
        ("sbi", sbi(b"SBI\x1a", "Tin roof", &tail)),
        (
            "4op",
            sbi(b"4OP\x1a", "Broad", &[&PLAIN[..], &OTHER, &[0, 0]].concat()),
        ),
        (
            "ibk",
            [&b"IBK\x1a"[..], &ibk, &room("Nine", 9 * 128)].concat(),
        ),
        ("op2", op2()),
        ("wopl", wopl(2)),
        (
            "opli",
            [
                &b"WOPL3-INST\0\x02\0\0"[..],
                &wohl("Alone", [2, 0], 0, 0, 0),
            ]
            .concat(),
        ),
        ("a2i", a2(b"_A2ins_", 2, 9, &len(packed.len()), &[&packed])),
        (
            "a2i pair",
            a2(b"_A2ins_", 2, 10, &len(long.len()), &[&long]),
        ),
        ("a2i old", a2(b"_A2ins_", 2, 8, &[old.len() as u8], &[&old])),
        (
            "a2f",
            a2(b"_A2ins_w/fm-macro_", 4, 1, &len(falls.len()), &[&falls]),
        ),
        (
            "a2b",
            a2(b"_A2insbank_", 4, 4, &len(names.len()), &[&names]),
        ),
        ("a2w", a2w()),
        ("bnk", bnk()),
        ("ins", ins(&PLAIN)),
        ("s3m", s3m(8363, 63)),
    ]
}

fn file(kind: &str) -> Vec<u8> {
    all().into_iter().find(|f| f.0 == kind).unwrap().1
}

fn first(kind: &str) -> Voice {
    read(&file(kind)).unwrap().remove(0)
}

fn opl() -> &'static Classic {
    of(PresetSource::Opl).unwrap()
}

// ----- what they come to --------------------------------------------------------------------

#[test]
fn every_kind_of_file_is_known_by_what_is_in_it() {
    for (kind, bytes) in all() {
        let file = VoiceFile::read(&bytes).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(file.source(), PresetSource::Opl, "{kind}");
        for i in 0..file.len() {
            file.check(i).unwrap_or_else(|e| panic!("{kind} {i}: {e}"));
        }
        voice_bank(kind, &bytes).unwrap_or_else(|e| panic!("{kind}: {e}"));
    }
}

#[test]
fn a_sound_of_a_file_is_a_patch_with_a_name_and_a_level() {
    let file = VoiceFile::read(&op2()).unwrap();
    let patch = |db: f32| -> Value {
        let sound = FileSound {
            index: 0,
            name: Some("Tin Moon"),
            db,
            unison: false,
        };
        serde_json::from_str(&file.patch(&sound).unwrap()).unwrap()
    };
    let (plain, louder) = (patch(0.0), patch(6.0));
    assert_eq!(louder["metadata"]["name"], "Tin Moon");
    let gain = |patch: &Value| patch["playing"]["gain"].as_f64().unwrap();
    let db = 20.0 * (gain(&louder) / gain(&plain)).log10();
    assert!((db - 6.0).abs() < 0.01, "{db}");
}

#[test]
fn a_sound_blasters_instrument() {
    let one = first("sbi");
    assert_eq!(
        (one.name.as_str(), registers(&one)),
        ("Tin roof", &hex(&[&PLAIN])[..])
    );
    holds(
        &one,
        &[
            ("drum", json!(2)),
            ("detune_semi", json!(5)),
            ("fixed_note", json!(50)),
            ("mode", json!("not said")),
        ],
    );
    let four = first("4op");
    assert_eq!(registers(&four), hex(&[&PLAIN, &OTHER]));
    holds(&four, &[("mode", json!(1)), ("connection2", json!(1))]);
    // Many in one file, the last without the bytes that fill it up.
    let many = [file("sbi"), file("4op"), file("sbi")].concat();
    assert_eq!(read(&many[..many.len() - 5]).unwrap().len(), 3);
    assert!(read(&many[..many.len() - 6])
        .unwrap_err()
        .contains("ends early"));
    let bank = read(&file("ibk")).unwrap();
    assert_eq!((bank.len(), bank[0].name.as_str()), (128, "Nine"));
}

#[test]
fn dooms_bank_has_its_programs_and_drums() {
    let voices = read(&op2()).unwrap();
    // One is empty.
    assert_eq!(voices.len(), 174);
    let double = &voices[0];
    assert_eq!(registers(double), hex(&[&PLAIN, &OTHER]));
    holds(
        double,
        &[
            ("mode", json!(2)),
            ("second_semi", json!(7)),
            // Three steps of a thirty-second of a semitone.
            ("second_cents", json!(9.375)),
            ("detune_oct", json!("not said")),
        ],
    );
    assert_eq!(registers(&voices[1]), hex(&[&PLAIN]));
    holds(&voices[4], &[("detune_oct", json!(1))]);
    holds(&voices[127], &[("fixed_note", json!(36))]);

    let bank = voice_bank("Doom", &op2()).unwrap();
    assert_eq!((bank.programs().len(), bank.kits().len()), (127, 1));
    assert!(bank.programs().iter().all(|p| p.program != 3));
    let last = bank.programs().last().unwrap();
    assert_eq!((last.program, last.name.as_str()), (127, "Number 127"));
    let keys: Vec<u8> = bank.kits()[0].keys().collect();
    assert_eq!((keys.len(), keys[0]), (47, 35));
}

#[test]
fn the_bank_editors_files() {
    for version in 1..=3 {
        let voices = read(&wopl(version)).unwrap();
        let names: Vec<&str> = voices.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, ["Double", "Four", "Varied", "Snare", "Clap"]);
        let (double, four) = (&voices[0], &voices[1]);
        assert_eq!(registers(double), hex(&[&PLAIN, &OTHER]));
        holds(
            double,
            &[
                ("mode", json!(2)),
                ("detune_oct", json!(-1)),
                ("second_semi", json!(19)),
                ("second_cents", json!(-6.25)),
                ("deep_tremolo", json!(true)),
                ("deep_vibrato", json!("not said")),
            ],
        );
        holds(four, &[("mode", json!(1))]);
        holds(&voices[3], &[("fixed_note", json!(50)), ("drum", json!(2))]);
        holds(&voices[4], &[("fixed_note", json!(39))]);
        let bank = voice_bank("W", &wopl(version)).unwrap();
        assert!(bank.program(0, 0, 1).is_some_and(|p| p.name == "Four"));
        let eight = if version > 1 { 8 } else { 1 };
        assert!(bank
            .program(eight, 0, 2)
            .is_some_and(|p| p.name == "Varied"));
        assert_eq!(bank.kits()[0].keys().collect::<Vec<_>>(), [38, 39]);
    }
    holds(&first("opli"), &[("detune_semi", json!(2))]);
}

#[test]
fn adlib_trackers_instruments() {
    let one = first("a2i");
    assert_eq!(
        (one.name.as_str(), registers(&one)),
        ("Pair", &hex(&[&PLAIN])[..])
    );
    // Five steps of an F-number in the middle of an octave.
    holds(&one, &[("pan", json!(1)), ("detune_cents", json!(-18.0))]);
    let pair = first("a2i pair");
    assert_eq!(registers(&pair), hex(&[&PLAIN, &OTHER]));
    holds(&pair, &[("mode", json!(1)), ("pan2", json!(2))]);
    assert_eq!(first("a2i old").name, "Old one");
    assert_eq!(read(&file("a2b")).unwrap().len(), 250);
}

/// Which half of an octave has the faster envelopes is a thing of the player: Adlib Tracker II's
/// and not Creative's, and Doom's where the note is one of those that come out right.
#[test]
fn envelopes_go_faster_up_the_keys_as_in_the_player() {
    let mut faster = PLAIN;
    faster[1] |= 0x10;
    let split = |file: &[u8], i: usize| says(&read(file).unwrap()[i], "note_select");
    let tracker = |first: &Registers, second: &Registers| {
        let pair = [
            tracked("One", first, 0, 0, 0),
            tracked("Two", second, 0, 0, 0),
        ];
        let packed = aplib::pack(&pair.concat());
        let length = (packed.len() as u16).to_le_bytes();
        split(&a2(b"_A2ins_", 2, 9, &length, &[&packed]), 0)
    };
    assert_eq!(tracker(&faster, &OTHER), true);
    assert_eq!(tracker(&PLAIN, &faster), true);
    assert_eq!(tracker(&PLAIN, &PLAIN), "not said");
    assert_eq!(split(&sbi(b"SBI\x1a", "One", &faster), 0), "not said");

    // The first drum has the note 24: a C.
    let mut doom = op2();
    let drum = 8 + 128 * 36;
    let as_it_is = split(&doom, 127);
    doom[drum + 4..drum + 20].copy_from_slice(&dmx(&faster, 0));
    let mut with = |key: u8| {
        doom[drum + 3] = key;
        split(&doom, 127)
    };
    assert_eq!((as_it_is, with(24)), (json!("not said"), json!("not said")));
    assert_eq!((with(30), with(31)), (json!("not said"), json!(true)));
}

#[test]
fn a_table_of_adlib_trackers_is_one_of_the_node() {
    // It falls by an octave, then by two more.
    let falls = first("a2f");
    assert_eq!(falls.voice["table"], json!([[0, 1], [-5, 1], [-17, 1]]));
    assert!(falls.voice.get("loop").is_none());
    // The registers a note begins with are the first row's, whose levels go up.
    let mut begins = PLAIN;
    (begins[2], begins[3]) = (53, 3);
    assert_eq!(registers(&falls), hex(&[&begins]));

    let voices = read(&a2w()).unwrap();
    // The first two are one of four operators.
    let names: Vec<&str> = voices.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["Own 0", "Own 2", "Own 3"]);
    holds(&voices[0], &[("mode", json!(1))]);
    let moved = &voices[1];
    assert_eq!(registers(moved), hex(&[&PLAIN]));
    // Notes of two ticks from the second on, modulation of two from the first: the first tick is
    // alone, and from the second on it comes round after twelve.
    let table = moved.voice["table"].as_array().unwrap();
    let begins = [
        json!([0, 1]),
        json!([0, 1]),
        json!([0, 1, -9]),
        json!([4, 1, -9]),
    ];
    assert_eq!((&table[..4], table.len()), (&begins[..], 13));
    assert_eq!(moved.voice["loop"], 2);
    holds(
        moved,
        &[
            ("step_rate", json!(50.0)),
            ("vibrato", json!(18.0)),
            ("vibrato_rate", json!(12.5)),
            ("vibrato_delay", json!(0.2)),
        ],
    );
}

#[test]
fn adlibs_own_files() {
    let bank = read(&bnk()).unwrap();
    let names: Vec<&str> = bank.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["BELL", "DRUM"]);
    assert_eq!(registers(&bank[0]), hex(&[&PLAIN]));
    assert_eq!(registers(&bank[1]), hex(&[&OTHER]));
    holds(&bank[1], &[("drum", json!(2))]);
    assert_eq!(registers(&first("ins")), hex(&[&PLAIN]));
    // The first ones had no waves.
    let early = read(&file("ins")[..54]).unwrap();
    let mut sines = PLAIN;
    (sines[8], sines[9]) = (0, 0);
    assert_eq!(registers(&early[0]), hex(&[&sines]));
    // A number that an instrument cannot have: it is something else.
    let mut other = file("ins");
    other[2] = 4;
    assert!(read(&other).unwrap().is_empty());
}

#[test]
fn a_songs_adlib_instruments() {
    let one = first("s3m");
    assert_eq!(
        (one.name.as_str(), registers(&one)),
        ("Tin whistle", &hex(&[&PLAIN])[..])
    );
    holds(&one, &[("detune_cents", json!("not said"))]);
    let moved = &read(&s3m(16726 + 485, 31)).unwrap()[0];
    holds(
        moved,
        &[
            ("detune_oct", json!(1)),
            ("detune_cents", json!(49.0)),
            // The modulator stays, the carrier has half its level.
            ("op1_level", json!(63 - 0x1a)),
            ("op2_level", json!(30)),
        ],
    );
}

/// Files of other people's songs, whose instruments nobody here made and none is kept.
#[test]
fn the_instruments_of_whole_songs_are_read() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../opl/tests/fixtures/a2m");
    let mut songs = 0;
    for by in std::fs::read_dir(folder).unwrap() {
        let by = by.unwrap().path();
        let Some(song) = std::fs::read_dir(by).ok().and_then(|mut d| d.next()) else {
            continue;
        };
        let path = song.unwrap().path();
        if path.extension().is_none_or(|e| e != "a2m") {
            continue;
        }
        let file = VoiceFile::read(&std::fs::read(&path).unwrap()).unwrap();
        assert!(!file.is_empty(), "{}", path.display());
        for i in 0..file.len() {
            file.check(i).unwrap();
        }
        songs += 1;
    }
    assert!(songs >= 5, "{songs} songs");
}

#[test]
fn a_damaged_file_is_refused_or_read() {
    let mut dice = 7u32;
    let mut throw = |below: usize| {
        dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (dice >> 8) as usize % below
    };
    for (kind, bytes) in all() {
        let step = bytes.len() / 40 + 1;
        for end in (0..bytes.len()).step_by(step) {
            for voice in read(&bytes[..end]).unwrap_or_default() {
                (opl().program)(&voice.voice).unwrap_or_else(|e| panic!("{kind}: {e}"));
            }
        }
        for _ in 0..40 {
            let mut other = bytes.clone();
            for _ in 0..6 {
                let at = throw(other.len());
                // More often in its head.
                let at = if throw(2) == 0 { at } else { at.min(throw(48)) };
                other[at] = throw(256) as u8;
            }
            let Ok(voices) = read(&other) else {
                continue;
            };
            let last = voices.len().saturating_sub(3);
            for voice in voices.iter().take(3).chain(&voices[last..]) {
                (opl().program)(&voice.voice).unwrap_or_else(|e| panic!("{kind}: {e}"));
            }
            if let Err(e) = voice_bank("Damaged", &other) {
                assert!(!e.contains("programs["), "{kind}: {e}");
            }
        }
    }
    // What was packed in a way that is not read says so.
    let old = a2(b"_A2ins_", 2, 2, &[1], &[&[0]]);
    assert!(read(&old).unwrap_err().contains("packer"));
    let next = a2(b"_A2insbank_", 4, 11, &[1, 0, 0, 0], &[&[0]]);
    assert!(read(&next).unwrap_err().contains("not known"));
}
