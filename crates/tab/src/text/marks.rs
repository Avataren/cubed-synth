//! What stands in brackets behind a note: `(hammer vibrato bend=2)`. The names are those of the
//! document's `play`, and the short ones of text tabs are read too.

use cubed_tracker::native::tab::{
    Bend, BendPoint, Damp, Harmonic, Mark, Play, Reach, Shake, SlideIn, SlideOut, Strike, Stroke,
    BEND_PARTS, MAX_LATE,
};

use super::value::{self, Length};
use crate::frac::Frac;
use crate::stretch::TabNote;

/// Ticks between two strings of a strummed chord if nothing else is said.
const STRUM: u16 = 20;

/// What the marks of a note or of a beat say.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Marks {
    /// What they change, in their order: `bend=2` of a beat and `vibrato` of a note.
    changes: Vec<Change>,
    pub len: Option<Length>,
    /// Ticks the note is off its beat's place.
    pub at: i32,
    pub vel: Option<u8>,
    pub silent: bool,
    pub tie: bool,
    /// The way of the hand over the strings, and the ticks from one to the next.
    pub strum: Option<(Stroke, u16)>,
}

#[derive(Clone, Debug, PartialEq)]
enum Change {
    Reach(Reach),
    SlideIn(SlideIn),
    SlideOut(SlideOut),
    Bend(Bend),
    Vibrato(Shake),
    Damp(Damp),
    Harmonic(Harmonic, u8),
    /// The fret a natural harmonic is touched over.
    Over(u8),
    Strike(Strike),
    Stroke(Stroke),
    Mark(Mark),
    Ring,
    Staccato,
    Grace,
    Late(Length),
    Tremolo(Length),
    Trill(i8, Length),
}

/// What a mark makes of a velocity that is not given.
pub(super) fn louder(vel: u8, mark: Mark) -> u8 {
    let by = match mark {
        Mark::None => 0,
        Mark::Ghost => -36,
        Mark::Accent => 16,
        Mark::Heavy => 27,
    };
    (vel as i32 + by).clamp(1, 127) as u8
}

impl Marks {
    /// These, and then those of a note: what both say, the note's own says last.
    pub fn with(&self, own: &Marks) -> Marks {
        let mut all = self.clone();
        all.changes.extend(own.changes.iter().cloned());
        all.len = own.len.or(self.len);
        all.at = if own.at != 0 { own.at } else { self.at };
        all.vel = own.vel.or(self.vel);
        all.silent |= own.silent;
        all.tie |= own.tie;
        all.strum = own.strum.or(self.strum);
        all
    }

    /// What of it makes a note's [`Play`], and its velocity in a tab of this one.
    pub fn play(&self, velocity: u8, quarter: u32) -> Result<(Play, u8), String> {
        let mut play = Play::default();
        let ticks = |length: &Length| length.after(Frac::ZERO, quarter).round();
        for change in &self.changes {
            match change {
                Change::Reach(x) => play.reach = *x,
                Change::SlideIn(x) => play.slide_in = *x,
                Change::SlideOut(x) => play.slide_out = *x,
                Change::Bend(x) => play.bend = *x,
                Change::Vibrato(x) => play.vibrato = *x,
                Change::Damp(x) => play.damp = *x,
                Change::Harmonic(x, partial) => {
                    (play.harmonic, play.partial, play.over) = (*x, *partial, 0);
                }
                Change::Over(fret) if play.harmonic == Harmonic::None => {
                    if !play.touch(*fret) {
                        return Err(format!("no harmonic is over fret {fret}"));
                    }
                }
                Change::Over(fret) => {
                    play.over = *fret;
                    if !play.has_place() {
                        return Err(format!("over={fret} is no place of this harmonic"));
                    }
                }
                Change::Strike(x) => play.strike = *x,
                Change::Stroke(x) => play.stroke = *x,
                Change::Mark(x) => play.mark = *x,
                Change::Ring => play.ring = true,
                Change::Staccato => play.staccato = true,
                Change::Grace => play.grace = true,
                Change::Late(x) => {
                    let ticks = ticks(x);
                    if !(0..=MAX_LATE as i64).contains(&ticks) {
                        return Err(format!("late= is at most {MAX_LATE}tk"));
                    }
                    play.late = ticks as u16;
                }
                Change::Tremolo(x) => {
                    let ticks = ticks(x);
                    if !(20..=960).contains(&ticks) {
                        return Err("tremolo= is a length from 20tk to 960tk, as t".to_owned());
                    }
                    play.tremolo = ticks as u16;
                }
                Change::Trill(to, x) => {
                    let ticks = ticks(x);
                    if !(20..=960).contains(&ticks) {
                        return Err("a trill's notes last from 20tk to 960tk each".to_owned());
                    }
                    (play.trill, play.trill_ticks) = (*to, ticks as u16);
                }
            }
        }
        let vel = self.vel.unwrap_or_else(|| louder(velocity, play.mark));
        Ok((play, vel))
    }

    /// Reads what stands between the brackets.
    pub fn read(text: &str) -> Result<Marks, String> {
        let mut out = Marks::default();
        // `bend = 2` and `bend=0:0, 0.5:2` are one mark each, and commas may stand between marks.
        let mut words: Vec<String> = Vec::new();
        let mut points = false;
        for word in text.split([' ', '\t', ';']).filter(|w| !w.is_empty()) {
            for (i, one) in word.split(',').enumerate() {
                let number = one.starts_with(|c: char| c.is_ascii_digit());
                let last = words.last_mut();
                match last {
                    Some(last) if number && (i > 0 || points) && last.contains(':') => {
                        last.push(',');
                        last.push_str(one);
                    }
                    Some(last) if last.ends_with('=') || one.starts_with('=') => last.push_str(one),
                    // `bend=1 1/2`
                    Some(last) if number && one.contains('/') && last.contains('=') => {
                        last.push(' ');
                        last.push_str(one);
                    }
                    _ if one.is_empty() => {}
                    _ => words.push(one.to_owned()),
                }
            }
            points = word.ends_with(',');
        }
        for word in &words {
            out.add(word)?;
        }
        Ok(out)
    }

    fn add(&mut self, word: &str) -> Result<(), String> {
        let (name, value) = match word.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (word, None),
        };
        let given = value.unwrap_or("");
        let wrong = |is: &str| format!("'{word}': {name}= is {is}");
        let length = |usual: &str| match value {
            None | Some("") => value::read(usual).ok_or_else(|| wrong("a length")),
            Some(text) => value::read(text).ok_or_else(|| wrong("a length as q, e, s, t or 60tk")),
        };
        let lower = name.to_ascii_lowercase();
        let mut alone = true;
        // The few letters that mean something else as capitals.
        let change = match name {
            "S" => Change::Reach(Reach::Shift),
            _ => match lower.as_str() {
                "" => return Ok(()),
                "hammer" | "h" | "p" | "pull" | "hammer-on" | "pull-off" | "legato" => {
                    Change::Reach(Reach::Hammer)
                }
                "slide" | "s" | "legato-slide" => Change::Reach(Reach::Slide),
                "shift" | "shift-slide" => Change::Reach(Reach::Shift),
                "in" | "slidein" | "slide-in" => {
                    alone = false;
                    Change::SlideIn(match given {
                        "" | "below" | "up" | "/" => SlideIn::Below,
                        "above" | "down" | "\\" => SlideIn::Above,
                        _ => return Err(wrong("below or above")),
                    })
                }
                "out" | "slideout" | "slide-out" => {
                    alone = false;
                    Change::SlideOut(match given {
                        "" | "down" | "\\" => SlideOut::Down,
                        "up" | "/" => SlideOut::Up,
                        _ => return Err(wrong("down or up")),
                    })
                }
                "bend" | "b" | "release" | "prebend" | "prebend-release" => {
                    alone = false;
                    let shape = if lower == "b" { "bend" } else { &lower };
                    let given = if given.is_empty() { "2" } else { given };
                    let bend = read_bend(shape, given).ok_or_else(|| {
                        wrong(
                            "semitones to 12 (2, 1, 0.5), or full, half, 1/2, 1 1/2, or up to 8 \
                             points in order as 0:0,0.5:2,1:0 (where in the note 0-1 : semitones)",
                        )
                    })?;
                    Change::Bend(bend)
                }
                "vibrato" | "vib" | "v" | "~" => {
                    alone = false;
                    Change::Vibrato(match given {
                        "" | "slight" => Shake::Slight,
                        "wide" => Shake::Wide,
                        _ => return Err(wrong("slight or wide")),
                    })
                }
                "~~" | "wide" => Change::Vibrato(Shake::Wide),
                "palm" | "pm" | "p.m." | "palm-mute" | "m" => Change::Damp(Damp::Palm),
                "dead" | "x" => Change::Damp(Damp::Dead),
                "harmonic" | "natural" | "artificial" | "pinch" | "tapped" | "nh" | "ah" | "ph"
                | "th" => {
                    alone = false;
                    let (kind, partial) = match (lower.as_str(), given.split_once(':')) {
                        ("harmonic", None) if !given.is_empty() => (given, ""),
                        ("harmonic", Some(both)) => both,
                        ("harmonic", None) => ("natural", ""),
                        (kind, _) => (kind, given),
                    };
                    let kind = match kind {
                        "natural" | "nh" => Harmonic::Natural,
                        "artificial" | "ah" => Harmonic::Artificial,
                        "pinch" | "ph" => Harmonic::Pinch,
                        "tapped" | "th" => Harmonic::Tapped,
                        _ => {
                            return Err(wrong(
                                "natural, artificial, pinch or tapped, with the overtone \
                                 (2 the octave) as pinch:3",
                            ))
                        }
                    };
                    let partial = match partial {
                        "" => 2,
                        _ => partial
                            .parse()
                            .ok()
                            .filter(|n| (2..=16).contains(n))
                            .ok_or_else(|| wrong("an overtone from 2 (the octave) to 16"))?,
                    };
                    Change::Harmonic(kind, partial)
                }
                "over" => {
                    alone = false;
                    let fret = given.parse().ok().filter(|n| (1..=36).contains(n));
                    Change::Over(fret.ok_or_else(|| wrong("a fret from 1 to 36, as over=19"))?)
                }
                "tap" | "t" => Change::Strike(Strike::Tap),
                "slap" => Change::Strike(Strike::Slap),
                "pop" => Change::Strike(Strike::Pop),
                "down" => Change::Stroke(Stroke::Down),
                "up" => Change::Stroke(Stroke::Up),
                "ghost" | "g" => Change::Mark(Mark::Ghost),
                "accent" | "a" | ">" => Change::Mark(Mark::Accent),
                "heavy" | "marcato" | "^" => Change::Mark(Mark::Heavy),
                "ring" | "r" | "let-ring" => Change::Ring,
                "staccato" => Change::Staccato,
                "grace" => Change::Grace,
                "late" => {
                    alone = false;
                    // (A bare number is ticks.)
                    Change::Late(match given.parse() {
                        Ok(ticks) => Length::Ticks(ticks),
                        Err(_) => length("20tk")?,
                    })
                }
                "tremolo" => {
                    alone = false;
                    Change::Tremolo(length("t")?)
                }
                "trill" | "tr" => {
                    alone = false;
                    let is = "semitones up or down to 12, and each note's length, as 2:t";
                    let (to, each) = given.split_once(':').unwrap_or((given, "t"));
                    let to = to.strip_prefix('+').unwrap_or(to).parse().ok();
                    let to = to.filter(|n: &i8| *n != 0 && (-12..=12).contains(n));
                    let to = to.ok_or_else(|| wrong(is))?;
                    Change::Trill(to, value::read(each).ok_or_else(|| wrong(is))?)
                }
                _ => return self.add_other(word, &lower, value),
            },
        };
        if alone && value.is_some() {
            return Err(format!("'{word}': {name} has no ="));
        }
        self.changes.push(change);
        Ok(())
    }

    /// The marks that are not of a [`Play`].
    fn add_other(&mut self, word: &str, name: &str, value: Option<&str>) -> Result<(), String> {
        let given = value.unwrap_or("");
        let wrong = |is: &str| Err(format!("'{word}': {name}= is {is}"));
        match name {
            "vel" | "velocity" => match given.parse() {
                Ok(vel @ 1..=127) => self.vel = Some(vel),
                _ => return wrong("1 to 127"),
            },
            "len" | "for" => match value::read(given) {
                Some(len) => self.len = Some(len),
                None => return wrong("a length as q, e., h+e or 117tk"),
            },
            "at" => {
                let ticks = given.strip_suffix("tk").unwrap_or(given);
                let ticks = ticks.strip_prefix('+').unwrap_or(ticks);
                match ticks.parse::<i32>() {
                    Ok(ticks) if ticks.abs() < 61_440 => self.at = ticks,
                    _ => return wrong("ticks before or after the beat, as +15tk or -15tk"),
                }
            }
            "strum" => {
                let (way, each) = given.split_once(':').unwrap_or((given, ""));
                let way = match way {
                    "" | "down" => Stroke::Down,
                    "up" => Stroke::Up,
                    _ => return wrong("down or up, with the ticks between two strings as down:20"),
                };
                let each = each.strip_suffix("tk").unwrap_or(each);
                let each = match each {
                    "" => STRUM,
                    _ => match each.parse() {
                        Ok(each @ 1..=MAX_LATE) => each,
                        _ => return wrong("down or up, with the ticks between two strings"),
                    },
                };
                self.strum = Some((way, each));
            }
            "silent" => self.silent = true,
            "tie" => self.tie = true,
            "mute" | "muted" => {
                return Err(format!(
                    "'{word}': is it palm (palm mute), dead (x) or silent (not played)?"
                ))
            }
            _ => {
                let near = NAMES.iter().map(|n| (distance(name, n), n)).min();
                let near = near.filter(|(far, n)| *far <= 1 + n.len() / 3);
                let meant = near.map_or(String::new(), |(_, n)| format!(" (is it {n}?)"));
                return Err(format!(
                    "'{word}' is no mark{meant}; there are {}",
                    NAMES.join(" ")
                ));
            }
        }
        Ok(())
    }
}

/// The marks as the writer spells them.
const NAMES: [&str; 34] = [
    "hammer",
    "slide",
    "shift",
    "in=",
    "out=",
    "bend=",
    "release=",
    "prebend=",
    "prebend-release=",
    "vibrato",
    "palm",
    "dead",
    "harmonic=",
    "over=",
    "tap",
    "slap",
    "pop",
    "down",
    "up",
    "strum=",
    "ghost",
    "accent",
    "heavy",
    "ring",
    "staccato",
    "grace",
    "late=",
    "tremolo=",
    "trill=",
    "tie",
    "vel=",
    "len=",
    "at=",
    "silent",
];

/// How many letters are to be changed to make one word of another.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.trim_end_matches('=').chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, c) in a.chars().take(64).enumerate() {
        let mut before = row[0];
        row[0] = i + 1;
        for (j, d) in b.iter().enumerate() {
            let other = before + usize::from(c != *d);
            before = row[j + 1];
            row[j + 1] = other.min(before + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

/// The shapes of a bend that have a name, of so many cents.
fn shape(name: &str, cents: i16) -> Option<Bend> {
    let points: &[(u8, i16)] = match name {
        "bend" => &[(0, 0), (60, cents)],
        "release" => &[(0, 0), (60, cents), (120, cents), (180, 0)],
        "prebend" => &[(0, cents)],
        "prebend-release" => &[(0, cents), (60, cents), (180, 0)],
        _ => return None,
    };
    let points: Vec<BendPoint> = points
        .iter()
        .map(|&(at, cents)| BendPoint { at, cents })
        .collect();
    Bend::new(&points)
}

fn read_bend(name: &str, text: &str) -> Option<Bend> {
    let cents = |text: &str| -> Option<i16> {
        let far = cubed_tracker::native::tab::MAX_NOTE_BEND as f64;
        let semitones = match text {
            "full" => 2.0,
            "half" => 1.0,
            "quarter" => 0.5,
            _ if text.contains('/') => 2.0 * steps(text)?,
            _ => text.parse::<f64>().ok()?,
        };
        (-far..=far)
            .contains(&semitones)
            .then(|| (semitones * 100.0).round() as i16)
    };
    if !text.contains(':') {
        return shape(name, cents(text)?);
    }
    let points: Option<Vec<BendPoint>> = text
        .split(',')
        .filter(|p| !p.is_empty())
        .map(|point| {
            let (at, to) = point.split_once(':')?;
            let at = at.parse::<f64>().ok().filter(|x| (0.0..=1.0).contains(x))?;
            Some(BendPoint {
                at: (at * BEND_PARTS as f64).round() as u8,
                cents: cents(to)?,
            })
        })
        .collect();
    Bend::new(&points?)
}

/// `1/2`, `1 1/2`, `-1/4`: the whole tones that tab books write over an arrow.
fn steps(text: &str) -> Option<f64> {
    let (sign, text) = match text.strip_prefix('-') {
        Some(text) => (-1.0, text),
        None => (1.0, text),
    };
    let (whole, part) = text.split_once(' ').unwrap_or(("0", text));
    let whole: u8 = whole.parse().ok()?;
    let (n, d) = part.split_once('/')?;
    let (n, d): (u8, u8) = (n.parse().ok()?, d.parse().ok()?);
    (n < d && whole < 7).then(|| sign * (whole as f64 + n as f64 / d as f64))
}

/// A number with so many places at most.
fn number(v: f64, places: usize) -> String {
    let text = format!("{v:.places$}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text {
        "-0" => "0".to_owned(),
        _ => text.to_owned(),
    }
}

fn write_bend(bend: &Bend) -> String {
    let points = bend.points();
    let most = points.iter().max_by_key(|p| p.cents.abs());
    let cents = most.map_or(0, |p| p.cents);
    for name in ["bend", "release", "prebend", "prebend-release"] {
        if shape(name, cents) == Some(*bend) {
            return format!("{name}={}", number(cents as f64 / 100.0, 2));
        }
    }
    let points: Vec<String> = points
        .iter()
        .map(|p| {
            let at = p.at as f64 / BEND_PARTS as f64;
            format!("{}:{}", number(at, 3), number(p.cents as f64 / 100.0, 2))
        })
        .collect();
    format!("bend={}", points.join(","))
}

/// A length on its own.
fn length(ticks: u16, quarter: u32) -> String {
    match value::step(Frac::ZERO, ticks as u32, quarter, "") {
        Some(one) => one.text.clone(),
        None => format!("{ticks}tk"),
    }
}

/// `strum=down`, with its ticks if they are not the usual ones.
pub(super) fn write_strum(way: Stroke, each: u16) -> String {
    let name = way.name().unwrap_or("down");
    match each {
        STRUM => format!("strum={name}"),
        _ => format!("strum={name}:{each}"),
    }
}

/// The marks of a note, but for its place and length. `velocity`: the one of a note that says
/// none. `harmonic`: false where the note's place says it already.
pub(super) fn write(note: &TabNote, velocity: u8, quarter: u32, harmonic: bool) -> Vec<String> {
    let play = &note.play;
    let mut out: Vec<String> = Vec::new();
    let mut put = |text: Option<&str>| out.extend(text.map(str::to_owned));
    put(play.reach.name());
    put(play.slide_in.name().map(|x| format!("in={x}")).as_deref());
    if !play.bend.is_none() {
        put(Some(&write_bend(&play.bend)));
    }
    put(match play.vibrato {
        Shake::None => None,
        Shake::Slight => Some("vibrato"),
        Shake::Wide => Some("vibrato=wide"),
    });
    put(play.slide_out.name().map(|x| format!("out={x}")).as_deref());
    put(play.damp.name());
    if let Some(name) = play.harmonic.name().filter(|_| harmonic) {
        put(Some(&match play.partial {
            0 | 2 => format!("harmonic={name}"),
            n => format!("harmonic={name}:{n}"),
        }));
        if play.over > 0 {
            put(Some(&format!("over={}", play.over)));
        }
    }
    put(play.strike.name());
    put(play.stroke.name());
    put(play.mark.name());
    put(play.ring.then_some("ring"));
    put(play.staccato.then_some("staccato"));
    put(play.grace.then_some("grace"));
    if play.late > 0 {
        put(Some(&format!("late={}tk", play.late)));
    }
    if play.tremolo > 0 {
        put(Some(&format!("tremolo={}", length(play.tremolo, quarter))));
    }
    if play.trill != 0 {
        let each = length(play.trill_ticks, quarter);
        put(Some(&format!("trill={}:{each}", play.trill)));
    }
    if note.vel != louder(velocity, play.mark) {
        put(Some(&format!("vel={}", note.vel)));
    }
    put(note.mute.then_some("silent"));
    out
}
