//! How a note is played on a string, and what a track's guitar is: what a tab shows and a piano
//! roll does not.
//!
//! A tab is a view of the notes a clip has. A note keeps its time, length, **sounding** pitch and
//! velocity, and carries a [`Play`] beside them: the string it is on, how it is reached, how it is
//! bent, damped and let go. The fret is not kept: it is the pitch less the open string's (and the
//! capo's), so a note that is moved in the piano roll is right in the tab. Everything of a `Play`
//! may be left out, and a note without one is played as ever.
//!
//! In the file, so that a program that does not know tabs still plays the notes:
//!
//! ```jsonc
//! // a clip, after "notes": [tick, pitch, how]; the nth of a tick and pitch is the nth such note
//! "play": [[0,64,{"string":1,"bend":[[0,0],[0.5,2]],"vibrato":"slight"}],
//!          [240,67,{"string":1,"reach":"hammer"}]]
//! // "data", after "audio": the tracks that have a fretboard, the thinnest string first
//! "tab": {"tracks":[{"track":3,"tuning":[64,59,55,50,45,40],"capo":2,"frets":24}]}
//! ```
//!
//! Only what differs from nothing is written (a `{}` in `play` only counts, before a second note
//! of its tick and pitch). `play` never costs the clip: what cannot be read of one note is left
//! out, with a word about it from `validate()`, and the rest is read. `tab` is read whole or kept
//! as text, as the other keys of the song are.

use std::fmt::Write as _;

use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::clip::{read, Bounded, Item, Num};
use super::program::MAX_TRACKS;

/// The most strings of a fretboard.
pub const MAX_STRINGS: usize = 12;
/// The highest fret.
pub const MAX_FRET: u8 = 36;
/// The most points of a bend.
pub const MAX_BEND_POINTS: usize = 8;
/// How far a note is bent, semitones up or down.
pub const MAX_NOTE_BEND: f32 = 12.0;
/// The parts a note's length is counted in by a [`BendPoint`].
pub const BEND_PARTS: u8 = 240;
/// The most ticks a note sounds after its place.
pub const MAX_LATE: u16 = 240;

/// Declares a choice with its names in the file; the first is nothing and is not written.
macro_rules! choice {
    ($(#[$meta:meta])* $name:ident { $(#[$none:meta])* $first:ident, $($(#[$doc:meta])* $item:ident = $text:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name { $(#[$none])* #[default] $first, $($(#[$doc])* $item,)+ }

        impl $name {
            /// Everything it can be but nothing, with its name.
            pub const ALL: &'static [($name, &'static str)] = &[$(($name::$item, $text)),+];

            /// Its name; none for nothing.
            pub fn name(self) -> Option<&'static str> {
                $name::ALL.iter().find(|x| x.0 == self).map(|x| x.1)
            }

            pub fn from_name(name: &str) -> Option<$name> {
                $name::ALL.iter().find(|x| x.1 == name).map(|x| x.0)
            }
        }
    };
}

choice! {
    /// How a note is reached from the one before it on its string.
    Reach {
        /// It is struck.
        Struck,
        /// A finger comes down on the ringing string or leaves it (hammer-on, pull-off: which of
        /// the two is a matter of the pitches): no new stroke.
        Hammer = "hammer",
        /// The finger slides there on the ringing string (a legato slide): no new stroke.
        Slide = "slide",
        /// The finger slides there and the string is struck as it arrives (a shift slide).
        Shift = "shift",
    }
}
choice! {
    /// A slide from nowhere, into the note.
    SlideIn { None, Below = "below", Above = "above", }
}
choice! {
    /// A slide to nowhere, out of the note.
    SlideOut { None, Down = "down", Up = "up", }
}
choice! {
    /// What lies on the string.
    Damp {
        Open,
        /// The palm, by the bridge.
        Palm = "palm",
        /// The left hand's fingers: a click with hardly a pitch (an `x` in a tab).
        Dead = "dead",
    }
}
choice! {
    /// A note as an overtone of its string.
    Harmonic {
        None,
        /// A finger touches the open string over a fret.
        Natural = "natural",
        /// A stopped string is touched so many frets higher by the hand that plucks (artificial).
        Artificial = "artificial",
        /// The thumb touches the string as the plectrum leaves it.
        Pinch = "pinch",
        /// A stopped string is tapped so many frets higher.
        Tapped = "tapped",
    }
}
choice! {
    /// What sets the string going.
    Strike { Pluck, Tap = "tap", Slap = "slap", Pop = "pop", }
}
choice! {
    /// Which way the plectrum goes. Only drawn.
    Stroke { None, Down = "down", Up = "up", }
}
choice! {
    /// The finger shakes the string.
    Shake { None, Slight = "slight", Wide = "wide", }
}
choice! {
    /// How hard it is played, as written. Only drawn: the velocity is what is heard.
    Mark { None, Ghost = "ghost", Accent = "accent", Heavy = "heavy", }
}
choice! {
    /// The bends that have a name, each of one height: [`Bend::usual`] draws them.
    BendKind {
        None,
        Bend = "bend",
        /// Up, and down again.
        Release = "release",
        /// Bent before it is struck.
        Prebend = "prebend",
        PrebendRelease = "prebend-release",
        /// The other way and back, as with the whammy bar.
        Dip = "dip",
    }
}

/// A place of a note's bend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BendPoint {
    /// Where in the note's length, 0-[`BEND_PARTS`].
    pub at: u8,
    /// How far the pitch is from the note's own, in cents.
    pub cents: i16,
}

/// How a note's pitch moves while it sounds: straight lines between up to eight points, level
/// before the first and after the last. A first point that is not 0 is a string bent before it is
/// struck.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Bend {
    points: [BendPoint; MAX_BEND_POINTS],
    count: u8,
}

impl Bend {
    /// None if there are more than eight points, they are not in order, or go too far.
    pub fn new(points: &[BendPoint]) -> Option<Bend> {
        let far = (MAX_NOTE_BEND * 100.0) as i16;
        let fits = |p: &BendPoint| p.at <= BEND_PARTS && (-far..=far).contains(&p.cents);
        if points.len() > MAX_BEND_POINTS
            || !points.iter().all(fits)
            || !points.windows(2).all(|p| p[0].at <= p[1].at)
        {
            return None;
        }
        let mut bend = Bend::default();
        // (A bend that stays at the note's pitch is none.)
        if points.iter().any(|p| p.cents != 0) {
            bend.points[..points.len()].copy_from_slice(points);
            bend.count = points.len() as u8;
        }
        Some(bend)
    }

    /// The usual bend of a kind, so many cents high, on a note of so many ticks. It rises within
    /// 300 ticks, as a hand does, but takes no less than a tenth of the note and no more than half
    /// of it.
    pub fn usual(kind: BendKind, cents: i16, len: u32) -> Bend {
        let rise = (300.0 / len.max(1) as f64).clamp(0.1, 0.5);
        let points: &[(f64, i16)] = match kind {
            BendKind::None => &[],
            BendKind::Bend => &[(0.0, 0), (rise, cents), (1.0, cents)],
            BendKind::Release => {
                let r = rise.min(0.35);
                &[(0.0, 0), (r, cents), ((1.0 - r).max(0.65), cents), (1.0, 0)]
            }
            BendKind::Prebend => &[(0.0, cents), (1.0, cents)],
            BendKind::PrebendRelease => {
                let at = rise.min(0.4);
                &[(0.0, cents), (at, cents), (2.0 * at, 0), (1.0, 0)]
            }
            BendKind::Dip => {
                let r = rise.min(0.3);
                let down = cents.saturating_neg();
                &[(0.0, 0), (r, down), (2.0 * r, 0), (1.0, 0)]
            }
        };
        let far = (MAX_NOTE_BEND * 100.0) as i16;
        let points: Vec<BendPoint> = points
            .iter()
            .map(|&(at, cents)| BendPoint {
                at: (at * BEND_PARTS as f64).round() as u8,
                cents: cents.clamp(-far, far),
            })
            .collect();
        Bend::new(&points).unwrap_or_default()
    }

    /// Which of the usual bends of a note of so many ticks it is, and how high.
    pub fn named(&self, len: u32) -> Option<(BendKind, i16)> {
        let top = self.points().iter().max_by_key(|p| p.cents.abs())?.cents;
        BendKind::ALL.iter().find_map(|&(kind, _)| {
            let top = if kind == BendKind::Dip { -top } else { top };
            (Bend::usual(kind, top, len) == *self).then_some((kind, top))
        })
    }

    pub fn points(&self) -> &[BendPoint] {
        &self.points[..self.count as usize]
    }

    pub fn is_none(&self) -> bool {
        self.count == 0
    }

    /// The bends of the two notes that a cut at a part of the length makes of one (0-1, neither):
    /// the pitch goes on where it was, so the second may start bent.
    pub fn cut(&self, part: f32) -> (Bend, Bend) {
        let points = self.points();
        let cut = (part * BEND_PARTS as f32).clamp(0.5, BEND_PARTS as f32 - 0.5);
        let next = points.partition_point(|p| p.at as f32 <= cut);
        let here = |before: bool| {
            // (On a jump the first ends below it and the second starts above it.)
            let on = points.partition_point(|p| (p.at as f32) < cut);
            let cents = match points.get(on).filter(|p| p.at as f32 == cut) {
                Some(p) if before => p.cents,
                _ => (self.at(cut / BEND_PARTS as f32) * 100.0).round() as i16,
            };
            (cut, cents)
        };
        let as_is = |p: &BendPoint| (p.at as f32, p.cents);
        let end = points.partition_point(|p| (p.at as f32) < cut);
        let first = points[..end].iter().map(as_is).chain([here(true)]);
        let second = [here(false)]
            .into_iter()
            .chain(points[next..].iter().map(as_is));
        (
            Bend::through(first.map(|(at, c)| (at / cut, c))),
            Bend::through(second.map(|(at, c)| ((at - cut) / (BEND_PARTS as f32 - cut), c))),
        )
    }

    /// The bend through places (a part 0-1, cents) in order. Those that lie on the line between
    /// their neighbours are left out, and where there are still too many, those next to it.
    pub fn through(places: impl IntoIterator<Item = (f32, i16)>) -> Bend {
        let far = (MAX_NOTE_BEND * 100.0) as i16;
        let mut points: Vec<BendPoint> = Vec::new();
        for (at, cents) in places {
            let at = (at.clamp(0.0, 1.0) * BEND_PARTS as f32).round() as u8;
            points.push(BendPoint {
                at: at.max(points.last().map_or(0, |p| p.at)),
                cents: cents.clamp(-far, far),
            });
        }
        // How far the line leads past a point if it is left out.
        let off = |points: &[BendPoint], i: usize| -> f32 {
            let p = points[i];
            let line = match (i.checked_sub(1).map(|i| points[i]), points.get(i + 1)) {
                (None, None) => return f32::MAX,
                (None, Some(b)) => b.cents as f32,
                (Some(a), None) => a.cents as f32,
                (Some(a), Some(b)) if a.at == b.at => {
                    // (Only the middle of a jump.)
                    return 0.0;
                }
                (Some(a), Some(b)) => {
                    let along = (p.at - a.at) as f32 / (b.at - a.at) as f32;
                    a.cents as f32 + (b.cents - a.cents) as f32 * along
                }
            };
            (p.cents as f32 - line).abs()
        };
        while points.len() > 1 {
            let least = (0..points.len())
                .map(|i| (off(&points, i), i))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            match least {
                Some((off, i)) if off < 0.75 || points.len() > MAX_BEND_POINTS => {
                    points.remove(i);
                }
                _ => break,
            }
        }
        Bend::new(&points).unwrap_or_default()
    }

    /// Semitones from the note's pitch at a part of its length, 0-1 (after it as at its end).
    pub fn at(&self, part: f32) -> f32 {
        let points = self.points();
        let part = part.clamp(0.0, 1.0) * BEND_PARTS as f32;
        let next = points.partition_point(|p| p.at as f32 <= part);
        let cents = match (next.checked_sub(1).map(|i| points[i]), points.get(next)) {
            (None, None) => 0.0,
            (Some(p), None) => p.cents as f32,
            (None, Some(p)) => p.cents as f32,
            (Some(a), Some(b)) => {
                let along = (part - a.at as f32) / (b.at - a.at) as f32;
                a.cents as f32 + (b.cents - a.cents) as f32 * along
            }
        };
        cents / 100.0
    }
}

/// How a note is played. The default is a note that says nothing of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Play {
    /// The string, 1 the thinnest (the top line of a tab); 0: none is given. A string sounds one
    /// note at a time.
    pub string: u8,
    pub reach: Reach,
    pub slide_in: SlideIn,
    pub slide_out: SlideOut,
    pub bend: Bend,
    pub vibrato: Shake,
    pub damp: Damp,
    pub harmonic: Harmonic,
    /// Which overtone of the stopped (or open) string the note's pitch is, 2-16; 0 with none.
    pub partial: u8,
    /// The fret over which a natural harmonic is touched, where several give the same overtone
    /// (19 and 7); 0: over the lowest of them. It changes nothing of the sound.
    pub over: u8,
    pub strike: Strike,
    pub stroke: Stroke,
    pub mark: Mark,
    /// It sounds until its string is played again, whatever its length says, for two bars at most.
    pub ring: bool,
    /// It is written with its whole length and sounds for half of it.
    pub staccato: bool,
    /// A short note before the beat. Only drawn (small).
    pub grace: bool,
    /// Ticks it sounds after its place: the strings of a chord that is strummed.
    pub late: u16,
    /// Struck again every so many ticks (tremolo picking); 0: once.
    pub tremolo: u16,
    /// A trill with the note so many semitones from it, -12 to 12; 0: none.
    pub trill: i8,
    /// The ticks of each note of the trill.
    pub trill_ticks: u16,
}

/// Semitones from a string to its `partial`th overtone, as the nearest key: 2 is the octave.
pub fn overtone(partial: u8) -> u8 {
    (12.0 * (partial.max(1) as f64).log2()).round() as u8
}

/// The frets over which an open string's `partial`th overtone is found, the lowest first: where a
/// wave of it rests, and none of a lower one does.
fn places_of(partial: u8) -> impl Iterator<Item = u8> {
    let divides =
        move |rest: u8| (2..=rest).any(|d| rest.is_multiple_of(d) && partial.is_multiple_of(d));
    (1..partial)
        .filter(move |rest| !divides(*rest))
        .map(move |rest| {
            let left = 1.0 - rest as f64 / partial as f64;
            (-12.0 * left.log2()).round() as u8
        })
        .filter(|fret| (1..=MAX_FRET).contains(fret))
}

/// The overtone (2-8) that a finger over a fret of an open string leaves sounding: the lowest,
/// which is the loudest. Over some frets there is none.
pub fn overtone_at(fret: u8) -> Option<u8> {
    (2..=8).find(|partial| places_of(*partial).any(|f| f == fret))
}

impl Play {
    pub fn is_plain(&self) -> bool {
        *self == Play::default()
    }

    /// Makes it the natural harmonic over a fret; false, and nothing changes, if there is none.
    pub fn touch(&mut self, fret: u8) -> bool {
        let Some(partial) = overtone_at(fret) else {
            return false;
        };
        (self.harmonic, self.partial, self.over) = (Harmonic::Natural, partial, fret);
        self.settle();
        true
    }

    /// The fret over which a natural harmonic is touched, from the open string; none for any other
    /// note.
    pub fn touched(&self) -> Option<u8> {
        match self.over {
            _ if self.harmonic != Harmonic::Natural => None,
            0 => places_of(self.partial).next(),
            over => Some(over),
        }
    }

    /// Whether `over` is a place of the harmonic there is.
    pub fn has_place(&self) -> bool {
        self.harmonic == Harmonic::Natural && places_of(self.partial).any(|f| f == self.over)
    }

    /// Takes `over` away where it says nothing: the usual place, and one that is none.
    pub(crate) fn settle(&mut self) {
        if !self.has_place() || places_of(self.partial).next() == Some(self.over) {
            self.over = 0;
        }
    }

    /// What the string below a harmonic sounds, for a note of `pitch`; any other note's own
    /// pitch. None below the MIDI keys.
    pub fn stopped(&self, pitch: u8) -> Option<u8> {
        match self.harmonic {
            Harmonic::None => Some(pitch),
            _ => pitch.checked_sub(overtone(self.partial)),
        }
    }

    /// Whether every number is within its limits (a [`Bend`] always is): what an object can say.
    #[cfg(feature = "native-edit")]
    pub(crate) fn is_right(&self) -> bool {
        let every = |n: u16| n == 0 || (20..=960).contains(&n);
        self.string as usize <= MAX_STRINGS
            && match self.harmonic {
                Harmonic::None => self.partial == 0,
                _ => (2..=16).contains(&self.partial),
            }
            && (self.over == 0 || self.has_place())
            && self.late <= MAX_LATE
            && every(self.tremolo)
            && every(self.trill_ticks)
            && (self.trill == 0) == (self.trill_ticks == 0)
            && (-12..=12).contains(&self.trill)
    }

    /// `{}` for a plain one.
    pub fn to_json(&self) -> Value {
        let mut v = Map::new();
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                v.insert(key.to_owned(), value);
            }
        };
        let some = |n: i64| (n != 0).then(|| json!(n));
        let on = |yes: bool| yes.then_some(Value::Bool(true));
        put("string", some(self.string as i64));
        put("reach", self.reach.name().map(Value::from));
        put("slideIn", self.slide_in.name().map(Value::from));
        put("slideOut", self.slide_out.name().map(Value::from));
        let place = |p: &BendPoint| {
            let at = (p.at as f64 / BEND_PARTS as f64 * 1e4).round() / 1e4;
            json!([at, p.cents as f64 / 100.0])
        };
        let bend: Vec<Value> = self.bend.points().iter().map(place).collect();
        put("bend", (!bend.is_empty()).then_some(Value::Array(bend)));
        put("vibrato", self.vibrato.name().map(Value::from));
        put("damp", self.damp.name().map(Value::from));
        put("harmonic", self.harmonic.name().map(Value::from));
        put("partial", some(self.partial as i64));
        let mut settled = *self;
        settled.settle();
        put("over", some(settled.over as i64));
        put("strike", self.strike.name().map(Value::from));
        put("stroke", self.stroke.name().map(Value::from));
        put("mark", self.mark.name().map(Value::from));
        put("ring", on(self.ring));
        put("staccato", on(self.staccato));
        put("grace", on(self.grace));
        put("late", some(self.late as i64));
        put("tremolo", some(self.tremolo as i64));
        let trill = json!([self.trill, self.trill_ticks]);
        put("trill", (self.trill != 0).then_some(trill));
        Value::Object(v)
    }

    /// Changes what an object names: a `null` (or `false`) takes it away. An edit and a file are
    /// read by this. (A script's whole numbers may be floats, and its empty table a list.)
    pub fn change(&mut self, with: &Value) -> Result<(), String> {
        let with = match with {
            Value::Object(with) => with,
            Value::Array(list) if list.is_empty() => return Ok(()),
            _ => return Err("how a note is played is an object".to_owned()),
        };
        // (Nothing is changed by an object with a mistake in it.)
        let mut next = *self;
        for (key, value) in with {
            next.set(key, value).map_err(|e| format!("'{key}' {e}"))?;
        }
        if next.harmonic == Harmonic::None {
            next.partial = 0;
        } else if next.partial == 0 {
            // (Where it is touched says which it is.)
            next.partial = overtone_at(next.over).unwrap_or(2);
        }
        // What `over` was goes with the harmonic it belonged to; one that is named must be right.
        let named = with.get("over").is_some() && next.over != 0;
        if named && !next.has_place() {
            if next.harmonic != Harmonic::Natural {
                return Err("'over' is only for a natural harmonic".to_owned());
            }
            let places: Vec<String> = places_of(next.partial).map(|f| f.to_string()).collect();
            return Err(format!(
                "'over' {} is no place of overtone {}, which is over fret {}",
                next.over,
                next.partial,
                places.join(", ")
            ));
        }
        next.settle();
        if next.trill == 0 {
            next.trill_ticks = 0;
        }
        *self = next;
        Ok(())
    }

    pub fn from_json(value: &Value) -> Result<Play, String> {
        let mut play = Play::default();
        play.change(value)?;
        Ok(play)
    }

    /// The same, but what cannot be read of it is left out: what is right, and what was wrong.
    pub(crate) fn from_what_is_right(value: &Value) -> (Play, Option<String>) {
        let wrong = match Play::from_json(value) {
            Ok(play) => return (play, None),
            Err(wrong) => wrong,
        };
        let mut right = value.clone();
        if let Value::Object(map) = &mut right {
            map.retain(|key, v| Play::default().set(key, v).is_ok());
        }
        if Play::from_json(&right).is_err() {
            // (Each key is right, but the place is not one of this harmonic.)
            right.as_object_mut().map(|map| map.remove("over"));
        }
        (Play::from_json(&right).unwrap_or_default(), Some(wrong))
    }

    fn set(&mut self, key: &str, v: &Value) -> Result<(), String> {
        let v = if *v == Value::Bool(false) {
            &Value::Null
        } else {
            v
        };
        macro_rules! named {
            ($kind:ident) => {
                match v {
                    Value::Null => $kind::default(),
                    _ => v.as_str().and_then($kind::from_name).ok_or_else(|| {
                        let names: Vec<&str> = $kind::ALL.iter().map(|x| x.1).collect();
                        format!("is one of {}", names.join(", "))
                    })?,
                }
            };
        }
        let whole = |least: i64, most: i64| match v {
            Value::Null => Ok(0),
            _ => whole_number(v)
                .filter(|n| *n == 0 || (least..=most).contains(n))
                .ok_or_else(|| format!("is a whole number, {least} to {most}")),
        };
        let yes = || match v {
            Value::Null => Ok(false),
            _ => match whole_number(v) {
                Some(n @ 0..=1) => Ok(n == 1),
                _ => v.as_bool().ok_or("is true or false"),
            },
        };
        match key {
            "string" => self.string = whole(1, MAX_STRINGS as i64)? as u8,
            "reach" => self.reach = named!(Reach),
            "slideIn" => self.slide_in = named!(SlideIn),
            "slideOut" => self.slide_out = named!(SlideOut),
            "bend" => self.bend = read_bend(v)?,
            "vibrato" => self.vibrato = named!(Shake),
            "damp" => self.damp = named!(Damp),
            "harmonic" => self.harmonic = named!(Harmonic),
            "partial" => self.partial = whole(2, 16)? as u8,
            "over" => self.over = whole(1, MAX_FRET as i64)? as u8,
            "strike" => self.strike = named!(Strike),
            "stroke" => self.stroke = named!(Stroke),
            "mark" => self.mark = named!(Mark),
            "ring" => self.ring = yes()?,
            "staccato" => self.staccato = yes()?,
            "grace" => self.grace = yes()?,
            "late" => self.late = whole(1, MAX_LATE as i64)? as u16,
            "tremolo" => self.tremolo = whole(20, 960)? as u16,
            "trill" => (self.trill, self.trill_ticks) = read_trill(v)?,
            _ => return Err("is nothing a note is played with".to_owned()),
        }
        Ok(())
    }
}

fn whole_number(v: &Value) -> Option<i64> {
    let x = v.as_f64()?;
    (x.fract() == 0.0 && x.abs() < 1e9).then_some(x as i64)
}

fn read_bend(v: &Value) -> Result<Bend, String> {
    if v.is_null() || v.as_object().is_some_and(Map::is_empty) {
        return Ok(Bend::default());
    }
    let wrong =
        "is a list of up to 8 points [where in the note 0-1, semitones -12 to 12], in order";
    let point = |p: &Value| {
        let [at, semitones] = p.as_array()?.as_slice() else {
            return None;
        };
        let at = at.as_f64().filter(|x| (0.0..=1.0).contains(x))?;
        let far = MAX_NOTE_BEND as f64;
        let semitones = semitones.as_f64().filter(|x| (-far..=far).contains(x))?;
        Some(BendPoint {
            at: (at * BEND_PARTS as f64).round() as u8,
            cents: (semitones * 100.0).round() as i16,
        })
    };
    let points: Option<Vec<BendPoint>> = match v.as_array() {
        Some(list) if list.len() <= MAX_BEND_POINTS => list.iter().map(point).collect(),
        _ => None,
    };
    points
        .and_then(|points| Bend::new(&points))
        .ok_or_else(|| wrong.to_owned())
}

fn read_trill(v: &Value) -> Result<(i8, u16), String> {
    if v.is_null() {
        return Ok((0, 0));
    }
    let list = v.as_array().map(Vec::as_slice);
    let Some([Some(to), Some(ticks)]) = list.and_then(|l| {
        let [to, ticks] = l else { return None };
        Some([whole_number(to), whole_number(ticks)])
    }) else {
        return Err("is [semitones, ticks of each note]".to_owned());
    };
    if !(-12..=12).contains(&to) || to == 0 || !(20..=960).contains(&ticks) {
        return Err("goes 1 to 12 semitones up or down, every 20 to 960 ticks".to_owned());
    }
    Ok((to as i8, ticks as u16))
}

/// What a track's notes are fingered on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fretboard {
    /// The MIDI keys of the open strings, the thinnest first, without the capo.
    pub tuning: Vec<u8>,
    /// The fret it sits on, 0-24. A tab counts its frets from there.
    pub capo: u8,
    /// How many there are, 1-[`MAX_FRET`].
    pub frets: u8,
}

impl Default for Fretboard {
    /// A guitar as it is mostly tuned.
    fn default() -> Fretboard {
        Fretboard {
            tuning: vec![64, 59, 55, 50, 45, 40],
            capo: 0,
            frets: 24,
        }
    }
}

impl Fretboard {
    pub fn new(tuning: Vec<u8>, capo: u8, frets: u8) -> Result<Fretboard, String> {
        if tuning.is_empty() || tuning.len() > MAX_STRINGS {
            return Err(format!("a fretboard has 1 to {MAX_STRINGS} strings"));
        }
        if tuning.iter().any(|key| *key > 115) {
            return Err("a string is tuned to a MIDI key from 0 to 115".to_owned());
        }
        if !(1..=MAX_FRET).contains(&frets) || capo > 24 || capo >= frets {
            return Err(format!(
                "there are 1 to {MAX_FRET} frets, and the capo is on one of them, 0 to 24"
            ));
        }
        Ok(Fretboard {
            tuning,
            capo,
            frets,
        })
    }

    pub fn strings(&self) -> u8 {
        self.tuning.len() as u8
    }

    /// What a string (1 the thinnest) sounds as it is, over the capo.
    pub fn open(&self, string: u8) -> Option<u8> {
        let key = self.tuning.get((string as usize).checked_sub(1)?)?;
        Some(key + self.capo)
    }

    /// The pitch of a fret of a string, counted from the capo.
    pub fn pitch(&self, string: u8, fret: u8) -> Option<u8> {
        let pitch = self.open(string)?.checked_add(fret)?;
        (fret + self.capo <= self.frets && pitch < 128).then_some(pitch)
    }

    /// The fret that the left hand holds a note's string at, 0 for an open one (of a harmonic that
    /// of the string below it), if there is one: a note without a string has none.
    pub fn held(&self, pitch: u8, play: &Play) -> Option<u8> {
        self.fret(play.string, play.stopped(pitch)?)
    }

    /// The fret a tab writes for a note: the one it is [`held`](Self::held) at, and of a natural
    /// harmonic of an open string the one it is touched over.
    pub fn stopped(&self, pitch: u8, play: &Play) -> Option<u8> {
        match self.held(pitch, play)? {
            0 => Some(play.touched().unwrap_or(0)),
            fret => Some(fret),
        }
    }

    /// The fret a pitch has on a string, if it has one there.
    pub fn fret(&self, string: u8, pitch: u8) -> Option<u8> {
        let fret = pitch.checked_sub(self.open(string)?)?;
        (fret + self.capo <= self.frets).then_some(fret)
    }
}

/// The fretboard of a track of the song, in all its patterns.
#[derive(Clone, Debug)]
pub struct TabTrack {
    pub track: u8,
    pub board: Fretboard,
    /// Which content this is, as of a clip: equal `rev`, equal fretboard (0 only before the song
    /// has numbered it).
    pub rev: u64,
}

/// Equal without the `rev`.
impl PartialEq for TabTrack {
    fn eq(&self, o: &TabTrack) -> bool {
        self.track == o.track && self.board == o.board
    }
}

/// `data.tab`: which tracks have a fretboard, and which.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SongTab {
    /// By track, one a track.
    pub tracks: Vec<TabTrack>,
}

impl SongTab {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    pub fn track(&self, track: usize) -> Option<&TabTrack> {
        self.tracks.iter().find(|t| t.track as usize == track)
    }

    /// One line a track, as JSON.
    pub(crate) fn lines(&self) -> impl Iterator<Item = String> + '_ {
        self.tracks.iter().map(|t| {
            let mut line = format!(
                r#"{{"track":{},"tuning":{}"#,
                t.track,
                json!(t.board.tuning)
            );
            if t.board.capo != 0 {
                let _ = write!(line, r#","capo":{}"#, t.board.capo);
            }
            let _ = write!(line, r#","frets":{}}}"#, t.board.frets);
            line
        })
    }
}

/// The song's fretboards from their JSON text.
pub(crate) fn read_tab(text: &str) -> Result<SongTab, String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct TabIn {
        #[serde(default = "none")]
        tracks: Bounded<TrackIn>,
    }
    fn none() -> Bounded<TrackIn> {
        Bounded(Vec::new())
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct TrackIn {
        track: Num,
        tuning: Bounded<KeyIn>,
        capo: Option<Num>,
        frets: Option<Num>,
    }
    impl Item<'_> for TrackIn {
        const MAX: usize = MAX_TRACKS;
        const WHAT: &'static str = "track";
    }
    #[derive(Deserialize)]
    #[serde(transparent)]
    struct KeyIn(Num);
    impl Item<'_> for KeyIn {
        const MAX: usize = MAX_STRINGS;
        const WHAT: &'static str = "string";
    }
    if !text.starts_with('{') {
        return Err("it is no object".to_owned());
    }
    let mut tab = SongTab::default();
    for t in read::<TabIn>(text)?.tracks.0 {
        let track = t.track.whole("track", 0, MAX_TRACKS as u32 - 1)? as u8;
        if tab.track(track as usize).is_some() {
            return Err(format!("track {track} is there twice"));
        }
        let of = |n: Option<Num>, what, usual: u8| match n {
            Some(n) => Ok(n.whole(what, 0, 127)? as u8),
            None => Ok::<u8, String>(usual),
        };
        let usual = Fretboard::default();
        let keys = t.tuning.0.iter().map(|k| k.0.whole("tuning", 0, 127));
        let tuning: Result<Vec<u8>, String> = keys.map(|k| Ok(k? as u8)).collect();
        let board = Fretboard::new(
            tuning?,
            of(t.capo, "capo", usual.capo)?,
            of(t.frets, "frets", usual.frets)?,
        );
        let board = board.map_err(|e| format!("track {track}: {e}"))?;
        tab.tracks.push(TabTrack {
            track,
            board,
            rev: 0,
        });
    }
    tab.tracks.sort_by_key(|t| t.track);
    Ok(tab)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usual_bend_is_as_quick_as_a_hand() {
        let of = |kind, len| -> Vec<(u8, i16)> {
            let bend = Bend::usual(kind, 200, len);
            assert_eq!(bend.named(len), Some((kind, 200)));
            bend.points().iter().map(|p| (p.at, p.cents)).collect()
        };
        // A quarter rises in 300 ticks of its 960; a sixteenth in half of it, a very long note in
        // a tenth.
        assert_eq!(of(BendKind::Bend, 960), [(0, 0), (75, 200), (240, 200)]);
        assert_eq!(of(BendKind::Bend, 240), [(0, 0), (120, 200), (240, 200)]);
        assert_eq!(of(BendKind::Bend, 9600), [(0, 0), (24, 200), (240, 200)]);
        assert_eq!(
            of(BendKind::Release, 960),
            [(0, 0), (75, 200), (165, 200), (240, 0)]
        );
        assert_eq!(
            of(BendKind::Release, 240),
            [(0, 0), (84, 200), (156, 200), (240, 0)]
        );
        assert_eq!(of(BendKind::Prebend, 960), [(0, 200), (240, 200)]);
        assert_eq!(
            of(BendKind::PrebendRelease, 480),
            [(0, 200), (96, 200), (192, 0), (240, 0)]
        );
        assert_eq!(
            of(BendKind::Dip, 960),
            [(0, 0), (72, -200), (144, 0), (240, 0)]
        );
        assert!(Bend::usual(BendKind::None, 200, 960).is_none());
        assert!(Bend::usual(BendKind::Bend, 0, 0).is_none());
        // One of a quarter is none of a whole note.
        let bend = Bend::usual(BendKind::Bend, 100, 960);
        assert_eq!(bend.named(3840), None);
        assert_eq!(Bend::default().named(960), None);
    }

    #[test]
    fn a_bend_is_cut_where_it_is() {
        let of = |points: &[(u8, i16)]| {
            let points: Vec<BendPoint> = points
                .iter()
                .map(|&(at, cents)| BendPoint { at, cents })
                .collect();
            Bend::new(&points).unwrap()
        };
        let up = of(&[(0, 0), (120, 200)]);
        assert_eq!(
            up.cut(0.25),
            (of(&[(0, 0), (240, 100)]), of(&[(0, 100), (80, 200)]))
        );
        assert_eq!(up.cut(0.5), (of(&[(0, 0), (240, 200)]), of(&[(0, 200)])));
        assert_eq!(up.cut(0.75), (of(&[(0, 0), (160, 200)]), of(&[(0, 200)])));
        // On a jump each has its side of it.
        let jump = of(&[(0, 0), (120, 0), (120, 300)]);
        assert_eq!(jump.cut(0.5), (Bend::default(), of(&[(0, 300)])));
        // Eight points and a cut between them.
        let full: Vec<(u8, i16)> = (0..8).map(|i| (i * 30, (i as i16 % 2) * 100)).collect();
        let full = of(&full);
        let (a, b) = full.cut(0.4);
        for i in 0..=40 {
            let part = i as f32 / 40.0;
            assert!((a.at(part) - full.at(part * 0.4)).abs() < 0.05, "{part}");
            assert!(
                (b.at(part) - full.at(0.4 + part * 0.6)).abs() < 0.05,
                "{part}"
            );
        }
        assert_eq!(Bend::default().cut(0.3), Default::default());
        // Too many places: what is left is near them.
        let wave = Bend::through((0..=30).map(|i| {
            let part = i as f32 / 30.0;
            let up = (part * std::f32::consts::PI).sin();
            (part, (up * 200.0) as i16)
        }));
        assert_eq!(wave.points().len(), MAX_BEND_POINTS);
        assert!((wave.at(0.5) - 2.0).abs() < 0.2 && wave.at(1.0).abs() < 0.2);
    }

    #[test]
    fn a_harmonic_is_stopped_below_what_it_sounds() {
        let board = Fretboard::default();
        let mut play = Play {
            string: 1,
            harmonic: Harmonic::Natural,
            partial: 3,
            ..Play::default()
        };
        assert_eq!(board.held(83, &play), Some(0));
        assert_eq!(board.stopped(83, &play), Some(7), "as a tab writes it");
        assert_eq!(
            board.stopped(85, &play),
            Some(2),
            "of a string that is held"
        );
        play.harmonic = Harmonic::Artificial;
        play.partial = 2;
        assert_eq!(board.stopped(81, &play), Some(5));
        assert_eq!(board.stopped(75, &play), None);
        assert_eq!(
            board.stopped(75, &Play::default()),
            None,
            "without a string"
        );
        assert_eq!([12, 7, 5, 4].map(overtone_at), [2, 3, 4, 5].map(Some));
        assert_eq!([2, 3, 4, 5].map(overtone), [12, 19, 24, 28]);
        assert_eq!([1, 11, 14, 20].map(overtone_at), [None; 4]);
    }

    #[test]
    fn a_harmonic_stays_where_it_was_touched() {
        let places = |partial| places_of(partial).collect::<Vec<u8>>();
        assert_eq!(places(2), [12]);
        assert_eq!(places(3), [7, 19]);
        assert_eq!(places(4), [5, 24]);
        assert_eq!(places(5), [4, 9, 16, 28]);
        assert_eq!(places(6), [3, 31]);
        for partial in 2..=16 {
            assert!(!places(partial).is_empty() && places(partial).is_sorted());
        }
        let board = Fretboard::default();
        let mut play = Play {
            string: 3,
            ..Play::default()
        };
        for fret in [12, 7, 19, 5, 24, 4, 9, 16, 3] {
            assert!(play.touch(fret));
            assert_eq!(play.touched(), Some(fret));
            let pitch = 55 + overtone(play.partial);
            assert_eq!(board.stopped(pitch, &play), Some(fret));
            assert_eq!(Play::from_json(&play.to_json()).unwrap(), play);
        }
        assert!(!play.touch(11));
        assert_eq!(play.touched(), Some(3), "it stays what it was");
        // In words: the usual place is not said.
        let of = |v: Value| Play::from_json(&v).map(|p| p.to_json());
        assert_eq!(
            of(json!({"harmonic": "natural", "partial": 3, "over": 19})).unwrap(),
            json!({"harmonic": "natural", "partial": 3, "over": 19})
        );
        assert_eq!(
            of(json!({"harmonic": "natural", "partial": 3, "over": 7})).unwrap(),
            json!({"harmonic": "natural", "partial": 3})
        );
        assert_eq!(
            of(json!({"harmonic": "natural", "over": 9})).unwrap(),
            json!({"harmonic": "natural", "partial": 5, "over": 9})
        );
        for (wrong, says) in [
            (
                json!({"harmonic": "natural", "partial": 3, "over": 12}),
                "'over' 12 is no place of overtone 3, which is over fret 7, 19",
            ),
            (
                json!({"harmonic": "pinch", "over": 7}),
                "only for a natural harmonic",
            ),
            (json!({"over": 7}), "only for a natural harmonic"),
            (
                json!({"harmonic": "natural", "over": 99}),
                "'over' is a whole number, 1 to 36",
            ),
        ] {
            let e = of(wrong.clone()).unwrap_err();
            assert!(e.contains(says), "{wrong}: {e}");
        }
        // It goes with its harmonic.
        for (change, left) in [
            (json!({"harmonic": null}), json!({})),
            (
                json!({"harmonic": "pinch"}),
                json!({"harmonic": "pinch", "partial": 3}),
            ),
            (
                json!({"partial": 4}),
                json!({"harmonic": "natural", "partial": 4}),
            ),
            (
                json!({"over": null}),
                json!({"harmonic": "natural", "partial": 3}),
            ),
        ] {
            let mut play = Play::default();
            assert!(play.touch(19));
            play.change(&change).unwrap();
            assert_eq!(play.to_json(), left, "{change}");
        }
        // Of a file with a wrong place the harmonic stays.
        let (play, wrong) = Play::from_what_is_right(
            &json!({"string": 2, "harmonic": "natural", "partial": 2, "over": 5}),
        );
        assert_eq!(
            play.to_json(),
            json!({"string": 2, "harmonic": "natural", "partial": 2})
        );
        assert!(wrong.unwrap().contains("no place"));
    }

    #[test]
    fn a_play_is_written_as_it_is_read() {
        assert_eq!(Play::default().to_json(), json!({}));
        let all = json!({
            "string": 2, "reach": "slide", "slideIn": "below", "slideOut": "up",
            "bend": [[0.0, 0.0], [0.25, 2.0], [1.0, -0.5]], "vibrato": "wide", "damp": "palm",
            "harmonic": "pinch", "partial": 5, "strike": "tap", "stroke": "up", "mark": "ghost",
            "ring": true, "staccato": true, "grace": true, "late": 30, "tremolo": 120,
            "trill": [2, 60],
        });
        let play = Play::from_json(&all).unwrap();
        assert_eq!(play.to_json(), all);
        assert_eq!(Play::from_json(&play.to_json()), Ok(play));
        // Taken away one by one, nothing is left.
        let mut less = play;
        for key in all.as_object().unwrap().keys() {
            less.change(&json!({ key: null })).unwrap();
        }
        assert!(less.is_plain(), "{less:?}");
    }

    #[test]
    fn a_mistake_changes_nothing_and_says_what_is_wrong() {
        let mut play = Play::from_json(&json!({"string": 3})).unwrap();
        for (wrong, says) in [
            (json!({"string": 13}), "1 to 12"),
            (json!({"reach": "jump"}), "hammer, slide, shift"),
            (
                json!({"string": 1, "bend": [[0.5, 1], [0.2, 0]]}),
                "in order",
            ),
            (json!({"bend": [[0, 13]]}), "-12 to 12"),
            (json!({"trill": [0, 60]}), "1 to 12"),
            (json!({"fret": 3}), "nothing a note"),
            (json!([1]), "an object"),
        ] {
            let e = play.change(&wrong).unwrap_err();
            assert!(e.contains(says), "{wrong}: {e}");
            assert_eq!(play.string, 3);
        }
    }

    #[test]
    fn a_bend_goes_in_straight_lines() {
        let of = |points: &[(u8, i16)]| {
            let points: Vec<_> = points
                .iter()
                .map(|&(at, cents)| BendPoint { at, cents })
                .collect();
            Bend::new(&points).unwrap()
        };
        let bend = of(&[(0, 0), (120, 200), (120, 100), (240, 0)]);
        for (part, semitones) in [
            (-1.0, 0.0),
            (0.25, 1.0),
            (0.5, 1.0),
            (0.75, 0.5),
            (2.0, 0.0),
        ] {
            assert!(
                (bend.at(part) - semitones).abs() < 1e-4,
                "{part}: {}",
                bend.at(part)
            );
        }
        assert_eq!(of(&[(60, 100)]).at(0.0), 1.0, "bent before it is struck");
        assert!(of(&[(0, 0), (240, 0)]).is_none());
        assert_eq!(Bend::default().at(0.5), 0.0);
    }

    #[test]
    fn frets_are_counted_from_the_capo() {
        let guitar = Fretboard::new(vec![64, 59, 55, 50, 45, 40], 2, 22).unwrap();
        assert_eq!(guitar.pitch(6, 0), Some(42));
        assert_eq!(guitar.fret(6, 42), Some(0));
        assert_eq!(guitar.fret(6, 41), None, "behind the capo");
        assert_eq!((guitar.pitch(1, 20), guitar.pitch(1, 21)), (Some(86), None));
        assert_eq!((guitar.pitch(0, 0), guitar.pitch(7, 0)), (None, None));
        assert!(Fretboard::new(vec![], 0, 22).is_err());
        assert!(Fretboard::new(vec![40], 22, 22).is_err());
    }
}
