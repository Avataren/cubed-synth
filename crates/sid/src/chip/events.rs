//! The chip from event to event: what [`Chip::render`] plays, for a fraction of the work.
//!
//! `render` clocks three voices cycle by cycle. A note mostly needs one of them, and mostly nothing
//! happens in a cycle but that an accumulator goes on. [`Chip::run`] goes from one cycle in which
//! more happens to the next: a register is written, an oscillator resets another or turns its
//! triangle over. Those cycles are [`Chip::clock`]'s; between them each voice goes by itself
//! (`voice/stretch.rs`), and one that is not heard is only carried along.
//!
//! What it leaves the chip in is what `render` does, register for register and counter for counter.
//! The samples are those of `render` as an `f64` has them, but for its last digits.
//!
//! Beside that it takes a sound from outside, the chip's EXT IN: through the filter where $17 has
//! its bit set, straight to the output where not.

use super::super::filter::Filter;
use super::super::revision::RevisionProfile;
use super::super::voice::stretch::{Heard, Lag, Place};
use super::super::waveform::{RING, SYNC, TRI};
use super::super::{SidModel, PAL_CLOCK_HZ};
use super::{source_of, Chip, ALL_VOICES, VOICE3_OFF};

/// Output samples that are worked out at once.
const CHUNK: usize = 32;

/// Bit 3 of $17: the sound from outside goes through the filter.
pub const FILTER_OUTSIDE: u8 = 0x08;

/// The rates [`Chip::at_any_rate`] works at.
const RATES: std::ops::RangeInclusive<f64> = 8_000.0..=800_000.0;

impl Chip {
    /// A chip for one note, at any output rate: beyond 800 kHz and below 8 kHz at the rate that is
    /// nearest, which plays a wrong pitch.
    pub fn at_any_rate(
        model: SidModel,
        profile: &'static RevisionProfile,
        sample_rate: f64,
    ) -> Chip {
        let rate = if sample_rate.is_finite() {
            sample_rate.clamp(*RATES.start(), *RATES.end())
        } else {
            super::DEFAULT_SAMPLE_RATE
        };
        // (At a rate it is known to take, and then at the one that is wanted.)
        let mut chip = match Chip::with_profile(model, super::DEFAULT_SAMPLE_RATE, profile) {
            Ok(chip) => chip,
            Err(e) => unreachable!("{e}"),
        };
        chip.sample_rate = rate;
        chip.filter = Filter::with_profile(model, profile, rate);
        chip.cycles_per_sample = PAL_CLOCK_HZ / rate;
        chip.dc_r = (-2.0 * std::f64::consts::PI * super::DC_BLOCK_HZ / rate).exp();
        chip
    }

    /// Fills `out` as [`render`](Self::render) does, with the sound `outside` at EXT IN: a voice at
    /// full level is between -1 and 1 there. It has to be as long as `out`.
    pub fn run(&mut self, out: &mut [f32], outside: Option<&[f32]>) {
        let mut done = 0;
        while done < out.len() {
            // A register that is written in a sample is heard from that sample on.
            let most = if self.pending.is_empty() { CHUNK } else { 1 };
            let n = most.min(out.len() - done);
            let mut cycles = [0u32; CHUNK];
            for cycles in &mut cycles[..n] {
                self.cycle_frac += self.cycles_per_sample;
                *cycles = self.cycle_frac as u32;
                self.cycle_frac -= *cycles as f64;
            }
            let mut sums = [[0.0f64; CHUNK]; 3];
            self.count(&cycles[..n], &mut sums);
            let outside = outside.and_then(|x| x.get(done..done + n));
            self.mix(&cycles[..n], &sums, outside, &mut out[done..done + n]);
            done += n;
        }
    }

    /// The digital part: the cycles of each sample, and what each voice adds up to in them.
    fn count(&mut self, cycles: &[u32], sums: &mut [[f64; CHUNK]; 3]) {
        let mut place = Place::first(cycles);
        let mut left: u32 = cycles.iter().sum();
        while left > 0 {
            if !self.pending.is_empty() {
                self.apply_due_writes();
            }
            let mask = self.voice_mask;
            let alone = self.until_event().min(left);
            if alone == 0 {
                self.clock();
                for (i, sums) in sums.iter_mut().enumerate() {
                    if mask & (1 << i) != 0 {
                        sums[place.sample] += self.voices[i].output();
                    }
                }
                place.skip(cycles, 1);
                left -= 1;
                continue;
            }
            let sources: [u32; 3] =
                std::array::from_fn(|i| self.voices[source_of(i)].accumulator());
            for (i, (voice, sums)) in self.voices.iter_mut().zip(&mut *sums).enumerate() {
                let heard = (mask & (1 << i) != 0).then_some(Heard {
                    cycles,
                    place,
                    sums,
                });
                voice.run(alone, sources[i], &self.lag, heard);
            }
            self.cycles += alone as u64;
            place.skip(cycles, alone);
            left -= alone;
        }
    }

    /// How many cycles from now on no register is written and no oscillator reaches another.
    #[inline]
    fn until_event(&self) -> u32 {
        let mut until = u32::MAX;
        for (cycle, _, _) in &self.pending {
            until = until.min((cycle - self.cycles) as u32);
        }
        for (i, voice) in self.voices.iter().enumerate() {
            if voice.is_falling_to_test() {
                return 0;
            }
            let source = &self.voices[source_of(i)];
            if voice.has_control(SYNC) {
                until = until.min(source.until_msb(false) - 1);
            }
            if voice.has_control(RING) && voice.has_control(TRI) {
                until = until.min(source.until_msb(true) - 1);
            }
        }
        until
    }

    /// The analog part: what goes through the filter and what goes past it, the volume and the
    /// output's coupling.
    fn mix(
        &mut self,
        cycles: &[u32],
        sums: &[[f64; CHUNK]; 3],
        outside: Option<&[f32]>,
        out: &mut [f32],
    ) {
        let n = cycles.len();
        let (mut filtered, mut direct) = ([0.0f64; CHUNK], [0.0f64; CHUNK]);
        let mut fed = false;
        for (i, sums) in sums.iter().enumerate() {
            let to = if self.voice_mask & (1 << i) == 0 {
                continue;
            } else if self.res_filt & (1 << i) != 0 {
                fed = true;
                &mut filtered
            } else if i != 2 || self.mode_vol & VOICE3_OFF == 0 {
                &mut direct
            } else {
                continue;
            };
            for ((to, sum), cycles) in to.iter_mut().zip(sums).zip(cycles) {
                *to += sum / (*cycles).max(1) as i32 as f64;
            }
        }
        if let Some(outside) = outside {
            let through = self.res_filt & FILTER_OUTSIDE != 0;
            fed |= through;
            let to = if through { &mut filtered } else { &mut direct };
            for (to, x) in to.iter_mut().zip(outside) {
                *to += f64::from(*x);
            }
        }
        if fed || !self.filter.is_empty() {
            self.filter.run(&mut filtered[..n]);
            if !fed {
                self.filter.settle();
            }
        }
        let standing = self.standing();
        let gain = self.volume_level(self.mode_vol) * self.base_gain * self.trim;
        let sign = self.filter_sign;
        let (r, mut x0, mut y) = (self.dc_r, self.dc_x, self.dc_y);
        for ((out, filtered), direct) in out.iter_mut().zip(&filtered).zip(&direct) {
            let x = (sign * filtered + direct + standing) * gain;
            y = x - x0 + r * y;
            x0 = x;
            *out = y as f32;
        }
        (self.dc_x, self.dc_y) = (x0, y);
    }

    /// The level that stands at the volume control when nothing plays.
    fn standing(&self) -> f64 {
        match self.model {
            SidModel::Sid8580 => 0.0,
            SidModel::Sid6581 => self.mix_dc,
        }
    }

    /// Closes the envelopes, their counters at 0 as after a long rest, with no writes waiting. The
    /// registers and the oscillators stay as they are.
    pub fn close(&mut self) {
        self.flush_writes();
        for (i, voice) in self.voices.iter_mut().enumerate() {
            voice.quench();
            self.written[7 * i + 4] = voice.control();
        }
    }

    /// Empties the filter and the coupling of the output: as they are when the registers have stood
    /// for long and nothing plays.
    pub fn settle(&mut self) {
        self.filter.empty();
        let gain = self.volume_level(self.mode_vol) * self.base_gain * self.trim;
        (self.dc_x, self.dc_y) = (self.standing() * gain, 0.0);
    }

    /// The filter of an 8580 opens as far as that of the chip does, up to 12 kHz. A song is played
    /// with the ceiling of 4 kHz that GoatTracker's playback has (`filter.rs`), and mixed for it.
    pub fn open_filter(&mut self) {
        self.filter.open();
    }

    /// Puts the oscillators somewhere in their cycles (24 bits each): they run on from when the
    /// computer was switched on, so nobody knows where a note finds them.
    pub fn set_phases(&mut self, phases: [u32; 3]) {
        for (voice, phase) in self.voices.iter_mut().zip(phases) {
            voice.set_phase(phase);
        }
    }

    /// Whether the envelopes of the voices that are heard are closed for as long as no gate opens.
    pub fn is_closed(&self) -> bool {
        (self.voices.iter().enumerate())
            .all(|(i, voice)| self.voice_mask & (1 << i) == 0 || voice.is_closed())
    }

    /// A gate that went up and down before the envelope made a step leaves it at 0 but not at rest:
    /// on the chip the release then begins at the top. Here it is closed.
    pub fn close_unstruck(&mut self) {
        for voice in &mut self.voices {
            voice.close_unstruck();
        }
    }

    /// How far the output is from rest: what its coupling still has to lose.
    pub fn unrest(&self) -> f64 {
        self.dc_y.abs()
    }

    /// The cutoff register whose cutoff is `octaves` above that of `register` on this chip, as near
    /// as it has one.
    pub fn cutoff_moved(&self, register: u16, octaves: f64) -> u16 {
        let hz = self.cutoff_hz_of(register);
        self.filter.register_for(hz * octaves.exp2())
    }

    /// The cutoff that a value of its register has on this chip, in hertz.
    pub fn cutoff_hz_of(&self, register: u16) -> f64 {
        let hz = match self.model {
            SidModel::Sid8580 => super::super::filter::cutoff_hz(register),
            SidModel::Sid6581 => {
                super::super::filter::cutoff_hz_6581_with(self.filter.profile(), register)
            }
        };
        hz.min(self.filter.ceiling())
    }
}

/// What a chip keeps for its voices' lag.
pub(super) fn lag() -> Lag {
    Lag::new(super::super::voice::attack_lag_alpha())
}

const _: () = assert!(ALL_VOICES == 7);
