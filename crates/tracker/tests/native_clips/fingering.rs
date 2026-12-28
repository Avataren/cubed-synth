//! Strings for notes that have none: the shapes a guitarist would take, as they are written
//! (`x32010`: from the thickest string, `x` one that is not played).

use super::*;

const GUITAR: [u8; 6] = [64, 59, 55, 50, 45, 40];
const BASS: [u8; 4] = [43, 38, 33, 28];

/// A song with a clip of `[tick, len, pitch]` on a track with this tuning.
fn song(tuning: &[u8], capo: u8, notes: &[[u32; 3]]) -> NativeDoc {
    let mut d = doc();
    let notes: Vec<[u32; 4]> = notes.iter().map(|n| [n[0], n[1], n[2], 100]).collect();
    add(&mut d, 0, 0, &notes);
    ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 0, "tuning": tuning, "capo": capo}),
    );
    d
}

fn suggest(d: &mut NativeDoc) -> Value {
    ok(
        d,
        json!({"op": "suggest_strings", "pattern": 0, "channel": 0}),
    )
}

/// `(string, fret)` of each note.
fn spots(d: &NativeDoc) -> Vec<(u8, Option<u8>)> {
    let board = d.fretboard(0).unwrap();
    let of = |n: &Note| (n.play.string, board.stopped(n.pitch, &n.play));
    clip(d, 0, 0).notes.iter().map(of).collect()
}

/// The chords of a song (four beats each), as shapes.
fn shapes(tuning: &[u8], chords: &[&[u32]]) -> Vec<String> {
    let mut notes = Vec::new();
    for (i, chord) in chords.iter().enumerate() {
        notes.extend(chord.iter().map(|p| [i as u32 * 960, 960, *p]));
    }
    let mut d = song(tuning, 0, &notes);
    assert_eq!(suggest(&mut d)["out"], json!([]), "all can be played");
    let clip = clip(&d, 0, 0);
    let spots = spots(&d);
    let shape = |i: usize| {
        (1..=tuning.len() as u8)
            .rev()
            .map(|string| {
                let mut here = clip.notes.iter().zip(&spots);
                let on = here.find(|(n, s)| n.tick as usize == i * 960 && s.0 == string);
                on.map_or("x".to_owned(), |(_, s)| match s.1.unwrap() {
                    f @ 0..=9 => f.to_string(),
                    f => format!("({f})"),
                })
            })
            .collect::<String>()
    };
    (0..chords.len()).map(shape).collect()
}

/// A line of single notes an eighth each, as `string:fret`.
fn line(tuning: &[u8], pitches: &[u32]) -> Vec<String> {
    line_of(tuning, pitches, 480)
}

/// The same with notes of so many ticks.
fn line_of(tuning: &[u8], pitches: &[u32], len: u32) -> Vec<String> {
    let notes: Vec<[u32; 3]> = pitches
        .iter()
        .enumerate()
        .map(|(i, p)| [i as u32 * len, len, *p])
        .collect();
    let mut d = song(tuning, 0, &notes);
    suggest(&mut d);
    let spots = spots(&d);
    spots
        .iter()
        .map(|(s, f)| format!("{s}:{}", f.unwrap()))
        .collect()
}

#[test]
fn chords_are_the_shapes_of_a_chord_book() {
    for (name, pitches, shape) in [
        ("C", &[48, 52, 55, 60, 64][..], "x32010"),
        ("G", &[43, 47, 50, 55, 59, 67], "320003"),
        ("G with a D", &[43, 47, 50, 55, 62, 67], "320033"),
        ("D", &[50, 57, 62, 66], "xx0232"),
        ("Dm", &[50, 57, 62, 65], "xx0231"),
        ("E minor", &[40, 47, 52, 55, 59, 64], "022000"),
        ("E", &[40, 47, 52, 56, 59, 64], "022100"),
        ("A minor", &[45, 52, 57, 60, 64], "x02210"),
        ("A", &[45, 52, 57, 61, 64], "x02220"),
        ("A7", &[45, 52, 55, 61, 64], "x02020"),
        ("F barre", &[41, 48, 53, 57, 60, 65], "133211"),
        ("F of four strings", &[53, 57, 60, 65], "xx3211"),
        ("F sharp minor", &[42, 49, 54, 57, 61, 66], "244222"),
        ("B flat", &[46, 53, 58, 62, 65], "x13331"),
        ("B minor", &[47, 54, 59, 62, 66], "x24432"),
        ("B7", &[47, 51, 57, 59, 66], "x21202"),
        ("C sharp minor", &[49, 56, 61, 64, 68], "x46654"),
        ("Cadd9", &[48, 52, 55, 62, 67], "x32033"),
    ] {
        let found = shapes(&GUITAR, &[pitches]);
        assert_eq!(found, [shape], "{name}");
    }
}

#[test]
fn power_chords_stay_a_shape_that_moves() {
    // E5 G5 A5, and with the octave.
    assert_eq!(
        shapes(&GUITAR, &[&[40, 47], &[43, 50], &[45, 52]]),
        ["02xxxx", "35xxxx", "x02xxx"]
    );
    assert_eq!(
        shapes(
            &GUITAR,
            &[&[41, 48, 53], &[43, 50, 55], &[44, 51, 56], &[46, 53, 58]]
        ),
        ["133xxx", "355xxx", "466xxx", "x133xx"]
    );
    // Dropped to D one finger holds them.
    assert_eq!(
        shapes(
            &[64, 59, 55, 50, 45, 38],
            &[&[38, 45, 50], &[41, 48, 53], &[43, 50, 55]]
        ),
        ["000xxx", "333xxx", "555xxx"]
    );
}

#[test]
fn a_scale_stays_in_its_box() {
    // The minor pentatonic in A, up and down again.
    let up = [45, 48, 50, 52, 55, 57, 60, 62, 64, 67, 69, 72];
    let boxed = [
        "6:5", "6:8", "5:5", "5:7", "4:5", "4:7", "3:5", "3:7", "2:5", "2:8", "1:5", "1:8",
    ];
    assert_eq!(line(&GUITAR, &up), boxed);
    let down: Vec<u32> = up.iter().rev().copied().collect();
    let mut there = boxed.to_vec();
    there.reverse();
    assert_eq!(line(&GUITAR, &down), there);
    // C major by the nut.
    assert_eq!(
        line(&GUITAR, &[48, 50, 52, 53, 55, 57, 59, 60]),
        ["5:3", "4:0", "4:2", "4:3", "3:0", "3:2", "2:0", "2:1"]
    );
    // High up there is one place for the hand: no fret is farther than it reaches.
    let solo = line(&GUITAR, &[76, 74, 72, 74, 72, 69, 72, 69, 67, 69]);
    let frets: Vec<u8> = solo.iter().map(|s| s[2..].parse().unwrap()).collect();
    let (low, high) = (frets.iter().min().unwrap(), frets.iter().max().unwrap());
    assert!(high - low <= 4, "{solo:?}");
}

#[test]
fn a_bass_line_lies_under_the_hand() {
    assert_eq!(
        line(&BASS, &[28, 31, 33, 35, 38, 40]),
        ["4:0", "4:3", "3:0", "3:2", "2:0", "2:2"]
    );
    // Over a chord of G with its octave: the closed shape, which moves to other roots.
    let chord = [31, 35, 38, 43, 38, 35];
    let closed = ["4:3", "3:2", "3:5", "2:5", "3:5", "3:2"];
    assert_eq!(line(&BASS, &chord), closed);
    // From A there are two such shapes; the lower one is nearer.
    let from_a: Vec<u32> = chord.iter().map(|p| p + 2).collect();
    assert_eq!(
        line(&BASS, &from_a),
        ["4:5", "3:4", "2:2", "1:2", "2:2", "3:4"]
    );
    // With five strings the same, and in whole notes the open ones may ring.
    let five = [43, 38, 33, 28, 23];
    assert_eq!(line(&five, &chord), closed);
    assert_eq!(
        line_of(&BASS, &chord[..4], 3840),
        ["4:3", "3:2", "2:0", "1:0"]
    );
    // Root and octave, two frets and two strings on.
    assert_eq!(
        line(&BASS, &[32, 44, 32, 44, 36, 48, 36, 48]),
        ["4:4", "2:6", "4:4", "2:6", "3:3", "1:5", "3:3", "1:5"]
    );
}

#[test]
fn what_is_joined_on_a_string_stays_on_it() {
    let mut d = doc();
    // A pull-off over five frets and a slide: alone, each would lie on two strings.
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "instrument": 1, "add": [
            {"tick": 0, "len": 240, "pitch": 69},
            {"tick": 240, "len": 240, "pitch": 64, "play": {"reach": "hammer"}},
            {"tick": 480, "len": 240, "pitch": 69, "play": {"reach": "hammer"}},
            {"tick": 720, "len": 240, "pitch": 76, "play": {"reach": "slide"}},
        ]}),
    );
    ok(&mut d, json!({"op": "set_fretboard", "channel": 0}));
    suggest(&mut d);
    let strings: Vec<u8> = spots(&d).iter().map(|s| s.0).collect();
    assert!(strings.iter().all(|s| *s == strings[0]), "{strings:?}");
}

#[test]
fn a_note_that_still_sounds_keeps_its_string() {
    // An arpeggio of C held down, and one that is left ringing.
    let mut d = song(
        &GUITAR,
        0,
        &[
            [0, 1920, 48],
            [240, 1680, 52],
            [480, 1440, 55],
            [720, 1200, 60],
            [960, 960, 64],
            [1200, 720, 60],
        ],
    );
    let r = suggest(&mut d);
    assert_eq!(r["out"], json!([]));
    assert_eq!(
        spots(&d)[..5],
        [
            (5, Some(3)),
            (4, Some(2)),
            (3, Some(0)),
            (2, Some(1)),
            (1, Some(0))
        ]
    );
    let mut d = doc();
    let ring = |tick: u32, pitch: u32| json!({"tick": tick, "len": 240, "pitch": pitch, "play": {"ring": true}});
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "instrument": 1, "add":
            [ring(0, 50), ring(240, 57), ring(480, 62), ring(720, 66), ring(960, 62), ring(1200, 57)]}),
    );
    ok(&mut d, json!({"op": "set_fretboard", "channel": 0}));
    suggest(&mut d);
    let strings: Vec<u8> = spots(&d).iter().map(|s| s.0).collect();
    assert_eq!(strings, [4, 3, 2, 1, 2, 3]);
}

#[test]
fn strings_that_are_there_stay_and_the_others_are_found_around_them() {
    let mut d = song(&GUITAR, 0, &[[0, 480, 57], [480, 480, 60], [960, 480, 62]]);
    let ids: Vec<u32> = clip(&d, 0, 0).notes.iter().map(|n| n.id).collect();
    // Up on the thick string: the others go there too.
    ok(
        &mut d,
        json!({"op": "finger_note", "pattern": 0, "channel": 0, "id": ids[0], "string": 6}),
    );
    let r = suggest(&mut d);
    assert_eq!((&r["set"], &r["out"]), (&json!(2), &json!([])));
    assert_eq!(d.undo_label(), Some("Find strings"));
    let there = spots(&d);
    assert_eq!(there[0], (6, Some(17)));
    assert!(there.iter().all(|s| s.1.unwrap() >= 12), "{there:?}");
    // Again there is nothing to do, and for all of them the nut is nearer.
    let steps = d.info()["undo_steps"].clone();
    assert_eq!(suggest(&mut d)["set"], json!(0));
    assert_eq!(d.info()["undo_steps"], steps);
    let r = ok(
        &mut d,
        json!({"op": "suggest_strings", "pattern": 0, "channel": 0, "all": true}),
    );
    assert_eq!(r["set"], json!(3));
    assert!(spots(&d).iter().all(|s| s.1.unwrap() <= 3));
    // Some alone.
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set":
            [{"id": ids[0], "play": null}, {"id": ids[1], "play": null}]}),
    );
    let r = ok(
        &mut d,
        json!({"op": "suggest_strings", "pattern": 0, "channel": 0, "ids": [ids[1]]}),
    );
    assert_eq!(r["set"], json!(1));
    assert_eq!(spots(&d)[0].0, 0);
    for (op, says) in [
        (json!({"channel": 0, "ids": [999]}), "no note 999"),
        (json!({"channel": 1}), "no fretboard yet"),
    ] {
        let mut op = op;
        op["op"] = json!("suggest_strings");
        op["pattern"] = json!(0);
        assert!(err(&mut d, op).contains(says));
    }
}

#[test]
fn what_no_string_can_play_is_said_and_costs_the_others_nothing() {
    // Two hands of a piano: ten notes, and one below the guitar.
    let notes = [38, 48, 52, 55, 59, 60, 64, 67, 71, 76].map(|p| [0, 960, p]);
    let mut d = song(&GUITAR, 0, &notes);
    let r = suggest(&mut d);
    let out: Vec<u32> = serde_json::from_value(r["out"].clone()).unwrap();
    assert!(out.contains(&clip(&d, 0, 0).notes[0].id), "D is too low");
    assert_eq!(r["set"].as_u64().unwrap() as usize + out.len(), 10);
    assert!(r["set"].as_u64().unwrap() >= 4, "{r}");
    let mut strings: Vec<u8> = spots(&d).iter().map(|s| s.0).filter(|s| *s > 0).collect();
    strings.sort_unstable();
    strings.dedup();
    assert_eq!(strings.len() as u64, r["set"].as_u64().unwrap());
    let held: Vec<u8> = spots(&d)
        .iter()
        .filter_map(|s| s.1)
        .filter(|f| *f > 0)
        .collect();
    assert!(held.iter().max().unwrap() - held.iter().min().unwrap() <= 4);
    // Every tuning there may be, and a capo.
    for tuning in [&[60][..], &[67, 60, 64, 69], &[0; 12], &[115; 12]] {
        let mut d = song(tuning, 1, &notes);
        suggest(&mut d);
    }
}

#[test]
fn a_note_goes_to_another_string_or_fret() {
    let mut d = song(&GUITAR, 2, &[[0, 480, 64], [0, 480, 57]]);
    let of = |d: &NativeDoc, pitch: u8| {
        let c = clip(d, 0, 0);
        c.notes.iter().find(|n| n.pitch == pitch).unwrap().id
    };
    let (e, a) = (of(&d, 64), of(&d, 57));
    let mut finger = |id: u32, how: Value| {
        let mut op = json!({"op": "finger_note", "pattern": 0, "channel": 0, "id": id});
        for (k, v) in how.as_object().unwrap() {
            op[k] = v.clone();
        }
        d.apply(&op)
            .map(|v| [v["pitch"].clone(), v["string"].clone(), v["fret"].clone()])
    };
    // (The capo is on the second fret: frets count from there.)
    assert_eq!(
        finger(e, json!({"string": 2})).unwrap(),
        [64, 2, 3].map(Value::from)
    );
    assert_eq!(
        finger(e, json!({"fret": 5})).unwrap(),
        [66, 2, 5].map(Value::from)
    );
    assert_eq!(
        finger(e, json!({"string": 1, "fret": 0})).unwrap(),
        [66, 1, 0].map(Value::from)
    );
    assert_eq!(
        finger(a, json!({"string": 3})).unwrap(),
        [57, 3, 0].map(Value::from)
    );
    for (id, how, says) in [
        (
            a,
            json!({"string": 2}),
            "A-3 is below string 2, which is C#4",
        ),
        (a, json!({"string": 7}), "no string 7 (1 to 6)"),
        (a, json!({"fret": 23}), "the last fret is 22"),
        (a, json!({}), "'string' or 'fret' is needed"),
        (999, json!({"string": 1}), "no note 999"),
        (e, json!({"string": 3}), "string 3 plays A-3 there"),
    ] {
        let e = finger(id, how.clone()).unwrap_err();
        assert!(e.contains(says), "{how}: {e}");
    }
    let mut d = song(&GUITAR, 0, &[[0, 480, 90]]);
    let id = clip(&d, 0, 0).notes[0].id;
    let mut at = |how: Value| {
        let mut op = json!({"op": "finger_note", "pattern": 0, "channel": 0, "id": id});
        for (k, v) in how.as_object().unwrap() {
            op[k] = v.clone();
        }
        d.apply(&op)
    };
    let e = at(json!({"string": 1})).unwrap_err();
    assert!(
        e.contains("would be fret 26 of string 1, and the last is 24"),
        "{e}"
    );
    let e = at(json!({"fret": 3})).unwrap_err();
    assert!(e.contains("on no string yet"), "{e}");
    // A harmonic is where it is touched.
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set":
            [{"id": id, "play": {"string": 6, "harmonic": "natural"}}]}),
    );
    let mut at = |fret: u8| {
        let op = json!({"op": "finger_note", "pattern": 0, "channel": 0, "id": id, "fret": fret});
        d.apply(&op).map(|v| json!([v["pitch"], v["fret"]]))
    };
    assert_eq!(at(12).unwrap(), json!([52, 12]));
    assert_eq!(at(7).unwrap(), json!([59, 7]));
    assert_eq!(at(19).unwrap(), json!([59, 19]));
    assert_eq!(at(5).unwrap(), json!([64, 5]));
    assert!(at(11).unwrap_err().contains("no harmonic over fret 11"));
    assert_eq!(at(24).unwrap(), json!([64, 24]));
    assert_eq!(
        clip(&d, 0, 0).notes[0].play.to_json(),
        json!({"string": 6, "harmonic": "natural", "partial": 4, "over": 24})
    );
    // The same overtone is on no other open string.
    let e = err(
        &mut d,
        json!({"op": "finger_note", "pattern": 0, "channel": 0, "id": id, "string": 5}),
    );
    assert!(e.contains("the open string 5 has no E-4"), "{e}");
}

#[test]
fn a_whole_clip_is_fingered_in_time() {
    // The most notes a clip holds, chords and lines, in a pattern of the most rows.
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 0, "rows": 256}),
    );
    let mut r = Rng(7);
    let mut notes = Vec::new();
    for i in 0..4000u32 {
        notes.push([
            i * 15 % 61_000,
            15 + r.below(400) as u32,
            36 + r.below(50) as u32,
            100,
        ]);
    }
    add(&mut d, 0, 0, &notes);
    ok(&mut d, json!({"op": "set_fretboard", "channel": 0}));
    let start = std::time::Instant::now();
    let r = suggest(&mut d);
    println!(
        "{} notes, {:?}",
        clip(&d, 0, 0).notes.len(),
        start.elapsed()
    );
    assert!(r["set"].as_u64().unwrap() > 1000, "{}", r["set"]);
}

/// A song with a clip of `(tick, len, string, fret)` on a guitar.
fn tab(notes: &[(u32, u32, u8, u32)]) -> NativeDoc {
    let mut d = song(&GUITAR, 0, &[]);
    let add: Vec<Value> = notes
        .iter()
        .map(|(tick, len, string, fret)| {
            let pitch = u32::from(GUITAR[*string as usize - 1]) + fret;
            json!({"tick": tick, "len": len, "pitch": pitch, "vel": 100, "play": {"string": string}})
        })
        .collect();
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "instrument": 1, "add": add}),
    );
    assert_eq!(clip(&d, 0, 0).notes.len(), notes.len());
    d
}

#[test]
fn looking_for_strings_takes_none_away_and_no_note() {
    let all = json!({"op": "suggest_strings", "pattern": 0, "channel": 0, "all": true});
    // (Without its string a note is where and what it was.)
    let bare = |d: &NativeDoc| -> Vec<[u32; 4]> {
        let of = |n: &Note| [n.id, n.tick.into(), n.len.into(), n.pitch.into()];
        let mut notes: Vec<[u32; 4]> = clip(d, 0, 0).notes.iter().map(of).collect();
        notes.sort_unstable();
        notes
    };
    // One pitch on four strings, and a chord from the third fret to the eighth: no hand has them.
    let wide = [
        (0, 960, 2, 3),
        (0, 960, 3, 7),
        (0, 960, 4, 12),
        (0, 960, 6, 22),
        (960, 960, 6, 3),
        (960, 960, 4, 0),
        (960, 960, 3, 7),
        (960, 960, 2, 8),
        (960, 960, 1, 7),
        (1920, 480, 6, 5),
    ];
    let mut d = tab(&wide);
    let was = (bare(&d), spots(&d));
    let r = ok(&mut d, all.clone());
    assert_eq!((bare(&d), &spots(&d)[..9]), (was.0.clone(), &was.1[..9]));
    assert_eq!(r["out"], json!([]), "each has a string");
    // Another tuning takes pitches from their strings, and no note is lost over it either.
    ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 0, "tuning": [62, 59, 57, 50, 45, 40], "frets": 24}),
    );
    assert_eq!(bare(&d), was.0);

    // The same with whatever there may be.
    let mut seed = 7u32;
    let mut any = |below: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) % below
    };
    for _ in 0..150 {
        let mut notes = Vec::new();
        for beat in 0..12 {
            for string in 1..=6 {
                if any(3) == 0 {
                    let len = 60 + any(4) * 150;
                    notes.push((beat * 240 + any(2) * 10, len, string, any(23)));
                }
            }
        }
        let mut d = tab(&notes);
        let before = bare(&d);
        ok(&mut d, all.clone());
        assert_eq!(bare(&d), before);
        assert!(spots(&d).iter().all(|s| s.0 != 0 && s.1.is_some()));
    }
}
