//! What runs on by itself in the chip, whatever is played: the two LFOs and the noise. The whole
//! [`Chip`](crate::Chip) and a [`Voice`](crate::voice::Voice) by itself share it.
//!
//! From ymfm's `opl_registers_base::clock_noise_and_lfo` (see the crate's notice).

/// Samples the tremolo takes to come round: a triangle of 210 steps of 64, about 3.7 Hz.
pub const TREMOLO: u32 = 210 * 64;
/// Samples of one of the vibrato's eight steps, about 6.1 Hz for all of them.
pub const VIBRATO_STEP: u32 = 1024;
/// How far up its triangle the tremolo is at `at` samples of its round.
#[inline]
fn triangle(at: u32) -> u32 {
    if at < TREMOLO / 2 {
        at
    } else {
        TREMOLO + 63 - at
    }
}

/// The bits of the triangle that the depth leaves out: deep is 4.8 dB, shallow 1.
#[inline]
fn left_out(deep: bool) -> u32 {
    if deep {
        7
    } else {
        9
    }
}

/// What the tremolo takes from an operator that feels it, in steps of the envelope.
#[inline]
pub fn tremolo(at: u32, deep: bool) -> u32 {
    triangle(at) >> left_out(deep)
}

/// For how many samples after `at` it stays the same.
#[inline]
pub fn tremolo_stands(at: u32, deep: bool) -> u32 {
    let mask = (1 << left_out(deep)) - 1;
    let part = triangle(at) & mask;
    if at < TREMOLO / 2 {
        (mask - part).min(TREMOLO / 2 - 1 - at)
    } else {
        part.min(TREMOLO - 1 - at)
    }
}

/// The vibrato at `at` samples, as [`compute_phase_step`](crate::operator::compute_phase_step)
/// takes it: deep is 14 cents, shallow 7.
#[inline]
pub fn vibrato(at: u32, deep: bool) -> i32 {
    const STEPS: [i32; 8] = [8, 4, 0, -4, -8, -4, 0, 4];
    STEPS[((at / VIBRATO_STEP) & 7) as usize] >> (!deep as u32)
}

/// For how many samples after `at` it stays the same.
#[inline]
pub fn vibrato_stands(at: u32) -> u32 {
    VIBRATO_STEP - 1 - at % VIBRATO_STEP
}

/// The noise that the snare, the hi-hat and the cymbal are made with: a shift register of 23 bits.
#[derive(Clone, Copy, Debug)]
pub struct Noise(u32);

impl Default for Noise {
    /// As when the chip is switched on.
    fn default() -> Noise {
        Noise(1)
    }
}

impl Noise {
    /// Somewhere in its round, by any number.
    pub fn at(place: u32) -> Noise {
        // (With nothing in its 23 bits it would stay silent.)
        Noise((place & 0x7f_ffff).max(1))
    }

    #[inline]
    pub fn clock(&mut self) {
        let l = self.0 << 1;
        self.0 = l | (((l >> 23) ^ (l >> 9) ^ (l >> 8) ^ (l >> 1)) & 1);
    }

    /// Its bit, 0 or 1.
    #[inline]
    pub fn bit(self) -> u32 {
        (self.0 >> 23) & 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stands_as_long_as_it_says_and_no_longer() {
        for deep in [false, true] {
            let mut at = 0;
            while at < TREMOLO {
                let n = tremolo_stands(at, deep);
                for later in 0..=n {
                    assert_eq!(tremolo(at + later, deep), tremolo(at, deep), "{at}");
                }
                at += n + 1;
            }
            assert_eq!(at, TREMOLO, "it ends with a round");
        }
        for at in 0..10_000 {
            let n = vibrato_stands(at);
            assert_eq!(vibrato(at, true), vibrato(at + n, true));
        }
    }
}
