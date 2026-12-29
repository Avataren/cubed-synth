//! Voices whose sound is made as they play instead of read from a clip:
//! chip-music players, streams, synths.

use std::sync::Arc;

use cubed_dsp::live::ParamEdit;
use cubed_dsp::Beat;

use crate::clip::ClipVoice;
use crate::engine::EngineVoice;
#[cfg(feature = "songs")]
use crate::midi::SongSounds;
use crate::sfx::SfxVoice;
use crate::smooth::{balance, fade_step, start_fade, step_ramp, GainRamp, Smoothed};
use crate::song::{SongControl, SongReader};
#[cfg(feature = "songs")]
use crate::songs::{LiveControl, SongData};
use crate::spatial::{equal_power, Hearing, Spatial, SpatialVoice};

/// Makes sound as it plays. It runs on the audio thread: `render` must not
/// allocate, lock or block.
pub trait Source: Send {
    /// Writes the next `left.len()` frames over `left` and `right` (the same
    /// length, at most `MixerConfig::max_block`). Returns false once the
    /// source has finished: what it wrote this time still plays, and it is
    /// not called again.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> bool;

    /// Takes an event the host sent the voice (`Command::SourceEvent`), such
    /// as a note for a synth. Sources that play by themselves ignore them.
    fn event(&mut self, event: SourceEvent) {
        let _ = event;
    }

    /// Takes a finished block of a song that is edited while it plays
    /// (`Command::SongData`) and leaves what it replaced in its place. A source without any
    /// leaves the block as it is. Must neither allocate nor free.
    #[cfg(feature = "songs")]
    fn deliver(&mut self, data: &mut SongData) {
        let _ = data;
    }

    /// What it takes to build the synth of a MIDI song on other sounds
    /// ([`SongData::Synth`]): ask for it before handing the source to the mixer. `None` for
    /// everything else.
    #[cfg(feature = "songs")]
    fn song_sounds(&self) -> Option<SongSounds> {
        None
    }

    /// What is set by hand on a song that is edited (`Command::SongLive`). Must not allocate.
    #[cfg(feature = "songs")]
    fn live(&mut self, control: LiveControl) {
        let _ = control;
    }

    /// What a host reads of a module song while it plays (see `song`): ask for it
    /// before handing the source to the mixer. `None` for everything else.
    fn song_reader(&self) -> Option<Arc<dyn SongReader>> {
        None
    }

    /// The beat of a song over the frames `render` wrote last, or the tempo it has while it is
    /// stopped. The mixer hands that of the song that plays to everything else it renders
    /// ([`follow`](Self::follow), `Insert::beat`). `None` for what is no song, or one without a
    /// tempo to tell.
    fn beat(&self) -> Option<Beat> {
        None
    }

    /// Where the beat is, from the next frame `render` writes on: that of the song that plays
    /// beside the source, or the tempo the host has set. The mixer calls it before every
    /// `render` of a source that is not the song itself. A synth plays what follows the tempo in
    /// its patch by it.
    fn follow(&mut self, beat: &Beat) {
        let _ = beat;
    }

    /// What comes in at the computer's input (`Mixer::set_input`), for the frames that the next
    /// `render` writes: the mixer calls it right before that, with as many frames as `render` gets.
    /// If it does not, nothing came in, so a source forgets what it heard once it has rendered. A
    /// block can be of any length up to `MixerConfig::max_block`.
    fn hear(&mut self, left: &[f32], right: &[f32]) {
        let _ = (left, right);
    }

    /// Whether what it hears would be heard of it now: somebody monitors through it. (A host that
    /// has to go and get the input does so while one of them does.)
    fn listens(&self) -> bool {
        false
    }
}

/// Something the host tells a playing source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SourceEvent {
    /// Starts MIDI note `note` (69 is A4) at `velocity` (0-1); with a
    /// `duration` in frames it releases by itself after that long.
    NoteOn {
        note: u8,
        velocity: f32,
        duration: u32,
    },
    NoteOff {
        note: u8,
    },
    AllNotesOff,
    /// Sets a parameter of a synth's node, or of the patch (see
    /// `cubed_dsp::live`): applied before its next block and smoothed, so it
    /// does not click. Other sources ignore it.
    Param(ParamEdit),
    /// A change to a module song's transport: play, seek, loop, mute, preview
    /// (see `SongControl`). Other sources ignore it.
    Song(SongControl),
    /// A MIDI message as its bytes (status, data, data; a message of two has
    /// anything in the third) for a synth that is played by MIDI
    /// (`midi::MidiSynthSource`), or for the synth of a MIDI song while it plays.
    /// Bytes that are no message, and system exclusives, do nothing. Other
    /// sources ignore it.
    Midi([u8; 3]),
    /// Whether the player wants to hear the computer's input ([`Source::hear`]) through a synth
    /// whose patch has an `audio_input` node: its voice stays open as long as this is on. Other
    /// sources, and synths without that node, ignore it.
    Monitor(bool),
}

/// What makes a source voice's sound.
// The engine voice holds its exhaust's delay line in place (a few KB): voices are made on
// the audio thread, which must not allocate.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Generator {
    /// A host's source object, handed back when the voice ends.
    Boxed(Box<dyn Source>),
    /// A procedural sound effect, made in place from plain data.
    Sfx(SfxVoice),
    /// An engine sound, made in place from plain data and steered by `SetEngine`.
    Engine(EngineVoice),
}

/// A playing source.
pub(crate) struct SourceVoice {
    /// Taken when the voice ends, a boxed one to be handed back off the
    /// audio thread.
    pub(crate) source: Option<Generator>,
    pub(crate) gain: Smoothed,
    pub(crate) pan: Smoothed,
    fade: Option<(u32, u32)>,
    pub(crate) ramp: Option<GainRamp>,
    pub(crate) spatial: Option<SpatialVoice>,
}

impl SourceVoice {
    pub(crate) fn new(
        source: Generator,
        gain: f32,
        pan: f32,
        spatial: Option<(Spatial, u64)>,
    ) -> SourceVoice {
        SourceVoice {
            source: Some(source),
            gain: Smoothed::new(gain.max(0.0)),
            pan: Smoothed::new(pan.clamp(-1.0, 1.0)),
            fade: None,
            ramp: None,
            spatial: spatial.map(|(params, frame)| SpatialVoice::new(params, frame)),
        }
    }

    /// See [`Source::follow`].
    pub(crate) fn follow(&mut self, beat: &Beat) {
        if let Some(Generator::Boxed(source)) = &mut self.source {
            source.follow(beat);
        }
    }

    /// See [`Source::hear`].
    pub(crate) fn hear(&mut self, left: &[f32], right: &[f32]) {
        if let Some(Generator::Boxed(source)) = &mut self.source {
            source.hear(left, right);
        }
    }

    pub(crate) fn stop(&mut self, frames: u32) {
        start_fade(&mut self.fade, frames);
    }

    /// Adds the voice's next `left.len()` frames into the buffers, rendering
    /// the source into `scratch`. Returns false once it has finished.
    pub(crate) fn render(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        scratch: (&mut [f32], &mut [f32]),
        coeff: f32,
        hearing: &Hearing,
    ) -> bool {
        let n = left.len().min(right.len());
        let Some(source) = self.source.as_mut() else {
            return false;
        };
        let (sl, sr) = (&mut scratch.0[..n], &mut scratch.1[..n]);
        // A source keeps its own clock, so it renders even when silent.
        let alive = match source {
            Generator::Boxed(source) => source.render(sl, sr),
            Generator::Sfx(sfx) => {
                let more = sfx.render(sl);
                sr.copy_from_slice(sl);
                more
            }
            Generator::Engine(engine) => {
                let more = engine.render(sl);
                sr.copy_from_slice(sl);
                more
            }
        };
        // A synth that is heard live and takes over from another rises exactly as the other falls,
        // so that the voice or the guitar in both stays as loud. Any other ramp goes through the
        // smoothing that every gain has, and is some 9 ms behind the fall.
        let steady =
            self.ramp.is_some() && matches!(source, Generator::Boxed(source) if source.listens());
        step_ramp(&mut self.gain, &mut self.ramp, n);
        let (fade_start, fade_end, fade_frames) = fade_step(&mut self.fade, n);
        let audible = fade_frames.unwrap_or(n).min(n);
        let (gain_start, gain_end) = self.gain.advance(if steady { 0.0 } else { coeff });
        let (pan_start, pan_end) = self.pan.advance(coeff);
        let g0 = gain_start * fade_start;
        let g1 = gain_end * fade_end;

        let (l0, r0, l1, r1) = match &mut self.spatial {
            None => {
                let (l0, r0) = balance(pan_start);
                let (l1, r1) = balance(pan_end);
                (g0 * l0, g0 * r0, g1 * l1, g1 * r1)
            }
            Some(spatial) => {
                // Summed to mono, low-passed and placed; no doppler, since a
                // source plays at its own rate.
                let block = spatial.advance(hearing, coeff);
                for (l, r) in sl.iter_mut().zip(sr.iter()) {
                    *l = 0.5 * (*l + r);
                }
                spatial.filter(sl, block.lowpass_coeff);
                sr.copy_from_slice(sl);
                let (a0, b0) = equal_power(block.pan.0);
                let (a1, b1) = equal_power(block.pan.1);
                let (g0, g1) = (g0 * block.gain.0, g1 * block.gain.1);
                (g0 * a0, g0 * b0, g1 * a1, g1 * b1)
            }
        };
        let step_l = (l1 - l0) / n as f32;
        let step_r = (r1 - r0) / n as f32;
        for i in 0..audible {
            left[i] += sl[i] * (l0 + step_l * i as f32);
            right[i] += sr[i] * (r0 + step_r * i as f32);
        }
        alive && !fade_frames.is_some_and(|f| f <= n)
    }
}

impl Voice {
    pub(crate) fn source(&self) -> Option<&(dyn Source + 'static)> {
        match self {
            Voice::Source(v) => match v.source.as_ref()? {
                Generator::Boxed(source) => Some(source.as_ref()),
                Generator::Sfx(_) | Generator::Engine(_) => None,
            },
            Voice::Clip(_) => None,
        }
    }

    /// The source playing on this voice, if it is one.
    pub(crate) fn source_mut(&mut self) -> Option<&mut (dyn Source + 'static)> {
        match self {
            Voice::Source(v) => match v.source.as_mut()? {
                Generator::Boxed(source) => Some(source.as_mut()),
                Generator::Sfx(_) | Generator::Engine(_) => None,
            },
            Voice::Clip(_) => None,
        }
    }
}

/// A voice of either kind.
// A source voice can hold an engine sound in place (see `Generator`).
#[allow(clippy::large_enum_variant)]
pub(crate) enum Voice {
    Clip(ClipVoice),
    Source(SourceVoice),
}

impl Voice {
    /// The engine sound playing on this voice, if it is one.
    pub(crate) fn engine_mut(&mut self) -> Option<&mut EngineVoice> {
        match self {
            Voice::Source(v) => match v.source.as_mut()? {
                Generator::Engine(engine) => Some(engine),
                _ => None,
            },
            Voice::Clip(_) => None,
        }
    }

    pub(crate) fn clip(&self) -> Option<usize> {
        match self {
            Voice::Clip(v) => Some(v.clip),
            Voice::Source(_) => None,
        }
    }

    pub(crate) fn gain(&mut self) -> &mut Smoothed {
        match self {
            Voice::Clip(v) => &mut v.gain,
            Voice::Source(v) => &mut v.gain,
        }
    }

    pub(crate) fn pan(&mut self) -> &mut Smoothed {
        match self {
            Voice::Clip(v) => &mut v.pan,
            Voice::Source(v) => &mut v.pan,
        }
    }

    pub(crate) fn ramp(&mut self) -> &mut Option<GainRamp> {
        match self {
            Voice::Clip(v) => &mut v.ramp,
            Voice::Source(v) => &mut v.ramp,
        }
    }

    pub(crate) fn spatial(&mut self) -> &mut Option<SpatialVoice> {
        match self {
            Voice::Clip(v) => &mut v.spatial,
            Voice::Source(v) => &mut v.spatial,
        }
    }

    pub(crate) fn stop(&mut self, frames: u32) {
        match self {
            Voice::Clip(v) => v.stop(frames),
            Voice::Source(v) => v.stop(frames),
        }
    }

    /// Only clips change speed; a source plays at its own rate.
    pub(crate) fn set_pitch(&mut self, pitch: f32) {
        if let Voice::Clip(v) = self {
            v.set_pitch(pitch);
        }
    }
}
