//! Effects on a bus, and in the chains of a song's tracks and of the song.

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

/// How many frames switching an insert on or off takes: a crossfade between the
/// sound with it and the sound without.
const INSERT_FADE: f32 = 512.0;
/// Frames of a fade done at a time.
const FADE_CHUNK: usize = 64;

/// An effect with its switch, on a bus or in a chain of a song.
pub(crate) struct InsertSlot {
    pub(crate) insert: Box<dyn Insert>,
    bypass: bool,
    /// Whether it has yet to process its first block.
    fresh: bool,
    /// How far it is in, 0 to 1: how much of the bus it is given, and how much of
    /// what it makes is heard. What is missing goes past it.
    given: f32,
    heard: f32,
}

impl InsertSlot {
    pub(crate) fn new(insert: Box<dyn Insert>) -> InsertSlot {
        InsertSlot {
            insert,
            bypass: false,
            fresh: true,
            given: 1.0,
            heard: 1.0,
        }
    }

    pub(crate) fn set_bypass(&mut self, bypass: bool) {
        if self.bypass && !bypass && self.heard == 0.0 {
            // It was off altogether: heard as it is given the bus.
            self.heard = 1.0;
            self.given = 0.0;
        }
        self.bypass = bypass;
    }

    #[cfg(feature = "songs")]
    pub(crate) fn is_off(&self) -> bool {
        self.bypass
    }

    /// Whether it is off and has faded out: everything goes past it.
    pub(crate) fn is_out(&self) -> bool {
        self.bypass && self.heard == 0.0
    }

    /// Finishes a change nobody can hear: nothing is on the bus.
    pub(crate) fn settle(&mut self) {
        if self.bypass && self.heard > 0.0 {
            self.insert.reset();
        }
        self.heard = if self.bypass { 0.0 } else { 1.0 };
        self.given = self.heard;
        self.fresh = false;
    }

    /// `playing`: the bus was heard in the block before. `key`: what an effect that follows a
    /// level listens to in place of what it processes, as long as the block.
    pub(crate) fn process(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        key: Option<(&[f32], &[f32])>,
        playing: bool,
    ) {
        if std::mem::replace(&mut self.fresh, false) {
            if playing && !self.bypass {
                self.given = 0.0;
            } else {
                self.settle();
            }
        }
        if self.is_out() {
            return;
        }
        if !self.bypass && self.heard == 1.0 && self.given == 1.0 {
            self.run(left, right, key);
            return;
        }
        for (i, (left, right)) in left
            .chunks_mut(FADE_CHUNK)
            .zip(right.chunks_mut(FADE_CHUNK))
            .enumerate()
        {
            let at = i * FADE_CHUNK..i * FADE_CHUNK + left.len();
            let key = key.map(|(l, r)| (&l[at.clone()], &r[at]));
            self.cross(left, right, key);
        }
        if self.is_out() {
            // Off and gone. It is switched on again from silence, and given the bus
            // little by little: an echo would start with a click after the fade.
            self.insert.reset();
            self.given = 0.0;
        }
    }

    fn run(&mut self, left: &mut [f32], right: &mut [f32], key: Option<(&[f32], &[f32])>) {
        match key {
            Some(key) => self.insert.process_keyed(left, right, key),
            None => self.insert.process(left, right),
        }
    }

    fn cross(&mut self, left: &mut [f32], right: &mut [f32], key: Option<(&[f32], &[f32])>) {
        // No corners where the fade starts and ends.
        let curve = |x: f32| x * x * (3.0 - 2.0 * x);
        let step = 1.0 / INSERT_FADE;
        let mut past = [[0.0f32; FADE_CHUNK]; 2];
        let mut gain = [0.0f32; FADE_CHUNK];
        for i in 0..left.len() {
            self.given = (self.given + step).min(1.0);
            self.heard = if self.bypass {
                (self.heard - step).max(0.0)
            } else {
                (self.heard + step).min(1.0)
            };
            let given = curve(self.given);
            gain[i] = curve(self.heard);
            let missing = 1.0 - given * gain[i];
            (past[0][i], past[1][i]) = (left[i] * missing, right[i] * missing);
            left[i] *= given;
            right[i] *= given;
        }
        self.run(left, right, key);
        for i in 0..left.len() {
            left[i] = left[i] * gain[i] + past[0][i];
            right[i] = right[i] * gain[i] + past[1][i];
        }
    }
}
