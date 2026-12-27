//! How clips of recorded sound are cut and put together on the song's timeline.
//!
//! A clip starts at a tick and lasts seconds, so what follows from an edge is worked out in
//! seconds, and a new start is put on a tick that is played; the sound is moved in the clip by
//! exactly as much, so that it stays where it was in the song.

use std::collections::HashMap;

use crate::edit::json::Res;
use crate::native::audio::{MIN_CLIP_SECONDS, SEAM_SECONDS};
use crate::native::clip::Counters;
use crate::native::{AudioClip, SongAudio, SongTimes, Take};

/// The least a clip lasts, seconds.
pub(super) const SHORTEST: f64 = MIN_CLIP_SECONDS;
/// Two places closer than this are the same: a rounding error of seconds, far less than a sample.
const SAME: f64 = 1e-7;

/// The song's timeline.
pub(super) struct Line<'a>(pub &'a SongTimes);

/// A place that is played, and when.
#[derive(Clone, Copy)]
pub(super) struct Place {
    order: u16,
    tick: u32,
    seconds: f64,
}

impl Line<'_> {
    pub fn start(&self, c: &AudioClip) -> f64 {
        self.0.seconds(c.order, c.tick)
    }

    /// From when to when a clip is, if the song gets to its start.
    fn span(&self, c: &AudioClip) -> Option<(f64, f64)> {
        let start = self.start(c);
        let played = self.0.is_played(c.order, c.tick);
        played.then_some((start, start + c.seconds))
    }

    /// The first place that is played from a time on.
    fn from(&self, seconds: f64) -> Option<Place> {
        let (order, tick) = self.0.first_from(seconds)?;
        let seconds = self.0.seconds(order, tick);
        Some(Place {
            order,
            tick,
            seconds,
        })
    }

    /// A place, or the one that is played next when it is not.
    pub fn place(&self, order: u16, tick: u32) -> Option<Place> {
        let seconds = self.0.seconds(order, tick);
        if self.0.is_played(order, tick) {
            return Some(Place {
                order,
                tick,
                seconds,
            });
        }
        self.from(seconds)
    }

    /// The last tick before a time in the pattern that is played then, or its first.
    fn before(&self, seconds: f64) -> Option<Place> {
        let next = self.from(seconds);
        let (order, tick) = match next {
            Some(p) if p.seconds <= seconds + SAME => return next,
            Some(p) if p.tick > 0 => (p.order, p.tick - 1),
            _ => {
                let (order, tick) = self.0.place(seconds - SAME);
                (order, tick as u32)
            }
        };
        self.place(order, tick)
    }
}

/// Holds the fades within the clip: together they are never longer. `out_wins`: it is the fade
/// in that gives way.
pub(super) fn fit_fades(c: &mut AudioClip, out_wins: bool) {
    let (first, second) = if out_wins {
        (&mut c.fade_out, &mut c.fade_in)
    } else {
        (&mut c.fade_in, &mut c.fade_out)
    };
    *first = first.min(c.seconds);
    *second = second.min(c.seconds - *first);
}

/// Lets a clip start at a place that is `by` seconds after its start (before it when negative),
/// with the sound that is there.
fn start_at(c: &mut AudioClip, at: Place, by: f64) {
    for t in &mut c.takes {
        t.from = (t.from + by).max(0.0);
    }
    c.seconds -= by;
    (c.order, c.tick) = (at.order, at.tick);
}

/// Moves the start of a clip to a place, as far as every take of it has sound and the clip lasts.
pub(super) fn trim_start(c: &mut AudioClip, line: &Line, (order, tick): (u16, u32)) -> Res<()> {
    let (start, end) = line.span(c).ok_or_else(not_played)?;
    let earliest = c.takes.iter().fold(f64::MAX, |m, t| m.min(t.from));
    let (least, most) = (start - earliest, end - SHORTEST);
    let wanted = line.0.seconds(order, tick);
    let at = if wanted < least - SAME {
        line.from(least)
    } else if wanted > most + SAME {
        line.before(most)
    } else {
        // (The end of the song is no place to start at: the last tick is.)
        let place = line.place(order, tick);
        place.or_else(|| line.before(wanted))
    };
    if let Some(at) = at.filter(|p| (least - SAME..=most + SAME).contains(&p.seconds)) {
        start_at(c, at, at.seconds - start);
        fit_fades(c, true);
    }
    Ok(())
}

/// Moves the end of a clip to a place, no farther than what is left of its take (`longest`).
pub(super) fn trim_end(
    c: &mut AudioClip,
    line: &Line,
    (order, tick): (u16, u32),
    longest: f64,
) -> Res<()> {
    let (start, _) = line.span(c).ok_or_else(not_played)?;
    let wanted = line.0.seconds(order, tick) - start;
    // (A clip with a shorter take among its takes may be longer than that take is.)
    c.seconds = wanted.max(SHORTEST).min(longest.max(c.seconds));
    fit_fades(c, false);
    Ok(())
}

fn not_played() -> String {
    "the clip starts where the song does not get to: move it first".to_owned()
}

/// Cuts a clip in two at a place in it: `c` is what is left of it, the other is returned. None,
/// and nothing changes, when the place is not in it.
pub(super) fn split(c: &mut AudioClip, line: &Line, at: Place) -> Option<AudioClip> {
    let (start, end) = line.span(c)?;
    if at.seconds < start + SHORTEST || at.seconds > end - SHORTEST {
        return None;
    }
    let mut right = c.clone();
    start_at(&mut right, at, at.seconds - start);
    right.fade_in = 0.0;
    fit_fades(&mut right, true);
    c.seconds = at.seconds - start;
    c.fade_out = 0.0;
    fit_fades(c, false);
    Some(right)
}

/// Puts `next` behind `c`, which it follows, as one clip: the takes both have.
pub(super) fn join(c: &mut AudioClip, line: &Line, next: &AudioClip) -> Res<()> {
    let near = |a: f64, b: f64| (a - b).abs() < SEAM_SECONDS;
    if next.track != c.track {
        return Err("the clips are on different tracks".to_owned());
    }
    let (Some((start, end)), Some((from, to))) = (line.span(c), line.span(next)) else {
        return Err(not_played());
    };
    if !near(end, from) {
        return Err("the clips do not follow each other without a gap".to_owned());
    }
    let goes_on =
        |a: &Take, b: &Take| a.recording == b.recording && near(a.from + (from - start), b.from);
    if !goes_on(c.playing(), next.playing()) {
        return Err("the clips do not play on in the same recording".to_owned());
    }
    if c.gain != next.gain || c.mute != next.mute {
        return Err("the clips are not equally loud".to_owned());
    }
    let heard = c.playing().clone();
    c.takes
        .retain(|t| *t == heard || next.takes.iter().any(|n| goes_on(t, n)));
    c.take = c.takes.iter().position(|t| *t == heard).unwrap_or(0);
    c.seconds = to - start;
    c.fade_out = next.fade_out;
    fit_fades(c, false);
    Ok(())
}

/// Trims, splits and takes away what lies on the same track under the clips `over` (ids), so
/// that nothing sounds twice.
pub(super) fn cut_under(audio: &mut SongAudio, line: &Line, over: &[u32], ids: &mut Counters) {
    let mut spans: HashMap<u8, Vec<(f64, f64)>> = HashMap::new();
    let over: std::collections::HashSet<u32> = over.iter().copied().collect();
    for c in audio.clips.iter().filter(|c| over.contains(&c.id)) {
        if let Some(span) = line.span(c) {
            spans.entry(c.track).or_default().push(span);
        }
    }
    let mut out = Vec::with_capacity(audio.clips.len());
    for c in std::mem::take(&mut audio.clips) {
        let spans = match spans.get(&c.track) {
            Some(spans) if !over.contains(&c.id) => spans,
            _ => {
                out.push(c);
                continue;
            }
        };
        let id = c.id;
        let first = out.len();
        out.push(c);
        for &span in spans {
            let mut i = first;
            while i < out.len() {
                let (left, right) = cut_out(&out[i], line, span);
                match (left, right) {
                    (Some(left), Some(right)) => {
                        out[i] = left;
                        out.insert(i + 1, right);
                        i += 2;
                    }
                    (Some(one), None) | (None, Some(one)) => {
                        out[i] = one;
                        i += 1;
                    }
                    (None, None) => {
                        out.remove(i);
                    }
                }
            }
        }
        // The first piece is the clip it was.
        for piece in out[first..].iter_mut().skip(1) {
            piece.id = ids.id();
        }
        debug_assert!(out
            .get(first)
            .is_none_or(|c| c.id == id || over.contains(&c.id)));
    }
    audio.clips = out;
}

/// What is left of a clip before and after a stretch of the song.
fn cut_out(
    c: &AudioClip,
    line: &Line,
    (from, to): (f64, f64),
) -> (Option<AudioClip>, Option<AudioClip>) {
    let whole = || (Some(c.clone()), None);
    let Some((start, end)) = line.span(c) else {
        return whole();
    };
    if end <= from + SAME || start >= to - SAME {
        return whole();
    }
    let left = (from - start >= SHORTEST).then(|| {
        let mut left = c.clone();
        left.seconds = from - start;
        left.fade_out = 0.0;
        fit_fades(&mut left, false);
        left
    });
    let after = line.from(to).filter(|p| end - p.seconds >= SHORTEST);
    let right = after.map(|at| {
        let mut right = c.clone();
        start_at(&mut right, at, at.seconds - start);
        right.fade_in = 0.0;
        fit_fades(&mut right, true);
        right
    });
    (left, right)
}
