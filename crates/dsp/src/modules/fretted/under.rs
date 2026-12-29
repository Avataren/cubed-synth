//! Where the frets are under a string that is stopped at one of them.

use super::frets::{Fret, Round, Under, FEW, FRETS};
use super::neck::Settings;
use super::string::Str;
use crate::modules::kit::exp2;

/// How far the crowns of the frets are under an open string that nobody touches, in millimetres:
/// the nut, and the 20 frets of an electric bass. (Read off a drawing of a measured neck in
/// Issanchou, Le Carrou, Touzé, Fabre and Doaré, "String/frets contacts in the electric bass
/// sound", 2018.)
const NECK: [f32; FRETS + 1] = [
    0.0, 0.61, 0.87, 1.11, 1.31, 1.55, 1.71, 1.86, 1.96, 2.10, 2.20, 2.26, 2.31, 2.31, 2.31, 2.31,
    2.31, 2.31, 2.31, 2.31, 2.31,
];

/// How far they are under it, `fret` of them up the neck: between two of them on a straight line.
fn neck(fret: f32) -> f32 {
    let at = fret.max(0.0).min(FRETS as f32);
    let k = (at as usize).min(FRETS - 1);
    NECK[k] + (at - k as f32) * (NECK[k + 1] - NECK[k])
}

impl Str {
    /// Puts the frets, or a few places for all of them, under the string: `gap` is as far as it
    /// has to be pulled to touch them in the middle of an open string.
    pub(super) fn frets_under(
        &mut self,
        set: &Settings,
        gap: f32,
        (hold, back): (f32, f32),
        fresh: bool,
    ) {
        let open = exp2(self.fret / 12.0);
        if self.line.frets.round == Round::Always {
            let last = 0.28 * open;
            for k in 0..FEW {
                let x = if set.wood {
                    [0.975, 0.93, 0.85, 0.72][k]
                } else {
                    // The next frets, one further on, and the last of all.
                    [0.944, 0.84, 0.63, last][k]
                };
                let hold = if x > 0.95 && !set.wood { 0.0 } else { hold };
                let fret = Fret {
                    x,
                    under: Under::Slope(gap),
                    hold,
                    back,
                    impact: set.impact,
                };
                self.line.put_fret(k, &fret, fresh);
            }
            return;
        }
        if self.line.frets.round == Round::Over {
            return;
        }
        // A string that is stopped at a fret runs from its crown to the bridge.
        let from = neck(self.fret);
        let scale = 0.5 * gap * self.period * open / NECK[12];
        for k in 0..FRETS {
            let on = (k + 1) as f32;
            if self.fret + on > FRETS as f32 + 0.02 {
                self.line.no_fret(k);
                continue;
            }
            let x = exp2(-on / 12.0);
            let fret = Fret {
                x,
                under: Under::Deep(scale * (neck(self.fret + on) - from * x)),
                hold,
                back,
                impact: set.impact,
            };
            self.line.put_fret(k, &fret, fresh);
        }
    }
}
