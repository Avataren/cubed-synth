//! Tabs as people draw them: read in many styles, written and read again, and damaged.

mod common;

use common::Rng;
use cubed_tab::score::{Grace, Kind, Score};
use cubed_tab::tab::{BendKind, Damp, Harmonic, Mark, Play, Reach, SlideIn, SlideOut, Strike};
use cubed_tab::{drawn_text, exact_text, read_text, tab_text, Drawing, Frame, Reading, TabNote};

fn read(text: &str) -> Reading {
    read_text(text, &Frame::default()).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

/// The lines of the bars in the exact form.
fn bars(text: &str) -> Vec<String> {
    let read = read(text);
    let exact = exact_text(&read.notes, &read.frame);
    let bars = exact
        .lines()
        .filter(|l| l.starts_with("bar") || l.starts_with(' '));
    bars.map(str::to_owned).collect()
}

/// A bar on the six strings, with something on some of them.
fn strings(on: &[(usize, &str)]) -> String {
    let wide = on.iter().map(|o| o.1.len()).max().unwrap_or(16);
    let names = ["e", "B", "G", "D", "A", "E"];
    // (A bar line on one of them is on all.)
    let is_line = |at: usize| on.iter().any(|o| o.1.as_bytes().get(at) == Some(&b'|'));
    let line = |(i, name): (usize, &&str)| {
        let own = on.iter().find(|o| o.0 == i + 1).map_or("", |o| o.1);
        let mut line = format!("{name}|{own}");
        for at in own.len()..wide {
            line.push(if is_line(at) { '|' } else { '-' });
        }
        line + "|\n"
    };
    names.iter().enumerate().map(line).collect()
}

/// One note's way of playing: the second of `5..7`.
fn plays(on: &str) -> Vec<Play> {
    read(&strings(&[(3, on)]))
        .notes
        .iter()
        .map(|n| n.play)
        .collect()
}

#[test]
fn spaces_are_lengths() {
    // Eighths and quarters, a pattern of sixteenths, triplets, and chords.
    let text = strings(&[
        (6, "-0-0-----3-------"),
        (5, "-----2-------0---"),
        (4, "-----2-------2---"),
    ]);
    assert_eq!(
        bars(&text),
        ["bar 1 4/4: e 6:0  e 6:0  q 5:2 4:2  q 6:3  q 5:0 4:2"]
    );
    let text = strings(&[(1, "-3-3-5-3-7---5-3-3-3-5-3-7---5-3-")]);
    let bar = "bar 1 4/4: s 1:3  s 1:3  s 1:5  s 1:3  e 1:7  s 1:5  s 1:3 *3  s 1:5  s 1:3  e 1:7";
    assert!(bars(&text)[0].starts_with(bar), "{:?}", bars(&text));
    // (Nothing else tells triplets from the sixteenths of 3/4.)
    let text = format!("4/4\n{}", strings(&[(2, "-5-7-8-5-7-8-5-7-8-5-7-8-")]));
    let read = read(&text);
    assert!(read
        .notes
        .iter()
        .enumerate()
        .all(|(i, n)| n.tick == i as u32 * 320));
    // Without a dash before the first, and with three to an eighth.
    assert_eq!(
        bars(&strings(&[(6, "0---3---5---3---")]))[0],
        "bar 1 4/4: q 6:0  q 6:3  q 6:5  q 6:3"
    );
    let text = strings(&[(6, "--0--0--3--0--5--0--3--0--")]);
    assert_eq!(
        bars(&text)[0],
        "bar 1 4/4: e 6:0  e 6:0  e 6:3  e 6:0  e 6:5  e 6:0  e 6:3  e 6:0"
    );
    // The 10 pushes the others on, or does not.
    for on in ["-10--8---10--8---", "-10-8--10-8--"] {
        assert_eq!(
            bars(&strings(&[(1, on)]))[0],
            "bar 1 4/4: q 1:10  q 1:8  q 1:10  q 1:8",
            "{on}"
        );
    }
}

#[test]
fn the_metre_is_heard_or_read() {
    let three = "-3---0---0---";
    let text = strings(&[(5, three)]);
    let text = text.replace(&format!("{three}|"), &format!("{three}|{three}|{three}|"));
    let r = read(&text.replace(
        "|-------------|",
        "|-------------|-------------|-------------|",
    ));
    assert_eq!((r.frame.bars.len(), r.frame.bars[2].beats), (3, 3));
    assert_eq!(r.guessed[0], "It is in 3/4");
    let six = strings(&[(1, "-0-2-3-5-3-2-")]);
    let r = read(&format!("6/8\n{six}"));
    assert_eq!((r.frame.bars[0].beats, r.frame.bars[0].unit), (6, 8));
    assert!(r
        .notes
        .iter()
        .enumerate()
        .all(|(i, n)| n.tick == i as u32 * 480));
    assert_eq!(r.guessed, Vec::<String>::new());
    // A metre before some later strings is theirs.
    let r = read(&format!(
        "4/4\n{}\n3/4\n{}",
        strings(&[(1, "-0---0---0---0---")]),
        strings(&[(1, "-0---0---0---")])
    ));
    let of: Vec<u16> = r.frame.bars.iter().map(|b| b.beats).collect();
    assert_eq!(of, [4, 3]);
}

#[test]
fn letters_and_counts_say_the_lengths() {
    // The spaces say nothing here.
    let on = strings(&[(1, "-0-1-3-5-")]);
    let text = format!("   h q e e\n{on}");
    let r = read(&text);
    let ticks: Vec<u32> = r.notes.iter().map(|n| n.tick).collect();
    assert_eq!(
        (ticks, r.frame.bars[0].beats),
        (vec![0, 1920, 2880, 3360], 4)
    );
    assert!(r.sure > 0.9);
    let r = read(&format!("  (e)e  q h\n{}", strings(&[(1, "---1--3-5-")])));
    let ticks: Vec<u32> = r.notes.iter().map(|n| n.tick).collect();
    assert_eq!(ticks, [480, 960, 1920]);
    let r = read(&format!(
        "{}   1 e & 2 3 4 &\n",
        strings(&[(1, "-0-1-3-5-7-8-7-")])
    ));
    let ticks: Vec<u32> = r.notes.iter().map(|n| n.tick).collect();
    assert_eq!(ticks, [0, 240, 480, 960, 1920, 2880, 3360]);
    // Chords of E are no eighths, and letters that make no bar are told.
    let chords = format!("   E       E\n{}", strings(&[(6, "-0---0---0---0---")]));
    assert_eq!(bars(&chords)[0], "bar 1 4/4: q 6:0 *4");
    let r = read(&format!("4/4\n   h h h h\n{on}"));
    assert!(
        r.warnings[0].contains("bar 1 do not fit the metre"),
        "{:?}",
        r.warnings
    );
}

#[test]
fn the_signs_between_the_numbers_are_understood() {
    let reach = |on: &str| plays(on)[1].reach;
    assert_eq!(reach("-5h7-----"), Reach::Hammer);
    assert_eq!(reach("-7p5-----"), Reach::Hammer);
    assert_eq!(reach("-7----p5-"), Reach::Hammer);
    for on in [
        "-5/7-----",
        "-7\\5-----",
        "-5s7-----",
        "-5-/-7----",
        "-5/////7--",
    ] {
        assert_eq!(reach(on), Reach::Slide, "{on}");
    }
    assert_eq!(plays("-5-------/7--")[1].slide_in, SlideIn::Below);
    assert_eq!(plays("-5\\-------3-")[0].slide_out, SlideOut::Down);
    let over = "-------5/|-7------";
    assert_eq!(plays(over)[1].reach, Reach::Slide);
    assert_eq!(plays("-------5/|---------")[0].slide_out, SlideOut::Up);

    let bend = |on: &str| {
        let r = read(&strings(&[(3, on)]));
        assert_eq!(r.notes.len(), 1, "{on}");
        r.notes[0].play.bend.named(r.notes[0].len)
    };
    assert_eq!(bend("-7b9-----"), Some((BendKind::Bend, 200)));
    assert_eq!(bend("-7b8r7---"), Some((BendKind::Release, 100)));
    assert_eq!(bend("-7b(9)r(7)-"), Some((BendKind::Release, 200)));
    assert_eq!(bend("-7b9--r7---"), Some((BendKind::Release, 200)));
    assert_eq!(bend("-7b1/2---"), Some((BendKind::Bend, 100)));
    assert_eq!(bend("-7bfull--"), Some((BendKind::Bend, 200)));
    assert_eq!(bend("-15b17---"), Some((BendKind::Bend, 200)));
    assert_eq!(bend("-7pb9----"), Some((BendKind::Prebend, 200)));
    assert_eq!(bend("-9r7-----"), Some((BendKind::PrebendRelease, 200)));
    assert_eq!(bend("-5\\/-----"), Some((BendKind::Dip, 100)));
    let r = read(&strings(&[(3, "-7b------")]));
    assert!(r.guessed.iter().any(|g| g.contains("whole tone (once)")));
    let r = read(&format!("     1/2\n{}", strings(&[(3, "-7b------")])));
    assert_eq!(
        r.notes[0].play.bend.named(3840),
        Some((BendKind::Bend, 100))
    );

    let one = |on: &str| plays(on)[0];
    assert_eq!(one("-x-------").damp, Damp::Dead);
    assert_eq!(one("-(5)-----").mark, Mark::Ghost);
    assert_eq!(one("-<12>----").harmonic, Harmonic::Natural);
    assert_eq!(one("-t12-----").strike, Strike::Tap);
    assert_eq!(one("-5tr7----").trill, 2);
    assert_eq!(one("-5~~~----").vibrato.name(), Some("slight"));
    let keys = |on: &str| -> Vec<u8> {
        read(&strings(&[(1, on)]))
            .notes
            .iter()
            .map(|n| n.pitch - 64)
            .collect()
    };
    assert_eq!(keys("-12-10-9-"), [12, 10, 9]);
    assert_eq!(keys("-5775-333-"), [5, 7, 7, 5, 3, 3, 3]);
    assert_eq!(keys("-101210--"), [10, 12, 10]);
    assert_eq!(keys("-55--"), [5, 5]);
    // A grace note takes no time of its own.
    let r = read(&strings(&[(1, "-g5h7---5---5---5---")]));
    assert_eq!((r.notes.len(), r.drawn[0].columns.len()), (4, 4));
}

#[test]
fn marks_over_the_strings_reach_as_far_as_their_lines() {
    let text = format!(
        "   PM-----|     let ring---\n{}",
        strings(&[(6, "-0-0-0-0-3-0-2-0-")])
    );
    let r = read(&text);
    let palm: Vec<bool> = r.notes.iter().map(|n| n.play.damp == Damp::Palm).collect();
    assert_eq!(palm, [true, true, true, true, false, false, false, false]);
    let ring: Vec<bool> = r.notes.iter().map(|n| n.play.ring).collect();
    assert_eq!(
        ring,
        [false, false, false, false, false, false, false, true]
    );
}

#[test]
fn what_is_left_out_and_guessed_is_told() {
    let bar = strings(&[(2, "-0---1q--3---0---")]).replace("-|\n", "-| x4\n");
    let r = read(&format!("Words of a song\n\n   Am    G\n{bar}"));
    assert_eq!(r.warnings.len(), 3, "{:?}", r.warnings);
    assert!(r.warnings[0].contains("'q'") && r.warnings[0].contains("bar 1"));
    assert!(r.warnings[1].contains("not repeated"));
    assert_eq!(r.guessed[0], "It is in 4/4");
    let bare = "|-0---1---3---0---|\n".to_owned() + &"|-----------------|\n".repeat(5);
    let r = read(&bare);
    assert_eq!(
        r.guessed[1],
        "The strings are those of a guitar in standard tuning"
    );
    // A bar in brackets goes on from the one before.
    let r = read(&strings(&[(1, "-5---------------|-(5)-----7-------")]));
    assert_eq!((r.notes.len(), r.notes[0].len), (2, 3840 + 1920));
    assert_eq!(r.drawn[1].columns.len(), 1);
    let e = read_text("Only words\nand more of them", &Frame::default()).unwrap_err();
    assert!(e.to_string().contains("no tab in this text"));
    // The exact form goes on being read, also with its mistakes.
    assert!(read("bar 1: q 6:0").exact);
    let e = read_text("bar 1: q 6:0 z", &Frame::default()).unwrap_err();
    assert!(e.to_string().contains("bar 1"));
}

#[test]
fn no_bar_lines_are_no_hindrance() {
    let line = strings(&[(5, &"-3---0---2---0--".repeat(4))]).replace("|\n", "\n");
    let r = read(&line.replace('|', "-"));
    assert_eq!((r.frame.bars.len(), r.notes.len()), (1, 16));
    assert!(
        r.guessed.iter().any(|g| g.contains("no bar lines")),
        "{:?}",
        r.guessed
    );
    assert!(r.notes.windows(2).all(|n| n[1].tick - n[0].tick == 480));
    // The bar lines of a string that has slipped are still its own.
    let slipped = strings(&[(1, "-0---1---3---5---|-0---1---3---5---")]).replace("A|", "A|-");
    let r = read(&slipped);
    assert_eq!((r.frame.bars.len(), r.notes.len()), (2, 8));
}

#[test]
fn a_column_is_found_again_in_the_text() {
    let text = format!(
        "Words\n\n{}",
        strings(&[(3, "-5h7--9---|-10-x---12b14r12-")])
    );
    let r = read(&text);
    let lines: Vec<&str> = text.lines().collect();
    for bar in &r.drawn {
        assert_eq!(bar.line, 3);
        for column in &bar.columns {
            let sign = lines[bar.line + 1].as_bytes()[*column];
            assert!(sign.is_ascii_digit() || sign == b'x', "{column}");
        }
    }
    let count: Vec<usize> = r.drawn.iter().map(|b| b.columns.len()).collect();
    assert_eq!(count, [3, 3]);
    // As many beats as columns, in the exact text too.
    let exact = exact_text(&r.notes, &r.frame);
    let beats = |bar: &str| {
        let line = exact.lines().find(|l| l.starts_with(bar)).unwrap();
        line.split("  ").filter(|b| b.contains("3:")).count()
    };
    assert_eq!((beats("bar 1"), beats("bar 2")), (3, 3));
}

/// A riff drawn by us, with most of what a drawn tab can say.
#[test]
fn a_drawn_tab_is_read_as_it_was() {
    let text = "strings standard\ncapo 2\nbar 1 4/4: e(palm) 6:0 *2  q 5:2 4:2  s 3:2  s 3:4(hammer)  e 3:2(hammer)  q 2:3(bend=2)\nbar 2: e r  e 1:12(tap)  q 1:10(vibrato)  h 2:5(slide)\nbar 3 3/4: e3 5:3  e3 4:2  e3 3:0  q 5:x 4:x  q 3:<12>\nbar 4: q. 1:7(release=2)  e 1:5(ghost)  q 1:3(out=down)\nbar 5: r\n";
    let r = read(text);
    for lengths in [true, false] {
        for width in [0, 80, 40] {
            let how = Drawing { width, lengths };
            let drawn = drawn_text(&r.notes, &r.frame, &how);
            if width > 0 {
                assert!(
                    drawn.lines().all(|l| l.chars().count() <= width.max(60)),
                    "{drawn}"
                );
            }
            let again = read(&drawn);
            assert_eq!(again.frame.fretboard.capo, 2);
            let of = |r: &Reading| -> Vec<(u32, u8, u8)> {
                r.notes
                    .iter()
                    .map(|n| (n.tick, n.play.string, n.pitch))
                    .collect()
            };
            if lengths || width != 40 {
                assert_eq!(of(&again), of(&r), "{drawn}");
                assert_eq!(again.frame.bars, r.frame.bars, "{drawn}");
                let play = |r: &Reading| -> Vec<(Reach, Damp, Strike, Mark)> {
                    let of = |p: &Play| (p.reach, p.damp, p.strike, p.mark);
                    r.notes.iter().map(|n| of(&n.play)).collect()
                };
                assert_eq!(play(&again), play(&r), "{drawn}");
            }
        }
    }
    let exact = tab_text(&r.notes, &r.frame, true, 80);
    assert_eq!(exact, exact_text(&r.notes, &r.frame));
}

/// The example of `FORMAT.md`, and what a text says of its song.
#[test]
fn the_example_is_right() {
    let format = include_str!("../FORMAT.md");
    let (_, drawn) = format.split_once("## The drawn form").unwrap();
    let example = drawn.split("```").nth(1).unwrap();
    assert_eq!(
        bars(example),
        [
            "bar 1 4/4: e(palm) 6:0 5:0 4:0  e(palm) 6:0 5:0 4:0  e(palm) 6:3 5:3 4:3  \
             e(palm) 6:5 5:5 4:5",
            "     e 4:5  q 4:3(hammer)  e 4:0",
            "bar 2: h 2:8(bend=2)  q 2:7(vibrato)  e 3:7  e 3:9(slide)"
        ]
    );
    let r = read(&format!("Small riff by Somebody\nTempo: 96\n{example}"));
    assert_eq!((r.tempo, r.artist.as_str()), (Some(96.0), "Somebody"));
    let again = read(&r.exact_text());
    assert_eq!(
        (again.tempo, &again.title, &again.artist),
        (r.tempo, &r.title, &r.artist)
    );
    assert_eq!((again.exact, &again.notes), (true, &r.notes));
    let named = read("title No. #1 in A\ntempo: 88.5 bpm # slow\nbar 1: q 6:0  h. r");
    assert_eq!(
        (named.title.as_str(), named.tempo),
        ("No. #1 in A", Some(88.5))
    );
    let e = read_text("tempo fast\nbar 1: q 6:0", &Frame::default()).unwrap_err();
    assert!(e.to_string().contains("tempo is a number"));
}

/// Nothing that somebody pastes breaks the reader.
#[test]
fn a_damaged_drawing_does_no_harm() {
    let mut rng = Rng(11);
    let one = strings(&[
        (1, "-0-2h3p2/5\\3b5r3~(3)<12>-x-|-t12p5--"),
        (4, "-7----7-----9--10-11-|--|:-*--%"),
    ]);
    let text = format!("Tuning: Eb\nCapo 3 - 6/8, 120 bpm\n\n  PM--|  let ring---| 1/2 full\n   q e e. (s)  h\n{one}   1 & 2 & 3 e & a\n\n{one}{one}");
    let signs: Vec<char> =
        "-|0123456789hpbrsx/\\~()<>[]{}*:%tTvgo.=^ \t\n\reEBGDA#\u{2014}\u{1d15f}\u{e9}\0"
            .chars()
            .collect();
    let rounds = if cfg!(debug_assertions) { 1500 } else { 60_000 };
    for _ in 0..rounds {
        let mut letters: Vec<char> = text.chars().collect();
        for _ in 0..1 + rng.below(12) {
            if letters.is_empty() {
                break;
            }
            let at = rng.below(letters.len());
            match rng.below(5) {
                0 => {
                    letters.remove(at);
                }
                1 => letters.insert(at, signs[rng.below(signs.len())]),
                2 => {
                    let many = 1 + rng.below(40);
                    let sign = signs[rng.below(signs.len())];
                    letters.splice(at..at, std::iter::repeat_n(sign, many));
                }
                3 => letters.truncate(at.max(1)),
                _ => letters[at] = signs[rng.below(signs.len())],
            }
        }
        let text: String = letters.into_iter().collect();
        let Ok(r) = read_text(&text, &Frame::default()) else {
            continue;
        };
        // What was read can be written and is read again.
        let end = r.frame.ticks();
        let wrong = |n: &&TabNote| n.pitch > 127 || n.len == 0 || n.end() > end;
        assert_eq!(r.notes.iter().find(wrong), None, "{end}\n{text}");
        assert_eq!(r.drawn.len(), if r.exact { 0 } else { r.frame.bars.len() });
        let exact = exact_text(&r.notes, &r.frame);
        let again = read_text(&exact, &Frame::default());
        let again = again.unwrap_or_else(|e| panic!("{e}\n{exact}\n{text}"));
        assert_eq!(sorted(&again.notes), sorted(&r.notes), "{text}\n{exact}");
        read_text(
            &drawn_text(&r.notes, &r.frame, &Drawing::default()),
            &Frame::default(),
        )
        .ok();
    }
}

fn sorted(notes: &[TabNote]) -> Vec<TabNote> {
    let mut notes = notes.to_vec();
    notes.sort_by_key(|n| (n.tick, n.pitch, n.play.string, n.len, n.vel));
    notes
}

/// Texts that are large, or that ask for much.
#[test]
fn a_huge_drawing_is_over_soon() {
    let start = std::time::Instant::now();
    let many = strings(&[(1, "-0-2-3-5-7-8-7-5-"), (6, "-0-------0-------")]).repeat(1500);
    let long = strings(&[(1, &"-0-1".repeat(20_000))]);
    let bars = strings(&[(1, &"-0-1-|".repeat(600))]).repeat(40);
    let full = strings(&[(1, &"0".repeat(4000)), (2, &"x".repeat(4000))]);
    let same =
        strings(&[(1, &"0-2-".repeat(500))]) + &strings(&[(1, "--%--|--%--|--%--")]).repeat(500);
    let blank = "e|---\t\n".repeat(100_000);
    for text in [many, long, bars, full, same, blank] {
        if let Ok(r) = read_text(&text, &Frame::default()) {
            exact_text(&r.notes, &r.frame);
            drawn_text(&r.notes, &r.frame, &Drawing::default());
        }
    }
    let most = if cfg!(debug_assertions) { 60 } else { 6 };
    assert!(start.elapsed().as_secs() < most, "{:?}", start.elapsed());
}

/// How somebody spaces what they type.
#[derive(Clone, Copy, Debug)]
enum Style {
    /// So many columns a sixteenth.
    Even(usize),
    /// So many dashes behind every number for a sixteenth: long numbers push the others on.
    Dashes(usize),
    /// As `Even(2)`, but one in ten is a column off.
    Loose,
    /// A dash for a short note, a few more for a long one.
    Tight,
}

/// Bars with their onsets in sixteenths of a quarter as somebody would type them.
fn typed(bars: &[Vec<(u32, u8, u8)>], long: u32, style: Style, rng: &mut Rng) -> String {
    let mut lines = vec![String::new(); 6];
    for bar in bars {
        let mut at = 1;
        let mut own: Vec<String> = vec!["-".to_owned(); 6];
        let mut i = 0;
        while i < bar.len() {
            let on = bar[i].0;
            let chord: Vec<_> = bar[i..].iter().take_while(|n| n.0 == on).collect();
            i += chord.len();
            let next = bar.get(i).map_or(long, |n| n.0);
            let wide = chord
                .iter()
                .map(|n| 1 + usize::from(n.2 > 9))
                .max()
                .unwrap_or(1);
            let steps = (next - on) as usize;
            if on > 0 && chord[0].0 == bar[0].0 {
                at += on as usize
                    * match style {
                        Style::Even(columns) | Style::Dashes(columns) => columns,
                        _ => 2,
                    };
            }
            for (_, string, fret) in &chord {
                let line = &mut own[*string as usize - 1];
                while line.len() < at {
                    line.push('-');
                }
                line.push_str(&fret.to_string());
            }
            at += match style {
                Style::Even(columns) => (steps * columns).max(wide + 1),
                Style::Dashes(columns) => wide - 1 + (steps * columns).max(2),
                Style::Loose => {
                    let off = if rng.one_in(10) { 1 } else { 0 };
                    (steps * 2 + off).max(wide + 1)
                }
                Style::Tight => wide + 1 + (steps as f64).log2().round() as usize,
            };
        }
        if bar.is_empty() {
            at += 2 * long as usize;
        }
        for (line, own) in lines.iter_mut().zip(own) {
            line.push_str(&format!("{own:-<at$}|"));
        }
    }
    let names = ["e", "B", "G", "D", "A", "E"];
    let lines = names.iter().zip(lines).map(|(n, l)| format!("{n}|{l}\n"));
    lines.collect()
}

/// Real rhythms typed in several styles: how many lengths are read right, and whether the figure
/// says so. `TAB_FILES=folder cargo test -p cubed-tab --release --test drawn how -- --ignored
/// --nocapture`
#[test]
#[ignore = "needs a folder of files"]
fn how_often_the_spaces_are_read_right() {
    let folder = std::env::var("TAB_FILES").unwrap();
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    files.sort();
    let mut rng = Rng(5);
    let mut songs = Vec::new();
    for path in files {
        let Ok(score) = cubed_tab::gp::read(&std::fs::read(path).unwrap()) else {
            continue;
        };
        songs.extend(rhythms(&score));
    }
    println!("{} parts of eight bars", songs.len());
    for style in [
        Style::Even(1),
        Style::Even(2),
        Style::Even(3),
        Style::Dashes(2),
        Style::Loose,
        Style::Tight,
    ] {
        let (mut all, mut right, mut meters) = (0usize, 0usize, 0usize);
        // By how sure it was, in fifths.
        let mut by = [(0usize, 0usize); 5];
        for (bars, long, meter) in &songs {
            let text = typed(bars, *long, style, &mut rng);
            let r = read(&text);
            let bar = r.frame.bars[0];
            meters += usize::from((bar.beats, bar.unit) == *meter);
            let mut start = 0;
            for (i, own) in bars.iter().enumerate() {
                let Some(bar) = r.frame.bars.get(i) else {
                    break;
                };
                let ticks = bar.ticks(r.frame.quarter);
                let mut found: Vec<u32> = r
                    .notes
                    .iter()
                    .map(|n| n.tick)
                    .filter(|t| (start..start + ticks).contains(t))
                    .map(|t| (t - start) / 60)
                    .collect();
                found.dedup();
                let mut wanted: Vec<u32> = own.iter().map(|n| n.0 * 4).collect();
                wanted.dedup();
                let same = wanted.iter().zip(&found).filter(|(a, b)| a == b).count();
                let fifth = &mut by[((r.drawn[i].sure * 5.0) as usize).min(4)];
                (fifth.0, fifth.1) = (fifth.0 + wanted.len(), fifth.1 + same);
                all += wanted.len();
                right += same;
                start += ticks;
            }
        }
        let part = |(all, right): (usize, usize)| match all {
            0 => "   -".to_owned(),
            _ => format!("{:3}%/{all}", 100 * right / all),
        };
        println!(
            "{style:?}: {} right, metre {}%, by sureness {:?}",
            part((all, right)),
            100 * meters / songs.len().max(1),
            by.map(part)
        );
    }
}

/// A stretch of bars of one metre: onsets in sixteenths, string, fret.
type Rhythm = (Vec<Vec<(u32, u8, u8)>>, u32, (u16, u16));

/// The guitar tracks of a score in stretches of eight bars, where all is on sixteenths.
fn rhythms(score: &Score) -> Vec<Rhythm> {
    let mut out = Vec::new();
    for track in score
        .tracks
        .iter()
        .filter(|t| t.kind == Kind::Strings && t.tuning.len() == 6)
    {
        let bars = score.bar_list(960);
        for (list, meters) in track.bars.chunks(8).zip(bars.chunks(8)) {
            let meter = (meters[0].beats, meters[0].unit);
            if meters.iter().any(|m| (m.beats, m.unit) != meter) || meter.1 > 8 {
                continue;
            }
            let long = meters[0].ticks(960) / 240;
            let bar = |voices: &Vec<Vec<cubed_tab::score::Beat>>| -> Option<Vec<(u32, u8, u8)>> {
                let mut at = cubed_tab::Frac::ZERO;
                let mut out = Vec::new();
                for beat in voices.first()? {
                    if beat.grace != Grace::None {
                        continue;
                    }
                    let on = at * cubed_tab::Frac::whole(4);
                    for n in beat.notes.iter().filter(|n| !n.tie && n.play.string > 0) {
                        if on.denominator() != 1 || on.numerator() >= long as i64 {
                            return None;
                        }
                        out.push((on.numerator() as u32, n.play.string, n.fret));
                    }
                    at = at + beat.value.length();
                }
                Some(out)
            };
            let bars: Option<Vec<_>> = list.iter().map(bar).collect();
            if let Some(bars) = bars.filter(|b| b.iter().map(Vec::len).sum::<usize>() > 7) {
                out.push((bars, long, meter));
            }
        }
    }
    out
}

/// Tabs as they stand on the web, written by us without a look at the reader.
#[test]
fn tabs_in_the_manner_of_the_web() {
    let verse = read(include_str!("web/1-verse.txt"));
    assert_eq!((verse.frame.bars.len(), verse.frame.fretboard.capo), (4, 2));
    assert_eq!(
        (verse.title.as_str(), verse.artist.as_str()),
        ("River Road", "Nobody")
    );
    assert_eq!(verse.notes.len(), 41);

    // The second riff is for another tuning.
    let riff = read(include_str!("web/2-riff.txt"));
    let said =
        "Bar 3 is written for the tuning D A D F A D, and the first for D G C F A D: a track";
    assert!(riff.warnings[0].starts_with(said), "{:?}", riff.warnings);
    assert_eq!(riff.frame.fretboard.tuning, [62, 57, 53, 48, 43, 38]);

    // Without bar lines, and with a count that says no more than the metre.
    let bass = read(include_str!("web/3-bass.txt"));
    assert_eq!((bass.frame.fretboard.strings(), bass.notes.len()), (4, 13));
    let bar = bass.frame.bars[0];
    assert_eq!((bar.beats % 4, bar.unit), (0, 4));
    let said = format!("each line of the tab is one long bar, of {}/4", bar.beats);
    assert!(
        bass.guessed.iter().any(|g| g.ends_with(&said)),
        "{:?}",
        bass.guessed
    );
    assert!(bass.guessed.iter().all(|g| !g.starts_with("It is in")));

    // Bars that are drawn alike are read alike.
    let bare = read(include_str!("web/4-nolabels.txt"));
    let starts = |bar: u32| -> Vec<u32> {
        let own = bare.notes.iter().filter(|n| n.tick / 3840 == bar);
        let mut own: Vec<u32> = own.map(|n| n.tick % 3840).collect();
        own.dedup();
        own
    };
    assert!(bare.frame.bars.iter().all(|b| (b.beats, b.unit) == (4, 4)));
    assert_eq!(starts(0), starts(1));
    assert_eq!(starts(3), [0, 1440, 2400, 3360]);

    // One bar alone is in 4/4, and nobody can be sure of it.
    let one = read(include_str!("web/5-crlf.txt"));
    assert_eq!((one.frame.bars.len(), one.frame.bars[0].beats), (1, 4));
    assert!(one.sure <= 0.6);
}

/// A first bar that is much narrower than the next is an upbeat.
#[test]
fn a_narrow_first_bar_is_an_upbeat() {
    let r = read(&strings(&[(
        2,
        "-3---|-5---5---7---7---|-8---7---5---3---",
    )]));
    let beats: Vec<u16> = r.frame.bars.iter().map(|b| b.beats).collect();
    assert_eq!(beats, [1, 4, 4]);
    assert_eq!(
        r.guessed[..2],
        ["It is in 4/4", "It begins with an upbeat of 1/4"]
    );
}
