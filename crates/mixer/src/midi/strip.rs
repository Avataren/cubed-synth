//! What the sixteen channels of a MIDI synth, and the tracks of a song, do to their sound,
//! sample by sample.
//!
//! A controller steps, 128 values and a few dozen messages a second, and a step
//! in a level is a click. So every value a channel has is a [`Lane`]: one number
//! per sample of the block, on its way to where the last message said. A message
//! in the middle of a block first has the lanes written up to its frame, then
//! moves their targets, so it works from the frame it is at.

use cubed_midi::channel::curve;
use cubed_midi::{Channels, CHANNELS};

use super::{BLOCK, MACROS_AT_REST};

/// Macros of a voice.
pub(crate) const MACROS: usize = 4;

/// How fast levels, pans, sends and macros follow their controller: the time
/// constant.
const LEVEL_SECONDS: f32 = 0.004;
/// The vibrato of a full modulation wheel, in semitones, where no message set another.
const WHEEL_VIBRATO: f32 = 0.5;
/// A channel that is muted or heard again fades over this many frames.
const MUTE_FRAMES: f32 = 96.0;

/// A volume a channel that is fainter may be faded in to while a note of it still rings.
const FADED_IN: u8 = 64;

/// What is left after a sample of the way a level has to go.
pub(crate) fn level_keep(rate: f32) -> f32 {
    (-1.0 / (LEVEL_SECONDS * rate)).exp()
}

/// How much of the way is left after 1, 2 and so on samples. A song's strips glide by this
/// table, eight samples at a time, where many lanes move all the time.
#[derive(Clone, Copy, Debug)]
struct Glide([f32; GLIDE_STEP]);

const GLIDE_STEP: usize = 32;

impl Glide {
    fn new(rate: f32) -> Glide {
        let keep = level_keep(rate) as f64;
        Glide(std::array::from_fn(|i| keep.powi(i as i32 + 1) as f32))
    }
}

/// A value over the block, gliding to a target.
#[derive(Clone, Debug)]
pub(crate) struct Lane {
    pub at: [f32; BLOCK],
    now: f32,
    target: f32,
}

impl Lane {
    pub(crate) fn new(value: f32) -> Lane {
        Lane {
            at: [value; BLOCK],
            now: value,
            target: value,
        }
    }

    pub(crate) fn set(&mut self, target: f32, snap: bool) {
        self.target = target;
        if snap {
            self.now = target;
        }
    }

    /// One pole towards the target; `keep` is what is left of the distance after
    /// a sample.
    pub(crate) fn fill(&mut self, from: usize, to: usize, keep: f32) {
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

    /// As [`fill`](Self::fill), by the table: the same but for what a sum of `f32` loses.
    fn fill_by(&mut self, from: usize, to: usize, glide: &Glide) {
        let span = &mut self.at[from..to];
        if self.now == self.target {
            span.fill(self.now);
            return;
        }
        for span in span.chunks_mut(GLIDE_STEP) {
            let way = self.now - self.target;
            for (x, left) in span.iter_mut().zip(&glide.0) {
                *x = self.target + way * left;
            }
            self.now = span[span.len() - 1];
        }
        if (self.now - self.target).abs() < 1e-5 {
            self.now = self.target;
        }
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

    /// At rest at a value, with nothing left of a glide.
    pub(crate) fn rests_at(&self, value: f32) -> bool {
        self.now == value && self.target == value
    }

    /// Goes to its target without a glide.
    pub(crate) fn arrive(&mut self) {
        self.now = self.target;
    }

    /// Where it is now, and where it goes.
    pub(crate) fn way(&self) -> (f32, f32) {
        (self.now, self.target)
    }

    /// Whether the lane holds one value from `from` on.
    pub(crate) fn is_flat(&self, from: usize, to: usize) -> bool {
        self.now == self.target && self.at[from] == self.at[to - 1]
    }
}

/// What the strip of a song's track is set to: its faders, or what its lanes say just now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StripValues {
    /// Linear, 0 to 2.
    pub volume: f32,
    /// -1 left, 1 right. The middle passes a sound as it is; a side is 3 dB louder than
    /// the middle was there, so that the power stays.
    pub pan: f32,
    /// How much goes to the reverb and the chorus, 0 to 1.
    pub reverb: f32,
    pub chorus: f32,
    /// What keys and clip notes have the macros at. (Cells have macros of their own.)
    pub macros: [f32; MACROS],
    /// Semitones added to keys and clip notes.
    pub pitch: f32,
}

impl Default for StripValues {
    /// An untouched strip, which changes no sample.
    fn default() -> StripValues {
        StripValues {
            volume: 1.0,
            pan: 0.0,
            reverb: 0.0,
            chorus: 0.0,
            macros: MACROS_AT_REST,
            pitch: 0.0,
        }
    }
}

impl From<&cubed_tracker::native::Strip> for StripValues {
    fn from(strip: &cubed_tracker::native::Strip) -> StripValues {
        StripValues {
            volume: strip.volume,
            pan: strip.pan,
            reverb: strip.reverb,
            chorus: strip.chorus,
            ..StripValues::default()
        }
    }
}

/// One channel's lanes, or one track's.
#[derive(Clone, Debug)]
pub(crate) struct Strip {
    /// How far into the block the lanes are written.
    pub filled: usize,
    /// Nothing of the channel sounds: its values go straight to their targets, so
    /// a song's setup is in place at its first note.
    pub idle: bool,
    /// Sustain pedal travel for dampers that glide in the instrument's effect.
    pub pedal: f32,

    left: Lane,
    right: Lane,
    /// How far the pan narrows a stereo sound: 0 at the centre, 1 at the sides.
    narrow: Lane,
    pub reverb: Lane,
    pub chorus: Lane,
    /// 1, or 0 while the channel is muted. A voice reads it, so that a previewed
    /// note is heard on a muted channel.
    pub audible: Lane,
    /// What a voice's level is multiplied by before the patch's effects hear it: the volume of
    /// a song's instrument, as it is in the level of a cell's voice. 1 on a MIDI channel.
    pub gain: Lane,
    /// What the four macros are at. Macro 0 is the modulation: the wheel or the
    /// channel's aftertouch, whichever is more.
    pub macros: [Lane; MACROS],
    /// What [`level`](Self::level) may come to while a note dies away: the expression pedal goes
    /// all the way down, and a faint channel is faded in as far as [`FADED_IN`].
    pub may_be: f32,
    /// The level, after the channel's, at which a voice is lost in the rest of the music; 0
    /// where none is.
    pub lost_under: f32,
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
    glide: Glide,
    /// The strip is a song's, which goes by the table.
    by_table: bool,
}

impl Strip {
    pub(crate) fn new(rate: f32) -> Strip {
        Strip {
            filled: 0,
            idle: true,
            pedal: 0.0,
            left: Lane::new(0.0),
            right: Lane::new(0.0),
            narrow: Lane::new(0.0),
            reverb: Lane::new(0.0),
            chorus: Lane::new(0.0),
            audible: Lane::new(1.0),
            gain: Lane::new(1.0),
            macros: std::array::from_fn(|_| Lane::new(0.0)),
            may_be: 0.0,
            lost_under: 0.0,
            pitch: [0.0; BLOCK],
            pitch_now: 0.0,
            vibrato_reach: 0.0,
            vibrato_rate: 0.0,
            vibrato_depth: 0.0,
            vibrato_delay: 0.0,
            keep: level_keep(rate),
            glide: Glide::new(rate),
            by_table: false,
        }
    }

    /// Takes the channel's state as the values to go to.
    /// `bend` is how far the program lets the pitch wheel reach.
    pub(crate) fn follow(&mut self, channels: &Channels, channel: usize, bend: Option<f32>) {
        debug_assert!(channel < CHANNELS);
        let c = &channels[channel as u8];
        self.pedal = c.sustain as f32 / 127.0;
        let snap = self.idle;
        let gain = channels.gain(channel as u8);
        let (left, right) = c.pan_gains();
        self.left.set(gain * left, snap);
        self.right.set(gain * right, snap);
        let swelled = curve(channels.master.volume) * curve(c.volume.max(FADED_IN));
        self.may_be = swelled * left.max(right);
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
        self.pitch_now = channels.pitch_of(channel as u8, bend);
        let (semitones, part) = c.modulation_range;
        self.vibrato_reach = semitones as f32 + part as f32 / 128.0;
        self.vibrato_rate = c.vibrato_rate as f32 / 64.0;
        self.vibrato_depth = c.vibrato_depth as f32 / 64.0;
        self.vibrato_delay = c.vibrato_delay as f32 / 64.0;
    }

    /// Takes the values of a song's track as those to go to, from the frame the lanes are
    /// written to (each at once while nothing of the track sounds). For a lane that moves,
    /// a few times a block: [`fill`](Self::fill) up to a frame, then the values there.
    pub(crate) fn set(&mut self, values: &StripValues) {
        self.by_table = true;
        let snap = self.idle;
        let (left, right) = if values.pan == 0.0 {
            (1.0, 1.0)
        } else {
            let angle = (values.pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
            let (right, left) = angle.sin_cos();
            let centre = std::f32::consts::SQRT_2;
            (left * centre, right * centre)
        };
        self.left.set(values.volume * left, snap);
        self.right.set(values.volume * right, snap);
        self.narrow.set(values.pan.abs().min(1.0), snap);
        self.reverb.set(values.reverb, snap);
        self.chorus.set(values.chorus, snap);
        for (lane, value) in self.macros.iter_mut().zip(values.macros) {
            lane.set(value, snap);
        }
        self.pitch_now = values.pitch;
        self.vibrato_reach = WHEEL_VIBRATO;
    }

    /// The volume over the block, for a track whose volume goes into its voices: one with
    /// the pan in the middle, where both sides are the volume.
    pub(crate) fn volume(&self) -> &Lane {
        &self.left
    }

    pub(crate) fn set_audible(&mut self, on: bool) {
        self.audible.set(on as u8 as f32, self.idle);
    }

    pub(crate) fn is_audible(&self) -> bool {
        self.audible.target != 0.0
    }

    /// It was muted and faded out up to here: it stays so for this block, whatever comes.
    pub(crate) fn stay_silent(&mut self) {
        if self.audible.now == 0.0 {
            self.audible.target = 0.0;
        }
    }

    pub(crate) fn set_gain(&mut self, gain: f32) {
        self.gain.set(gain, self.idle);
    }

    /// The gain over a stretch of the block; `None` where it is 1.
    pub(crate) fn gain(&self, from: usize, to: usize) -> Option<&[f32]> {
        let rest = self.gain.at[from] == 1.0 && self.gain.is_flat(from, to);
        (!rest).then(|| &self.gain.at[from..to])
    }

    /// Goes on from another strip's block, with its own gain.
    pub(crate) fn go_on_from(&mut self, other: &Strip) {
        let gain = self.gain.target;
        self.clone_from(other);
        self.gain.set(gain, other.idle);
    }

    /// Whether the voices reach the patch's effects at all.
    pub(crate) fn is_open(&self) -> bool {
        self.gain.target != 0.0
    }

    /// Writes the lanes up to `to`.
    pub(crate) fn fill(&mut self, to: usize) {
        let from = self.filled;
        if from >= to {
            return;
        }
        self.filled = to;
        let lanes = [
            &mut self.left,
            &mut self.right,
            &mut self.narrow,
            &mut self.reverb,
            &mut self.chorus,
            &mut self.gain,
        ];
        for lane in lanes.into_iter().chain(&mut self.macros) {
            if self.by_table {
                lane.fill_by(from, to, &self.glide);
            } else {
                lane.fill(from, to, self.keep);
            }
        }
        self.audible.fill_line(from, to, 1.0 / MUTE_FRAMES);
        self.pitch[from..to].fill(self.pitch_now);
    }

    /// The next block starts; `idle` says whether anything of the channel sounds.
    pub(crate) fn next_block(&mut self, idle: bool) {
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
                &mut self.gain,
            ];
            for lane in lanes.into_iter().chain(&mut self.macros) {
                lane.now = lane.target;
            }
        }
    }

    /// The vibrato's settings as messages give them: the wheel's reach, and the rate, the depth
    /// and the delay of the program's own.
    pub(crate) fn vibrato(&self) -> [i16; 4] {
        [
            (self.vibrato_reach * 128.0) as i16,
            (self.vibrato_rate * 64.0) as i16,
            (self.vibrato_depth * 64.0) as i16,
            (self.vibrato_delay * 64.0) as i16,
        ]
    }

    /// The pitch the channel is at now.
    pub(crate) fn pitch_now(&self) -> f32 {
        self.pitch_now
    }

    /// The louder side's level at a frame of the block.
    pub(crate) fn level_at(&self, frame: usize) -> f32 {
        self.left.at[frame].max(self.right.at[frame])
    }

    /// Puts a stereo sound through the channel's level and pan. At the centre
    /// both sides pass at -3 dB (a song's track: as they are); towards a side they move together, so that a
    /// stereo sound panned hard is heard there whole.
    pub(crate) fn place(&self, left: &mut [f32; BLOCK], right: &mut [f32; BLOCK]) {
        for i in 0..BLOCK {
            let (l, r) = (left[i], right[i]);
            let middle = 0.5 * (l + r);
            let narrow = self.narrow.at[i];
            left[i] = (l + (middle - l) * narrow) * self.left.at[i];
            right[i] = (r + (middle - r) * narrow) * self.right.at[i];
        }
    }

    /// The louder side's level, muted or not.
    pub(crate) fn level(&self) -> f32 {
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
            strip.follow(&channels, 0, None);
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
