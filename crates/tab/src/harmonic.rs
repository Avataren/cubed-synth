//! Natural harmonics as tabs write them: `<12>`, and `<2.7>` where the place is between frets.

use cubed_tracker::native::tab::{Harmonic, Play};

/// The seventh overtone's first place. It is the one that the nearest fret does not say: that is
/// the sixth's (3.2). (2.4, 3.2, 5.8 and the others are as good as their whole numbers.)
const SEVENTH: (&str, std::ops::Range<f64>) = ("2.7", 2.6..2.9);

/// Makes a note the natural harmonic over a fret. False, and nothing changes, if there is none.
pub(crate) fn touch(play: &mut Play, fret: f64) -> bool {
    if SEVENTH.1.contains(&fret) {
        (play.harmonic, play.partial, play.over) = (Harmonic::Natural, 7, 0);
        return true;
    }
    (0.5..256.0).contains(&fret) && play.touch(fret.round() as u8)
}

/// The overtone that a string sounds when it is touched so many frets over where it is stopped.
pub(crate) fn overtone_over(frets: f64) -> Option<u8> {
    let mut play = Play::default();
    touch(&mut play, frets).then_some(play.partial)
}

/// The place that [`touch`] makes the same natural harmonic of; none for a note that is none, or
/// for a high overtone.
pub(crate) fn written(play: &Play) -> Option<String> {
    let fret = play.touched()?.to_string();
    let mut texts = [fret.as_str(), SEVENTH.0].into_iter();
    let same = |text: &&str| {
        let mut again = Play::default();
        let there = text.parse().is_ok_and(|fret| touch(&mut again, fret));
        there && (again.partial, again.over) == (play.partial, play.over)
    };
    texts.find(same).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harmonics_are_where_a_guitarist_finds_them() {
        for (fret, partial, text) in [
            (12.0, 2, "12"),
            (7.0, 3, "7"),
            (19.0, 3, "19"),
            (5.0, 4, "5"),
            (24.0, 4, "24"),
            (4.0, 5, "4"),
            (3.9, 5, "4"),
            (9.0, 5, "9"),
            (16.0, 5, "16"),
            (3.0, 6, "3"),
            (3.2, 6, "3"),
            (2.7, 7, "2.7"),
            (5.8, 7, "6"),
            (2.4, 8, "2"),
        ] {
            let mut play = Play::default();
            assert!(touch(&mut play, fret), "fret {fret}");
            assert_eq!((play.harmonic, play.partial), (Harmonic::Natural, partial));
            assert_eq!(written(&play).as_deref(), Some(text), "fret {fret}");
        }
        for fret in [0.0, 1.0, 11.0, -3.0, f64::NAN, 1e9] {
            assert!(!touch(&mut Play::default(), fret), "fret {fret}");
        }
        assert_eq!(written(&Play::default()), None);
    }
}
