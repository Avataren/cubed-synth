//! Effects on a bus.

use cubed_dsp::{AudioNode, Beat};

/// An effect in a bus's insert chain. It processes the bus's stereo block in
/// place and must not allocate, lock or block: it runs on the audio thread.
pub trait Insert: Send {
    fn process(&mut self, left: &mut [f32], right: &mut [f32]);

    /// Clears delay lines and envelopes, e.g. when the insert is re-enabled.
    fn reset(&mut self) {}

    /// Changes parameter `index` (see `effects::EffectKind::params`); an
    /// insert without parameters ignores it.
    fn set_param(&mut self, index: usize, value: f32) {
        let _ = (index, value);
    }

    /// As `process`, for an effect that follows the level of a sound: it listens to `key` (as long
    /// as the block) and not to what it processes.
    fn process_keyed(&mut self, left: &mut [f32], right: &mut [f32], key: (&[f32], &[f32])) {
        let _ = key;
        self.process(left, right);
    }

    /// How far it turned the last block down, in dB: the most of it, 0 or more.
    fn reduction_db(&self) -> f32 {
        0.0
    }

    /// Lets what it listens to be heard instead of what it makes, for one that follows a level.
    fn listen(&mut self, on: bool) {
        let _ = on;
    }

    /// How many frames it can hold a sound back for: after so much silence in and out nothing is
    /// left in it. `None` if it does not say.
    fn memory(&self) -> Option<usize> {
        None
    }

    /// Frames that passed while it was not run.
    fn skip(&mut self, frames: usize) {
        let _ = frames;
    }

    /// How many frames late its sound comes out: the same for good, whatever its settings are.
    fn latency(&self) -> usize {
        0
    }

    /// Where the song's beat is over the frames that are processed next (a block that comes in
    /// pieces is told once), for an effect that follows the tempo.
    fn beat(&mut self, beat: &Beat) {
        let _ = beat;
    }
}

/// One of `cubed-dsp`'s effect nodes (reverb, delay, chorus, compressor,
/// limiter, ...) as an insert, through its `StereoEffect` path. A node that
/// has no stereo path passes the signal through.
pub struct DspInsert(Box<dyn AudioNode + Send>);

impl DspInsert {
    pub fn new(node: impl AudioNode + Send + 'static) -> DspInsert {
        DspInsert(Box::new(node))
    }

    /// The node, e.g. to downcast it and change its parameters before the
    /// insert is sent to the mixer.
    pub fn node_mut(&mut self) -> &mut dyn AudioNode {
        self.0.as_mut()
    }
}

impl Insert for DspInsert {
    fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        if let Some(effect) = self.0.as_stereo_effect() {
            effect.process_stereo(left, right);
        }
    }

    fn reset(&mut self) {
        self.0.reset();
    }

    fn beat(&mut self, beat: &Beat) {
        if let Some(effect) = self.0.as_stereo_effect() {
            effect.beat(beat);
        }
    }
}
