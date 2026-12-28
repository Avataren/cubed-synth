//! The exact text form: what is written comes back, whatever the notes; and what people write.

mod common;

use common::Rng;
use cubed_tab::tab::{Bend, BendKind, Fretboard, Play};
use cubed_tab::{exact_text, read_exact, Bar, Frame, OpenTie, TabNote};

fn sorted(notes: &[TabNote]) -> Vec<TabNote> {
    let mut notes = notes.to_vec();
    notes.sort_by_key(|n| (n.tick, n.pitch, n.play.string, n.len, n.vel));
    notes
}

fn comes_back(notes: &[TabNote], frame: &Frame) -> String {
    let text = exact_text(notes, frame);
    let read = read_exact(&text, frame).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let (a, b) = (sorted(notes), sorted(&read.notes));
    if let Some(i) = (0..a.len().max(b.len())).find(|i| a.get(*i) != b.get(*i)) {
        panic!("note {i}\n{:?}\n{:?}\n{text}", a.get(i), b.get(i));
    }
    assert_eq!(&read.frame, frame, "{text}");
    // (Notes by chance are hammered from anywhere.)
    let mut warnings = read.warnings.iter();
    let other = warnings.find(|w| !w.contains("from nothing"));
    assert_eq!(other, None, "{text}");
    text
}

/// Any note at all.
fn any_play(rng: &mut Rng) -> Play {
    use cubed_tab::tab::*;
    let mut play = Play {
        string: rng.below(9) as u8,
        ..Play::default()
    };
    macro_rules! some {
        ($field:ident, $kind:ident) => {
            if rng.one_in(6) {
                play.$field = $kind::ALL[rng.below($kind::ALL.len())].0;
            }
        };
    }
    some!(reach, Reach);
    some!(slide_in, SlideIn);
    some!(slide_out, SlideOut);
    some!(vibrato, Shake);
    some!(damp, Damp);
    some!(harmonic, Harmonic);
    some!(strike, Strike);
    some!(stroke, Stroke);
    some!(mark, Mark);
    if play.harmonic != Harmonic::None {
        play.partial = 2 + rng.below(15) as u8;
    }
    if play.harmonic == Harmonic::Natural && rng.one_in(2) {
        assert!(play.touch([19, 24, 9, 16, 12, 7, 5, 4, 28, 31][rng.below(10)]));
    }
    if rng.one_in(5) {
        let mut at: Vec<u8> = (0..1 + rng.below(8))
            .map(|_| rng.below(241) as u8)
            .collect();
        at.sort_unstable();
        let points: Vec<BendPoint> = at
            .into_iter()
            .map(|at| BendPoint {
                at,
                cents: rng.below(2401) as i16 - 1200,
            })
            .collect();
        play.bend = Bend::new(&points).unwrap();
    }
    play.ring = rng.one_in(8);
    play.staccato = rng.one_in(8);
    play.grace = rng.one_in(8);
    if rng.one_in(8) {
        play.late = 1 + rng.below(240) as u16;
    }
    if rng.one_in(8) {
        play.tremolo = 20 + rng.below(941) as u16;
    }
    if rng.one_in(8) {
        play.trill = [-12, -2, -1, 1, 2, 12][rng.below(6)];
        play.trill_ticks = 20 + rng.below(941) as u16;
    }
    play
}

fn any_frame(rng: &mut Rng) -> Frame {
    let strings = 1 + rng.below(8);
    let tuning = (0..strings).map(|_| 20 + rng.below(60) as u8).collect();
    let capo = [0, 0, 3][rng.below(3)];
    let fretboard = Fretboard::new(tuning, capo, 12 + rng.below(25) as u8).unwrap();
    let quarter = [960, 960, 960, 720, 480, 1440, 240][rng.below(7)];
    let first = 1 + rng.below(40) as u32;
    let bars = (0..1 + rng.below(6)).map(|i| {
        let (beats, unit) = [(4, 4), (3, 4), (6, 8), (7, 8), (1, 4)][rng.below(5)];
        Bar::new(first + i as u32, beats, unit)
    });
    Frame::new(fretboard, quarter, bars.collect())
}

#[test]
fn any_notes_come_back() {
    let mut rng = Rng(7);
    for round in 0..3000 {
        let frame = any_frame(&mut rng);
        let end = frame.ticks();
        let sixteenth = frame.quarter / 4;
        // On the beat, in tuplets, a hand's unevenness, or anywhere.
        let how = round % 4;
        let notes: Vec<TabNote> = (0..rng.below(40))
            .map(|_| {
                let tick = match how {
                    0 => rng.below((end / sixteenth) as usize) as u32 * sixteenth,
                    1 => {
                        let n = [3, 5, 6, 7, 9][rng.below(5)];
                        let quarter = rng.below((end / frame.quarter) as usize) as u32;
                        let part = rng.below(n) as u32 * frame.quarter;
                        quarter * frame.quarter + (part + n as u32 / 2) / n as u32
                    }
                    2 => {
                        let on = rng.below((end / sixteenth) as usize) as u32 * sixteenth;
                        (on + rng.below(31) as u32).saturating_sub(15)
                    }
                    _ => rng.below(end as usize) as u32,
                };
                let len = match rng.below(4) {
                    0 => 1 + rng.below(9000) as u32,
                    1 => frame.quarter / 16,
                    n => sixteenth * n as u32,
                };
                let mut play = any_play(&mut rng);
                if rng.one_in(6) {
                    let kind = BendKind::ALL[rng.below(5)].0;
                    let cents = [50, 100, 200, 300, -100][rng.below(5)];
                    play.bend = Bend::usual(kind, cents, len);
                }
                TabNote {
                    tick: tick.min(end - 1),
                    len,
                    pitch: rng.below(128) as u8,
                    vel: [100, 100, 100, 1 + rng.below(127) as u8][rng.below(4)],
                    mute: rng.one_in(20),
                    play,
                }
            })
            .collect();
        comes_back(&notes, &frame);
    }
}

fn words(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

#[test]
fn a_riff_is_written_as_people_write_it() {
    let frame = Frame::of_bars(Fretboard::default(), 5, 4, 4, 4);
    let text = "\
strings 1=E4 2=B3 3=G3 4=D3 5=A2 6=E2
bar 5 4/4: s 6:0(palm) *4  e 6:3 5:5  e(slide) 6:5 5:7  e. 2:8(bend=2)  g 2:5
   s 2:8(hammer vibrato)  r
bar 6: q(ring) 6:3 5:2 4:0 3:0 2:0 1:3  q. 1:<12>  e 6:x  r
bars 7-8: r
";
    let read = read_exact(text, &frame).unwrap();
    assert_eq!(words(&comes_back(&read.notes, &frame)), words(text));
}

/// Reads bars of 4/4 for a guitar.
fn notes(text: &str) -> Vec<TabNote> {
    let read = read_exact(text, &Frame::default());
    read.unwrap_or_else(|e| panic!("{e}\n{text}")).notes
}

fn places(text: &str) -> Vec<(u32, u32, u8)> {
    notes(text)
        .iter()
        .map(|n| (n.tick, n.len, n.pitch))
        .collect()
}

#[test]
fn one_music_is_written_in_many_ways() {
    let is = notes("bar 1 4/4: e 6:0(palm)  e 6:3(hammer)  q 5:2 4:2  h r");
    for text in [
        "e 6:0(pm) e 6:3(h) q 5:2 4:2",
        "| E 6:0 (palm), E 6:3 (p); Q [5:2 4:2]; H rest |",
        "bar 1: 8 6:0(palm) 1/8 6:3(pull-off) 4 5:2 4:2 r",
        "```\nbar 1 4/4:\n  e 6:0(palm)   # the riff\n  e 6:3(hammer)\n  q 5:2 4:2\n  r\n```",
        "BAR 1 e 6:0(palm) e 6:3(hammer) q 5:2 4:2 h r",
    ] {
        assert_eq!(notes(text), is, "{text}");
    }
    let is = notes("e 2:5  e 2:5  e 2:5  e 2:5");
    assert_eq!(notes("e 2:5 *4"), is);
    assert_eq!(
        notes("bar 1: e 2:5(bend=2) r")[0].play,
        notes("e 2:5(b=full)")[0].play
    );
    assert_eq!(
        notes("q 2:5(bend=0:0, 0.5:2, 1:0 ~)")[0]
            .play
            .bend
            .points()
            .len(),
        3
    );
    assert_eq!(
        notes("q 2:5(bend = 2, vibrato, hammer)"),
        notes("q 2:5(h ~ b)")
    );
}

#[test]
fn lengths_ties_and_grace_notes() {
    // A tuplet of seven ends where it has to.
    assert_eq!(places("s7 1:0 *7  q 1:1")[7], (960, 960, 65));
    assert_eq!(
        places("q 1:0  e 1:0(tie)  e 1:3"),
        [(0, 1440, 64), (1440, 480, 67)]
    );
    // Over the bar line.
    assert_eq!(
        places("bar 1: h. r  q 1:0\nbar 2: h 1:0(tie)  h 1:1"),
        [(2880, 2880, 64), (5760, 1920, 65)]
    );
    // A grace note takes from the note before on its string, and from no other.
    assert_eq!(
        places("q 1:0 2:0  g 1:2  q 1:3"),
        [(0, 960, 59), (0, 900, 64), (900, 60, 66), (960, 960, 67)]
    );
    // Before the first beat it is on it.
    assert_eq!(places("g 1:2  q 1:3")[0], (0, 60, 66));
    assert!(notes("g 1:2  q 1:3")[0].play.grace);
    let strum: Vec<u16> = notes("h(strum=down:30) 6:3 5:2 1:3")
        .iter()
        .map(|n| n.play.late)
        .collect();
    assert_eq!(strum, [0, 30, 60]);
    let loud: Vec<u8> = notes("q 1:0(accent) q 1:0(ghost) q 1:0(accent vel=50) q 1:0")
        .iter()
        .map(|n| n.vel)
        .collect();
    assert_eq!(loud, [116, 64, 50, 100]);
}

#[test]
fn bars_are_named_once_and_come_again() {
    let text = "bar 3 3/4: q 1:0 r\nbar 4: = bar 3\nbars 5-6: = bars 3-4\nbar 8 2/4: q 1:1 r";
    let read = read_exact(text, &Frame::default()).unwrap();
    let ticks: Vec<u32> = read.notes.iter().map(|n| n.tick).collect();
    assert_eq!(ticks, [0, 2880, 5760, 8640, 5 * 2880]);
    assert_eq!(read.frame.bars.len(), 6);
    assert_eq!(read.warnings, ["bar 7 is not in the text: it is empty"]);
    assert_eq!(read.named, [(3, 6), (8, 8)]);
    assert_eq!(read.frame.bars[5], Bar::new(8, 2, 4));
    let short = read_exact("bar 1: q 1:0  e 1:0", &Frame::default()).unwrap();
    assert_eq!(
        short.warnings,
        ["bar 1 is 2 1/2 quarters short: they are a rest at its end"]
    );
    // A text for bars that are there has their metres.
    let frame = Frame::of_bars(Fretboard::default(), 9, 2, 6, 8);
    let read = read_exact("bar 9: q. 1:0 *2\nbar 10: q. 1:0 r", &frame).unwrap();
    assert_eq!((read.frame, read.warnings.len()), (frame, 0));
}

#[test]
fn a_mistake_says_where_it_is_and_what_was_meant() {
    for (text, says) in [
        ("bar 1: q 6:0 *4 e 6:0", "bar 1 (line 1): the bar is too long: its lengths add up to 4 1/2 quarters, and it has 4"),
        ("bar 1: r\nbar 2:\n q 2:25", "bar 2 (line 3): string 2 has the frets 0 to 24, not 25"),
        ("bar 1: q 7:3", "there is no string 7"),
        ("bar 1: 6:3", "has no length"),
        ("bar 1: q r 6:3", "has no length"),
        ("bar 1: q 6:3(wobble)", "'wobble' is no mark; there are hammer slide"),
        ("bar 1: q 6:3(vibratto)", "is no mark (is it vibrato?)"),
        ("bar 1: q 6:3(hamer)", "is it hammer?"),
        ("bar 1: q 6:3(mute)", "is it palm"),
        ("bar 1: q 6:3(bend=13)", "bend= is semitones to 12"),
        ("bar 1: q 6:3(hammer=2)", "hammer has no ="),
        ("bar 1: q 6:5h7", "'6:5h7' is not understood"),
        ("bar 1: q 5h7", "each note has its own length"),
        ("bar 1: q G:7", "the number of the string"),
        ("bar 1: q 6:3(palm", "a ( without its )"),
        ("bar 1: r q 6:3", "nothing comes after it"),
        ("bar 2: r\nbar 1: r", "bar 1 is there already or out of order"),
        (
            "bar 5: r\nbar 6: = bar 3",
            "bar 6 (line 2): it is to be the same as bar 3, and that bar is not in this text",
        ),
        ("bar 1: = bar 1", "one before it"),
        ("bar one: r", "a bar begins as"),
        ("bar 1: q 6:0\nstrings 1=E4", "before the first bar"),
        ("strings E B G", "1=E4 2=B3"),
        ("", "there is no bar in the text"),
        ("bar 1: q 6:3 q 6:5(tie)", "is it a hammer or a slide"),
        ("bar 1: q 1:0(at=-5tk)", "back before the start"),
        ("bar 1: h ?:5", "a key, as ?:@E4"),
        ("bar 1: *3", "stands behind the beat"),
    ] {
        match read_exact(text, &Frame::default()) {
            Ok(read) => panic!("{text}: {:?}", read.notes),
            Err(e) => assert!(e.to_string().contains(says), "{text}\n{e}"),
        }
    }
    // All at once, but not without end.
    let e = read_exact("bar 1: q 9:1 q 1:99\nbar 2: q z", &Frame::default()).unwrap_err();
    assert_eq!(e.mistakes.len(), 3, "{e}");
    let long = "bar 1: q z\n".to_owned() + &"q z\n".repeat(500);
    assert_eq!(
        read_exact(&long, &Frame::default())
            .unwrap_err()
            .mistakes
            .len(),
        12
    );
}

/// What a tie goes on with may be in a bar that the text does not have.
#[test]
fn a_tie_to_nothing_is_told() {
    let read = |text| read_exact(text, &Frame::default()).unwrap();
    let found = read("bar 8: h 3:5(tie) 1:0  h 1:3");
    assert_eq!(
        found.warnings,
        [
            "bar 8: 3:5(tie) has no note right before it on its string in this text to go on \
             with: it is struck here"
        ]
    );
    assert_eq!(found.notes.len(), 3);
    let tie = OpenTie {
        note: 0,
        bar: 8,
        string: 3,
    };
    assert_eq!(found.open_ties, [tie]);
    assert_eq!(found.notes[0].play.string, 3);
    // One that has ended is none either, be it a rest or a bar that is left out between them.
    for text in [
        "bar 1: q 3:5  q r  h 3:5(tie)",
        "bar 1: w 3:5\nbar 3: w 3:5(tie)",
    ] {
        let found = read(text);
        assert_eq!((found.notes.len(), found.open_ties.len()), (2, 1), "{text}");
    }
    let whole = read("bar 1: w 3:5\nbar 2: w 3:5(tie)");
    assert_eq!((whole.notes.len(), whole.notes[0].len), (1, 7680));
    assert_eq!((whole.open_ties.len(), whole.warnings.len()), (0, 0));
}

/// A stroke over the strings, and a velocity, are written as somebody would.
#[test]
fn strums_and_velocities_are_written_short() {
    let frame = Frame::default();
    let again = |text: &str| {
        let notes = read_exact(text, &frame).unwrap().notes;
        comes_back(&notes, &frame)
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n")
    };
    for bar in [
        "bar 1 4/4: h(strum=down) 6:0 5:2 4:2  h(strum=up:30) 3:0 2:0 1:0",
        "bar 1 4/4: q(accent) 6:0 5:2  q 6:0 5:2  h 6:0(vel=80)",
        "velocity 80\nbar 1 4/4: e 6:0 *5  e 6:0(accent)  q 6:0(ghost)",
        "bar 1 4/4: h(accent) 6:0 5:2 4:2  h(accent) 6:3 5:5 4:5",
    ] {
        assert_eq!(again(bar), bar);
    }
    // One that is not even is written as it is.
    let uneven = "bar 1 4/4: w(down) 6:0 5:2(late=20tk) 4:2(late=50tk)";
    assert_eq!(again(uneven), uneven);
}

/// A harmonic stays over the fret somebody wrote it at.
#[test]
fn a_bend_with_a_name_is_as_quick_on_a_long_note() {
    let bend = |text: &str| notes(text)[0].play.bend;
    let usual = |kind, cents, len| Bend::usual(kind, cents, len);
    assert_eq!(bend("bar 1: q 2:8(bend)"), usual(BendKind::Bend, 200, 960));
    let tied = "bar 1: w 2:8(bend=2)\nbar 2: w 2:8(tie)";
    assert_eq!(bend(tied), usual(BendKind::Bend, 200, 7680));
    assert_eq!(
        bend("bar 1: q 2:8(release=half)"),
        usual(BendKind::Release, 100, 960)
    );
    let dip = "bar 1 4/4: h 2:8(dip=1)  h 2:8(bend=2)";
    let all = notes(dip);
    assert_eq!(all[0].play.bend, usual(BendKind::Dip, 100, 1920));
    let frame = read_exact(dip, &Frame::default()).unwrap().frame;
    assert!(exact_text(&all, &frame).contains("h 2:8(dip=1)  h 2:8(bend=2)"));
    // One with points of its own keeps them.
    let own = "bar 1 4/4: q 2:8(bend=0:0,0.25:2)  h. r";
    let points = notes(own)[0].play.bend.points().to_vec();
    assert_eq!(points.iter().map(|p| p.at).collect::<Vec<u8>>(), [0, 60]);
}

#[test]
fn harmonics_stay_where_they_are_touched() {
    let frame = Frame::default();
    let bar = "bar 1 4/4: e 1:<19>  e 1:<7>  e 3:<24>  e 3:<5>  s 4:<9>  s 4:<16>  s 4:<4>  s 4:<2.7>  q 6:<12>";
    let read = read_exact(bar, &frame).unwrap();
    let over: Vec<(u8, u8, u8)> = read
        .notes
        .iter()
        .map(|n| (n.play.partial, n.play.over, n.pitch))
        .collect();
    assert_eq!(
        over[..4],
        [(3, 19, 83), (3, 0, 83), (4, 24, 79), (4, 0, 79)]
    );
    let text = exact_text(&read.notes, &frame);
    for place in bar.split_whitespace().filter(|w| w.contains('<')) {
        assert!(text.contains(place), "{place} in {text}");
    }
    let stopped = "bar 1: w 3:2(harmonic=natural:3 over=19)";
    assert!(comes_back(&read_exact(stopped, &frame).unwrap().notes, &frame).contains("over=19"));
    assert!(read_exact("bar 1: w 3:2(harmonic=natural:3 over=5)", &frame).is_err());
}

/// A note is only reached from one before it on its own string.
#[test]
fn a_hammer_from_nothing_is_told() {
    let warnings = |text| read_exact(text, &Frame::default()).unwrap().warnings;
    let fine = "bar 1: e 3:5 2:5  e 3:7(hammer)  e 3:9(slide)  e 2:8(shift)  h r";
    let found = warnings(fine);
    assert_eq!(
        found,
        ["bar 1: shift to 2:8 from nothing: the note before it on its string has ended"]
    );
    let found = warnings("bar 1: h 3:5  h 4:7(slide)\nbar 2: h 3:<12>(hammer)  h ?:@E4(hammer)");
    assert_eq!(
        found,
        [
            "bar 1: slide to 4:7 from nothing: no note comes before it on its string",
            "bar 2: hammer to 3:<12> from nothing: the note before it on its string has ended",
            "bar 2: hammer to ?:@E4 from nothing: it has no string",
        ]
    );
    // A text from the middle of a song does not know what is before it.
    let found = warnings("bar 5: h 4:7(slide)  q r  q 4:9(shift)");
    assert_eq!(
        found,
        ["bar 5: shift to 4:9 from nothing: the note before it on its string has ended"]
    );
}

/// Every example of `FORMAT.md` (they are marked as `tab`): each of their bars is full.
#[test]
fn the_examples_of_the_format_are_read() {
    let format = include_str!("../FORMAT.md");
    let mut read = 0;
    for block in format.split("```").skip(1).step_by(2) {
        let Some(block) = block.strip_prefix("tab\n") else {
            // The head's lines, the errors and the grammar.
            assert!(
                !block.contains("\nbar 1"),
                "an example without its mark: {block}"
            );
            continue;
        };
        let found = read_exact(block, &Frame::default()).unwrap_or_else(|e| panic!("{e}\n{block}"));
        assert_eq!(found.warnings, Vec::<String>::new(), "{block}");
        comes_back(&found.notes, &found.frame);
        read += 1;
    }
    assert_eq!(read, 6);
    // Every mark of the table, with the values it names.
    let marks = format
        .split("## Marks")
        .nth(1)
        .unwrap()
        .split("## Three")
        .next()
        .unwrap();
    let mut read = 0;
    for row in marks.lines().filter(|l| l.starts_with("| `")) {
        let names = row.split('|').nth(1).unwrap();
        for mark in names.split('`').skip(1).step_by(2) {
            let text = format!("q 1:3 q(strum) 1:3({mark}) r");
            read_exact(&text, &Frame::default()).unwrap_or_else(|e| panic!("{e}\n{text}"));
            read += 1;
        }
    }
    assert!(read > 35, "{read}");
}

/// Letters by chance, and a good text with letters changed: no panic, and no end of time.
#[test]
fn a_damaged_text_is_an_error() {
    let good = "strings 1=E4 2=B3 3=G3\nmeter 3/4\nbar 1 4/4: e 3:0(palm bend=0:0,0.5:2) *4 g 2:5(len=q)  q3 2:<7> r\nbars 2-4: = bar 1\nbar 9: e+s ?:@E4(at=-7tk trill=2:t) 130tk 1:x(tie)";
    read_exact(good, &Frame::default()).unwrap();
    let mut rng = Rng(99);
    let letters: Vec<char> = "0123456789:()=*,.-+|<>@?#rgqestbar \n♯é".chars().collect();
    for _ in 0..20_000 {
        let mut text: Vec<char> = good.chars().collect();
        for _ in 0..1 + rng.below(6) {
            let at = rng.below(text.len());
            match rng.below(3) {
                0 => drop(text.remove(at)),
                1 => text.insert(at, letters[rng.below(letters.len())]),
                _ => text[at] = letters[rng.below(letters.len())],
            }
        }
        let text: String = text.into_iter().collect();
        if let Ok(read) = read_exact(&text, &Frame::default()) {
            exact_text(&read.notes, &read.frame);
        }
    }
    for text in [
        "bars 1-4000: = bar 0",
        "bar 1 256/1: q 1:0 *256 *256 *256 *256 *256",
        "bar 1: 9999999tk 1:0",
        "bar 1048575: q 1:0\nbar 1: q 1:0",
        "bar 1: r\nbar 1048575: q 1:0",
        "bar 1: q 1:0(len=16777215tk) q 1:0(tie len=16777215tk)",
    ] {
        let _ = read_exact(text, &Frame::default());
    }
}
