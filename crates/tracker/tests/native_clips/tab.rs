//! How notes are played on strings, and the fretboards of tracks: in the file, in the edits and
//! in what a view reads. And what a song without them is: what it always was.

use cubed_tracker::native::edit::{Block, KeepNotes, PasteMode};
use cubed_tracker::native::{Bend, BendPoint, Fretboard, Play, Reach};

use super::*;

/// The `play` of a clip's notes, `{}` for a plain one.
fn plays(d: &NativeDoc, pattern: usize, channel: usize) -> Vec<Value> {
    let clip = clip(d, pattern, channel);
    clip.notes.iter().map(|n| n.play.to_json()).collect()
}

/// `[tick, len, pitch, string]` of a clip.
fn strings(d: &NativeDoc, pattern: usize, channel: usize) -> Vec<[u32; 4]> {
    let of = |n: &Note| {
        [
            n.tick as u32,
            n.len as u32,
            n.pitch as u32,
            n.play.string as u32,
        ]
    };
    clip(d, pattern, channel).notes.iter().map(of).collect()
}

/// Adds notes as objects for instrument 1 and returns their ids.
fn put(d: &mut NativeDoc, notes: Value) -> Vec<u32> {
    let r = ok(
        d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "instrument": 1, "add": notes}),
    );
    serde_json::from_value(r["ids"].clone()).unwrap()
}

/// The JSON of a song with a tab.
fn song() -> Value {
    let mut d = doc();
    ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 0, "tuning": [64, 59, 55, 50, 45, 38], "capo": 2}),
    );
    // (A note that says its string is on it, whether it has the pitch or not.)
    put(
        &mut d,
        json!([
            {"tick": 0, "len": 480, "pitch": 64, "vel": 90,
             "play": {"string": 1, "bend": [[0, 0], [0.5, 2]], "vibrato": "slight"}},
            {"tick": 240, "len": 240, "pitch": 67, "play": {"string": 1, "reach": "hammer"}},
            {"tick": 480, "len": 240, "pitch": 40},
        ]),
    );
    json_of(&d.song())
}

const CLIP: &str = "/data/patterns/0/tracks/0/clip";

/// The song with one place of the file changed.
fn with(path: &str, value: Value) -> Value {
    let mut v = song();
    *v.pointer_mut(path).unwrap_or_else(|| panic!("no {path}")) = value;
    v
}

#[test]
fn a_tab_is_written_as_the_specification_says() {
    let v = song();
    assert_eq!(
        v.pointer(CLIP).unwrap().to_string(),
        r#"{"instrument":1,"notes":[[0,480,64,90],[240,240,67,100],[480,240,40,100]],"play":[[0,64,{"bend":[[0.0,0.0],[0.5,2.0]],"string":1,"vibrato":"slight"}],[240,67,{"reach":"hammer","string":1}]]}"#
    );
    assert_eq!(
        v["data"]["tab"].to_string(),
        r#"{"tracks":[{"capo":2,"frets":24,"track":0,"tuning":[64,59,55,50,45,38]}]}"#
    );
    let song = read(&v);
    assert_eq!(
        json_of(&song),
        v,
        "read and written again it is the same file"
    );
    let board = song.fretboard(0).unwrap();
    assert_eq!((board.capo, board.strings()), (2, 6));
    assert!(song.fretboard(1).is_none());
    // The text a file has: a line for the clip and one for each fretboard.
    let text = to_json(&song, WriteMode::Lossless).unwrap();
    assert!(
        text.contains(r#"{"track":0,"tuning":[64,59,55,50,45,38],"capo":2,"frets":24}"#),
        "{text}"
    );
    let d = NativeDoc::from_song(song).unwrap();
    assert!(d.validate().is_empty(), "{:?}", d.validate());
    // The DAW's own form has the notes and what it keeps of a track, not the fretboards.
    let daw = to_json(&d.song(), WriteMode::DawCanonical).unwrap();
    let back = read_cmod(daw.as_bytes()).unwrap();
    assert!(back.tab.is_none());
    assert_eq!(
        back.patterns[0].tracks[0].clip,
        d.model().patterns[0].tracks[0].clip
    );
}

#[test]
fn two_strings_may_sound_one_pitch_and_the_file_says_which_is_which() {
    let mut d = doc();
    // A unison bend, the plain one last; and a pitch that only the second note says more of.
    put(
        &mut d,
        json!([
            {"tick": 0, "len": 240, "pitch": 64, "play": {"string": 2, "bend": [[0, -2], [1, 0]]}},
            {"tick": 0, "len": 480, "pitch": 64, "play": {"string": 1}},
        ]),
    );
    assert_eq!(strings(&d, 0, 0), [[0, 480, 64, 1], [0, 240, 64, 2]]);
    let v = json_of(&d.song());
    let mut again = read(&v);
    assert_eq!(json_of(&again), v);
    assert!(again.patterns == d.model().patterns);
    // A file of another hand: the entries count, whatever the order of the strings.
    let mut other = v.clone();
    *other.pointer_mut(CLIP).unwrap() = json!({"instrument": 1,
        "notes": [[0, 100, 64, 90], [0, 200, 64, 80], [0, 300, 64, 70]],
        "play": [[0, 64, {}], [0, 64, {"string": 5}], [0, 64, {"string": 3}]]});
    again = read(&other);
    let d = NativeDoc::from_song(again).unwrap();
    assert_eq!(
        strings(&d, 0, 0),
        [[0, 100, 64, 0], [0, 300, 64, 3], [0, 200, 64, 5]]
    );
    let back = read(&json_of(&d.song()));
    assert!(back == d.song());
    // The ids of a snapshot stay with their notes.
    let there = read_cmod(&d.to_snapshot().unwrap()).unwrap();
    assert!(there.patterns == d.model().patterns);
    let ids = |s: &NativeSong| -> Vec<(u32, u8)> {
        let c = s.patterns[0].tracks[0].clip.clone().unwrap();
        c.notes.iter().map(|n| (n.id, n.play.string)).collect()
    };
    assert_eq!(ids(&there), ids(d.model()));
    assert_eq!(there.tab, d.model().tab);
}

#[test]
fn what_cannot_be_read_of_a_note_costs_only_that() {
    let entry = |how: Value| json!([[0, 64, how], [240, 67, {"string": 1, "reach": "hammer"}]]);
    for (play, says, first) in [
        // Of one note a key is wrong: the others of it stay.
        (
            entry(json!({"string": 2, "bend": "up"})),
            "of pitch 64 on tick 0: 'bend' is a list",
            json!({"string": 2}),
        ),
        (
            entry(json!({"string": 1, "later": 3})),
            "'later' is nothing a note is played with",
            json!({"string": 1}),
        ),
        (entry(json!({"string": 99})), "1 to 12", json!({})),
        (entry(json!([1, 2])), "is an object", json!({})),
        // An entry that is none, or for no note.
        (
            json!([7, [0, 64, {"string": 3}], [240, 67, {"string": 1, "reach": "hammer"}]]),
            "entry 0: ",
            json!({"string": 3}),
        ),
        (
            json!([[0, 65, {"string": 3}], [240, 67, {"string": 1, "reach": "hammer"}]]),
            "there is no note of pitch 65 on tick 0",
            json!({}),
        ),
        (
            json!([[0, 64, {"string": 3}], [0, 64, {"string": 4}], [9e9, 1, {}], [240, 67, {"string": 1, "reach": "hammer"}]]),
            "and 1 more",
            json!({"string": 3}),
        ),
    ] {
        let v = with(&format!("{CLIP}/play"), play.clone());
        let d = NativeDoc::from_song(read(&v)).unwrap();
        assert_eq!(notes(&d, 0, 0).len(), 3, "{play}: the notes stay");
        assert_eq!(
            plays(&d, 0, 0),
            [first, json!({"string": 1, "reach": "hammer"}), json!({})],
            "{play}"
        );
        let problems = d.validate();
        assert_eq!(problems.len(), 1, "{play}: {problems:?}");
        assert!(
            problems[0].contains(says) && problems[0].contains("pattern 0, track 0"),
            "{play}: {problems:?}"
        );
        // Written again it is right.
        let again = NativeDoc::from_song(read(&json_of(&d.song()))).unwrap();
        assert!(again.model() == d.model());
        assert!(again.validate().is_empty());
    }
    // No list at all, and nothing.
    for (play, problems) in [
        (json!("text"), 1),
        (json!({}), 1),
        (json!(1e300), 1),
        (json!(null), 0),
        (json!([]), 0),
    ] {
        let v = with(&format!("{CLIP}/play"), play.clone());
        let d = NativeDoc::from_song(read(&v)).unwrap();
        assert_eq!(plays(&d, 0, 0), vec![json!({}); 3], "{play}");
        assert_eq!(d.validate().len(), problems, "{play}: {:?}", d.validate());
    }
}

#[test]
fn a_million_entries_and_deep_ones_cost_no_note() {
    let v = with(&format!("{CLIP}/play"), json!("HERE"));
    let plain = to_json(&read(&song()), WriteMode::Lossless).unwrap().len();
    let with_text = |play: &str| v.to_string().replace("\"HERE\"", play);
    let many = |entry: &str| format!("[{}{entry}]", format!("{entry},").repeat(999_999));
    let deep = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    for play in [
        many(r#"[0,64,{"string":1}]"#),
        many("[0,64]"),
        many("7"),
        deep(60),
        deep(100_000),
        format!("[[0,64,{}]]", deep(100_000)),
        format!(r#"[[0,64,{{"string":1,"bend":{}}}]]"#, deep(100)),
    ] {
        let start = std::time::Instant::now();
        // (JSON that is too deep for the reader is no song at all.)
        let Ok(song) = read_cmod(with_text(&play).as_bytes()) else {
            assert!(play.contains(&deep(1000)));
            continue;
        };
        let clip = song.patterns[0].tracks[0].clip.clone().unwrap();
        assert_eq!(clip.notes.len(), 3);
        let said = clip.lost_play.clone().unwrap();
        assert!(said.len() < 400, "{said}");
        let written = to_json(&song, WriteMode::Lossless).unwrap().len();
        assert!(
            written < plain + 1000,
            "{written}: and it is not written again"
        );
        assert!(start.elapsed().as_secs() < 20);
    }
}

#[test]
fn fretboards_are_read_whole_or_kept_whole() {
    for bad in [
        json!(7),
        json!([]),
        json!({"tracks": 3}),
        json!({"tracks": [{"track": 0}]}),
        json!({"tracks": [{"track": 32, "tuning": [40]}]}),
        json!({"tracks": [{"track": 0, "tuning": []}]}),
        json!({"tracks": [{"track": 0, "tuning": [120]}]}),
        json!({"tracks": [{"track": 0, "tuning": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]}]}),
        json!({"tracks": [{"track": 0, "tuning": [40], "frets": 99}]}),
        json!({"tracks": [{"track": 0, "tuning": [40], "capo": 24, "frets": 12}]}),
        json!({"tracks": [{"track": 0, "tuning": [40]}, {"track": 0, "tuning": [40]}]}),
        json!({"tracks": [{"track": 0, "tuning": [40], "later": 1}]}),
        json!({"tracks": [], "later": 1}),
    ] {
        let v = with("/data/tab", bad.clone());
        let song = read(&v);
        assert!(song.tab.is_none(), "{bad}");
        assert_eq!(json_of(&song), v, "{bad} is kept");
        let mut d = NativeDoc::from_song(song).unwrap();
        let problems = d.validate().join("\n");
        assert!(
            problems.contains("the fretboards of the song's tracks cannot be read"),
            "{bad}: {problems}"
        );
        // Another edit leaves it, a fretboard replaces it, and undo brings it back.
        ok(&mut d, json!({"op": "set_title", "title": "t"}));
        assert_eq!(json_of(&d.song())["data"]["tab"], bad);
        ok(&mut d, json!({"op": "set_fretboard", "channel": 1}));
        assert!(d.validate().is_empty(), "{:?}", d.validate());
        d.undo().unwrap();
        d.undo().unwrap();
        assert_eq!(json_of(&d.song()), v);
    }
    // What says nothing leaves nothing.
    for empty in [json!({}), json!({"tracks": []})] {
        let song = read(&with("/data/tab", empty));
        assert!(song.tab.is_none() && song.kept_tab().is_none());
        assert!(json_of(&song)["data"].get("tab").is_none());
    }
}

#[test]
fn notes_are_edited_with_how_they_are_played() {
    let mut d = doc();
    let ids = put(
        &mut d,
        // (A script's numbers are floats, and its empty table a list.)
        json!([
            {"tick": 0, "len": 240, "pitch": 64, "play": {"string": 2.0, "ring": 1, "late": 30.0}},
            {"tick": 240, "len": 240, "pitch": 65, "play": []},
            [480, 240, 66, 100],
        ]),
    );
    assert_eq!(
        plays(&d, 0, 0),
        [
            json!({"string": 2, "ring": true, "late": 30}),
            json!({}),
            json!({})
        ]
    );
    let set = |d: &mut NativeDoc, id: u32, play: Value| {
        ok(
            d,
            json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set": [{"id": id, "play": play}]}),
        )
    };
    // Only what is named changes; null takes away, as false does.
    set(
        &mut d,
        ids[0],
        json!({"ring": null, "late": false, "vibrato": "wide"}),
    );
    assert_eq!(plays(&d, 0, 0)[0], json!({"string": 2, "vibrato": "wide"}));
    // Nothing for all of it.
    let steps = d.info()["undo_steps"].clone();
    set(&mut d, ids[0], json!({}));
    set(&mut d, ids[0], json!({"string": 2}));
    assert_eq!(d.info()["undo_steps"], steps, "that is no edit");
    set(&mut d, ids[0], json!(null));
    assert_eq!(plays(&d, 0, 0)[0], json!({}));
    d.undo().unwrap();
    assert_eq!(plays(&d, 0, 0)[0], json!({"string": 2, "vibrato": "wide"}));
    // A mistake changes nothing and says whose it is.
    let e = err(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set": [{"id": ids[0], "vel": 3, "play": {"reach": "jump"}}]}),
    );
    assert!(
        e.contains(&format!("note {}", ids[0])) && e.contains("hammer, slide, shift"),
        "{e}"
    );
    let e = err(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "add": [{"tick": 0, "len": 1, "pitch": 1, "play": {"fret": 3}}]}),
    );
    assert!(e.contains("note 0 of 'add'") && e.contains("'fret'"), "{e}");
    // By the methods too, where a play may be one that no file can say.
    let wrong = Play {
        string: 40,
        ..Play::default()
    };
    let mut edit = cubed_tracker::native::edit::NotesEdit {
        add: vec![Note {
            len: 1,
            pitch: 60,
            vel: 1,
            play: wrong,
            ..Note::default()
        }],
        ..Default::default()
    };
    assert!(d.edit_notes(0, 0, &edit).is_err());
    edit.add[0].play = Play {
        string: 4,
        reach: Reach::Slide,
        bend: Bend::new(&[BendPoint { at: 0, cents: 50 }]).unwrap(),
        ..Play::default()
    };
    d.edit_notes(0, 0, &edit).unwrap();
}

#[test]
fn the_overlap_rule_lets_two_strings_sound_one_pitch() {
    let mut d = doc();
    let on = |tick: u32, len: u32, string: u8| json!({"tick": tick, "len": len, "pitch": 64, "play": {"string": string}});
    put(
        &mut d,
        json!([on(0, 480, 1), on(0, 480, 2), on(240, 480, 3)]),
    );
    assert_eq!(
        strings(&d, 0, 0),
        [[0, 480, 64, 1], [0, 480, 64, 2], [240, 480, 64, 3]]
    );
    // A note on one of them ends that one alone.
    let r = ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "add": [on(120, 60, 2)]}),
    );
    assert_eq!((&r["trimmed"], &r["removed"]), (&json!(1), &json!(0)));
    assert_eq!(
        strings(&d, 0, 0),
        [
            [0, 480, 64, 1],
            [0, 120, 64, 2],
            [120, 60, 64, 2],
            [240, 480, 64, 3]
        ]
    );
    // One without a string ends them all, and takes the place of what starts under it.
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "add": [[100, 200, 64, 100]]}),
    );
    assert_eq!(
        strings(&d, 0, 0),
        [[0, 100, 64, 1], [0, 100, 64, 2], [100, 200, 64, 0]]
    );
    // Two that are named and come to one string: the one named last stays.
    let mut d = doc();
    let ids = put(&mut d, json!([on(0, 480, 1), on(0, 480, 2)]));
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set": [{"id": ids[1], "play": {"string": 1}}]}),
    );
    assert_eq!(clip(&d, 0, 0).notes.len(), 1);
    assert_eq!(clip(&d, 0, 0).notes[0].id, ids[1]);
    // Without strings all is as it was.
    let mut d = doc();
    add(&mut d, 0, 0, &[[0, 480, 64, 100], [0, 480, 64, 90]]);
    assert_eq!(notes(&d, 0, 0), [[0, 480, 64, 90]]);
}

#[test]
fn a_track_gets_a_fretboard_and_loses_it() {
    let mut d = doc();
    assert_eq!(d.tab_revs(), [0; 4]);
    assert_eq!(
        ok(&mut d, json!({"op": "fretboard", "channel": 0})),
        json!(null)
    );
    let r = ok(&mut d, json!({"op": "set_fretboard", "channel": 2}));
    let guitar = json!({"tuning": [64, 59, 55, 50, 45, 40], "capo": 0, "frets": 24, "strings": 6});
    assert_eq!(
        r,
        json!({"fretboard": guitar, "notes": 0, "changed": {"tab": true}})
    );
    assert_eq!(d.undo_label(), Some("Change tuning"));
    assert_eq!(
        d.song_edits(),
        Some(vec![]),
        "a song that plays goes on as it is"
    );
    let first = d.tab_revs();
    assert!(first[2] > 0 && first.iter().filter(|r| **r > 0).count() == 1);
    // What is left out stays.
    ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 2, "tuning": [43.0, 38, 33, 28], "frets": 20}),
    );
    let second = d.tab_revs();
    assert_ne!(first, second);
    ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 2, "capo": 3}),
    );
    assert_eq!(
        ok(&mut d, json!({"op": "fretboard", "channel": 2})),
        json!({"tuning": [43, 38, 33, 28], "capo": 3, "frets": 20, "strings": 4})
    );
    // The same again is no edit, and undo gives the number back.
    let steps = d.info()["undo_steps"].clone();
    ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 2, "capo": 3}),
    );
    assert_eq!(d.info()["undo_steps"], steps);
    d.undo().unwrap();
    assert_eq!(d.tab_revs(), second);
    assert!(d.last_changes().tab);
    let r = ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 2, "tuning": null}),
    );
    assert_eq!(r["fretboard"], json!(null));
    assert!(d.model().tab.is_none(), "and the song has no tab any more");
    for (wrong, says) in [
        (json!({"channel": 4}), "track 4"),
        (json!({"channel": 0, "tuning": []}), "1 to 12 strings"),
        (json!({"channel": 0, "tuning": "standard"}), "MIDI keys"),
        (json!({"channel": 0, "tuning": [40, 200]}), "0 to 127"),
        (json!({"channel": 0, "capo": 30}), "the capo is on"),
        (json!({"channel": 0, "strings": 7}), "no field 'strings'"),
        (
            json!({"channel": 0, "tuning": null, "capo": 1}),
            "taken away",
        ),
    ] {
        let mut op = wrong.clone();
        op["op"] = json!("set_fretboard");
        let e = err(&mut d, op);
        assert!(e.contains(says), "{wrong}: {e}");
    }
    let board = Fretboard {
        tuning: vec![],
        capo: 0,
        frets: 0,
    };
    assert!(d.set_fretboard(0, Some(board), KeepNotes::Pitches).is_err());
}

#[test]
fn a_view_reads_how_notes_are_played_by_their_ids() {
    let d = NativeDoc::from_song(read(&song())).unwrap();
    let t = d.track_notes(0, 0).unwrap();
    let ids: Vec<u32> = t.notes.iter().map(|n| n.id).collect();
    let v = t.to_json();
    assert_eq!(v["stride"], json!(6));
    assert_eq!(v["notes"].as_array().unwrap().len(), 18);
    assert_eq!(
        v["play"],
        json!({
            (ids[0].to_string()): {"string": 1, "bend": [[0.0, 0.0], [0.5, 2.0]], "vibrato": "slight"},
            (ids[1].to_string()): {"string": 1, "reach": "hammer"},
        })
    );
    assert_eq!(t.plays().count(), 2);
    assert_eq!(d.track_notes(0, 1).unwrap().to_json()["play"], json!({}));
}

#[test]
fn whole_tracks_take_their_fretboards_along() {
    let mut d = NativeDoc::from_song(read(&song())).unwrap();
    ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 3, "tuning": [43, 38, 33, 28]}),
    );
    let start = d.song();
    let boards = |d: &NativeDoc| -> Vec<usize> {
        let strings = |t| d.fretboard(t).map_or(0, |b| b.strings() as usize);
        (0..d.tracks()).map(strings).collect()
    };
    let revs = d.tab_revs();
    assert_eq!(boards(&d), [6, 0, 0, 4]);
    ok(&mut d, json!({"op": "move_track", "channel": 0, "to": 2}));
    assert_eq!(boards(&d), [0, 0, 6, 4]);
    assert_eq!(d.tab_revs(), [0, 0, revs[0], revs[3]], "the same content");
    ok(&mut d, json!({"op": "duplicate_track", "channel": 2}));
    assert_eq!(boards(&d), [0, 0, 6, 6, 4]);
    assert_ne!(d.tab_revs()[2], d.tab_revs()[3]);
    assert_eq!(plays(&d, 0, 2), plays(&d, 0, 3));
    ok(
        &mut d,
        json!({"op": "remove_track", "channel": 2, "force": true}),
    );
    assert_eq!(boards(&d), [0, 0, 6, 4]);
    ok(
        &mut d,
        json!({"op": "set_channels", "count": 3, "force": true}),
    );
    assert_eq!(boards(&d), [0, 0, 6]);
    let end = d.song();
    while d.undo().is_some() {
        if same_song(&d.song(), &start) {
            break;
        }
    }
    assert!(same_song(&d.song(), &start));
    assert_eq!(d.tab_revs(), revs);
    for _ in 0..4 {
        d.redo().unwrap();
    }
    assert!(same_song(&d.song(), &end));
    // In a file the same.
    let again = NativeDoc::from_bytes(&d.to_bytes().unwrap()).unwrap();
    assert_eq!(again.model().tab, d.model().tab);
}

/// `transform_notes` on all notes of the first clip.
fn transform(d: &mut NativeDoc, mut op: Value) -> Value {
    op["op"] = json!("transform_notes");
    op["pattern"] = json!(0);
    op["channel"] = json!(0);
    ok(d, op)
}

#[test]
fn a_note_moved_to_another_pitch_stays_on_its_string_or_finds_one() {
    let mut d = doc();
    ok(&mut d, json!({"op": "set_fretboard", "channel": 0}));
    // E minor by the nut, and a line on the thickest string.
    let on = |tick: u32, pitch: u32, string: u32| json!({"tick": tick, "len": 480, "pitch": pitch, "play": {"string": string, "damp": "palm"}});
    let ids = put(
        &mut d,
        json!([
            on(0, 40, 6),
            on(0, 47, 5),
            on(0, 52, 4),
            on(960, 43, 6),
            on(1440, 45, 6)
        ]),
    );
    transform(&mut d, json!({"action": "move", "pitch": 3}));
    let of = |d: &NativeDoc| -> Vec<[u32; 2]> {
        strings(d, 0, 0).iter().map(|n| [n[2], n[3]]).collect()
    };
    assert_eq!(of(&d), [[43, 6], [50, 5], [55, 4], [46, 6], [48, 6]]);
    // Down below the open strings: what still has one goes there, the lowest have none.
    transform(&mut d, json!({"action": "move", "pitch": -5}));
    assert_eq!(of(&d), [[38, 0], [45, 5], [50, 4], [41, 6], [43, 6]]);
    transform(&mut d, json!({"action": "move", "pitch": -3}));
    assert_eq!(of(&d), [[35, 0], [42, 6], [47, 5], [38, 0], [40, 6]]);
    assert!(
        clip(&d, 0, 0)
            .notes
            .iter()
            .all(|n| n.play != Play::default()),
        "how else they are played is kept"
    );
    for _ in 0..3 {
        d.undo().unwrap();
    }
    assert_eq!(of(&d), [[40, 6], [47, 5], [52, 4], [43, 6], [45, 6]]);
    // The same by `transpose`, by `edit_notes`, and where a string is named it is that one.
    ok(
        &mut d,
        json!({"op": "transpose", "pattern": 0, "channel": 0, "semitones": -2}),
    );
    assert_eq!(of(&d), [[38, 0], [45, 5], [50, 4], [41, 6], [43, 6]]);
    d.undo().unwrap();
    ok(
        &mut d,
        json!({"op": "edit_notes", "pattern": 0, "channel": 0, "set": [{"id": ids[3], "pitch": 70}, {"id": ids[4], "pitch": 60, "play": {"string": 6}}]}),
    );
    let after = of(&d);
    assert_eq!(after[4], [60, 6]);
    assert!(after[3][1] > 0 && after[3][1] < 6, "{after:?}");
    // Without a fretboard nothing is known of strings, and they stay.
    ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 0, "tuning": null}),
    );
    transform(&mut d, json!({"action": "move", "pitch": -30}));
    assert_eq!(of(&d)[0], [10, 6]);
}

#[test]
fn a_track_tuned_otherwise_keeps_its_pitches_or_its_frets() {
    let start = || {
        let mut d = doc();
        ok(&mut d, json!({"op": "set_fretboard", "channel": 0}));
        let on = |tick: u32, pitch: u32, string: u32| json!({"tick": tick, "len": 240, "pitch": pitch, "play": {"string": string}});
        put(
            &mut d,
            json!([
                on(0, 40, 6),
                on(240, 43, 6),
                on(480, 45, 5),
                [720, 240, 64, 100]
            ]),
        );
        d
    };
    let drop_d = [64, 59, 55, 50, 45, 38];
    let mut d = start();
    let r = ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 0, "tuning": drop_d}),
    );
    assert_eq!(r["notes"], json!(0));
    let mut d = start();
    let r = ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 0, "tuning": drop_d, "keep": "frets"}),
    );
    assert_eq!(r["notes"], json!(2));
    assert_eq!(r["changed"]["tab"], json!(true));
    let sounds = |d: &NativeDoc| -> Vec<[u32; 2]> {
        strings(d, 0, 0).iter().map(|n| [n[2], n[3]]).collect()
    };
    assert_eq!(sounds(&d), [[38, 6], [41, 6], [45, 5], [64, 0]]);
    d.undo().unwrap();
    assert_eq!(sounds(&d), [[40, 6], [43, 6], [45, 5], [64, 0]]);
    assert_eq!(d.fretboard(0).unwrap().tuning[5], 40, "one step");
    // A capo: the shapes stay and sound higher, or the pitches stay where they can.
    ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 0, "capo": 2, "keep": "frets"}),
    );
    assert_eq!(sounds(&d), [[42, 6], [45, 6], [47, 5], [64, 0]]);
    d.undo().unwrap();
    ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 0, "capo": 2}),
    );
    assert_eq!(sounds(&d), [[40, 0], [43, 6], [45, 6], [64, 0]]);
    // A bass has no fifth string.
    let mut d = start();
    ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 0, "tuning": [43, 38, 33, 28], "keep": "frets"}),
    );
    assert!(sounds(&d).iter().all(|n| n[1] <= 4), "{:?}", sounds(&d));
    let e = err(
        &mut d,
        json!({"op": "set_fretboard", "channel": 0, "keep": "both"}),
    );
    assert!(e.contains("pitches or frets"), "{e}");
}

#[test]
fn a_note_is_split_with_its_bend_and_joined_again() {
    let mut d = doc();
    put(
        &mut d,
        json!([{"tick": 0, "len": 960, "pitch": 64, "play": {"string": 2, "bend": [[0, 0], [0.5, 2], [1, 0]],
            "slideIn": "below", "slideOut": "down", "vibrato": "wide", "late": 20, "ring": true}}]),
    );
    let whole = clip(&d, 0, 0).notes[0];
    transform(&mut d, json!({"action": "split", "tick": 240}));
    assert_eq!(strings(&d, 0, 0), [[0, 240, 64, 2], [240, 720, 64, 2]]);
    assert_eq!(
        plays(&d, 0, 0),
        [
            json!({"string": 2, "bend": [[0.0, 0.0], [1.0, 1.0]], "slideIn": "below", "vibrato": "wide", "late": 20, "ring": true}),
            json!({"string": 2, "bend": [[0.0, 1.0], [0.3333, 2.0], [1.0, 0.0]], "slideOut": "down", "vibrato": "wide", "ring": true}),
        ]
    );
    transform(&mut d, json!({"action": "join"}));
    let joined = clip(&d, 0, 0).notes[0];
    assert_eq!(clip(&d, 0, 0).notes.len(), 1);
    assert_eq!(joined.play.to_json(), whole.play.to_json());
    // Only if asked it is reached by anything.
    transform(
        &mut d,
        json!({"action": "split", "tick": 480, "reach": "hammer"}),
    );
    assert_eq!(plays(&d, 0, 0)[1]["reach"], json!("hammer"));
    let e = d
        .apply(&json!({"op": "transform_notes", "pattern": 0, "channel": 0, "action": "split", "tick": 480, "reach": "jump"}))
        .unwrap_err();
    assert!(e.contains("hammer, slide, shift"), "{e}");
    // Notes of one pitch on two strings are joined each on its own.
    let mut d = doc();
    let on = |tick: u32, string: u8| json!({"tick": tick, "len": 200, "pitch": 64, "play": {"string": string}});
    put(
        &mut d,
        json!([
            on(0, 1),
            on(0, 2),
            on(240, 1),
            on(240, 2),
            [480, 240, 64, 100]
        ]),
    );
    transform(&mut d, json!({"action": "join"}));
    assert_eq!(strings(&d, 0, 0), [[0, 440, 64, 1], [0, 720, 64, 2]]);
    let mut d = doc();
    put(&mut d, json!([[0, 240, 64, 100], on(240, 1), on(240, 2)]));
    transform(&mut d, json!({"action": "join"}));
    assert_eq!(strings(&d, 0, 0), [[0, 440, 64, 1], [240, 200, 64, 2]]);
}

#[test]
fn what_copies_notes_copies_how_they_are_played() {
    let start = song();
    let mut d = NativeDoc::from_song(read(&start)).unwrap();
    let first = plays(&d, 0, 0);
    transform(&mut d, json!({"action": "duplicate", "ticks": 960}));
    assert_eq!(plays(&d, 0, 0), [first.clone(), first.clone()].concat());
    transform(&mut d, json!({"action": "stretch", "factor": 2.0}));
    transform(
        &mut d,
        json!({"action": "quantise", "grid": 480, "what": "both"}),
    );
    transform(&mut d, json!({"action": "legato"}));
    transform(&mut d, json!({"action": "velocity", "set": 90}));
    assert_eq!(plays(&d, 0, 0), [first.clone(), first.clone()].concat());
    // Patterns: a copy, one split in two, more and fewer rows, rows put in.
    let rows = d.model().patterns[0].rows;
    ok(&mut d, json!({"op": "duplicate_pattern", "pattern": 0}));
    assert_eq!(plays(&d, 1, 0), plays(&d, 0, 0));
    ok(
        &mut d,
        json!({"op": "insert_row", "pattern": 0, "row": 1, "count": 2}),
    );
    ok(
        &mut d,
        json!({"op": "set_pattern_rows", "pattern": 1, "rows": rows / 2, "force": true}),
    );
    assert_eq!(plays(&d, 0, 0), plays(&d, 1, 0));
    // A clip that gets another instrument, and the whole song by undo.
    ok(
        &mut d,
        json!({"op": "set_clip", "pattern": 0, "channel": 0, "instrument": 3}),
    );
    assert_eq!(plays(&d, 0, 0), plays(&d, 1, 0));
    while d.undo().is_some() {}
    assert_eq!(json_of(&d.song()), start);
}

#[test]
fn the_clipboard_takes_how_notes_are_played_along() {
    let mut d = NativeDoc::from_song(read(&song())).unwrap();
    let v = ok(
        &mut d,
        json!({"op": "copy_range", "pattern": 0, "channel": 0, "row0": 0, "row1": 3}),
    );
    let block = Block::from_json(&v).unwrap();
    assert_eq!(v["notes"][0]["stride"], json!(5));
    assert_eq!(
        v["notes"][0]["play"],
        json!([
            [0, {"string": 1, "bend": [[0.0, 0.0], [0.5, 2.0]], "vibrato": "slight"}],
            [1, {"string": 1, "reach": "hammer"}],
        ])
    );
    assert_eq!(block.to_json(), v);
    // On a track without a fretboard as they are; on another guitar where they are there.
    d.paste_block(0, 8, 1, &block, PasteMode::Overwrite)
        .unwrap();
    assert_eq!(plays(&d, 0, 1), plays(&d, 0, 0));
    ok(
        &mut d,
        json!({"op": "set_fretboard", "channel": 2, "tuning": [66, 57, 52]}),
    );
    d.paste_block(0, 0, 2, &block, PasteMode::Mix).unwrap();
    let there: Vec<[u32; 2]> = strings(&d, 0, 2).iter().map(|n| [n[2], n[3]]).collect();
    assert_eq!(there, [[64, 2], [67, 1], [40, 0]]);
    // What is no `play` is refused with the block.
    for (bad, says) in [
        (json!(3), "'play'"),
        (json!([[9, {}]]), "0 to 2"),
        (json!([[0, {"fret": 3}]]), "'fret'"),
        (json!([[0]]), "which note"),
        (
            json!([[0, {}], [0, {}], [0, {}], [0, {}]]),
            "more than there are",
        ),
    ] {
        let mut v = v.clone();
        v["notes"][0]["play"] = bad.clone();
        let e = Block::from_json(&v).unwrap_err();
        assert!(e.contains(says), "{bad}: {e}");
    }
    // A block of notes that say nothing of it is what it was.
    let mut d = doc();
    add(&mut d, 0, 0, &[[0, 100, 60, 100]]);
    let plain = ok(
        &mut d,
        json!({"op": "copy_range", "pattern": 0, "channel": 0}),
    );
    assert!(plain["notes"][0].get("play").is_none());
}

/// The effect text of a cell's first column.
fn effect(d: &NativeDoc, row: u32) -> String {
    let track = &d.model().patterns[0].tracks[0];
    let e = track.entries.iter().find(|e| e.row_index() == Some(row));
    e.and_then(|e| e.macro_.clone()).unwrap_or_default()
}

#[test]
fn cells_say_what_they_can_of_a_tab() {
    let mut d = doc();
    let on = |row: u32, rows: u32, pitch: u32, play: Value| json!({"tick": row * 240, "len": rows * 240, "pitch": pitch, "play": play});
    put(
        &mut d,
        json!([
            on(0, 2, 64, json!({"string": 1, "bend": [[0, 0], [1, 2]]})),
            on(2, 2, 67, json!({"string": 1, "reach": "hammer"})),
            on(
                4,
                4,
                69,
                json!({"string": 1, "reach": "slide", "vibrato": "wide"})
            ),
            // Nothing sounds before it: it is struck.
            on(
                10,
                1,
                60,
                json!({"string": 1, "reach": "hammer", "vibrato": "slight"})
            ),
            on(
                12,
                4,
                62,
                json!({"string": 1, "staccato": true, "mark": "accent"})
            ),
            on(
                20,
                1,
                62,
                json!({"string": 1, "damp": "palm", "strike": "pop", "harmonic": "pinch"})
            ),
        ]),
    );
    let r = ok(
        &mut d,
        json!({"op": "convert_track", "pattern": 0, "channel": 0, "to": "cells"}),
    );
    let note = |row: usize| d.cell_numbers(0, row, 0).unwrap()[0];
    assert_eq!([0, 2, 4, 8].map(note), [64, 67, 69, 255]);
    let effects: Vec<String> = (0..9).map(|r| effect(&d, r)).collect();
    // (Speed 6: two semitones in three ticks, by sixteenths.)
    assert_eq!(effects, ["", "", "3FF", "", "30B", "476", "476", "476", ""]);
    assert_eq!((note(10), effect(&d, 10)), (60, "472".to_owned()));
    assert_eq!((note(12), note(14)), (62, 255), "half of its length");
    let lost: Vec<(String, u64)> = r["lost"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                l["what"].as_str().unwrap().to_owned(),
                l["count"].as_u64().unwrap(),
            )
        })
        .collect();
    for (what, count) in [
        ("string number", 6),
        ("bend", 1),
        ("hammer-on", 1),
        ("palm mute", 1),
        ("pop", 1),
        ("harmonic", 1),
        ("written mark", 1),
    ] {
        assert!(lost.contains(&(what.to_owned(), count)), "{what}: {lost:?}");
    }
    assert_eq!(lost.len(), 7, "{lost:?}");
    // A chord's note is hammered on where the note before it on its string is.
    let mut d = doc();
    put(
        &mut d,
        json!([
            on(0, 4, 64, json!({"string": 1})),
            on(0, 2, 55, json!({"string": 3})),
            on(2, 2, 57, json!({"string": 3, "reach": "hammer"})),
        ]),
    );
    ok(
        &mut d,
        json!({"op": "convert_track", "pattern": 0, "channel": 0, "to": "cells"}),
    );
    let cell = |row, track| d.cell_numbers(0, row, track).unwrap();
    assert_eq!((cell(0, 0)[0], cell(0, 1)[0]), (64, 55));
    assert_eq!((cell(2, 1)[0], cell(2, 1)[3], cell(2, 1)[4]), (57, 3, 0xFF));
}

#[test]
fn nobody_gets_a_tab_who_did_not_ask_for_one() {
    for (name, mut d) in songs() {
        let before = json_of(&d.song());
        ask(&mut d);
        let now = json_of(&d.song()).to_string();
        assert!(d.model().tab.is_none(), "{name}");
        for key in ["\"play\":", "\"tab\":"] {
            assert_eq!(
                now.contains(key),
                before.to_string().contains(key),
                "{name}: {key}"
            );
        }
    }
    /// Some of everything that touches notes and tracks.
    fn ask(d: &mut NativeDoc) {
        let last = d.pattern_count() - 1;
        for op in [
            json!({"op": "convert_track", "pattern": 0, "channel": 0, "to": "notes"}),
            json!({"op": "edit_notes", "pattern": 0, "channel": 0, "instrument": 1, "add": [[0, 240, 64, 100], [0, 480, 67, 90], [240, 240, 64, 80]]}),
            json!({"op": "transform_notes", "pattern": 0, "channel": 0, "action": "move", "pitch": 2}),
            json!({"op": "transform_notes", "pattern": 0, "channel": 0, "action": "split", "tick": 100}),
            json!({"op": "transform_notes", "pattern": 0, "channel": 0, "action": "join"}),
            json!({"op": "duplicate_pattern", "pattern": last}),
            json!({"op": "duplicate_track", "channel": 0}),
        ] {
            // (Some refuse some of it; what counts is what is there afterwards.)
            let _ = d.apply(&op);
        }
    }
}
