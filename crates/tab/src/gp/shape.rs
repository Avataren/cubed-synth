//! What the versions of Guitar Pro say in different words, as a [`Play`].

use cubed_tracker::native::tab::{
    overtone, Bend, BendPoint, Harmonic, Mark, Play, BEND_PARTS, MAX_BEND_POINTS, MAX_NOTE_BEND,
};

use crate::harmonic::{overtone_over, touch};

/// The velocity of a dynamic from `ppp` (1) to `fff` (8).
pub(crate) fn dynamic(n: i32) -> u8 {
    (15 + 16 * (n.clamp(1, 8) - 1)) as u8
}

/// The velocity of a note with a mark.
pub(crate) fn marked(vel: u8, mark: Mark) -> u8 {
    let by = match mark {
        Mark::None => 0,
        Mark::Ghost => -36,
        Mark::Accent => 16,
        Mark::Heavy => 27,
    };
    (vel as i32 + by).clamp(1, 127) as u8
}

/// A bend through points `(where in the note 0-1, cents)`. Those that lie on the line between
/// their neighbours say nothing, and of more than eight the ones that say least are left out.
pub(crate) fn bend(points: &[(f32, f32)]) -> Bend {
    let far = MAX_NOTE_BEND * 100.0;
    let mut points: Vec<(f32, f32)> = points
        .iter()
        .filter(|p| p.0.is_finite() && p.1.is_finite())
        .map(|p| (p.0.clamp(0.0, 1.0), p.1.clamp(-far, far)))
        .take(4096)
        .collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The first before the note's start and the last after its end say nothing either.
    let off = |points: &[(f32, f32)], i: usize| {
        let p = points[i];
        let line = match (i.checked_sub(1).map(|i| points[i]), points.get(i + 1)) {
            (Some(a), Some(b)) if b.0 > a.0 => a.1 + (b.1 - a.1) * (p.0 - a.0) / (b.0 - a.0),
            // (Two at one place are a jump.)
            (Some(a), Some(b)) => match (p.1 - a.1).abs() + (b.1 - p.1).abs() {
                way if way > (b.1 - a.1).abs() + 0.5 => f32::INFINITY,
                _ => p.1,
            },
            (Some(a), None) => a.1,
            (None, Some(b)) => b.1,
            (None, None) => 0.0,
        };
        (p.1 - line).abs()
    };
    while !points.is_empty() {
        let least = (0..points.len())
            .map(|i| (off(&points, i), i))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        match least {
            Some((far, i)) if far < 0.5 || points.len() > MAX_BEND_POINTS => {
                points.remove(i);
            }
            _ => break,
        }
    }
    if let [one] = &mut points[..] {
        // It is there from the start.
        one.0 = 0.0;
    }
    let points: Vec<BendPoint> = points
        .iter()
        .map(|p| BendPoint {
            at: (p.0 * BEND_PARTS as f32).round() as u8,
            cents: p.1.round() as i16,
        })
        .collect();
    Bend::new(&points).unwrap_or_default()
}

/// Makes a harmonic of a note. `stopped`: the key of its string where it is stopped; `touched`:
/// how many frets over that it is touched. None: the string has no overtone there. (Only a
/// natural one can be without: any other is at the octave then.)
pub(crate) fn harmonic(play: &mut Play, kind: Harmonic, stopped: u8, touched: f64) -> Option<u8> {
    let mut with = *play;
    if kind != Harmonic::Natural {
        let partial = overtone_over(touched).unwrap_or(2);
        (with.harmonic, with.partial, with.over) = (kind, partial, 0);
    } else if !touch(&mut with, touched) {
        return None;
    }
    let pitch = stopped.checked_add(overtone(with.partial))?;
    if pitch > 127 {
        return None;
    }
    *play = with;
    Some(pitch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(of: &[(f32, f32)]) -> Vec<(u8, i16)> {
        let bend = bend(of);
        bend.points().iter().map(|p| (p.at, p.cents)).collect()
    }

    #[test]
    fn a_bend_keeps_the_points_that_say_something() {
        assert_eq!(
            points(&[(0.0, 0.0), (0.5, 200.0), (1.0, 200.0)]),
            [(0, 0), (120, 200)]
        );
        assert_eq!(
            points(&[(0.0, 0.0), (0.25, 100.0), (0.5, 200.0)]),
            [(0, 0), (120, 200)]
        );
        assert_eq!(points(&[(0.0, 200.0), (1.0, 200.0)]), [(0, 200)]);
        assert_eq!(points(&[(0.0, 0.0), (1.0, 0.0)]), []);
        assert_eq!(
            points(&[(0.0, 0.0), (0.5, 0.0), (0.5, 200.0), (1.0, 0.0)]),
            [(0, 0), (120, 0), (120, 200), (240, 0)][1..]
        );
        // Of a shaking hand the largest moves.
        let many: Vec<(f32, f32)> = (0..60)
            .map(|i| (i as f32 / 59.0, if i % 2 == 0 { 0.0 } else { i as f32 }))
            .collect();
        assert!(bend(&many).points().len() <= 8);
        assert_eq!(points(&[(f32::NAN, 9.0), (0.2, f32::INFINITY)]), []);
    }

    #[test]
    fn harmonics_sound_where_they_are_touched() {
        let mut play = Play::default();
        assert_eq!(harmonic(&mut play, Harmonic::Natural, 40, 7.0), Some(59));
        assert_eq!((play.harmonic, play.partial), (Harmonic::Natural, 3));
        assert_eq!(harmonic(&mut play, Harmonic::Natural, 40, 19.0), Some(59));
        assert_eq!((play.partial, play.over, play.touched()), (3, 19, Some(19)));
        assert_eq!(harmonic(&mut play, Harmonic::Pinch, 120, 12.0), None);
        assert_eq!(harmonic(&mut play, Harmonic::Pinch, 40, 12.0), Some(52));
        assert_eq!((play.harmonic, play.over), (Harmonic::Pinch, 0));
    }
}
