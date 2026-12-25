//! The parts of a file as tracks: their notes cut to patterns, and what their controllers
//! do as a strip and lanes.

use cubed_tracker::native::{Lane, Note, NoteClip, Point, Strip, Target};

use super::grid::{span_at, Span, MAX_ROWS};
use super::read::{
    BankSound, Line, Loss, Losses, Part, Scale, CHORUS, MACROS, PAN, PITCH, REVERB, TARGETS,
    TICKS_PER_ROW, VOLUME,
};
use crate::midi::MACROS_AT_REST;

/// The longest note a clip can have.
const LONGEST: u64 = MAX_ROWS * TICKS_PER_ROW;
const MAX_CLIP_NOTES: usize = 4096;
const MAX_SONG_NOTES: usize = 262_144;
const MAX_LANE_POINTS: usize = 2048;
const MAX_SONG_POINTS: usize = 262_144;
/// What a note's end may leave ringing, in quarters: for so long a lane goes on under it.
const TAIL_QUARTERS: u64 = 8;

/// The parts that become one track.
pub(super) struct Source {
    pub track: usize,
    pub line: usize,
    pub sound: BankSound,
    /// By start, then key, in the song's ticks.
    notes: Vec<Long>,
}

/// A note of any length.
#[derive(Clone, Copy, Debug)]
struct Long {
    on: u64,
    off: u64,
    key: u8,
    vel: u8,
}

/// What of the notes could not be as in the file.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Counts {
    pub split: usize,
    pub shortened: usize,
    pub dropped: usize,
}

/// A track of the song to be: what it has in each span.
pub(super) struct Track {
    /// The file's track and the channel, of the first of its parts.
    pub track: usize,
    pub line: usize,
    pub sound: BankSound,
    pub strip: Strip,
    /// `(span, notes, lanes)` where it has any, by span.
    pub spans: Vec<(usize, Vec<Note>, Vec<Lane>)>,
}

impl Track {
    pub fn notes(&self) -> usize {
        self.spans.iter().map(|s| s.1.len()).sum()
    }

    pub fn lanes(&self) -> impl Iterator<Item = &Lane> {
        self.spans.iter().flat_map(|s| &s.2)
    }
}

/// Puts the parts on at most `room` tracks: those of a channel with the same sound go
/// together first, then the ones with the fewest notes are left out.
pub(super) fn sources(
    parts: Vec<Part>,
    room: usize,
    scale: &Scale,
    counts: &mut Counts,
    lost: &mut Losses,
) -> Vec<Source> {
    let mut all: Vec<Source> = Vec::with_capacity(parts.len());
    for part in parts {
        counts.shortened += part.struck_again;
        let notes = part.notes.iter().map(|n| Long {
            on: scale.tick(n.on),
            off: scale.tick(n.off).max(scale.tick(n.on) + 1),
            key: n.key,
            vel: n.vel,
        });
        all.push(Source {
            track: part.track,
            line: part.line,
            sound: part.sound,
            notes: notes.collect(),
        });
    }
    if all.len() > room {
        // Which of them another one can take, fewest notes first.
        let mut order: Vec<usize> = (0..all.len()).collect();
        order.sort_by_key(|i| all[*i].notes.len());
        let mut left = all.len();
        let mut first: std::collections::HashMap<(usize, BankSound), usize> = Default::default();
        for (i, s) in all.iter().enumerate() {
            first.entry((s.line, s.sound)).or_insert(i);
        }
        for i in order {
            if left <= room {
                break;
            }
            let to = first[&(all[i].line, all[i].sound)];
            if to != i {
                let notes = std::mem::take(&mut all[i].notes);
                all[to].notes.extend(notes);
                left -= 1;
            }
        }
        all.retain(|s| !s.notes.is_empty());
    }
    if all.len() > room {
        let mut order: Vec<usize> = (0..all.len()).collect();
        order.sort_by_key(|i| all[*i].notes.len());
        let out = all.len() - room;
        for i in &order[..out] {
            let notes = std::mem::take(&mut all[*i].notes);
            let first = notes.iter().map(|n| n.on).min().unwrap_or(0);
            counts.dropped += notes.len();
            lost.add_many(Loss::LeftOut, notes.len(), first);
        }
        all.retain(|s| !s.notes.is_empty());
    }
    for s in &mut all {
        s.settle(counts, lost);
    }
    all
}

impl Source {
    /// One note at a time on each key, as a clip has them.
    fn settle(&mut self, counts: &mut Counts, lost: &mut Losses) {
        self.notes.sort_by_key(|n| (n.on, n.key));
        // The latest note of each key, by its place in `kept`.
        let mut last: [Option<usize>; 128] = [None; 128];
        let mut kept: Vec<Long> = Vec::with_capacity(self.notes.len());
        for n in &self.notes {
            let last = &mut last[n.key as usize & 127];
            if let Some(before) = last.map(|i| &mut kept[i]) {
                if before.on == n.on {
                    before.off = before.off.max(n.off);
                    before.vel = before.vel.max(n.vel);
                    counts.dropped += 1;
                    lost.add(Loss::Doubled, n.on);
                    continue;
                }
                if before.off > n.on {
                    before.off = n.on;
                    counts.shortened += 1;
                }
            }
            *last = Some(kept.len());
            kept.push(*n);
        }
        self.notes = kept;
    }

    /// Where it sounds, `tail` ticks after each note included: apart from each other, in
    /// order.
    fn heard(&self, tail: u64) -> Vec<(u64, u64)> {
        let mut out: Vec<(u64, u64)> = Vec::new();
        for n in &self.notes {
            let end = n.off.saturating_add(tail);
            match out.last_mut() {
                Some(last) if n.on <= last.1 => last.1 = last.1.max(end),
                _ => out.push((n.on, end)),
            }
        }
        out
    }

    /// Cuts the notes to the spans. `room`: the notes the song can still take.
    fn cut(
        &self,
        spans: &[Span],
        room: &mut usize,
        counts: &mut Counts,
        lost: &mut Losses,
    ) -> Vec<(usize, Vec<Note>)> {
        let mut out: Vec<(usize, Vec<Note>)> = Vec::new();
        // A long note's later pieces come before some of the notes after it.
        let mut later: Vec<(usize, Note)> = Vec::new();
        let song_end = spans.last().map_or(0, |s| s.ticks().1);
        for n in &self.notes {
            if n.on >= song_end {
                counts.dropped += 1;
                lost.add(Loss::TooLong, n.on);
                continue;
            }
            let (mut on, mut first) = (n.on, true);
            while on < n.off {
                // (A note rings to the end of the song at most.)
                let len = (n.off - on).min(LONGEST);
                if on >= song_end {
                    break;
                }
                let at = span_at(spans, on);
                let note = Note {
                    tick: (on - spans[at].ticks().0) as u16,
                    len: len as u16,
                    pitch: n.key,
                    vel: n.vel,
                    ..Note::default()
                };
                let full = first
                    && out
                        .last()
                        .is_some_and(|(s, notes)| *s == at && notes.len() >= MAX_CLIP_NOTES);
                if *room == 0 || full {
                    if first {
                        counts.dropped += 1;
                        lost.add(Loss::TooMany, on);
                    }
                    break;
                }
                *room -= 1;
                if first {
                    match out.last_mut().filter(|(s, _)| *s == at) {
                        Some((_, notes)) => notes.push(note),
                        None => out.push((at, vec![note])),
                    }
                } else {
                    counts.split += 1;
                    later.push((at, note));
                }
                on += len;
                first = false;
            }
        }
        for (at, note) in later {
            let i = out.partition_point(|(s, _)| *s < at);
            if out.get(i).is_none_or(|(s, _)| *s != at) {
                out.insert(i, (at, Vec::new()));
            }
            let notes = &mut out[i].1;
            if notes.len() >= MAX_CLIP_NOTES {
                counts.split -= 1;
                *room += 1;
                continue;
            }
            let i = notes.partition_point(|n| (n.tick, n.pitch) < (note.tick, note.pitch));
            notes.insert(i, note);
        }
        out
    }
}

/// What a song can still take.
#[derive(Clone, Copy, Debug)]
pub(super) struct Room {
    pub notes: usize,
    pub points: usize,
}

impl Room {
    /// Of a song with so many notes and points in it.
    pub fn beside((notes, points): (usize, usize)) -> Room {
        Room {
            notes: MAX_SONG_NOTES.saturating_sub(notes),
            points: MAX_SONG_POINTS.saturating_sub(points),
        }
    }
}

/// Lays the tracks over the spans.
pub(super) fn lay(
    sources: &[Source],
    lines: &[Line],
    scale: &Scale,
    spans: &[Span],
    mut room: Room,
    counts: &mut Counts,
    lost: &mut Losses,
) -> Vec<Track> {
    let mut tracks: Vec<Track> = sources
        .iter()
        .map(|s| {
            let notes = s.cut(spans, &mut room.notes, counts, lost);
            Track {
                track: s.track,
                line: s.line,
                sound: s.sound,
                strip: Strip::default(),
                spans: notes
                    .into_iter()
                    .map(|(at, n)| (at, n, Vec::new()))
                    .collect(),
            }
        })
        .collect();

    // Fewer points to a lane until all of them fit in a song.
    for most in [MAX_LANE_POINTS, 256, 64, 16, 4, 1] {
        let mut points = 0;
        for (track, source) in tracks.iter_mut().zip(sources) {
            for span in &mut track.spans {
                span.2.clear();
            }
            let moves = &lines[source.line].moves;
            if moves[PITCH].iter().any(|m| m.1.abs() > 24.0) && most == MAX_LANE_POINTS {
                let first = moves[PITCH].iter().find(|m| m.1.abs() > 24.0);
                lost.add(Loss::Bend, first.map_or(0, |m| scale.tick(m.0)));
            }
            points += automate(track, source, moves, scale, spans, most);
        }
        if points <= room.points {
            return tracks;
        }
    }
    // A song of nothing but automation: the values held longest have to do.
    for track in &mut tracks {
        for span in &mut track.spans {
            span.2.clear();
        }
    }
    lost.add(Loss::Automation, 0);
    tracks
}

/// How a target's values are measured.
struct Measure {
    target: Target,
    /// What a step or a line may be off.
    tolerance: f32,
    /// A step of more than this is a jump, not part of a movement.
    jump: f32,
}

fn measure(target: usize) -> Measure {
    const STEP: f32 = 1.0 / 127.0;
    let (target, tolerance, jump) = match target {
        VOLUME => (Target::Volume, STEP, 0.25),
        PAN => (Target::Pan, STEP, 0.5),
        PITCH => (Target::Pitch, 0.02, 0.5),
        REVERB => (Target::Reverb, STEP, 0.25),
        CHORUS => (Target::Chorus, STEP, 0.25),
        n => (Target::Macro((n - MACROS) as u8), STEP, 0.25),
    };
    Measure {
        target,
        tolerance,
        jump,
    }
}

impl Measure {
    /// Where a value is for the ear: a volume by its root, as controllers send it.
    fn place(&self, value: f32) -> f32 {
        if self.target == Target::Volume {
            value.max(0.0).sqrt()
        } else {
            value
        }
    }

    /// How far a line may be from a value.
    fn slack(&self, value: f32) -> f32 {
        if self.target == Target::Volume {
            2.0 * self.tolerance * value.max(0.0).sqrt() + self.tolerance * self.tolerance
        } else {
            self.tolerance
        }
    }
}

/// Gives a track its strip and its lanes. How many points that took.
fn automate(
    track: &mut Track,
    source: &Source,
    moves: &[Vec<(u64, f32)>; TARGETS],
    scale: &Scale,
    spans: &[Span],
    most: usize,
) -> usize {
    let quarter = TICKS_PER_ROW * scale.rows_per_quarter as u64;
    let heard = source.heard(TAIL_QUARTERS * quarter);
    let mut points = 0;
    for (index, moves) in moves.iter().enumerate() {
        let measure = measure(index);
        let (min, max, _) = measure.target.range().unwrap_or((-1.0, 1.0, 0.0));
        let moves = audible(moves, scale, &heard, |v| {
            // (A song's numbers have five places.)
            ((v as f64 * 1e5).round() / 1e5).clamp(min as f64, max as f64) as f32
        });
        let base = match index {
            VOLUME | PAN | REVERB | CHORUS => held_longest(&moves, &heard),
            PITCH => 0.0,
            n => MACROS_AT_REST[n - MACROS],
        };
        match index {
            VOLUME => track.strip.volume = base,
            PAN => track.strip.pan = base,
            REVERB => track.strip.reverb = base,
            CHORUS => track.strip.chorus = base,
            _ => {}
        }
        if moves.iter().all(|m| near(&measure, m.1, base)) {
            continue;
        }
        let mut next = 0;
        for (from, to) in &heard {
            let (first, last) = (span_at(spans, *from), span_at(spans, *to));
            for at in first.max(next)..=last {
                next = at + 1;
                let (start, end) = spans[at].ticks();
                let Some(lane) = lane(&measure, &moves, start, end, base, quarter, most) else {
                    continue;
                };
                points += lane.points.len();
                let i = track.spans.partition_point(|s| s.0 < at);
                if track.spans.get(i).is_none_or(|s| s.0 != at) {
                    track.spans.insert(i, (at, Vec::new(), Vec::new()));
                }
                track.spans[i].2.push(lane);
            }
        }
    }
    points
}

fn near(measure: &Measure, a: f32, b: f32) -> bool {
    (measure.place(a) - measure.place(b)).abs() < 0.25 * measure.tolerance
}

/// The moves in the song's ticks, without those nobody hears: of the ones between two
/// stretches of sound only the last. The first is at tick 0.
fn audible(
    moves: &[(u64, f32)],
    scale: &Scale,
    heard: &[(u64, u64)],
    tidy: impl Fn(f32) -> f32,
) -> Vec<(u64, f32)> {
    let mut out: Vec<(u64, f32)> = Vec::with_capacity(moves.len());
    let mut at = 0;
    // The last one is in silence.
    let mut silent = true;
    for (tick, value) in moves {
        let (tick, value) = (scale.tick(*tick), tidy(*value));
        while heard.get(at).is_some_and(|h| h.1 <= tick) {
            at += 1;
            silent = false;
        }
        let now_silent = heard.get(at).is_none_or(|h| tick < h.0);
        match out.last_mut() {
            Some(last) if last.1 == value => {}
            Some(last) if last.0 == tick || (silent && now_silent) => *last = (tick, value),
            _ => out.push((tick, value)),
        }
        silent = now_silent;
    }
    if let Some(first) = out.first_mut() {
        first.0 = 0;
    }
    out
}

/// The value that sounds for the longest time.
fn held_longest(moves: &[(u64, f32)], heard: &[(u64, u64)]) -> f32 {
    let mut times: std::collections::HashMap<u32, (u64, usize)> = Default::default();
    let mut at = 0;
    for (i, (tick, value)) in moves.iter().enumerate() {
        let until = moves.get(i + 1).map_or(u64::MAX, |m| m.0);
        while heard.get(at).is_some_and(|h| h.1 <= *tick) {
            at += 1;
        }
        let mut time = 0;
        for (from, to) in heard[at..].iter().take_while(|h| h.0 < until) {
            time += (*to).min(until) - (*from).max(*tick);
        }
        times.entry(value.to_bits()).or_insert((0, i)).0 += time;
    }
    // The first of several, so that the same file is the same song each time.
    times
        .into_iter()
        .max_by_key(|(_, (time, i))| (*time, std::cmp::Reverse(*i)))
        .map_or(0.0, |(bits, _)| f32::from_bits(bits))
}

/// The lane of one span, if anything in it is not the base.
fn lane(
    measure: &Measure,
    moves: &[(u64, f32)],
    start: u64,
    end: u64,
    base: f32,
    quarter: u64,
    most: usize,
) -> Option<Lane> {
    let first = moves.partition_point(|m| m.0 <= start);
    let last = moves.partition_point(|m| m.0 < end);
    let value = moves.get(first.checked_sub(1)?)?.1;
    let inside = &moves[first..last.max(first)];
    if near(measure, value, base) && inside.iter().all(|m| near(measure, m.1, base)) {
        return None;
    }
    let steps: Vec<(u16, f32)> = std::iter::once((0, value))
        .chain(inside.iter().map(|m| ((m.0 - start) as u16, m.1)))
        .collect();
    let mut points = thin(measure, &steps, quarter, 1.0, false);
    let mut slack = 1.0;
    while points.len() > most && slack < 1e4 {
        slack *= 2.0;
        points = thin(measure, &steps, quarter, slack, true);
    }
    points.truncate(most.max(1));
    if let Some(last) = points.last_mut() {
        last.hold = true;
    }
    Some(Lane {
        points,
        ..Lane::new(measure.target.clone())
    })
}

/// Steps as points: one that stands alone holds, and a stream of them becomes lines that
/// pass each within the tolerance. `all`: everything is a stream.
fn thin(
    measure: &Measure,
    steps: &[(u16, f32)],
    quarter: u64,
    slack: f32,
    all: bool,
) -> Vec<Point> {
    let joined = |a: (u16, f32), b: (u16, f32)| {
        all || ((b.0 - a.0) as u64 <= quarter / 8
            && (measure.place(a.1) - measure.place(b.1)).abs() <= measure.jump)
    };
    let point = |(tick, value): (u16, f32), hold: bool| Point {
        tick,
        hold,
        value,
        ..Point::default()
    };
    let mut out: Vec<Point> = Vec::new();
    let mut i = 0;
    while i < steps.len() {
        let mut end = i;
        while end + 1 < steps.len() && joined(steps[end], steps[end + 1]) {
            end += 1;
        }
        // A line as far as it stays near every step under it, then the next.
        while i < end {
            let from = steps[i];
            let (mut low, mut high) = (f32::NEG_INFINITY, f32::INFINITY);
            let mut to = i + 1;
            for (k, step) in steps[i + 1..=end].iter().enumerate() {
                let time = (step.0 - from.0) as f32;
                let slope = (step.1 - from.1) / time;
                if k > 0 && !(low..=high).contains(&slope) {
                    break;
                }
                to = i + 1 + k;
                let slack = slack * measure.slack(step.1);
                low = low.max(slope - slack / time);
                high = high.min(slope + slack / time);
            }
            out.push(point(from, false));
            i = to;
        }
        out.push(point(steps[end], true));
        i = end + 1;
    }
    out
}

/// A clip of notes.
pub(super) fn clip(slot: u8, notes: &[Note]) -> NoteClip {
    let mut clip = NoteClip::new(slot);
    clip.notes = notes.to_vec();
    clip
}
