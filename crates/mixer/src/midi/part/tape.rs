//! A part whose notes are kept and played by a song's [`Library`]: what comes between its
//! voices and its effects.

use cubed_dsp::audio_engine::native::BetweenVoices;

use super::Part;
use crate::midi::recordings::{Cue, Key, Library, Patch, TakeLanes};
use crate::midi::strip::Strip;
use crate::midi::voice::{Pace, Source, Stage, Voice};
use crate::midi::BLOCK;

/// How long a played note takes to go when it is no longer what was recorded: beside its patch,
/// which comes to its sound meanwhile, and if there is no voice free for that. And when its take
/// does not say how it ends.
const BESIDE_SECONDS: f32 = 0.06;
const PATCH_SECONDS: f32 = 0.006;
const NO_END_SECONDS: f32 = 0.05;

impl Part {
    /// What its patch is to a recording.
    pub(crate) fn recorded(&self) -> &Patch {
        &self.recorded
    }

    /// Tells a voice that began in this block where its sound comes from.
    pub(crate) fn cue(&mut self, v: usize, cue: Cue, key: Option<Key>) {
        self.voices[v].source = match (cue, key) {
            (Cue::Keep(take), Some(key)) => Source::Kept(take, key),
            (Cue::Play(head), Some(key)) => Source::Played(head, key),
            _ => Source::Live,
        };
    }

    /// Before a block, its lanes written: ends the recording of a note that is not what it began
    /// as, and the playing of one whose patch was changed, or whose macros were moved under its
    /// key by hand. Its patch takes over there from the start of the note, if that is one that
    /// sounds as long as it is held; else the note goes, or rings on if only a macro moved.
    pub(super) fn look_at_recordings(&mut self, library: &mut Library, strip: &Strip, pace: &Pace) {
        let recorded = self.recorded;
        for v in 0..self.voices.len() {
            let voice = &mut self.voices[v];
            match voice.source {
                Source::Live => {}
                Source::Kept(take, key) => {
                    let still = recorded.takes > 0 && voice.holds_still();
                    if !(still && key.holds(recorded.macros, strip)) {
                        library.kept(take, false);
                        voice.source = Source::Live;
                    }
                }
                Source::Played(_, key) => {
                    let edited = recorded.takes == 0;
                    let moved = voice.is_pressed() || !key.holds(recorded.macros, strip);
                    let again = voice.is_held() && !voice.is_fading() && !recorded.rings;
                    if again && (edited || moved) {
                        self.begin_again(v, strip, pace);
                    } else if edited {
                        voice.give_up(pace.frames(PATCH_SECONDS));
                    }
                }
            }
        }
    }

    /// Plays the note of a voice from the start, on its patch.
    fn begin_again(&mut self, v: usize, strip: &Strip, pace: &Pace) {
        let free = self.voices.iter().position(|v| v.stage == Stage::Free);
        let old = &mut self.voices[v];
        let (start, order, pressed) = (old.start, old.order, old.pressure_target);
        let Some(free) = free else {
            old.next.get_or_insert((start, order));
            old.give_up(pace.frames(PATCH_SECONDS));
            return;
        };
        old.give_up(pace.frames(BESIDE_SECONDS));
        self.voices[free].begin(free, 0, start, order, strip, pace, &mut self.lanes);
        self.voices[free].pressure_target = pressed;
        self.write(free, BLOCK, strip, pace);
        self.voices[free].fill_macros(free, strip, &mut self.lanes);
    }

    /// Renders the block, whose lanes are written, with the takes that are played in it. The
    /// engine has a rest while there is nothing for it to do.
    pub(super) fn sound_with(&mut self, library: &mut Library, pace: &Pace) {
        let played = |v: &Voice| v.stage == Stage::Free || v.is_played();
        let idle = !self.has_effects && self.voices.iter().all(played);
        let (left, right) = (&mut self.left, &mut self.right);
        let mut host = Tape {
            voices: &mut self.voices,
            gains: self.lanes.gain_lanes(),
            ratios: self.lanes.frequencies(),
            library,
            no_end: pace.frames(NO_END_SECONDS),
        };
        if !idle {
            let gain = self.patch_gain;
            self.engine
                .process_with_frame_between(&self.lanes, gain, &mut host, left, right);
            return;
        }
        left.fill(0.0);
        right.fill(0.0);
        host.add(left, right);
        if self.patch_gain && self.engine.instrument_gain() != 1.0 {
            let gain = self.engine.instrument_gain();
            for x in left.iter_mut().chain(right) {
                *x *= gain;
            }
        }
    }
}

/// What is between a part's voices and its effects while a song keeps recordings.
struct Tape<'a> {
    voices: &'a mut [Voice],
    gains: &'a [f32],
    ratios: &'a [f32],
    library: &'a mut Library,
    /// How long a note takes to go whose take does not say how it ends.
    no_end: f32,
}

impl Voice {
    /// The frame of this block its note begins at.
    fn first_frame(&self) -> usize {
        if self.fresh {
            BLOCK - (self.age as usize).min(BLOCK)
        } else {
            0
        }
    }
}

impl BetweenVoices for Tape<'_> {
    fn heard(&mut self, voice: usize, left: &[f32], right: &[f32]) {
        let voice = &mut self.voices[voice];
        let Source::Kept(take, _) = voice.source else {
            return;
        };
        let (Ok(left), Ok(right)) = (left.try_into(), right.try_into()) else {
            return;
        };
        let from = voice.first_frame();
        if !(self.library).keep(take, left, right, from, voice.closed_at) {
            voice.source = Source::Live;
        }
    }

    fn add(&mut self, left: &mut [f32], right: &mut [f32]) {
        let (Ok(left), Ok(right)) = (
            <&mut [f32; BLOCK]>::try_from(left),
            <&mut [f32; BLOCK]>::try_from(right),
        ) else {
            return;
        };
        for (v, voice) in self.voices.iter_mut().enumerate() {
            if voice.stage == Stage::Free {
                continue;
            }
            let lanes = TakeLanes {
                from: voice.first_frame(),
                closed: voice.closed_at,
                gain: &self.gains[v * BLOCK..(v + 1) * BLOCK],
                ratio: voice.bent.then(|| &self.ratios[v * BLOCK..(v + 1) * BLOCK]),
            };
            if let Source::Played(head, _) = &mut voice.source {
                if !self.library.play(head, &lanes, left, right) {
                    voice.give_up(self.no_end);
                }
            }
        }
    }
}
