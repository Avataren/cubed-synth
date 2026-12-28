//! A track of a score as the notes that sound: ties joined, grace notes given their time, swing
//! played, and hammer-ons and slides told to the notes they lead to.

use cubed_tracker::native::tab::{Bend, Play, Reach, Shake, SlideOut, BEND_PARTS, MAX_STRINGS};

use crate::frac::Frac;
use crate::gp::shape;
use crate::score::{Beat, Change, Feel, Grace, Kind, Lost, Note, Pair, Score};
use crate::stretch::TabNote;

/// What a track plays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    /// By tick, then pitch.
    pub notes: Vec<TabNote>,
    /// The whammy bar as `(tick, semitones)`: straight lines between, level after the last.
    pub whammy: Vec<(u32, f32)>,
    /// By tick.
    pub changes: Vec<(u32, Change)>,
    /// The bars with more in them than their metre has room for, from 0, each with the notes that
    /// were left out.
    pub overfull: Vec<(usize, usize)>,
    pub lost: Lost,
}

/// A note on its string that another may go on from.
#[derive(Clone, Copy)]
struct Last {
    /// Its place in the list.
    note: usize,
    leads: Reach,
    bar: usize,
}

/// The last note of each string of a voice; the first is for notes without one.
type Strings = [Option<Last>; MAX_STRINGS + 1];

impl Score {
    /// The notes of a track, each bar once and one after another from tick 0. `quarter`: the
    /// ticks of a quarter note.
    pub fn sound(&self, track: usize, quarter: u32) -> Sound {
        let Some(of) = self.tracks.get(track) else {
            return Sound::default();
        };
        let mut player = Player {
            out: Sound::default(),
            quarter: quarter.max(16),
            bar: 0,
            whammy: 0.0,
            drums: of.kind == Kind::Drums,
        };
        let starts = self.bar_ticks(player.quarter);
        let mut last: Vec<Strings> = Vec::new();
        for (bar, voices) in of.bars.iter().enumerate().take(self.bars.len()) {
            if last.len() < voices.len() {
                last.resize(voices.len(), [None; MAX_STRINGS + 1]);
            }
            player.bar = bar;
            let time = Time {
                start: starts[bar],
                end: starts[bar + 1],
                quarter: player.quarter,
                feel: self.bars[bar].feel,
            };
            for (voice, beats) in voices.iter().enumerate() {
                player.voice(beats, &time, &mut last[voice]);
            }
        }
        for open in last.iter().flat_map(|l| l[1..].iter().flatten()) {
            player.leads_nowhere(open);
        }
        for tick in player.out.settle(of.kind) {
            let bar = starts.partition_point(|s| *s <= tick).max(1) - 1;
            player.out.lost.add("notes struck twice at once", bar);
        }
        player.out
    }
}

struct Player {
    out: Sound,
    quarter: u32,
    bar: usize,
    /// Where the whammy bar was left, in semitones.
    whammy: f32,
    drums: bool,
}

struct Time {
    start: u32,
    end: u32,
    quarter: u32,
    feel: Feel,
}

impl Time {
    /// The tick of a place in the bar, as it is felt.
    fn tick(&self, at: Frac) -> u32 {
        let at = swung(self.feel, at);
        let ticks = (at * Frac::whole(self.quarter as i64)).round();
        self.start + ticks.clamp(0, 1 << 24) as u32
    }
}

/// Where a place lies when two short notes are not played alike.
fn swung(feel: Feel, at: Frac) -> Frac {
    let (pair, first) = match feel {
        Feel::Straight => return at,
        Feel::Triplet(pair) => (pair, Frac::new(2, 3)),
        Feel::Dotted(pair) => (pair, Frac::new(3, 4)),
        Feel::Scottish(pair) => (pair, Frac::new(1, 4)),
    };
    let long = match pair {
        Pair::Eighths => Frac::whole(1),
        Pair::Sixteenths => Frac::new(1, 2),
    };
    let pairs = at / long;
    let whole = Frac::whole(pairs.numerator().div_euclid(pairs.denominator()));
    let part = pairs - whole;
    let half = Frac::new(1, 2);
    // What lies in the middle moves; triplets and the like in between go along with it, but
    // for those of the whole pair, which are what they are.
    let three = (part * Frac::whole(3)).denominator() == 1;
    let part = match part {
        p if p.is_zero() || three => p,
        p if p <= half => p * first / half,
        p => first + (p - half) * (Frac::whole(1) - first) / half,
    };
    (whole + part) * long
}

impl Player {
    fn leave_out(&mut self, notes: usize) {
        match self.out.overfull.last_mut().filter(|o| o.0 == self.bar) {
            Some(bar) => bar.1 += notes,
            None if notes > 0 => self.out.overfull.push((self.bar, notes)),
            None => {}
        }
    }

    fn voice(&mut self, beats: &[Beat], time: &Time, last: &mut Strings) {
        let mut at = Frac::ZERO;
        // Grace notes that wait for the beat they lead to.
        let mut graces: Vec<&Beat> = Vec::new();
        for beat in beats {
            if beat.grace != Grace::None {
                graces.push(beat);
                continue;
            }
            let next = at + beat.value.length();
            let (mut on, end) = (time.tick(at), time.tick(next).min(time.end));
            at = next;
            let changes = beat.changes.iter().map(|c| (on.min(time.end), *c));
            self.out.changes.extend(changes);
            if on >= time.end {
                self.leave_out(beat.notes.len());
                graces.clear();
                continue;
            }
            on = self.graces(&graces, on, end, last);
            graces.clear();
            for note in &beat.notes {
                self.note(note, on, end, last);
            }
            self.whammy(&beat.whammy, on, end, beat.notes.is_empty());
        }
        if !graces.is_empty() {
            self.lose("grace notes before nothing");
        }
    }

    /// (Version 3 has one sign for all slides, those out of a note too.)
    fn leads_nowhere(&mut self, open: &Last) {
        if matches!(open.leads, Reach::Slide | Reach::Shift) {
            self.out.lost.add("a slide with no note after it", open.bar);
        }
    }

    fn lose(&mut self, what: &str) {
        self.out.lost.add(what, self.bar);
    }

    /// The whammy bar over a beat. It is let go where a beat says nothing of it.
    fn whammy(&mut self, points: &[(f32, f32)], on: u32, end: u32, rest: bool) {
        let out = &mut self.out.whammy;
        if points.is_empty() {
            if self.whammy != 0.0 && !rest {
                out.extend([(on, self.whammy), (on, 0.0)]);
                self.whammy = 0.0;
            }
            return;
        }
        out.push((on, self.whammy));
        for (part, cents) in points {
            if part.is_finite() && cents.is_finite() {
                self.whammy = (cents / 100.0).clamp(-24.0, 24.0);
                let tick = on + (part.clamp(0.0, 1.0) * (end - on) as f32).round() as u32;
                out.push((tick, self.whammy));
            }
        }
    }

    /// Plays grace notes before a beat, or on it; where the beat's own notes begin.
    fn graces(&mut self, graces: &[&Beat], on: u32, end: u32, last: &mut Strings) -> u32 {
        let Some(first) = graces.first() else {
            return on;
        };
        // Each as long as it is written, but no longer than a 32nd, so that they are heard as
        // what they are; and never more than half of the beat they take it from.
        let long = |b: &&Beat| {
            let ticks = b.value.length() * Frac::whole(self.quarter as i64);
            (ticks.round() as u32).clamp(self.quarter / 16, self.quarter / 8)
        };
        let before = first.grace == Grace::Before && on > 0;
        let mut lengths: Vec<u32> = graces.iter().map(long).collect();
        let all: u32 = lengths.iter().sum();
        let room = match before {
            true => on.min(self.quarter / 2),
            false => (end - on) / 2,
        };
        if all > room {
            for long in &mut lengths {
                *long = ((*long as u64 * room as u64 / all as u64) as u32).max(1);
            }
        }
        let all: u32 = lengths.iter().sum();
        let mut tick = if before { on.saturating_sub(all) } else { on };
        for (beat, long) in graces.iter().zip(lengths) {
            for note in &beat.notes {
                if before {
                    self.cut(note.play.string, tick, on);
                }
                let mut grace = *note;
                grace.play.grace = true;
                self.note(&grace, tick, tick + long, last);
            }
            tick += long;
        }
        if before {
            on
        } else {
            tick.min(end.saturating_sub(1)).max(on)
        }
    }

    /// The note on a string that sounds up to a beat ends where a grace note comes before it.
    fn cut(&mut self, string: u8, tick: u32, on: u32) {
        for note in self.out.notes.iter_mut().rev().take(64) {
            let here = string > 0 && note.play.string == string && !note.play.grace;
            if here && note.tick < tick && note.end() > tick && note.end() <= on {
                note.len = tick - note.tick;
            }
        }
    }

    fn note(&mut self, note: &Note, on: u32, end: u32, last: &mut Strings) {
        let string = (note.play.string as usize).min(MAX_STRINGS);
        let before = last[string].filter(|_| string > 0);
        // (One note goes on from another along a string only. Of a drum it means nothing.)
        if string == 0 && note.leads != Reach::Struck && !self.drums {
            self.lose("a slide or slur between notes without strings");
        }
        let notes = &mut self.out.notes;
        // (Notes without strings are tied by their pitch.)
        let tied = match before {
            Some(before) => Some(before.note),
            None => {
                let mut near = notes.iter().enumerate().rev().take(256);
                near.find(|(_, n)| n.pitch == note.pitch && n.end() == on)
                    .map(|(i, _)| i)
            }
        };
        if let Some(i) = tied.filter(|i| note.tie && notes[*i].tick < end) {
            tie(&mut notes[i], note, on, end);
            if let Some(last) = &mut last[string] {
                last.leads = note.leads;
            }
            return;
        }
        let mut play = note.play;
        if let Some(b) = before.filter(|b| b.leads != Reach::Struck) {
            // (Not over a rest that is longer than a hand waits.)
            let from = notes[b.note];
            if on > from.end() + self.quarter {
                self.leads_nowhere(&b);
            } else if from.pitch != note.pitch {
                play.reach = b.leads;
            }
        }
        last[string] = Some(Last {
            note: self.out.notes.len(),
            leads: note.leads,
            bar: self.bar,
        });
        self.out.notes.push(TabNote {
            tick: on,
            len: end.max(on + 1) - on,
            pitch: note.pitch,
            vel: note.vel.max(1),
            mute: false,
            play,
        });
    }
}

/// Makes a note longer by one that is tied to it.
fn tie(note: &mut TabNote, more: &Note, on: u32, end: u32) {
    let old = note.len;
    note.len = end - note.tick;
    // What each says of the pitch, over the whole length.
    if !note.play.bend.is_none() || !more.play.bend.is_none() {
        let long = note.len as f32;
        let mut points: Vec<(f32, f32)> = Vec::new();
        let mut add = |bend: &Bend, from: u32, len: u32| {
            points.extend(bend.points().iter().map(|p| {
                let at = from as f32 + p.at as f32 / BEND_PARTS as f32 * len as f32;
                (at / long, p.cents as f32)
            }));
        };
        add(&note.play.bend, 0, old);
        add(&more.play.bend, on.saturating_sub(note.tick), end - on);
        note.play.bend = shape::bend(&points);
    }
    if note.play.vibrato == Shake::None {
        note.play.vibrato = more.play.vibrato;
    }
    if more.play.slide_out != SlideOut::None {
        note.play.slide_out = more.play.slide_out;
    }
    note.play.ring |= more.play.ring;
}

impl Sound {
    /// Puts all in order, with one note at a time on a string and a key.
    /// Sorts all, and gives where notes were left out.
    fn settle(&mut self, kind: Kind) -> Vec<u32> {
        self.changes.sort_by_key(|c| c.0);
        self.whammy.sort_by_key(|w| w.0);
        if kind == Kind::Drums {
            // (A drum has no string to be played on.)
            for note in &mut self.notes {
                note.play = Play::default();
            }
        }
        self.notes.sort_by_key(|n| (n.tick, n.pitch, n.play.string));
        // Two voices may strike one string or key together: that is one stroke.
        let mut twice = Vec::new();
        self.notes.dedup_by(|b, a| {
            let same = (a.tick, a.pitch, a.play.string) == (b.tick, b.pitch, b.play.string);
            if same {
                a.len = a.len.max(b.len);
                twice.push(a.tick);
            }
            same
        });
        twice
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::score::{MasterBar, Track, Value};

    /// A bar of 4/4 for a guitar.
    fn score(feel: Feel, beats: Vec<Beat>) -> Score {
        Score {
            bars: vec![MasterBar {
                beats: 4,
                unit: 4,
                feel,
                ..MasterBar::default()
            }],
            tracks: vec![Track {
                tuning: vec![64, 59, 55, 50, 45, 40],
                bars: vec![vec![beats]],
                ..Track::default()
            }],
            ..Score::default()
        }
    }

    fn beat(part: u16, notes: &[(u8, u8)]) -> Beat {
        let tuning = [64, 59, 55, 50, 45, 40];
        let note = |(string, fret): &(u8, u8)| {
            let mut note = Note {
                fret: *fret,
                pitch: tuning[*string as usize - 1] + fret,
                vel: 95,
                ..Note::default()
            };
            note.play.string = *string;
            note
        };
        Beat {
            value: Value {
                part,
                ..Value::default()
            },
            notes: notes.iter().map(note).collect(),
            ..Beat::default()
        }
    }

    fn played(score: &Score) -> Vec<(u32, u32, u8)> {
        let notes = score.sound(0, 960).notes;
        notes.iter().map(|n| (n.tick, n.len, n.pitch)).collect()
    }

    #[test]
    fn swing_is_played() {
        let eighths = || vec![beat(8, &[(1, 0)]), beat(8, &[(1, 1)]), beat(4, &[(1, 3)])];
        let of = |feel| played(&score(feel, eighths()));
        assert_eq!(of(Feel::Straight)[1], (480, 480, 65));
        let swing = of(Feel::Triplet(Pair::Eighths));
        assert_eq!(swing, [(0, 640, 64), (640, 320, 65), (960, 960, 67)]);
        assert_eq!(of(Feel::Dotted(Pair::Eighths))[1], (720, 240, 65));
        assert_eq!(of(Feel::Scottish(Pair::Eighths))[1], (240, 720, 65));
        // Triplets are what they are.
        let mut three = beat(8, &[(1, 0)]);
        three.value.tuplet = (3, 2);
        let of = played(&score(Feel::Triplet(Pair::Eighths), vec![three; 3]));
        assert_eq!(of.iter().map(|n| n.0).collect::<Vec<_>>(), [0, 320, 640]);
    }

    #[test]
    fn a_tie_is_one_note_with_both_bends() {
        let mut one = beat(4, &[(2, 7)]);
        one.notes[0].play.bend = shape::bend(&[(0.0, 0.0), (0.5, 200.0)]);
        let mut two = one.clone();
        two.notes[0].tie = true;
        two.notes[0].play.bend = shape::bend(&[(0.0, 200.0), (1.0, 0.0)]);
        two.notes[0].leads = Reach::Slide;
        let s = score(Feel::Straight, vec![one, two, beat(4, &[(2, 9)])]);
        let notes = s.sound(0, 960).notes;
        assert_eq!((notes.len(), notes[0].len), (2, 1920));
        let bend = notes[0].play.bend;
        let at: Vec<f32> = [0.0, 0.25, 0.5, 0.75, 1.0].map(|p| bend.at(p)).to_vec();
        assert_eq!(at, [0.0, 2.0, 2.0, 1.0, 0.0]);
        assert_eq!(notes[1].play.reach, Reach::Slide);
    }

    #[test]
    fn what_leads_to_no_note_is_told() {
        let lost = |string: u8, leads: Reach, after: bool| {
            let mut one = beat(4, &[(2, 7)]);
            one.notes[0].play.string = string;
            one.notes[0].leads = leads;
            let mut two = beat(4, &[(2, 9)]);
            two.notes[0].play.string = string;
            let beats = if after { vec![one, two] } else { vec![one] };
            let sound = score(Feel::Straight, beats).sound(0, 960);
            let reach = sound.notes.last().unwrap().play.reach;
            (
                sound
                    .lost
                    .0
                    .iter()
                    .map(|l| l.0.to_owned())
                    .collect::<Vec<_>>(),
                reach,
            )
        };
        assert_eq!(lost(2, Reach::Slide, true), (vec![], Reach::Slide));
        let nowhere = "a slide with no note after it".to_owned();
        assert_eq!(lost(2, Reach::Slide, false), (vec![nowhere], Reach::Struck));
        let bare = "a slide or slur between notes without strings".to_owned();
        assert_eq!(
            lost(0, Reach::Slide, true),
            (vec![bare.clone()], Reach::Struck)
        );
        assert_eq!(lost(0, Reach::Hammer, false), (vec![bare], Reach::Struck));
    }

    #[test]
    fn grace_notes_take_their_time_from_where_they_should() {
        let mut grace = beat(16, &[(2, 5)]);
        grace.grace = Grace::Before;
        grace.notes[0].leads = Reach::Hammer;
        let beats = |grace: &Beat| {
            vec![
                beat(4, &[(2, 3), (3, 0)]),
                grace.clone(),
                beat(4, &[(2, 7)]),
            ]
        };
        let s = score(Feel::Straight, beats(&grace));
        assert_eq!(
            played(&s),
            [(0, 960, 55), (0, 840, 62), (840, 120, 64), (960, 960, 66)]
        );
        let notes = s.sound(0, 960).notes;
        assert!(notes[2].play.grace);
        assert_eq!(notes[3].play.reach, Reach::Hammer);
        grace.grace = Grace::OnBeat;
        let s = score(Feel::Straight, beats(&grace));
        assert_eq!(played(&s)[2..], [(960, 120, 64), (1080, 840, 66)]);
        // Twenty of them have no more room than half a beat.
        let mut many = vec![beat(4, &[(1, 0)])];
        grace.grace = Grace::Before;
        many.extend(vec![grace; 20]);
        many.push(beat(4, &[(1, 1)]));
        let first = played(&score(Feel::Straight, many))[1];
        assert_eq!((first.0, first.1), (480, 24));
    }

    #[test]
    fn a_bar_that_is_too_full_does_not_run_into_the_next() {
        let s = score(Feel::Straight, vec![beat(2, &[(1, 0)]); 3]);
        let sound = s.sound(0, 960);
        assert_eq!(sound.notes.len(), 2);
        assert_eq!((sound.overfull, sound.lost.0.len()), (vec![(0, 1)], 0));
        // The last one ends with it.
        let s = score(Feel::Straight, vec![beat(4, &[(1, 0)]), beat(1, &[(1, 0)])]);
        assert_eq!(played(&s)[1], (960, 2880, 64));
    }

    #[test]
    fn the_whammy_bar_is_let_go_at_the_next_beat() {
        let mut dive = beat(4, &[(1, 0)]);
        dive.whammy = vec![(0.0, 0.0), (1.0, -400.0)];
        let s = score(Feel::Straight, vec![dive, beat(4, &[(1, 0)])]);
        let whammy = s.sound(0, 960).whammy;
        assert_eq!(
            whammy,
            [(0, 0.0), (0, 0.0), (960, -4.0), (960, -4.0), (960, 0.0)]
        );
    }
}
