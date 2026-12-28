//! How a note is played ([`Play`]): 16 bytes, and 4 for each point of its bend.
//!
//! `u8`: the string; how it is reached; the slides in and out; the vibrato; what damps it; the
//! harmonic (3 bits) and its partial; what strikes it (3 bits) and the stroke; the mark (3 bits),
//! ring and staccato (a bit each); grace (a bit) and the number of points. `u16`: late; tremolo;
//! the trill's semitones and 16 (5 bits), and its ticks. A point: its place, 0 (`u8`), its cents
//! (`i16`). A choice is its place in the type's `ALL`, from 1 on, and 0 for nothing. What only a
//! tab shows (`over`) is not sent.

use cubed_tracker::native::tab::{
    Bend, BendPoint, Damp, Harmonic, Mark, Play, Reach, Shake, SlideIn, SlideOut, Strike, Stroke,
    MAX_LATE, MAX_STRINGS,
};

use super::song::MALFORMED;
use super::{Reader, WireError, Writer};

fn number<T: Copy + PartialEq>(all: &[(T, &str)], what: T) -> u8 {
    all.iter()
        .position(|x| x.0 == what)
        .map_or(0, |i| i as u8 + 1)
}

fn choice<T: Copy + Default>(all: &[(T, &str)], number: u8) -> Result<T, WireError> {
    match number.checked_sub(1) {
        None => Ok(T::default()),
        Some(i) => all.get(i as usize).map(|x| x.0).ok_or(MALFORMED),
    }
}

pub(super) fn encode(w: &mut Writer, play: &Play) {
    let points = play.bend.points();
    for byte in [
        play.string,
        number(Reach::ALL, play.reach),
        number(SlideIn::ALL, play.slide_in),
        number(SlideOut::ALL, play.slide_out),
        number(Shake::ALL, play.vibrato),
        number(Damp::ALL, play.damp),
        number(Harmonic::ALL, play.harmonic) | play.partial << 3,
        number(Strike::ALL, play.strike) | number(Stroke::ALL, play.stroke) << 3,
        number(Mark::ALL, play.mark) | (play.ring as u8) << 3 | (play.staccato as u8) << 4,
        play.grace as u8 | (points.len() as u8) << 1,
    ] {
        w.u8(byte);
    }
    w.u16(play.late);
    w.u16(play.tremolo);
    // (Twelve semitones up or down, and up to 960 ticks.)
    w.u16((play.trill as i16 + 16) as u16 & 31 | play.trill_ticks << 5);
    for point in points {
        w.u8(point.at);
        w.u8(0);
        w.u16(point.cents as u16);
    }
}

pub(super) fn decode(r: &mut Reader) -> Result<Play, WireError> {
    let mut b = [0u8; 10];
    for byte in &mut b {
        *byte = r.u8()?;
    }
    let (late, tremolo, trill) = (r.u16()?, r.u16()?, r.u16()?);
    let mut points = [BendPoint::default(); 8];
    let count = (b[9] >> 1) as usize;
    for point in points.get_mut(..count).ok_or(MALFORMED)? {
        point.at = r.u8()?;
        r.u8()?;
        point.cents = r.u16()? as i16;
    }
    let play = Play {
        string: b[0],
        reach: choice(Reach::ALL, b[1])?,
        slide_in: choice(SlideIn::ALL, b[2])?,
        slide_out: choice(SlideOut::ALL, b[3])?,
        bend: Bend::new(&points[..count]).ok_or(MALFORMED)?,
        vibrato: choice(Shake::ALL, b[4])?,
        damp: choice(Damp::ALL, b[5])?,
        harmonic: choice(Harmonic::ALL, b[6] & 7)?,
        partial: b[6] >> 3,
        over: 0,
        strike: choice(Strike::ALL, b[7] & 7)?,
        stroke: choice(Stroke::ALL, b[7] >> 3)?,
        mark: choice(Mark::ALL, b[8] & 7)?,
        ring: b[8] & 8 != 0,
        staccato: b[8] & 16 != 0,
        grace: b[9] & 1 != 0,
        late,
        tremolo,
        trill: (trill & 31) as i8 - 16,
        trill_ticks: trill >> 5,
    };
    let struck_again = |ticks: u16| (20..=960).contains(&ticks);
    let good = play.string as usize <= MAX_STRINGS
        && play.partial <= 16
        && (play.partial >= 2) == (play.harmonic != Harmonic::None)
        && play.late <= MAX_LATE
        && (play.tremolo == 0 || struck_again(play.tremolo))
        && (-12..=12).contains(&play.trill)
        && match play.trill {
            0 => play.trill_ticks == 0,
            _ => struck_again(play.trill_ticks),
        }
        && b[8] < 32;
    if good {
        Ok(play)
    } else {
        Err(MALFORMED)
    }
}
