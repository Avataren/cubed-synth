//! When a voice that still sounds, or could, is over because nobody hears it.

use super::strip::Strip;
use super::voice::{Pace, Source, Voice};
use super::BLOCK;

/// A voice this far under its level is not heard (-90 dB).
const INAUDIBLE: f32 = 3e-5;
/// An open voice that has been inaudible for this long is over: a drum that has
/// rung out, and a plucked string with its key still down. A held note gets
/// longer, as its patch may have a pause in it.
const ONE_SHOT_OVER_SECONDS: f32 = 0.25;
const HELD_OVER_SECONDS: f32 = 3.0;

/// What a voice was at is forgotten at so many dB a second. Most sounds die away more slowly, so
/// it is only for the pauses there are in one, as in a tremolo that opens and closes: the louder
/// it was, the longer it may pause.
const FALL_DB: f32 = 100.0;
/// How long a voice has to be lost until it is given up, and how long it then takes to fade.
const LOST_SECONDS: f32 = 0.02;
const LOST_FADE_SECONDS: f32 = 0.01;
/// The blocks whose loudest is the level of the mix, 0.1 s.
const MIX_BLOCKS: usize = 38;

/// How loud the mix has been just now, and what is lost under it.
#[derive(Clone, Debug)]
pub(super) struct Mix {
    /// The peaks of the last blocks, and of as many before them.
    now: [f32; MIX_BLOCKS],
    before: [f32; MIX_BLOCKS],
    at: usize,
    /// How far under the mix a voice is lost; 0 if none ever is.
    under: f32,
}

impl Mix {
    /// `unheard_db` is [`SynthOptions::unheard_db`](super::SynthOptions::unheard_db).
    pub(super) fn new(unheard_db: Option<f32>) -> Mix {
        Mix {
            now: [0.0; MIX_BLOCKS],
            before: [0.0; MIX_BLOCKS],
            at: 0,
            under: unheard_db.map_or(0.0, |db| 10f32.powf(-db / 20.0)),
        }
    }

    pub(super) fn hides_voices(&self) -> bool {
        self.under > 0.0
    }

    /// Takes the peak of the mix's last block and says at what level a voice is lost in the
    /// next. One stroke, however loud, is over sooner than what it covers, so the mix is as loud
    /// as it has been twice.
    pub(super) fn lost_under(&mut self, peak: f32) -> f32 {
        self.before[self.at] = self.now[self.at];
        // (A mix that is no sound at all hides nothing.)
        self.now[self.at] = if peak.is_finite() { peak } else { 0.0 };
        self.at = (self.at + 1) % MIX_BLOCKS;
        let loudest = |peaks: &[f32]| peaks.iter().copied().fold(0.0, f32::max);
        self.under * loudest(&self.now).min(loudest(&self.before))
    }
}

/// What there is to know of a voice to tell whether it is lost in the mix.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Presence {
    /// It was heard once: what has yet to begin is not over.
    heard: bool,
    /// The highest level its channel might have come to since it began. A channel turned down for
    /// a moment comes back.
    channel: f32,
    /// How loud it is, or was a moment ago.
    level: f32,
    /// How many frames it has been lost for.
    lost_for: u32,
}

/// Whether a voice that was let go is lost in the mix, for so long that it will not be heard
/// again.
///
/// A one-shot never is. A reversed cymbal and a car that passes begin far under the music and
/// swell, and nothing of a patch tells that they will. Nor is one that is being recorded: its
/// take is heard again where the mix is not as loud.
fn is_lost(voice: &mut Voice, peak: f32, strip: &Strip, pace: &Pace) -> bool {
    let start = &voice.start;
    let kept = matches!(voice.source, Source::Kept(..));
    let one_of_the_song = !start.one_shot && !start.preview && !start.live && !kept;
    let ends = one_of_the_song && !voice.is_open() && voice.is_sounding();
    // (For a step as small as a block a line is as good as the power.)
    let keep = 1.0 - FALL_DB * std::f32::consts::LN_10 / 20.0 * BLOCK as f32 / pace.rate;

    let presence = &mut voice.presence;
    presence.channel = presence.channel.max(strip.may_be);
    presence.level = (peak * presence.channel).max(presence.level * keep);
    presence.heard |= presence.level > strip.lost_under;
    // (Of a muted voice there is nothing to be told.)
    let lost = presence.level < strip.lost_under && presence.heard && strip.is_audible();
    if !lost || !ends {
        presence.lost_for = 0;
        return false;
    }
    presence.lost_for = presence.lost_for.saturating_add(BLOCK as u32);
    presence.lost_for as f32 > LOST_SECONDS * pace.rate
}

/// Looks at a voice after a block in which its peak was `peak`: the frames it is to fade out
/// over if it is over. `gain` is what became of the peak before the channel's strip, and
/// `has_more` says whether the patch has more to say though it may be silent just now.
pub(super) fn unheard(
    voice: &mut Voice,
    peak: f32,
    gain: f32,
    strip: &Strip,
    pace: &Pace,
    has_more: impl FnOnce() -> bool,
) -> Option<f32> {
    if strip.lost_under > 0.0 && is_lost(voice, peak * gain, strip, pace) {
        return Some(LOST_FADE_SECONDS * pace.rate);
    }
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
