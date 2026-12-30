//! Clips and automation lanes: the notes and the curves a track of a pattern holds
//! beside its cells, and the song's studio (faders, output, meter, editor state).
//!
//! Time is [`TICKS_PER_ROW`] ticks a row, counted from the pattern's start. In the file
//! (all of it optional; a song without these keys reads and writes as if they did not
//! exist):
//!
//! ```jsonc
//! // a track, after "interpolations"
//! "clip":  {"instrument":3,"notes":[[0,240,60,100],[240,120,64,90,1]]},   // [tick, len, pitch, vel, mute?]
//!          // and "touch":0 before the notes where the patch is not to hear the velocities: see NoteClip;
//!          // and "play":[..] after them where some are played on a string: see `tab`
//! "lanes": [{"target":"volume","points":[[0,1],[960,0.5,"hold"],[1920,0.8,-0.4]]},   // [tick, value, "hold" | curve?]
//!           {"target":"3/2/cutoff","off":true,"points":[[0,800]]}],
//! // a pattern, after "tracks": only where it differs from the song's
//! "meter": {"rowsPerBeat":4,"rowsPerBar":12},
//! // "data", after "songPatches"
//! "studio": {"meter":{..},"tracks":[{"volume":0.8,"pan":-0.2,"reverb":0.3,"chorus":0},null],
//!            "returns":{"reverb":0.8,"chorus":1,"style":"hall","decay":1.9,"predelay":14,"tone":9000},
//!            "output":{"level":0.99,"limiter":true},"ui":{..},
//!            "chains":[..]}   // the effects of the tracks and of the song: see `chain`
//! ```
//!
//! **All or nothing**: a clip, a lane, a meter or a studio that is not exactly well formed
//! (a wrong type, a wrong number of elements, a value outside its limits) is kept as the text
//! the file has ([`Kept`]), is not played, and is written back as it was; the edit layer's
//! `validate()` says why. (The effects are another matter: nothing in them makes a studio
//! unreadable.) It never stops a song from opening. Reading stops at a limit: a file
//! cannot make the reader hold more than its own text and the limits below.
//!
//! A clip and a track's lanes sit behind an `Arc` and are replaced whole by every edit, so a
//! player can take them over as they are. Notes and points have **ids** (unique in a song,
//! given on load, never written into a user's file) and a clip and a set of lanes a **`rev`**
//! that belongs to the content: equal `rev`, equal content.

use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write as _};
use std::sync::Arc;

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::ser::{Error as _, Serialize, SerializeMap, Serializer};
use serde_json::value::RawValue;
use serde_json::{Number, Value};

use super::chain::Chains;
use super::chain_file::ChainsOut;
use super::model::{Extras, NativeSong, SharedExtras, SLOT_COUNT};
use super::program::MAX_TRACKS;
use super::tab::{Fretboard, Play};

/// Ticks of a row, whatever the speed: 960 a quarter note at 4 rows a beat.
pub const TICKS_PER_ROW: u32 = 240;
/// The last tick a note or a point can be on (256 rows).
pub const MAX_TICK: u32 = 256 * TICKS_PER_ROW - 1;
/// The longest note.
pub const MAX_NOTE_LEN: u32 = 256 * TICKS_PER_ROW;
/// The most notes of a clip.
pub const MAX_CLIP_NOTES: usize = 4096;
/// The most notes of a song's clips together.
pub const MAX_SONG_NOTES: usize = 262_144;
/// The most lanes of a track in a pattern.
pub const MAX_LANES: usize = 32;
/// The most points of a lane.
pub const MAX_LANE_POINTS: usize = 2048;
/// The most points of a song's lanes together.
pub const MAX_SONG_POINTS: usize = 262_144;
/// The most different parameters of one instrument that the lanes of one track move, over
/// all patterns.
pub const MAX_PARAM_TARGETS: usize = 64;
/// The most editor state a song carries, as JSON text.
pub const MAX_UI_BYTES: usize = 64 * 1024;
/// The longest name of a node or a parameter in a lane's target.
const MAX_TARGET_NAME: usize = 64;
/// The most `volume` of a lane or a strip.
pub const MAX_VOLUME: f32 = 2.0;
/// The most `output.level`.
pub const MAX_OUTPUT_LEVEL: f32 = 4.0;
/// How far a `pitch` lane bends, semitones up or down.
pub const MAX_BEND: f32 = 24.0;

// -------------------------------------------------------------------- values

/// A note of a clip. Equal means equal to the ear and in the file: the id does not count.
#[derive(Clone, Copy, Debug, Default)]
pub struct Note {
    /// Where it starts, 0-61,439. At or past the pattern's end it is kept and silent.
    pub tick: u16,
    /// How long it lasts, 1-61,440. It may reach over the pattern's end.
    pub len: u16,
    /// The MIDI key, 0-127 (60 is `C-4`).
    pub pitch: u8,
    /// 1-127.
    pub vel: u8,
    pub mute: bool,
    /// How it is played on a string: what a tab shows of it.
    pub play: Play,
    /// 0 only before the song has numbered it.
    pub id: u32,
}

impl Note {
    /// The first tick after it.
    pub fn end(&self) -> u32 {
        self.tick as u32 + self.len as u32
    }

    /// What the file's `play` names it by.
    fn place(&self) -> (u16, u8) {
        (self.tick, self.pitch)
    }

    /// Whether the two may sound the same pitch at one time: on two strings (a unison bend).
    /// Without a string a pitch sounds once.
    pub fn apart(&self, o: &Note) -> bool {
        let (a, b) = (self.play.string, o.play.string);
        a != b && a != 0 && b != 0
    }
}

impl PartialEq for Note {
    fn eq(&self, o: &Note) -> bool {
        (self.tick, self.len, self.pitch, self.vel, self.mute)
            == (o.tick, o.len, o.pitch, o.vel, o.mute)
            && self.play == o.play
    }
}

/// A point of a lane. Equal without its id, as a [`Note`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Point {
    /// 0-61,439; a lane has at most one point on a tick.
    pub tick: u16,
    /// The value stays until the next point (else it moves there along `curve`).
    pub hold: bool,
    /// How the line to the next point bends, -1 (fast first) to 1 (slow first); 0 is
    /// straight, and always 0 with `hold`.
    pub curve: f32,
    /// In the target's own unit.
    pub value: f32,
    pub id: u32,
}

impl PartialEq for Point {
    fn eq(&self, o: &Point) -> bool {
        (self.tick, self.hold, self.curve, self.value) == (o.tick, o.hold, o.curve, o.value)
    }
}

/// The notes of one track in one pattern, all played by one instrument.
#[derive(Clone, Debug)]
pub struct NoteClip {
    /// The slot, 1-130.
    pub instrument: u8,
    /// How much of a note's velocity its patch is told, 0-1. A new clip has 1 (and the file does
    /// not say so): a patch that listens to it sounds brighter or duller by it. With 0 the patch
    /// is told what the cells of a patch without a `playing` of its own tell it, nothing, and the
    /// velocity is only how loud the note is: so a track sounds the same as cells and as notes.
    pub touch: f32,
    /// By tick, then pitch, then string.
    pub notes: Vec<Note>,
    /// What was wrong with the file's `play`: how some notes are played is lost. Said by the
    /// edit layer's `validate()`, never written.
    pub lost_play: Option<Arc<str>>,
    /// Which content this is (0 only before the song has numbered it).
    pub rev: u64,
    /// Keys of the clip's object this program does not know.
    pub extras: Extras,
}

impl Default for NoteClip {
    fn default() -> NoteClip {
        NoteClip {
            instrument: 0,
            touch: 1.0,
            notes: Vec::new(),
            lost_play: None,
            rev: 0,
            extras: Extras::default(),
        }
    }
}

impl PartialEq for NoteClip {
    fn eq(&self, o: &NoteClip) -> bool {
        self.instrument == o.instrument
            && self.touch == o.touch
            && self.notes == o.notes
            && self.extras == o.extras
    }
}

/// One automated value of a track in a pattern.
#[derive(Clone, Debug, PartialEq)]
pub struct Lane {
    /// Its name everywhere; a track has one lane for a target in a pattern.
    pub target: Target,
    /// Switched off: kept, not played.
    pub off: bool,
    /// By tick, one a tick.
    pub points: Vec<Point>,
    pub extras: Extras,
}

/// The lanes of one track in one pattern.
#[derive(Clone, Debug, Default)]
pub struct Lanes {
    pub list: Vec<Lane>,
    pub rev: u64,
    /// Lanes of the file that cannot be read, each with how many lanes of `list` come before
    /// it: they are written back at their place and not played.
    pub kept: Vec<(usize, Kept)>,
}

impl PartialEq for Lanes {
    fn eq(&self, o: &Lanes) -> bool {
        self.list == o.list && self.kept == o.kept
    }
}

/// What a lane moves. [`Target::parse`] and `Display` are its text in the file.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Target {
    Volume,
    Pan,
    /// Semitones added to what the track plays.
    Pitch,
    /// `macro1` is `Macro(0)`.
    Macro(u8),
    Reverb,
    Chorus,
    /// `"<slot>/<node id>/<parameter key>"`. The node's id is kept as the patch spells it;
    /// `cubed_dsp::live::node_key` makes the number a live edit carries of it.
    Param {
        slot: u8,
        node: Arc<str>,
        key: Arc<str>,
    },
}

impl Target {
    /// Reads a target's text; `None` for text that names none.
    pub fn parse(text: &str) -> Option<Target> {
        Some(match text {
            "volume" => Target::Volume,
            "pan" => Target::Pan,
            "pitch" => Target::Pitch,
            "macro1" => Target::Macro(0),
            "macro2" => Target::Macro(1),
            "macro3" => Target::Macro(2),
            "macro4" => Target::Macro(3),
            "reverb" => Target::Reverb,
            "chorus" => Target::Chorus,
            _ => {
                let mut parts = text.split('/');
                let (slot, node, key) = (parts.next()?, parts.next()?, parts.next()?);
                let name = |s: &str| (1..=MAX_TARGET_NAME).contains(&s.len());
                let number = slot.parse::<u8>().ok()?;
                // "03" is no slot: a target has one spelling.
                if parts.next().is_some()
                    || !(1..=SLOT_COUNT).contains(&(number as usize))
                    || number.to_string() != slot
                    || !name(node)
                    || !name(key)
                {
                    return None;
                }
                Target::Param {
                    slot: number,
                    node: Arc::from(node),
                    key: Arc::from(key),
                }
            }
        })
    }

    /// The least and the most value, and what an untouched track has. A parameter's are the
    /// catalogue's, which this module does not know: any finite number.
    pub fn range(&self) -> Option<(f32, f32, f32)> {
        Some(match self {
            Target::Volume => (0.0, MAX_VOLUME, 1.0),
            Target::Pan => (-1.0, 1.0, 0.0),
            Target::Pitch => (-MAX_BEND, MAX_BEND, 0.0),
            Target::Macro(_) | Target::Reverb | Target::Chorus => (0.0, 1.0, 0.0),
            Target::Param { .. } => return None,
        })
    }

    /// The slot whose patch the target is in, for a parameter.
    pub fn slot(&self) -> Option<u8> {
        match self {
            Target::Param { slot, .. } => Some(*slot),
            _ => None,
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Target::Volume => f.write_str("volume"),
            Target::Pan => f.write_str("pan"),
            Target::Pitch => f.write_str("pitch"),
            Target::Macro(n) => write!(f, "macro{}", n + 1),
            Target::Reverb => f.write_str("reverb"),
            Target::Chorus => f.write_str("chorus"),
            Target::Param { slot, node, key } => write!(f, "{slot}/{node}/{key}"),
        }
    }
}

/// How the way from one point to the next bends: where on it (0-1) the value is, `u` (0-1)
/// of the time gone.
pub fn curve_place(curve: f32, u: f32) -> f32 {
    let c = 6.0 * curve;
    if c.abs() < 0.006 {
        u
    } else {
        ((c * u).exp() - 1.0) / (c.exp() - 1.0)
    }
}

impl Lane {
    /// The value at `tick` (it may have a fraction). `position` puts a value on the target's
    /// own scale (0-1) and `value` takes it back: a parameter's
    /// (`ParamSpec::position` and `value_at`), the identity for everything else. `None`: the
    /// lane has no points.
    pub fn value_at(
        &self,
        tick: f64,
        position: impl Fn(f32) -> f32,
        value: impl Fn(f32) -> f32,
    ) -> Option<f32> {
        // The first point after `tick`.
        let next = self.points.partition_point(|p| p.tick as f64 <= tick);
        let Some(p) = next.checked_sub(1).map(|i| self.points[i]) else {
            return self.points.first().map(|p| p.value);
        };
        let Some(q) = self.points.get(next).filter(|_| !p.hold) else {
            return Some(p.value);
        };
        let u = ((tick - p.tick as f64) / (q.tick - p.tick) as f64) as f32;
        let (a, b) = (position(p.value), position(q.value));
        Some(value(a + (b - a) * curve_place(p.curve, u)))
    }
}

/// Rows of a beat and of a bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meter {
    /// 1-32.
    pub rows_per_beat: u8,
    /// 1-256 (a bar of 7/8 has no whole number of quarters, so the bar counts rows).
    pub rows_per_bar: u16,
}

impl Default for Meter {
    fn default() -> Meter {
        Meter {
            rows_per_beat: 4,
            rows_per_bar: 16,
        }
    }
}

/// A track's fader, place and sends: what its lanes go back to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    /// 0-2.
    pub volume: f32,
    /// -1 (left) to 1.
    pub pan: f32,
    /// The sends, 0-1.
    pub reverb: f32,
    pub chorus: f32,
}

impl Default for Strip {
    fn default() -> Strip {
        Strip {
            volume: 1.0,
            pan: 0.0,
            reverb: 0.0,
            chorus: 0.0,
        }
    }
}

/// The song's output stage. A song without one goes out as it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    /// 0-4.
    pub level: f32,
    pub limiter: bool,
}

/// The rooms [`Returns::style`] counts through.
pub const REVERB_STYLES: [&str; 5] = ["room", "chamber", "plate", "hall", "vast"];
/// The limits of the numbers of [`Returns`], by their key: levels, seconds, milliseconds, Hz.
pub const RETURN_FIELDS: [(&str, f32, f32); 5] = [
    ("reverb", 0.0, 2.0),
    ("chorus", 0.0, 2.0),
    ("decay", 0.2, 12.0),
    ("predelay", 0.0, 150.0),
    ("tone", 1000.0, 20_000.0),
];

/// The reverb and the chorus that all tracks send to: how loud what comes back is, and which
/// room the reverb is. A song that says nothing has [`Returns::default`], the medium hall MIDI
/// files are played with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Returns {
    /// How loud each comes back, 0-2.
    pub reverb: f32,
    pub chorus: f32,
    /// One of [`REVERB_STYLES`].
    pub style: u8,
    /// Seconds until the reverb has fallen 60 dB.
    pub decay: f32,
    /// Milliseconds before it starts.
    pub predelay: f32,
    /// Where its highs end, in Hz.
    pub tone: f32,
}

impl Default for Returns {
    fn default() -> Returns {
        Returns {
            reverb: 1.0,
            chorus: 1.0,
            style: 3,
            decay: 1.9,
            predelay: 14.0,
            tone: 9000.0,
        }
    }
}

impl Returns {
    /// The numbers, in the order of [`RETURN_FIELDS`].
    pub fn numbers(&self) -> [f32; 5] {
        [
            self.reverb,
            self.chorus,
            self.decay,
            self.predelay,
            self.tone,
        ]
    }

    pub(crate) fn numbers_mut(&mut self) -> [&mut f32; 5] {
        [
            &mut self.reverb,
            &mut self.chorus,
            &mut self.decay,
            &mut self.predelay,
            &mut self.tone,
        ]
    }

    /// The same with everything where it may be; what is no number is as in the default.
    pub fn within_limits(mut self) -> Returns {
        let default = Returns::default();
        let limits = RETURN_FIELDS.iter().zip(default.numbers());
        for (((_, min, max), usual), slot) in limits.zip(self.numbers_mut()) {
            *slot = if slot.is_finite() {
                slot.clamp(*min, *max)
            } else {
                usual
            };
        }
        if self.style as usize >= REVERB_STYLES.len() {
            self.style = default.style;
        }
        self
    }

    pub fn style_name(&self) -> &'static str {
        REVERB_STYLES
            .get(self.style as usize)
            .unwrap_or(&REVERB_STYLES[3])
    }
}

/// `data.studio`: what a studio adds to a song. The DAW this format comes from drops it when
/// it saves (it keeps clips and lanes).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Studio {
    /// The song's meter; none is 4 rows a beat, 16 a bar.
    pub meter: Option<Meter>,
    /// By track; none is an untouched strip.
    pub tracks: Vec<Option<Strip>>,
    /// The shared effects; none is [`Returns::default`].
    pub returns: Option<Returns>,
    pub output: Option<Output>,
    /// The effects of the tracks and of the song.
    pub chains: Chains,
    /// Editor state, by view. Nobody plays it.
    pub ui: SharedExtras,
    pub extras: Extras,
}

impl Studio {
    /// Nothing to write.
    pub fn is_empty(&self) -> bool {
        *self == Studio::default()
    }
}

/// JSON the song carries and does not understand, as the text the file has.
#[derive(Clone, Debug)]
pub struct Kept {
    text: Arc<str>,
    why: Option<Arc<str>>,
}

impl PartialEq for Kept {
    fn eq(&self, o: &Kept) -> bool {
        self.text == o.text
    }
}

impl Kept {
    /// `text` must be a JSON value.
    pub(crate) fn new(text: &str, why: impl Into<Option<String>>) -> Kept {
        Kept {
            text: Arc::from(text),
            why: why.into().map(Arc::from),
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Why it is not read (`note 17: vel 200 is not 1 to 127`); none for a `null`, which says
    /// nothing.
    pub fn why(&self) -> Option<&str> {
        self.why.as_deref()
    }
}

impl Serialize for Kept {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        serde_json::from_str::<&RawValue>(&self.text)
            .map_err(S::Error::custom)?
            .serialize(s)
    }
}

/// What a track's `clip` and `lanes` keys hold when they cannot be read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptKeys {
    pub clip: Option<Kept>,
    pub lanes: Option<Kept>,
}

// -------------------------------------------------------------------- numbers

/// `v` as JSON says it: a whole number without a point, else the shortest decimal that reads
/// back as the same `f32`.
pub(crate) fn number(v: f32) -> Number {
    if v.fract() == 0.0 && v.abs() < 9.0e15 {
        return Number::from(v as i64);
    }
    let short = format!("{v}").parse::<f64>().unwrap_or(v as f64);
    // (Rounded twice, through f64, a decimal can land on the neighbour.)
    let short = if short as f32 == v { short } else { v as f64 };
    Number::from_f64(short).unwrap_or_else(|| Number::from(0))
}

/// A JSON number, of either spelling.
pub(super) struct Num(pub f64);

impl<'de> Deserialize<'de> for Num {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Num, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Num;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a number")
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Num, E> {
                Ok(Num(v as f64))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Num, E> {
                Ok(Num(v as f64))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Num, E> {
                Ok(Num(v))
            }
        }
        d.deserialize_any(V)
    }
}

impl Num {
    /// A whole number `min` to `max`.
    pub fn whole(&self, what: &str, min: u32, max: u32) -> Result<u32, String> {
        if self.0.fract() == 0.0 && (min as f64..=max as f64).contains(&self.0) {
            Ok(self.0 as u32)
        } else {
            Err(format!(
                "{what} {} is not {min} to {max}{}",
                self.0,
                if self.0.fract() == 0.0 {
                    ""
                } else {
                    " and whole"
                }
            ))
        }
    }

    /// A number `min` to `max`, as the `f32` it is held as (never -0).
    fn float(&self, what: &str, min: f32, max: f32) -> Result<f32, String> {
        let v = self.0 as f32;
        if v.is_finite() && (min..=max).contains(&v) {
            Ok(v + 0.0)
        } else {
            Err(format!("{what} {} is not {min} to {max}", self.0))
        }
    }
}

fn custom<E: de::Error>(msg: impl fmt::Display) -> E {
    E::custom(msg)
}

/// An error's text without the place `serde_json` appends: it counts lines of the value, not
/// of the file.
fn plain(e: impl fmt::Display) -> String {
    let text = e.to_string();
    let cut = text.rfind(" at line ").filter(|&at| {
        text[at + 9..]
            .split_once(" column ")
            .is_some_and(|(line, column)| {
                [line, column]
                    .iter()
                    .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
    });
    match cut {
        Some(at) => text[..at].to_owned(),
        None => text,
    }
}

pub(super) fn read<'a, T: Deserialize<'a>>(text: &'a str) -> Result<T, String> {
    serde_json::from_str(text).map_err(plain)
}

/// What a [`Bounded`] list holds.
pub(super) trait Item<'de>: Deserialize<'de> {
    const MAX: usize;
    /// One of them, for a message.
    const WHAT: &'static str;
}

/// A list that is read element by element and refused at its limit, whatever the file goes on
/// to say.
pub(super) struct Bounded<T>(pub Vec<T>);

impl<'de, T: Item<'de>> Deserialize<'de> for Bounded<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Bounded<T>, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Item<'de>> Visitor<'de> for V<T> {
            type Value = Bounded<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                write!(f, "a list of {}s", T::WHAT)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Bounded<T>, A::Error> {
                let mut out = Vec::new();
                while let Some(item) = seq
                    .next_element::<T>()
                    .map_err(|e| custom(format!("{} {}: {}", T::WHAT, out.len(), plain(e))))?
                {
                    if out.len() == T::MAX {
                        return Err(custom(format!("more than {} {}s", T::MAX, T::WHAT)));
                    }
                    out.push(item);
                }
                Ok(Bounded(out))
            }
        }
        d.deserialize_seq(V(std::marker::PhantomData))
    }
}

impl<'de> Deserialize<'de> for Note {
    /// `[tick, len, pitch, vel, mute?]`.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Note, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Note;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("[tick, length, pitch, velocity]")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Note, A::Error> {
                let mut n = [0u32; 4];
                let parts = [
                    ("tick", 0, MAX_TICK),
                    ("length", 1, MAX_NOTE_LEN),
                    ("pitch", 0, 127),
                    ("vel", 1, 127),
                ];
                for (i, (what, min, max)) in parts.into_iter().enumerate() {
                    let v: Num = seq
                        .next_element()?
                        .ok_or_else(|| custom(format!("{i} values, not 4 or 5")))?;
                    n[i] = v.whole(what, min, max).map_err(custom)?;
                }
                let mute = match seq.next_element::<Num>()? {
                    None => false,
                    Some(v) => v.whole("mute", 0, 1).map_err(custom)? == 1,
                };
                if seq.next_element::<de::IgnoredAny>()?.is_some() {
                    return Err(custom("more than 5 values"));
                }
                Ok(Note {
                    tick: n[0] as u16,
                    len: n[1] as u16,
                    pitch: n[2] as u8,
                    vel: n[3] as u8,
                    mute,
                    id: 0,
                    play: Play::default(),
                })
            }
        }
        d.deserialize_seq(V)
    }
}

impl Item<'_> for Note {
    const MAX: usize = MAX_CLIP_NOTES;
    const WHAT: &'static str = "note";
}

/// What a clip's `play` holds: entries, those that are none left out, and what was wrong.
#[derive(Default)]
struct PlaysIn {
    entries: Vec<(u16, u8, Play)>,
    wrong: Wrong,
}

/// Mistakes that are counted and of which the first is said.
#[derive(Default)]
struct Wrong {
    count: usize,
    first: Option<String>,
}

impl Wrong {
    fn add(&mut self, what: impl FnOnce() -> String) {
        self.count += 1;
        self.first.get_or_insert_with(what);
    }

    fn said(self) -> Option<Arc<str>> {
        let first = self.first?;
        Some(match self.count {
            1 => Arc::from(first),
            n => Arc::from(format!("{first}, and {} more", n - 1)),
        })
    }
}

impl PlaysIn {
    /// It never fails: a clip keeps its notes whatever stands here.
    fn read(text: &str) -> PlaysIn {
        struct List(PlaysIn);
        impl<'de> Deserialize<'de> for List {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<List, D::Error> {
                struct V;
                impl<'de> Visitor<'de> for V {
                    type Value = List;
                    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                        f.write_str("a list of [tick, pitch, how]")
                    }
                    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<List, A::Error> {
                        let mut out = PlaysIn::default();
                        let mut i = 0;
                        while out.entries.len() < MAX_CLIP_NOTES {
                            let Some(raw) = seq.next_element::<&'de RawValue>()? else {
                                return Ok(List(out));
                            };
                            out.entry(i, raw.get());
                            i += 1;
                        }
                        while seq.next_element::<de::IgnoredAny>()?.is_some() {
                            (out.wrong).add(|| format!("more than {MAX_CLIP_NOTES} entries"));
                        }
                        Ok(List(out))
                    }
                }
                d.deserialize_seq(V)
            }
        }
        if text == "null" {
            return PlaysIn::default();
        }
        read::<List>(text).map_or_else(
            |why| {
                let mut out = PlaysIn::default();
                out.wrong.add(|| why);
                out
            },
            |list| list.0,
        )
    }

    fn entry(&mut self, i: usize, text: &str) {
        let read = read::<(Num, Num, Value)>(text).and_then(|(tick, pitch, how)| {
            let tick = tick.whole("tick", 0, MAX_TICK)? as u16;
            Ok((tick, pitch.whole("pitch", 0, 127)? as u8, how))
        });
        match read {
            Ok((tick, pitch, how)) => {
                let (play, wrong) = Play::from_what_is_right(&how);
                self.entries.push((tick, pitch, play));
                if let Some(why) = wrong {
                    self.wrong
                        .add(|| format!("of pitch {pitch} on tick {tick}: {why}"));
                }
            }
            Err(why) => self.wrong.add(|| format!("entry {i}: {why}")),
        }
    }

    /// Gives `notes` (sorted by tick and pitch) what is there for them.
    fn give(mut self, notes: &mut [Note]) -> Option<Arc<str>> {
        let mut seen: HashMap<(u16, u8), usize> = HashMap::new();
        for (tick, pitch, play) in std::mem::take(&mut self.entries) {
            let nth = seen.entry((tick, pitch)).or_default();
            let at = notes.partition_point(|n| n.place() < (tick, pitch)) + *nth;
            *nth += 1;
            match notes.get_mut(at).filter(|n| n.place() == (tick, pitch)) {
                Some(n) => n.play = play,
                None => {
                    (self.wrong).add(|| format!("there is no note of pitch {pitch} on tick {tick}"))
                }
            }
        }
        self.wrong.said()
    }
}

/// An id a snapshot carries.
struct IdIn(u32);

impl<'de> Deserialize<'de> for IdIn {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<IdIn, D::Error> {
        let v = Num::deserialize(d)?;
        v.whole("id", 0, u32::MAX).map(IdIn).map_err(custom)
    }
}

impl Item<'_> for IdIn {
    const MAX: usize = MAX_CLIP_NOTES;
    const WHAT: &'static str = "id";
}

/// A point as the file has it; its value is checked against its lane's target later.
struct PointIn {
    tick: u16,
    value: Num,
    hold: bool,
    curve: f32,
}

impl<'de> Deserialize<'de> for PointIn {
    /// `[tick, value, "hold" | curve?]`.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<PointIn, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = PointIn;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("[tick, value]")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<PointIn, A::Error> {
                let short = |n| custom(format!("{n} values, not 2 or 3"));
                let tick: Num = seq.next_element()?.ok_or_else(|| short(0))?;
                let value: Num = seq.next_element()?.ok_or_else(|| short(1))?;
                let shape: Option<Shape> = seq.next_element()?;
                if seq.next_element::<de::IgnoredAny>()?.is_some() {
                    return Err(custom("more than 3 values"));
                }
                let (hold, curve) = match shape {
                    None => (false, 0.0),
                    Some(Shape::Hold) => (true, 0.0),
                    Some(Shape::Curve(c)) => (false, c.float("curve", -1.0, 1.0).map_err(custom)?),
                };
                Ok(PointIn {
                    tick: tick.whole("tick", 0, MAX_TICK).map_err(custom)? as u16,
                    value,
                    hold,
                    curve,
                })
            }
        }
        d.deserialize_seq(V)
    }
}

impl Item<'_> for PointIn {
    const MAX: usize = MAX_LANE_POINTS;
    const WHAT: &'static str = "point";
}

enum Shape {
    Hold,
    Curve(Num),
}

impl<'de> Deserialize<'de> for Shape {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Shape, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = Shape;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("\"hold\" or a curve")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Shape, E> {
                if v == "hold" {
                    Ok(Shape::Hold)
                } else {
                    Err(E::invalid_value(de::Unexpected::Str(v), &self))
                }
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Shape, E> {
                Ok(Shape::Curve(Num(v as f64)))
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Shape, E> {
                Ok(Shape::Curve(Num(v as f64)))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Shape, E> {
                Ok(Shape::Curve(Num(v)))
            }
        }
        d.deserialize_any(V)
    }
}

// -------------------------------------------------------------------- clips

/// A clip from its JSON text.
pub(crate) fn read_clip(text: &str) -> Result<NoteClip, String> {
    struct ClipIn(NoteClip);
    impl<'de> Deserialize<'de> for ClipIn {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<ClipIn, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = ClipIn;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("a clip object")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<ClipIn, A::Error> {
                    let mut instrument = None;
                    let mut touch = 1.0;
                    let mut notes: Option<Vec<Note>> = None;
                    let mut plays = PlaysIn::default();
                    let mut ids: Vec<IdIn> = Vec::new();
                    let mut extras = Extras::new();
                    while let Some(key) = map.next_key::<String>()? {
                        match key.as_str() {
                            "instrument" => {
                                let v: Num = map.next_value()?;
                                let v = v.whole("instrument", 1, SLOT_COUNT as u32);
                                instrument = Some(v.map_err(custom)?);
                            }
                            "touch" => {
                                let v: Num = map.next_value()?;
                                touch = v.float("touch", 0.0, 1.0).map_err(custom)?;
                            }
                            "notes" => notes = Some(map.next_value::<Bounded<Note>>()?.0),
                            "play" => plays = PlaysIn::read(map.next_value::<&RawValue>()?.get()),
                            // Only a snapshot has them: see `write_cmod_snapshot`.
                            "ids" => ids = map.next_value::<Bounded<IdIn>>()?.0,
                            _ => {
                                extras.insert(key, map.next_value::<Value>()?);
                            }
                        }
                    }
                    let mut notes = notes.ok_or_else(|| custom("it has no notes"))?;
                    if ids.len() == notes.len() {
                        for (n, id) in notes.iter_mut().zip(&ids) {
                            n.id = id.0;
                        }
                    }
                    notes.sort_by_key(Note::place);
                    let lost_play = plays.give(&mut notes);
                    notes.sort_by(note_order);
                    Ok(ClipIn(NoteClip {
                        instrument: instrument.ok_or_else(|| custom("it has no instrument"))? as u8,
                        touch,
                        notes,
                        lost_play,
                        rev: 0,
                        extras,
                    }))
                }
            }
            d.deserialize_map(V)
        }
    }
    read::<ClipIn>(text).map(|c| c.0)
}

pub(super) fn push_extras(out: &mut String, extras: &Extras, own: &[&str]) {
    for (k, v) in extras {
        if !own.contains(&k.as_str()) {
            let _ = write!(out, ",{}:{v}", Value::from(k.as_str()));
        }
    }
}

impl NoteClip {
    /// An empty clip of the instrument in `slot` (1-130).
    pub fn new(slot: u8) -> NoteClip {
        NoteClip {
            instrument: slot,
            ..NoteClip::default()
        }
    }

    /// The notes that start at or past `ticks` (the pattern's length): kept and silent.
    pub fn beyond(&self, ticks: u32) -> usize {
        self.notes.len() - self.notes.partition_point(|n| (n.tick as u32) < ticks)
    }

    /// The entries of `play`: where a note is, and how it is played. A plain one is there only to
    /// be counted, before another of its tick and pitch that is not.
    fn plays(&self) -> impl Iterator<Item = &Note> {
        let here = |n: &Note, o: &Note| n.place() == o.place();
        self.notes.iter().enumerate().filter_map(move |(i, n)| {
            let mut from_here = self.notes[i..].iter().take_while(|o| here(n, o));
            from_here.any(|o| !o.play.is_plain()).then_some(n)
        })
    }

    /// The clip as JSON on one line; with `ids`, the notes' ids beside them.
    pub(crate) fn text(&self, ids: bool) -> String {
        let mut out = String::with_capacity(40 + self.notes.len() * 18);
        let _ = write!(out, "{{\"instrument\":{}", self.instrument);
        if self.touch != 1.0 {
            let _ = write!(out, ",\"touch\":{}", number(self.touch));
        }
        out.push_str(",\"notes\":[");
        for (i, n) in self.notes.iter().enumerate() {
            let comma = if i == 0 { "" } else { "," };
            let mute = if n.mute { ",1" } else { "" };
            let _ = write!(
                out,
                "{comma}[{},{},{},{}{mute}]",
                n.tick, n.len, n.pitch, n.vel
            );
        }
        out.push(']');
        if self.notes.iter().any(|n| !n.play.is_plain()) {
            for (i, n) in self.plays().enumerate() {
                let start = if i == 0 { ",\"play\":[" } else { "," };
                let _ = write!(out, "{start}[{},{},{}]", n.tick, n.pitch, n.play.to_json());
            }
            out.push(']');
        }
        if ids {
            out.push_str(",\"ids\":[");
            for (i, n) in self.notes.iter().enumerate() {
                let _ = write!(out, "{}{}", if i == 0 { "" } else { "," }, n.id);
            }
            out.push(']');
        }
        push_extras(
            &mut out,
            &self.extras,
            &["instrument", "touch", "notes", "play", "ids"],
        );
        out.push('}');
        out
    }
}

// -------------------------------------------------------------------- lanes

/// One lane from its JSON text.
pub(crate) fn read_lane(text: &str) -> Result<Lane, String> {
    struct LaneIn(Lane);
    impl<'de> Deserialize<'de> for LaneIn {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<LaneIn, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = LaneIn;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("a lane object")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<LaneIn, A::Error> {
                    let mut target = None;
                    let mut off = false;
                    let mut points: Option<Vec<PointIn>> = None;
                    let mut extras = Extras::new();
                    while let Some(key) = map.next_key::<String>()? {
                        match key.as_str() {
                            "target" => {
                                let text: String = map.next_value()?;
                                target = Some(
                                    Target::parse(&text)
                                        .ok_or_else(|| custom(format!("'{text}' is no target")))?,
                                );
                            }
                            "off" => off = map.next_value()?,
                            "points" => points = Some(map.next_value::<Bounded<PointIn>>()?.0),
                            _ => {
                                extras.insert(key, map.next_value::<Value>()?);
                            }
                        }
                    }
                    let target = target.ok_or_else(|| custom("it has no target"))?;
                    let points = points.ok_or_else(|| custom("it has no points"))?;
                    let (min, max, _) = target.range().unwrap_or((f32::MIN, f32::MAX, 0.0));
                    let mut list = Vec::with_capacity(points.len());
                    for (i, p) in points.into_iter().enumerate() {
                        let value = p
                            .value
                            .float("value", min, max)
                            .map_err(|e| custom(format!("point {i}: {e}")))?;
                        list.push(Point {
                            tick: p.tick,
                            hold: p.hold,
                            curve: p.curve,
                            value,
                            id: 0,
                        });
                    }
                    list.sort_by_key(|p| p.tick);
                    if let Some(two) = list.windows(2).find(|w| w[0].tick == w[1].tick) {
                        return Err(custom(format!("two points on tick {}", two[0].tick)));
                    }
                    Ok(LaneIn(Lane {
                        target,
                        off,
                        points: list,
                        extras,
                    }))
                }
            }
            d.deserialize_map(V)
        }
    }
    read::<LaneIn>(text).map(|l| l.0)
}

/// A track's lanes from the JSON text of the list. A lane that cannot be read is kept among
/// them; only a list that is none (or too long) is refused whole.
pub(crate) fn read_lanes(text: &str) -> Result<Lanes, String> {
    struct LanesIn(Lanes);
    impl<'de> Deserialize<'de> for LanesIn {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<LanesIn, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = LanesIn;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("a list of lanes")
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<LanesIn, A::Error> {
                    let mut out = Lanes::default();
                    while let Some(raw) = seq.next_element::<&'de RawValue>()? {
                        if out.len() == MAX_LANES {
                            return Err(custom(format!("more than {MAX_LANES} lanes")));
                        }
                        let text = raw.get();
                        let lane = read_lane(text).and_then(|lane| {
                            if out.lane(&lane.target).is_some() {
                                Err(format!("a second lane for {}", lane.target))
                            } else {
                                Ok(lane)
                            }
                        });
                        match lane {
                            Ok(lane) => out.list.push(lane),
                            Err(why) => out.kept.push((out.list.len(), Kept::new(text, why))),
                        }
                    }
                    Ok(LanesIn(out))
                }
            }
            d.deserialize_seq(V)
        }
    }
    read::<LanesIn>(text).map(|l| l.0)
}

impl Lane {
    /// A lane for `target` without points.
    pub fn new(target: Target) -> Lane {
        Lane {
            target,
            off: false,
            points: Vec::new(),
            extras: Extras::new(),
        }
    }

    pub(crate) fn text(&self) -> String {
        let mut out = String::with_capacity(48 + self.points.len() * 16);
        let target = Value::from(self.target.to_string());
        let _ = write!(out, "{{\"target\":{target}");
        if self.off {
            out.push_str(",\"off\":true");
        }
        out.push_str(",\"points\":[");
        for (i, p) in self.points.iter().enumerate() {
            let comma = if i == 0 { "" } else { "," };
            let _ = write!(out, "{comma}[{},{}", p.tick, number(p.value));
            if p.hold {
                out.push_str(",\"hold\"");
            } else if p.curve != 0.0 {
                let _ = write!(out, ",{}", number(p.curve));
            }
            out.push(']');
        }
        out.push(']');
        push_extras(&mut out, &self.extras, &["target", "off", "points"]);
        out.push('}');
        out
    }
}

impl Lanes {
    /// How many lanes the file has here, read or not.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.list.len() + self.kept.len()
    }

    pub fn lane(&self, target: &Target) -> Option<&Lane> {
        self.list.iter().find(|l| l.target == *target)
    }

    /// Every point of every lane.
    pub fn points(&self) -> usize {
        self.list.iter().map(|l| l.points.len()).sum()
    }

    pub(crate) fn text(&self) -> String {
        let mut out = String::from("[");
        let mut kept = self.kept.iter().peekable();
        let mut first = true;
        let mut push = |text: &str| {
            if !std::mem::replace(&mut first, false) {
                out.push(',');
            }
            out.push_str(text);
        };
        for (i, lane) in self.list.iter().enumerate() {
            while let Some((_, k)) = kept.next_if(|(at, _)| *at <= i) {
                push(k.text());
            }
            push(&lane.text());
        }
        for (_, k) in kept {
            push(k.text());
        }
        out.push(']');
        out
    }
}

// -------------------------------------------------------------------- meter and studio

/// The fields of a small object of numbers and switches: each known, each once.
struct Fields<'a> {
    what: &'static str,
    map: &'a mut Extras,
}

impl Fields<'_> {
    fn num(&mut self, key: &str) -> Result<Option<Num>, String> {
        match self.map.remove(key) {
            None => Ok(None),
            Some(Value::Number(n)) => Ok(Some(Num(n.as_f64().unwrap_or(f64::NAN)))),
            Some(v) => Err(format!("{}: {key} {} is no number", self.what, brief(&v))),
        }
    }

    fn done(self) -> Result<(), String> {
        match self.map.keys().next() {
            None => Ok(()),
            Some(key) => Err(format!("{}: unknown key '{key}'", self.what)),
        }
    }
}

/// A value for a message, not longer than a line.
pub(crate) fn brief(v: &Value) -> String {
    match v {
        Value::Array(_) => "[..]".to_owned(),
        Value::Object(_) => "{..}".to_owned(),
        Value::String(s) if s.len() > 40 => "\"..\"".to_owned(),
        v => v.to_string(),
    }
}

fn meter_of(value: Value) -> Result<Meter, String> {
    let Value::Object(mut map) = value else {
        return Err(format!("the meter is {}, no object", brief(&value)));
    };
    let mut f = Fields {
        what: "meter",
        map: &mut map,
    };
    let (beat, bar) = (f.num("rowsPerBeat")?, f.num("rowsPerBar")?);
    f.done()?;
    let missing = || "the meter needs rowsPerBeat and rowsPerBar".to_owned();
    Ok(Meter {
        rows_per_beat: beat.ok_or_else(missing)?.whole("rowsPerBeat", 1, 32)? as u8,
        rows_per_bar: bar.ok_or_else(missing)?.whole("rowsPerBar", 1, 256)? as u16,
    })
}

/// A pattern's meter from its JSON text.
pub(crate) fn read_meter(text: &str) -> Result<Meter, String> {
    if text.len() > 4096 {
        return Err("the meter is longer than any meter".to_owned());
    }
    meter_of(read(text)?)
}

fn strip_of(value: Value) -> Result<Option<Strip>, String> {
    let mut map = match value {
        Value::Null => return Ok(None),
        Value::Object(map) => map,
        v => return Err(format!("{} is no strip", brief(&v))),
    };
    let mut f = Fields {
        what: "strip",
        map: &mut map,
    };
    let mut strip = Strip::default();
    for (key, slot, min, max) in [
        ("volume", &mut strip.volume, 0.0, MAX_VOLUME),
        ("pan", &mut strip.pan, -1.0, 1.0),
        ("reverb", &mut strip.reverb, 0.0, 1.0),
        ("chorus", &mut strip.chorus, 0.0, 1.0),
    ] {
        if let Some(v) = f.num(key)? {
            *slot = v.float(key, min, max)?;
        }
    }
    f.done()?;
    Ok(Some(strip))
}

fn returns_of(value: Value) -> Result<Returns, String> {
    let Value::Object(mut map) = value else {
        return Err(format!("the returns are {}, no object", brief(&value)));
    };
    let mut returns = Returns::default();
    if let Some(v) = map.remove("style") {
        let named = |name: &str| REVERB_STYLES.iter().position(|s| *s == name);
        let Some(style) = v.as_str().and_then(named) else {
            return Err(format!("style {} is no room", brief(&v)));
        };
        returns.style = style as u8;
    }
    let mut f = Fields {
        what: "returns",
        map: &mut map,
    };
    for ((key, min, max), slot) in RETURN_FIELDS.into_iter().zip(returns.numbers_mut()) {
        if let Some(v) = f.num(key)? {
            *slot = v.float(key, min, max)?;
        }
    }
    f.done()?;
    Ok(returns)
}

fn output_of(value: Value) -> Result<Output, String> {
    let Value::Object(mut map) = value else {
        return Err(format!("the output is {}, no object", brief(&value)));
    };
    let limiter = match map.remove("limiter") {
        None => true,
        Some(Value::Bool(on)) => on,
        Some(v) => return Err(format!("limiter {} is not true or false", brief(&v))),
    };
    let mut f = Fields {
        what: "output",
        map: &mut map,
    };
    let level = match f.num("level")? {
        Some(v) => v.float("level", 0.0, MAX_OUTPUT_LEVEL)?,
        None => 1.0,
    };
    f.done()?;
    Ok(Output { level, limiter })
}

/// The bytes `value` takes as JSON without spaces; counting stops past `max`.
pub(crate) fn json_len(value: &impl Serialize, max: usize) -> usize {
    struct Count(usize, usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            if self.0 > self.1 {
                return Err(std::io::ErrorKind::StorageFull.into());
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0, max);
    match serde_json::to_writer(&mut count, value) {
        Ok(()) => count.0,
        Err(_) => max + 1,
    }
}

/// The song's studio from its JSON text.
pub(crate) fn read_studio(text: &str) -> Result<Studio, String> {
    // Generous for what its limits allow, however it is indented.
    if text.len() > 256 * MAX_UI_BYTES {
        return Err("the studio is longer than any studio".to_owned());
    }
    struct StripIn(Option<Strip>);
    impl<'de> Deserialize<'de> for StripIn {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<StripIn, D::Error> {
            strip_of(Value::deserialize(d)?)
                .map(StripIn)
                .map_err(custom)
        }
    }
    impl Item<'_> for StripIn {
        const MAX: usize = MAX_TRACKS;
        const WHAT: &'static str = "track";
    }
    struct StudioIn(Studio);
    impl<'de> Deserialize<'de> for StudioIn {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<StudioIn, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = StudioIn;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("a studio object")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<StudioIn, A::Error> {
                    let mut out = Studio::default();
                    while let Some(key) = map.next_key::<String>()? {
                        match key.as_str() {
                            "meter" => {
                                let meter = meter_of(map.next_value()?);
                                out.meter = Some(meter.map_err(custom)?);
                            }
                            "tracks" => {
                                let list = map.next_value::<Bounded<StripIn>>()?.0;
                                out.tracks = list.into_iter().map(|s| s.0).collect();
                            }
                            "returns" => {
                                let returns = returns_of(map.next_value()?);
                                out.returns = Some(returns.map_err(custom)?);
                            }
                            "output" => {
                                let output = output_of(map.next_value()?);
                                out.output = Some(output.map_err(custom)?);
                            }
                            "ui" => {
                                let Value::Object(ui) = map.next_value()? else {
                                    return Err(custom("ui is no object"));
                                };
                                if json_len(&ui, MAX_UI_BYTES) > MAX_UI_BYTES {
                                    return Err(custom(format!(
                                        "ui is more than {MAX_UI_BYTES} bytes"
                                    )));
                                }
                                out.ui = ui.into();
                            }
                            "chains" => {
                                out.chains = Chains::read(map.next_value::<&RawValue>()?.get());
                            }
                            _ => {
                                out.extras.insert(key, map.next_value::<Value>()?);
                            }
                        }
                    }
                    Ok(StudioIn(out))
                }
            }
            d.deserialize_map(V)
        }
    }
    read::<StudioIn>(text).map(|s| s.0)
}

impl Serialize for Meter {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(2))?;
        map.serialize_entry("rowsPerBeat", &self.rows_per_beat)?;
        map.serialize_entry("rowsPerBar", &self.rows_per_bar)?;
        map.end()
    }
}

impl Serialize for Strip {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(4))?;
        map.serialize_entry("volume", &number(self.volume))?;
        map.serialize_entry("pan", &number(self.pan))?;
        map.serialize_entry("reverb", &number(self.reverb))?;
        map.serialize_entry("chorus", &number(self.chorus))?;
        map.end()
    }
}

impl Serialize for Returns {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(6))?;
        map.serialize_entry("style", self.style_name())?;
        for ((key, ..), value) in RETURN_FIELDS.iter().zip(self.numbers()) {
            map.serialize_entry(key, &number(value))?;
        }
        map.end()
    }
}

impl Serialize for Output {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(2))?;
        map.serialize_entry("level", &number(self.level))?;
        map.serialize_entry("limiter", &self.limiter)?;
        map.end()
    }
}

/// The studio of a song whose tracks have these ids.
pub(crate) struct StudioOut<'a>(pub &'a Studio, pub Vec<&'a str>);

impl Serialize for StudioOut<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let StudioOut(studio, ids) = self;
        let mut map = s.serialize_map(None)?;
        if let Some(meter) = &studio.meter {
            map.serialize_entry("meter", meter)?;
        }
        if !studio.tracks.is_empty() {
            map.serialize_entry("tracks", &studio.tracks)?;
        }
        if let Some(returns) = &studio.returns {
            map.serialize_entry("returns", returns)?;
        }
        if let Some(output) = &studio.output {
            map.serialize_entry("output", output)?;
        }
        if !studio.ui.is_empty() {
            map.serialize_entry("ui", &*studio.ui)?;
        }
        if !studio.chains.is_empty() {
            map.serialize_entry("chains", &ChainsOut(&studio.chains, ids))?;
        }
        for (k, v) in &studio.extras {
            const OWN: [&str; 6] = ["meter", "tracks", "returns", "output", "ui", "chains"];
            if !OWN.contains(&k.as_str()) {
                map.serialize_entry(k, v)?;
            }
        }
        map.end()
    }
}

/// A value written as the JSON text it already is.
pub(crate) struct Raw(pub String);

impl Serialize for Raw {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        serde_json::from_str::<&RawValue>(&self.0)
            .map_err(S::Error::custom)?
            .serialize(s)
    }
}

// -------------------------------------------------------------------- the song's

/// The next free id (of a note, a point, a clip of sound), that of an effect, and the next free
/// `rev` of a song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Counters {
    pub id: u32,
    pub effect: u32,
    pub rev: u64,
}

/// Ids above this in a file are given anew: what is left above it is for the edits to come.
pub(super) const MAX_FILE_ID: u32 = 1 << 31;

impl NativeSong {
    /// The meter of a pattern: its own, else the song's.
    pub fn meter(&self, pattern: usize) -> Meter {
        self.patterns
            .get(pattern)
            .and_then(|p| p.meter)
            .unwrap_or_else(|| self.song_meter())
    }

    /// The song's own meter.
    pub fn song_meter(&self) -> Meter {
        self.studio
            .as_ref()
            .and_then(|s| s.meter)
            .unwrap_or_default()
    }

    /// The fretboard a track's notes are fingered on, if it has one.
    pub fn fretboard(&self, track: usize) -> Option<&Fretboard> {
        Some(&self.tab.as_ref()?.track(track)?.board)
    }

    /// The strip of a track.
    pub fn strip(&self, track: usize) -> Strip {
        self.studio
            .as_ref()
            .and_then(|s| s.tracks.get(track).copied().flatten())
            .unwrap_or_default()
    }

    /// The effects all tracks send to.
    pub fn returns(&self) -> Returns {
        self.studio
            .as_ref()
            .and_then(|s| s.returns)
            .unwrap_or_default()
    }

    /// The song's output stage, if it has one.
    pub fn output(&self) -> Option<Output> {
        self.studio.as_ref().and_then(|s| s.output)
    }

    /// Notes in all clips and points in all lanes.
    pub fn note_and_point_count(&self) -> (usize, usize) {
        let mut count = (0, 0);
        for t in self.patterns.iter().flat_map(|p| &p.tracks) {
            count.0 += t.clip.as_ref().map_or(0, |c| c.notes.len());
            count.1 += t.lanes.as_ref().map_or(0, |l| l.points());
        }
        count
    }

    /// Turns what is over the limits that hold for a whole song into text that is kept and
    /// not played: clips past [`MAX_SONG_NOTES`], lanes past [`MAX_SONG_POINTS`] and lanes of
    /// more than [`MAX_PARAM_TARGETS`] parameters of an instrument on a track.
    pub(crate) fn hold_to_limits(&mut self) {
        let (notes, points) = self.note_and_point_count();
        // (A track of one pattern has at most 32 lanes: only several can pass the 64.)
        let many = self
            .patterns
            .iter()
            .flat_map(|p| &p.tracks)
            .filter_map(|t| t.lanes.as_ref())
            .map(|l| l.list.len())
            .sum::<usize>()
            > MAX_PARAM_TARGETS;
        if notes <= MAX_SONG_NOTES && points <= MAX_SONG_POINTS && !many {
            return;
        }
        let (mut notes, mut points) = (0, 0);
        let mut targets: HashMap<(usize, u8), HashSet<Target>> = HashMap::new();
        for pattern in &mut self.patterns {
            for t in 0..pattern.tracks.len() {
                let track = &pattern.tracks[t];
                if let Some(clip) = &track.clip {
                    if notes + clip.notes.len() > MAX_SONG_NOTES {
                        let why = format!("more than {MAX_SONG_NOTES} notes in the song");
                        let kept = Kept::new(&clip.text(false), why);
                        let track = &mut Arc::make_mut(pattern).tracks[t];
                        track.clip = None;
                        track.kept.get_or_insert_default().clip = Some(kept);
                    } else {
                        notes += clip.notes.len();
                    }
                }
                let Some(lanes) = &pattern.tracks[t].lanes else {
                    continue;
                };
                let mut over = Vec::new();
                for (i, lane) in lanes.list.iter().enumerate() {
                    if points + lane.points.len() > MAX_SONG_POINTS {
                        over.push((i, format!("more than {MAX_SONG_POINTS} points in the song")));
                        continue;
                    }
                    if let Some(slot) = lane.target.slot() {
                        let held = targets.entry((t, slot)).or_default();
                        if held.len() == MAX_PARAM_TARGETS && !held.contains(&lane.target) {
                            over.push((
                                i,
                                format!(
                                    "the track moves more than {MAX_PARAM_TARGETS} parameters of instrument {slot}"
                                ),
                            ));
                            continue;
                        }
                        held.insert(lane.target.clone());
                    }
                    points += lane.points.len();
                }
                if over.is_empty() {
                    continue;
                }
                if let Some(lanes) = &mut Arc::make_mut(pattern).tracks[t].lanes {
                    let lanes = Arc::make_mut(lanes);
                    // From the last: the places of those before stay.
                    for (i, why) in over.into_iter().rev() {
                        lanes.keep(i, why);
                    }
                }
            }
        }
    }

    /// Gives every note, point and clip of sound that has none an id, and every clip of notes,
    /// every set of lanes, every fretboard and the recorded sound a `rev`. What
    /// has one keeps it, unless two share one or it leaves no room for more: then all are
    /// given anew. The effects are given to their tracks and numbered likewise. Returns the next
    /// free ones.
    pub(crate) fn number_notes(&mut self) -> Counters {
        let mut ids: Vec<u32> = Vec::new();
        let mut revs: Vec<u64> = Vec::new();
        for t in self.patterns.iter().flat_map(|p| &p.tracks) {
            if let Some(clip) = &t.clip {
                revs.push(clip.rev);
                ids.extend(clip.notes.iter().map(|n| n.id));
            }
            if let Some(lanes) = &t.lanes {
                revs.push(lanes.rev);
                ids.extend(lanes.list.iter().flat_map(|l| &l.points).map(|p| p.id));
            }
        }
        if let Some(audio) = &self.audio {
            revs.push(audio.rev);
            ids.extend(audio.clips.iter().map(|c| c.id));
        }
        revs.extend(self.tab.iter().flat_map(|t| &t.tracks).map(|t| t.rev));
        /// Whether some are missing, and the first one after those there are; `None` for that
        /// if they cannot stay.
        fn left<T: Ord + Copy>(all: &mut Vec<T>, zero: T, most: T) -> (bool, Option<Option<T>>) {
            let count = all.len();
            all.retain(|v| *v != zero);
            all.sort_unstable();
            let missing = all.len() < count;
            let good = all.windows(2).all(|w| w[0] != w[1]) && all.last().is_none_or(|l| *l < most);
            (missing, good.then(|| all.last().copied()))
        }
        let (some_ids, last_id) = left(&mut ids, 0, MAX_FILE_ID);
        let (some_revs, last_rev) = left(&mut revs, 0, u64::MAX / 2);
        let mut next = Counters {
            id: last_id.flatten().map_or(1, |i| i + 1),
            effect: self.settle_chains(),
            rev: last_rev.flatten().map_or(1, |r| r + 1),
        };
        let (all_ids, all_revs) = (last_id.is_none(), last_rev.is_none());
        if !(some_ids || some_revs || all_ids || all_revs) {
            return next;
        }
        for pattern in &mut self.patterns {
            if !pattern
                .tracks
                .iter()
                .any(|t| t.clip.is_some() || t.lanes.is_some())
            {
                continue;
            }
            for t in &mut Arc::make_mut(pattern).tracks {
                if let Some(clip) = &mut t.clip {
                    let clip = Arc::make_mut(clip);
                    for n in clip.notes.iter_mut().filter(|n| all_ids || n.id == 0) {
                        n.id = next.id();
                    }
                    if all_revs || clip.rev == 0 {
                        clip.rev = next.rev();
                    }
                }
                if let Some(lanes) = &mut t.lanes {
                    let lanes = Arc::make_mut(lanes);
                    let points = lanes.list.iter_mut().flat_map(|l| &mut l.points);
                    for p in points.filter(|p| all_ids || p.id == 0) {
                        p.id = next.id();
                    }
                    if all_revs || lanes.rev == 0 {
                        lanes.rev = next.rev();
                    }
                }
            }
        }
        if let Some(audio) = &mut self.audio {
            let audio = Arc::make_mut(audio);
            for c in audio.clips.iter_mut().filter(|c| all_ids || c.id == 0) {
                c.id = next.id();
            }
            if all_revs || audio.rev == 0 {
                audio.rev = next.rev();
            }
        }
        if let Some(tab) = &mut self.tab {
            if all_revs || tab.tracks.iter().any(|t| t.rev == 0) {
                for t in &mut Arc::make_mut(tab).tracks {
                    if all_revs || t.rev == 0 {
                        t.rev = next.rev();
                    }
                }
            }
        }
        next
    }
}

impl Counters {
    pub fn id(&mut self) -> u32 {
        let id = self.id;
        self.id = self.id.wrapping_add(1).max(1);
        id
    }

    /// The id of a new effect.
    #[cfg(feature = "native-edit")]
    pub fn effect(&mut self) -> u32 {
        let id = self.effect;
        self.effect = self.effect.wrapping_add(1).max(1);
        id
    }

    pub fn rev(&mut self) -> u64 {
        let rev = self.rev;
        self.rev += 1;
        rev
    }
}

impl Lanes {
    /// Lane `i` becomes text that is kept and not played.
    fn keep(&mut self, i: usize, why: String) {
        let lane = self.list.remove(i);
        // Those with `i` lanes before them came before this one, the others after it.
        let place = self.kept.partition_point(|(at, _)| *at <= i);
        for (at, _) in &mut self.kept[place..] {
            *at -= 1;
        }
        self.kept.insert(place, (i, Kept::new(&lane.text(), why)));
    }
}

/// Notes in the order a clip has them.
pub(crate) fn note_order(a: &Note, b: &Note) -> std::cmp::Ordering {
    let key = |n: &Note| (n.tick, n.pitch, n.play.string);
    key(a).cmp(&key(b))
}

// What only an edit needs.
#[cfg(feature = "native-edit")]
impl Lanes {
    /// Takes lane `i` out; what is kept unread around it keeps its place.
    pub(crate) fn take(&mut self, i: usize) {
        self.list.remove(i);
        for (at, _) in &mut self.kept {
            if *at > i {
                *at -= 1;
            }
        }
    }

    /// Forgets the unread lanes whose text names `target`.
    pub(crate) fn drop_kept(&mut self, target: &str) {
        self.kept.retain(|(_, k)| k.target() != target);
    }
}

#[cfg(feature = "native-edit")]
impl Kept {
    /// The `target` an unread lane names, or nothing.
    pub(crate) fn target(&self) -> String {
        #[derive(serde::Deserialize)]
        struct Named {
            target: String,
        }
        serde_json::from_str::<Named>(&self.text)
            .map(|n| n.target)
            .unwrap_or_default()
    }
}
