//! When a voice that still sounds, or could, is over because nobody hears it.

use super::strip::Strip;
use super::voice::{Pace, Voice};
use super::BLOCK;

/// A voice this far under its level is not heard (-90 dB).
const INAUDIBLE: f32 = 3e-5;
/// An open voice that has been inaudible for this long is over: a drum that has
/// rung out, and a plucked string with its key still down. A held note gets
/// longer, as its patch may have a pause in it.
const ONE_SHOT_OVER_SECONDS: f32 = 0.25;
const HELD_OVER_SECONDS: f32 = 3.0;

/// Looks at a voice after a block in which its peak was `peak`: the frames it is to fade out
/// over if it is over. `has_more` says whether its patch has more to say though it may be
/// silent just now.
pub(super) fn unheard(
    voice: &mut Voice,
    peak: f32,
    strip: &Strip,
    pace: &Pace,
    has_more: impl FnOnce() -> bool,
) -> Option<f32> {
    // A muted voice cannot be told from one that is over. A held one ends
    // with its key; a one-shot has nothing else to end it, so it gets the
    // longer time to be over.
    let heard = (strip.is_audible() || voice.start.preview || voice.start.live) && strip.is_open();
    let ends = heard || voice.start.one_shot;
    let silent = voice.is_open() && ends && peak <= INAUDIBLE * voice.level();
    if !silent || has_more() {
        voice.silent_for = 0;
        return None;
    }
    voice.silent_for = voice.silent_for.saturating_add(BLOCK as u32);
    let over = if voice.start.one_shot && heard {
        ONE_SHOT_OVER_SECONDS
    } else {
        HELD_OVER_SECONDS
    };
    (voice.silent_for as f32 > over * pace.rate).then_some(1.0)
}
