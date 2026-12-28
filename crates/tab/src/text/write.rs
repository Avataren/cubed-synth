//! Writes the exact form: see `FORMAT.md`.

use cubed_tracker::native::tab::{Damp, Fretboard, Mark, Stroke, MAX_LATE};

use super::{marks, pitch, value};
use crate::frac::Frac;
use crate::harmonic;
use crate::stretch::{Frame, TabNote, VELOCITY};

/// Where a line is broken, in letters.
const WIDTH: usize = 96;

/// The notes that begin at one place.
pub(super) struct Beat {
    /// Its place, from the bar's start.
    pub at: u32,
    /// The notes, each with how far it is off the place.
    pub notes: Vec<(TabNote, i32)>,
    /// Grace notes that lead to it.
    pub graces: Vec<TabNote>,
}

pub(super) fn write(notes: &[TabNote], frame: &Frame) -> String {
    let mut notes = notes.to_vec();
    // As a hand goes over the strings: the thickest first.
    notes.sort_by_key(|n| (n.tick, std::cmp::Reverse(n.play.string), n.pitch, n.len));
    let mut out = header(&notes, frame);
    let velocity = common_velocity(&notes);
    let bars = lay(&notes, frame);

    let (mut start, mut meter) = (0u32, None);
    let mut empty: Option<(u32, u32)> = None;
    for (i, bar) in frame.bars.iter().enumerate() {
        let ticks = bar.ticks(frame.quarter);
        let same = meter == Some((bar.beats, bar.unit));
        if bars[i].is_empty() && same {
            empty = Some((empty.map_or(bar.number, |e| e.0), bar.number));
            start += ticks;
            continue;
        }
        rests(&mut out, &mut empty);
        meter = Some((bar.beats, bar.unit));
        let head = match same {
            true => format!("bar {}:", bar.number),
            false => format!("bar {} {}/{}:", bar.number, bar.beats, bar.unit),
        };
        let writer = Writer {
            frame,
            velocity,
            start,
            ticks,
            graces: bars[i + 1..]
                .iter()
                .find_map(|b| b.first())
                .map_or(&[], |b| &b.graces),
        };
        let beats = match bars[i].is_empty() {
            true => vec!["r".to_owned()],
            false => writer.bar(&bars[i]),
        };
        wrap(&mut out, &head, &beats);
        start += ticks;
    }
    rests(&mut out, &mut empty);
    out
}

/// The beats of every bar.
pub(super) fn lay(notes: &[TabNote], frame: &Frame) -> Vec<Vec<Beat>> {
    let mut leads = leads(notes, frame.quarter);
    'again: loop {
        let mut out = Vec::with_capacity(frame.bars.len());
        let (mut start, mut next) = (0u32, 0);
        for bar in &frame.bars {
            let ticks = bar.ticks(frame.quarter);
            let from = next;
            while notes.get(next).is_some_and(|n| n.tick < start + ticks) {
                next += 1;
            }
            let own: Vec<usize> = (from..next).filter(|i| leads[*i].is_none()).collect();
            let mut onsets: Vec<u32> = own.iter().map(|i| notes[*i].tick - start).collect();
            onsets.dedup();
            let mut places = onsets.clone();
            if !has_names(&onsets, ticks, frame.quarter) {
                // Grace notes lead to a beat that is on its place; others are plain notes.
                let here = |to: &Option<u32>| to.is_some_and(|t| t >= start && t < start + ticks);
                if leads.iter().any(here) {
                    leads
                        .iter_mut()
                        .filter(|to| here(to))
                        .for_each(|to| *to = None);
                    continue 'again;
                }
                places = nearest_places(&onsets, ticks, frame.quarter);
            }
            let mut beats: Vec<Beat> = Vec::new();
            for i in own {
                let on = notes[i].tick - start;
                let at = places[onsets.partition_point(|o| *o < on)];
                if beats.last().is_none_or(|b| b.at != at) {
                    let to = Some(notes[i].tick);
                    let graces = leads.iter().zip(notes).filter(|(l, _)| **l == to);
                    beats.push(Beat {
                        at,
                        notes: Vec::new(),
                        graces: graces.map(|(_, n)| *n).collect(),
                    });
                }
                if let Some(beat) = beats.last_mut() {
                    beat.notes.push((notes[i], on as i32 - at as i32));
                }
            }
            out.push(beats);
            start += ticks;
        }
        return out;
    }
}

/// The grace notes that take their time from the beat before: for each note the tick of the
/// beat it leads to.
fn leads(notes: &[TabNote], quarter: u32) -> Vec<Option<u32>> {
    let short = (quarter / 16).max(1);
    let mut out = vec![None; notes.len()];
    // From the last on: those that lead to a note or to another that does.
    let mut i = notes.len();
    while i > 0 {
        let to = i;
        let tick = notes[i - 1].tick;
        i = notes.partition_point(|n| n.tick < tick);
        let next = notes.get(to).filter(|n| tick + short == n.tick);
        let Some(next) = next else { continue };
        if notes[i..to].iter().all(|n| n.play.grace && n.len == short) {
            let place = out[to].unwrap_or(next.tick);
            out[i..to].fill(Some(place));
        }
    }
    out
}

fn rests(out: &mut String, empty: &mut Option<(u32, u32)>) {
    match empty.take() {
        Some((a, b)) if a == b => out.push_str(&format!("bar {a}: r\n")),
        Some((a, b)) => out.push_str(&format!("bars {a}-{b}: r\n")),
        None => {}
    }
}

fn header(notes: &[TabNote], frame: &Frame) -> String {
    let tuning = frame.fretboard.tuning.iter().enumerate();
    let strings = tuning.map(|(i, key)| format!("{}={}", i + 1, pitch::key_name(*key)));
    let strings: Vec<String> = strings.collect();
    let mut out = format!("strings {}\n", strings.join(" "));
    if frame.fretboard.capo > 0 {
        out.push_str(&format!("capo {}\n", frame.fretboard.capo));
    }
    if frame.fretboard.frets != Fretboard::default().frets {
        out.push_str(&format!("frets {}\n", frame.fretboard.frets));
    }
    let velocity = common_velocity(notes);
    if velocity != VELOCITY {
        out.push_str(&format!("velocity {velocity}\n"));
    }
    out
}

/// The velocity for the head: the usual one, unless most notes have another and the text is
/// shorter for saying so once. (An accent is louder by itself.)
fn common_velocity(notes: &[TabNote]) -> u8 {
    const MARKS: [Mark; 4] = [Mark::None, Mark::Ghost, Mark::Accent, Mark::Heavy];
    let mut count = [[0usize; 128]; MARKS.len()];
    for n in notes {
        let mark = MARKS.iter().position(|m| *m == n.play.mark);
        count[mark.unwrap_or(0)][n.vel as usize & 127] += 1;
    }
    let with = |velocity: u8| -> usize {
        let marks = MARKS.iter().zip(&count);
        let has = marks.map(|(mark, count)| count[marks::louder(velocity, *mark) as usize]);
        has.sum()
    };
    let (usual, line) = (with(VELOCITY), "velocity 90\n".len());
    let saves = |n: &usize| *n > notes.len() / 2 && (n.saturating_sub(usual)) * 7 > line;
    let all = (1..128).map(|v| (with(v), v));
    let best = all.filter(|(n, _)| saves(n)).max();
    best.map_or(VELOCITY, |b| b.1)
}

/// The even stroke of a chord over its strings, as a reader of it makes it again: the way and
/// the ticks from one string to the next.
fn strum(beat: &Beat) -> Option<(Stroke, u16)> {
    let way = beat.notes.first()?.0.play.stroke;
    let mut strings: Vec<u8> = beat.notes.iter().map(|(n, _)| n.play.string).collect();
    strings.sort_unstable();
    let whole = strings.windows(2).all(|s| s[0] < s[1]) && strings.first() != Some(&0);
    if way == Stroke::None || strings.len() < 2 || !whole {
        return None;
    }
    let nth = |n: &TabNote| {
        let nth = strings.iter().position(|s| *s == n.play.string);
        let nth = nth.unwrap_or(0) as u32;
        match way {
            Stroke::Up => nth,
            _ => strings.len() as u32 - 1 - nth,
        }
    };
    let second = beat.notes.iter().find(|(n, _)| nth(n) == 1)?;
    let each = second.0.play.late;
    let even = beat.notes.iter().all(|(n, _)| {
        let late = (nth(n) * each as u32).min(MAX_LATE as u32);
        n.play.stroke == way && n.play.late as u32 == late
    });
    (even && each > 0).then_some((way, each))
}

/// A bar's beats behind its name, over as many lines as they need.
fn wrap(out: &mut String, head: &str, beats: &[String]) {
    let mut width = head.len();
    out.push_str(head);
    for (i, beat) in beats.iter().enumerate() {
        if i > 0 && width + beat.len() + 2 > WIDTH {
            out.push_str("\n   ");
            width = 3;
        }
        out.push_str(if i == 0 { " " } else { "  " });
        out.push_str(beat);
        width += beat.len() + 2;
    }
    out.push('\n');
}

/// Whether one or two names say every step from a start to a bar's end.
fn has_names(onsets: &[u32], ticks: u32, quarter: u32) -> bool {
    let mut place = Frac::ZERO;
    let mut last = String::new();
    let ends = onsets.iter().copied().chain([ticks]);
    for to in ends {
        if to as i64 == place.round() {
            continue;
        }
        let (name, next) = value::any_step(place, to, quarter, &last);
        if name.ends_with("tk") {
            return false;
        }
        (place, last) = (next, name);
    }
    true
}

/// The places of notes that somebody played: the sixteenths, or the finer or triplet parts of a
/// quarter that are nearer to them.
fn nearest_places(onsets: &[u32], ticks: u32, quarter: u32) -> Vec<u32> {
    let mut best: Option<(f64, Vec<u32>)> = None;
    for (parts, cost) in [
        (4, 1.0),
        (6, 1.3),
        (8, 1.4),
        (12, 1.8),
        (16, 2.0),
        (24, 2.6),
    ] {
        if !quarter.is_multiple_of(parts) {
            continue;
        }
        let part = quarter / parts;
        let mut off = 0.0;
        let place = |on: &u32| {
            let mut at = (on + part / 2) / part * part;
            // (A note a little before the next bar stays in its own.)
            while at >= ticks && at > 0 {
                at -= part;
            }
            off += on.abs_diff(at) as f64;
            at
        };
        let places: Vec<u32> = onsets.iter().map(place).collect();
        let far = off / onsets.len().max(1) as f64 / quarter as f64;
        let cost = cost * (0.01 + far);
        if best.as_ref().is_none_or(|b| cost < b.0) {
            best = Some((cost, places));
        }
    }
    best.map_or_else(|| onsets.to_vec(), |b| b.1)
}

struct Writer<'a> {
    frame: &'a Frame,
    velocity: u8,
    start: u32,
    ticks: u32,
    /// The grace notes that lead to the first beat after this bar.
    graces: &'a [TabNote],
}

impl Writer<'_> {
    /// The words of a bar, each beat one.
    fn bar(&self, beats: &[Beat]) -> Vec<String> {
        let quarter = self.frame.quarter;
        let mut out: Vec<String> = Vec::new();
        let (mut place, mut last) = (Frac::ZERO, String::new());
        let mut step = |to: u32, place: &mut Frac| {
            let (name, next) = value::any_step(*place, to, quarter, &last);
            *place = next;
            last.clone_from(&name);
            name
        };
        if let Some(first) = beats.first().filter(|b| b.at > 0) {
            let rest = step(first.at, &mut place);
            out.push(format!("{rest} r"));
        }
        for (i, beat) in beats.iter().enumerate() {
            let next = beats.get(i + 1);
            let end = next.map_or(self.ticks, |b| b.at);
            // The note of its string that leads to the next beat takes time from this one.
            let cut = |note: &TabNote| {
                let graces = next.map_or(self.graces, |b| &b.graces);
                let string = note.play.string;
                let lead = graces
                    .iter()
                    .find(|g| string > 0 && g.play.string == string);
                lead.map(|g| g.tick).filter(|t| *t > note.tick)
            };
            let sounds = |note: &TabNote| match cut(note) {
                Some(tick) if note.end() == tick => self.start + end,
                _ => note.end(),
            };
            // Notes that end together before the next are as long as they are, and a rest.
            let first = sounds(&beat.notes[0].0) as i64 - self.start as i64;
            let together = beat
                .notes
                .iter()
                .all(|(n, at)| *at == 0 && sounds(n) as i64 - self.start as i64 == first);
            let mut stop = end;
            if together && first > beat.at as i64 && first < end as i64 {
                let middle = first as u32;
                let named = value::step(place, middle, quarter, "");
                let after = named.map(|n| value::Length::Part(n.part).after(place, quarter));
                let rest = after.is_some_and(|p| {
                    next.is_none() || !value::any_step(p, end, quarter, "").0.contains(['+', 'k'])
                });
                if rest {
                    stop = middle;
                }
            }
            for chord in beat.graces.chunk_by(|a, b| a.tick == b.tick) {
                out.push(self.grace(chord));
            }
            let from = place;
            let name = step(stop, &mut place);
            out.push(self.beat(&name, beat, from, place, &cut));
            if stop < end {
                match next {
                    None => out.push("r".to_owned()),
                    Some(_) => {
                        let rest = step(end, &mut place);
                        out.push(format!("{rest} r"));
                    }
                }
            }
        }
        // The same again and again.
        let mut short: Vec<String> = Vec::new();
        let mut i = 0;
        while i < out.len() {
            let same = out[i..].iter().take_while(|b| **b == out[i]).count();
            let rest = out[i].ends_with('r');
            if same >= 3 && !rest {
                short.push(format!("{} *{same}", out[i]));
            } else {
                short.extend(out[i..i + same].iter().cloned());
            }
            i += same;
        }
        short
    }

    fn beat(
        &self,
        name: &str,
        beat: &Beat,
        from: Frac,
        to: Frac,
        cut: &dyn Fn(&TabNote) -> Option<u32>,
    ) -> String {
        let long = (to.round() - from.round()).max(1) as u32;
        let mut notes: Vec<(String, Vec<String>)> = Vec::new();
        let strum = strum(beat);
        for (note, at) in &beat.notes {
            let mut own = *note;
            if strum.is_some() {
                (own.play.stroke, own.play.late) = (Stroke::None, 0);
            }
            let (place, mut marks) = self.note(&own);
            if *at != 0 {
                marks.push(format!("at={at:+}tk"));
            }
            // What a reader takes for its length.
            let mut usual = long;
            if let Some(tick) = cut(note).filter(|t| note.tick + usual > *t) {
                usual = tick - note.tick;
            }
            if note.len != usual {
                let end = from.round() as u32 + note.len;
                let named = value::any_step(from, end, self.frame.quarter, "").0;
                marks.push(format!("len={named}"));
            }
            notes.push((place, marks));
        }
        // What all notes of a chord have stands behind the length.
        let mut common: Vec<String> = Vec::new();
        if notes.len() > 1 {
            common.clone_from(&notes[0].1);
            common.retain(|m| notes.iter().all(|n| n.1.contains(m)));
            for (_, marks) in &mut notes {
                marks.retain(|m| !common.contains(m));
            }
        }
        if let Some((way, each)) = strum {
            common.push(marks::write_strum(way, each));
        }
        let mut out = format!("{name}{}", brackets(&common));
        for (place, marks) in &notes {
            out.push_str(&format!(" {place}{}", brackets(marks)));
        }
        out
    }

    fn grace(&self, chord: &[TabNote]) -> String {
        let mut out = "g".to_owned();
        for note in chord {
            let mut plain = *note;
            plain.play.grace = false;
            let (place, marks) = self.note(&plain);
            out.push_str(&format!(" {place}{}", brackets(&marks)));
        }
        out
    }

    /// `6:3`, and its marks.
    fn note(&self, note: &TabNote) -> (String, Vec<String>) {
        let play = &note.play;
        let board = &self.frame.fretboard;
        let quarter = self.frame.quarter;
        let fret = board.held(note.pitch, play);
        let touched = harmonic::written(play).filter(|_| fret == Some(0));
        let mut marks = marks::write(note, self.velocity, quarter, touched.is_none());
        let place = match (fret, touched) {
            (_, Some(touched)) => format!("<{touched}>"),
            (Some(0), _) if play.damp == Damp::Dead => {
                marks.retain(|m| m != "dead");
                "x".to_owned()
            }
            (Some(fret), _) => fret.to_string(),
            (None, _) => format!("@{}", pitch::key_name(note.pitch)),
        };
        let string = match play.string {
            0 => "?".to_owned(),
            n => n.to_string(),
        };
        (format!("{string}:{place}"), marks)
    }
}

fn brackets(marks: &[String]) -> String {
    match marks.is_empty() {
        true => String::new(),
        false => format!("({})", marks.join(" ")),
    }
}
