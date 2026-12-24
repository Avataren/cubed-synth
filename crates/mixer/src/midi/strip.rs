//! What the sixteen channels do to their sound, sample by sample.
//!
//! A controller steps, 128 values and a few dozen messages a second, and a step
//! in a level is a click. So every value a channel has is a [`Lane`]: one number
//! per sample of the block, on its way to where the last message said. A message
//! in the middle of a block first has the lanes written up to its frame, then
//! moves their targets, so it works from the frame it is at.

use cubed_midi::{Channels, CHANNELS};

use super::BLOCK;

/// Macros of a voice.
pub(super) const MACROS: usize = 4;

/// How fast levels, pans, sends and macros follow their controller: the time
/// constant.
const LEVEL_SECONDS: f32 = 0.004;
/// A channel that is muted or heard again fades over this many frames.
const MUTE_FRAMES: f32 = 96.0;

/// A value over the block, gliding to a target.
#[derive(Clone, Debug)]
pub(super) struct Lane {
    pub at: [f32; BLOCK],
    now: f32,
    target: f32,
}

impl Lane {
    fn new(value: f32) -> Lane {
        Lane {
            at: [value; BLOCK],
            now: value,
            target: value,
        }
    }

    fn set(&mut self, target: f32, snap: bool) {
        self.target = target;
        if snap {
            self.now = target;
        }
    }

    /// One pole towards the target; `keep` is what is left of the distance after
    /// a sample.
    fn fill(&mut self, from: usize, to: usize, keep: f32) {
        let span = &mut self.at[from..to];
        if self.now == self.target {
            span.fill(self.now);
            return;
        }
        let mut now = self.now;
        for x in span {
            now = self.target + (now - self.target) * keep;
            *x = now;
        }
        if (now - self.target).abs() < 1e-5 {
            now = self.target;
        }
        self.now = now;
    }

    /// A straight line towards the target, for a fade that has to end.
    fn fill_line(&mut self, from: usize, to: usize, step: f32) {
        let span = &mut self.at[from..to];
        if self.now == self.target {
            span.fill(self.now);
            return;
        }
        for x in span {
            let left = self.target - self.now;
            self.now = if left.abs() <= step {
                self.target
            } else {
                self.now + step.copysign(left)
            };
            *x = self.now;
        }
    }

    /// Whether the lane holds one value from `from` on.
    pub(super) fn is_flat(&self, from: usize, to: usize) -> bool {
        self.now == self.target && self.at[from] == self.at[to - 1]
    }
}

/// One channel's lanes.
#[derive(Clone, Debug)]
pub(super) struct Strip {
    /// How far into the block the lanes are written.
    pub filled: usize,
    /// Nothing of the channel sounds: its values go straight to their targets, so
    /// a song's setup is in place at its first note.
    pub idle: bool,

    left: Lane,
    right: Lane,
    /// How far the pan narrows a stereo sound: 0 at the centre, 1 at the sides.
    narrow: Lane,
    pub reverb: Lane,
    pub chorus: Lane,
    /// 1, or 0 while the channel is muted. A voice reads it, so that a previewed
    /// note is heard on a muted channel.
    pub audible: Lane,
    /// What the four macros are at. Macro 0 is the modulation: the wheel or the
    /// channel's aftertouch, whichever is more.
    pub macros: [Lane; MACROS],
    /// How far off its keys the channel plays, in semitones. It steps: each voice
    /// smooths it, so that a new note starts at the new pitch while the old one
    /// still glides there.
    pub pitch: [f32; BLOCK],
    pitch_now: f32,

    /// The vibrato of a full modulation, in semitones.
    pub vibrato_reach: f32,
    /// The channel's changes to the program's own vibrato, -1 to 1.
    pub vibrato_rate: f32,
    pub vibrato_depth: f32,
    pub vibrato_delay: f32,

    keep: f32,
}

impl Strip {
    pub(super) fn new(rate: f32) -> Strip {
        Strip {
            filled: 0,
            idle: true,
            left: Lane::new(0.0),
            right: Lane::new(0.0),
            narrow: Lane::new(0.0),
            reverb: Lane::new(0.0),
            chorus: Lane::new(0.0),
            audible: Lane::new(1.0),
            macros: std::array::from_fn(|_| Lane::new(0.0)),
            pitch: [0.0; BLOCK],
            pitch_now: 0.0,
            vibrato_reach: 0.0,
            vibrato_rate: 0.0,
            vibrato_depth: 0.0,
            vibrato_delay: 0.0,
            keep: (-1.0 / (LEVEL_SECONDS * rate)).exp(),
        }
    }

    /// Takes the channel's state as the values to go to.
    pub(super) fn follow(&mut self, channels: &Channels, channel: usize) {
        debug_assert!(channel < CHANNELS);
        let c = &channels[channel as u8];
        let snap = self.idle;
        let gain = channels.gain(channel as u8);
        let (left, right) = c.pan_gains();
        self.left.set(gain * left, snap);
        self.right.set(gain * right, snap);
        self.narrow
            .set((c.pan.max(1) as f32 - 64.0).abs() / 63.0, snap);
        self.reverb.set(c.reverb as f32 / 127.0, snap);
        self.chorus.set(c.chorus as f32 / 127.0, snap);
        let macros = [
            c.modulation.max(c.pressure) as f32 / 127.0,
            centred(c.cutoff),
            centred(c.resonance),
            c.breath as f32 / 127.0,
        ];
        for (lane, value) in self.macros.iter_mut().zip(macros) {
            lane.set(value, snap);
        }
        self.pitch_now = channels.pitch(channel as u8);
        let (semitones, part) = c.modulation_range;
        self.vibrato_reach = semitones as f32 + part as f32 / 128.0;
        self.vibrato_rate = c.vibrato_rate as f32 / 64.0;
        self.vibrato_depth = c.vibrato_depth as f32 / 64.0;
        self.vibrato_delay = c.vibrato_delay as f32 / 64.0;
    }

    pub(super) fn set_audible(&mut self, on: bool) {
        self.audible.set(on as u8 as f32, self.idle);
    }

    pub(super) fn is_audible(&self) -> bool {
        self.audible.target != 0.0
    }

    /// Writes the lanes up to `to`.
    pub(super) fn fill(&mut self, to: usize) {
        let from = self.filled;
        if from >= to {
            return;
        }
        self.filled = to;
        let keep = self.keep;
        for lane in [
            &mut self.left,
            &mut self.right,
            &mut self.narrow,
            &mut self.reverb,
            &mut self.chorus,
        ] {
            lane.fill(from, to, keep);
        }
        for lane in &mut self.macros {
            lane.fill(from, to, keep);
        }
        self.audible.fill_line(from, to, 1.0 / MUTE_FRAMES);
        self.pitch[from..to].fill(self.pitch_now);
    }

    /// The next block starts; `idle` says whether anything of the channel sounds.
    pub(super) fn next_block(&mut self, idle: bool) {
        self.filled = 0;
        self.idle = idle;
        if idle {
            let lanes = [
                &mut self.left,
                &mut self.right,
                &mut self.narrow,
                &mut self.reverb,
                &mut self.chorus,
                &mut self.audible,
            ];
            for lane in lanes.into_iter().chain(&mut self.macros) {
                lane.now = lane.target;
            }
        }
    }

    /// The pitch the channel is at now.
    pub(super) fn pitch_now(&self) -> f32 {
        self.pitch_now
    }

    /// Puts a stereo sound through the channel's level and pan. At the centre
    /// both sides pass at -3 dB; towards a side they move together, so that a
    /// stereo sound panned hard is heard there whole.
    pub(super) fn place(&self, left: &mut [f32; BLOCK], right: &mut [f32; BLOCK]) {
        for i in 0..BLOCK {
            let (l, r) = (left[i], right[i]);
            let middle = 0.5 * (l + r);
            let narrow = self.narrow.at[i];
            left[i] = (l + (middle - l) * narrow) * self.left.at[i];
            right[i] = (r + (middle - r) * narrow) * self.right.at[i];
        }
    }

    /// The louder side's level, muted or not.
    pub(super) fn level(&self) -> f32 {
        self.left.target.max(self.right.target)
    }
}

/// A controller that is an offset, -64 to 63, as 0 to 1 with 0 at exactly a half.
fn centred(value: i8) -> f32 {
    if value >= 0 {
        0.5 + value as f32 / 126.0
    } else {
        0.5 + value as f32 / 128.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_centred_controller_is_a_half_and_reaches_both_ends() {
        assert_eq!(centred(0), 0.5);
        assert_eq!(centred(-64), 0.0);
        assert_eq!(centred(63), 1.0);
    }

    #[test]
    fn a_stereo_sound_panned_to_a_side_is_all_there() {
        let mut strip = Strip::new(48_000.0);
        let mut channels = Channels::default();
        for (pan, expected) in [
            (64, (0.5f32.sqrt(), 0.0)),
            (127, (0.0, 0.5)),
            (0, (0.5, 0.0)),
        ] {
            channels.message(cubed_midi::Message::ControlChange {
                channel: 0,
                controller: 10,
                value: pan,
            });
            channels.message(cubed_midi::Message::ControlChange {
                channel: 0,
                controller: 7,
                value: 127,
            });
            strip.filled = 0;
            strip.follow(&channels, 0);
            strip.fill(BLOCK);
            let (mut left, mut right) = ([1.0; BLOCK], [0.0; BLOCK]);
            strip.place(&mut left, &mut right);
            assert!(
                (left[5] - expected.0).abs() < 1e-6,
                "pan {pan}: {}",
                left[5]
            );
            assert!(
                (right[5] - expected.1).abs() < 1e-6,
                "pan {pan}: {}",
                right[5]
            );
        }
    }
}
