use crate::graph::ModulationProcessor;
use crate::modules::kit;
use crate::traits::{AudioNode, PortId};
use crate::traits::{Inputs, Outputs};
use cubed_simd::num::SimdFloat;
use cubed_simd::StdFloat;
use cubed_simd::{f32x4, Simd};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use std::any::Any;
#[cfg(feature = "wasm")]
use wasm_bindgen::prelude::wasm_bindgen;

/// The type of noise to generate.
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum NoiseType {
    White = 0,
    Pink = 1,
    Brownian = 2,
}

/// External update struct (e.g. from UI).
#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NoiseUpdate {
    pub noise_type: NoiseType,
    pub cutoff: f32,
    pub gain: f32,
    pub enabled: bool,
}

// --- Noise Constants ---
const PINK_P0: f32 = 0.99886;
const PINK_W0: f32 = 0.0555179;
const PINK_P1: f32 = 0.99332;
const PINK_W1: f32 = 0.0750759;
const PINK_P2: f32 = 0.96900;
const PINK_W2: f32 = 0.153_852;
const PINK_P3: f32 = 0.86650;
const PINK_W3: f32 = 0.3104856;
const PINK_P4: f32 = 0.55000;
const PINK_W4: f32 = 0.5329522;
const PINK_P5: f32 = -0.76160;
const PINK_W5: f32 = 0.0168980;
const PINK_W6_FACTOR: f32 = 0.115926;
const PINK_FINAL_WHITE_FACTOR: f32 = 0.5362;
const PINK_OUTPUT_SCALE: f32 = 0.15;

const BROWN_DECAY: f32 = 1.0 / 1.02;
const BROWN_WHITE_INPUT_SCALE: f32 = 0.02 / 1.02;
const BROWN_OUTPUT_SCALE: f32 = 4.57;

/// A noise generator node using SIMD and a simple RNG.
pub struct NoiseGenerator {
    sample_rate: f32,
    enabled: bool,
    base_gain: f32,
    /// See [`set_makeup`](Self::set_makeup).
    makeup: f32,
    noise_type: NoiseType,
    base_cutoff_normalized: f32,
    dc_offset: f32,

    // RNG state (xorshift-like)
    rng_state: [u32; 4],

    // Filter state (left channel)
    lp_state: f32x4,
    lp_state_scalar: f32,
    pink_b: [f32x4; 6],
    pink_b_scalar: [f32; 6],
    brown_state: f32x4,
    brown_state_scalar: f32,

    // Filter state (right channel)
    lp_state_r: f32x4,
    lp_state_scalar_r: f32,
    pink_b_r: [f32x4; 6],
    pink_b_scalar_r: [f32; 6],
    brown_state_r: f32x4,
    brown_state_scalar_r: f32,

    /// The clean quality, and whether it is the one that plays.
    clean: CleanNoise,
    is_clean: bool,

    // Scratch buffers for modulation
    scratch_cutoff_add: Vec<f32>,
    scratch_cutoff_mult: Vec<f32>,
    scratch_gain_add: Vec<f32>,
    scratch_gain_vca: Vec<f32>,
}

impl ModulationProcessor for NoiseGenerator {}

impl NoiseGenerator {
    const MIN_FREQUENCY_HZ: f32 = 10.0;
    const MAX_FREQUENCY_HZ_FACTOR: f32 = 0.499;
    const INITIAL_RNG_SEED: u32 = 123;
    const MAX_FILTER_ALPHA: f32 = 0.999;

    #[inline(always)]
    fn hz_to_normalized(hz: f32, sr: f32) -> f32 {
        let max_hz = sr * Self::MAX_FREQUENCY_HZ_FACTOR;
        let clamped = hz.clamp(Self::MIN_FREQUENCY_HZ, max_hz);
        (clamped - Self::MIN_FREQUENCY_HZ) / (max_hz - Self::MIN_FREQUENCY_HZ)
    }

    pub fn new(sample_rate: f32) -> Self {
        assert!(sample_rate > 0.0);
        let cap = 128;
        let init_cut = sample_rate * Self::MAX_FREQUENCY_HZ_FACTOR;
        let norm = Self::hz_to_normalized(init_cut, sample_rate);

        NoiseGenerator {
            sample_rate,
            enabled: true,
            base_gain: 1.0,
            makeup: 1.0,
            noise_type: NoiseType::White,
            base_cutoff_normalized: norm,
            dc_offset: 0.0,
            rng_state: [Self::INITIAL_RNG_SEED, 362436069, 521288629, 88675123],
            lp_state: f32x4::splat(0.0),
            lp_state_scalar: 0.0,
            pink_b: [f32x4::splat(0.0); 6],
            pink_b_scalar: [0.0; 6],
            brown_state: f32x4::splat(0.0),
            brown_state_scalar: 0.0,
            lp_state_r: f32x4::splat(0.0),
            lp_state_scalar_r: 0.0,
            pink_b_r: [f32x4::splat(0.0); 6],
            pink_b_scalar_r: [0.0; 6],
            brown_state_r: f32x4::splat(0.0),
            brown_state_scalar_r: 0.0,
            clean: CleanNoise::new(sample_rate),
            is_clean: false,
            scratch_cutoff_add: vec![0.0; cap],
            scratch_cutoff_mult: vec![1.0; cap],
            scratch_gain_add: vec![0.0; cap],
            scratch_gain_vca: vec![1.0; cap],
        }
    }

    /// What the noise is scaled by where the voices run at a multiple of the rate
    /// and part of it is above hearing (1 where they do not).
    pub(crate) fn set_makeup(&mut self, makeup: f32) {
        self.makeup = makeup;
    }

    fn ensure_scratch(&mut self, size: usize) {
        let grow = |v: &mut Vec<f32>, val: f32| {
            if v.len() < size {
                v.resize(size, val);
            }
        };
        grow(&mut self.scratch_cutoff_add, 0.0);
        grow(&mut self.scratch_cutoff_mult, 1.0);
        grow(&mut self.scratch_gain_add, 0.0);
        grow(&mut self.scratch_gain_vca, 1.0);
    }

    pub fn update(&mut self, upd: NoiseUpdate) {
        let old = self.noise_type;
        self.noise_type = upd.noise_type;
        if upd.cutoff.is_finite() {
            self.base_cutoff_normalized = Self::hz_to_normalized(upd.cutoff, self.sample_rate);
        }
        self.base_gain = upd.gain.max(0.0);
        self.enabled = upd.enabled;
        if old != self.noise_type {
            self.reset_noise_state();
        }
    }

    /// Quality 0 is the classic sound, any other the clean one: true pink and brown
    /// spectra, a cutoff where [`set_cutoff_position`](Self::set_cutoff_position)
    /// says it is, and noise of its own for each side of every `voice` and `node`.
    /// The same two numbers are the same noise.
    pub fn set_quality(&mut self, quality: u8, voice: usize, node: u128) {
        self.is_clean = quality != 0;
        let node = (node >> 64) as u64 ^ node as u64;
        self.clean
            .set_stream(node.wrapping_add((voice as u64 + 1).wrapping_mul(0x2545_f491_4f6c_dd1d)));
    }

    /// The cutoff of the clean quality, along its range: 0 is 20 Hz, 0.5 632 Hz, and
    /// every 0.1 a little under an octave; 1 is no filter at all. The same position
    /// is the same frequency at any sample rate.
    pub fn set_cutoff_position(&mut self, position: f32) {
        if position.is_finite() {
            self.clean.position = position.clamp(0.0, 1.0);
        }
    }

    pub fn set_seed(&mut self, seed: u32) {
        self.rng_state[0] = if seed == 0 { 1 } else { seed };
        self.reset_noise_state();
    }

    pub fn set_dc_offset(&mut self, off: f32) {
        self.dc_offset = off.clamp(-1.0, 1.0);
    }

    fn reset_noise_state(&mut self) {
        self.lp_state = f32x4::splat(0.0);
        self.lp_state_scalar = 0.0;
        self.pink_b = [f32x4::splat(0.0); 6];
        self.pink_b_scalar = [0.0; 6];
        self.brown_state = f32x4::splat(0.0);
        self.brown_state_scalar = 0.0;
        self.lp_state_r = f32x4::splat(0.0);
        self.lp_state_scalar_r = 0.0;
        self.pink_b_r = [f32x4::splat(0.0); 6];
        self.pink_b_scalar_r = [0.0; 6];
        self.brown_state_r = f32x4::splat(0.0);
        self.brown_state_scalar_r = 0.0;
    }

    // --- RNG ---
    #[inline(always)]
    fn next_rand_scalar(&mut self) -> f32 {
        let t = self.rng_state[1].wrapping_mul(5);
        let tmp = t.rotate_left(7).wrapping_mul(9);
        let shift = self.rng_state[1] << 9;
        self.rng_state[2] ^= self.rng_state[0];
        self.rng_state[3] ^= self.rng_state[1];
        self.rng_state[1] ^= self.rng_state[2];
        self.rng_state[0] ^= self.rng_state[3];
        self.rng_state[2] ^= shift;
        self.rng_state[3] = self.rng_state[3].rotate_left(11);
        (tmp as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    #[inline(always)]
    fn next_rand_simd(&mut self) -> f32x4 {
        f32x4::from_array([
            self.next_rand_scalar(),
            self.next_rand_scalar(),
            self.next_rand_scalar(),
            self.next_rand_scalar(),
        ])
    }

    // --- Noise generators ---
    #[inline(always)]
    fn white_simd(&mut self) -> f32x4 {
        self.next_rand_simd()
    }
    #[inline(always)]
    fn white_scalar(&mut self) -> f32 {
        self.next_rand_scalar()
    }

    #[inline(always)]
    fn pink_simd(&mut self) -> f32x4 {
        let w = self.white_simd();
        for i in 0..6 {
            let (p, wt) = match i {
                0 => (PINK_P0, PINK_W0),
                1 => (PINK_P1, PINK_W1),
                2 => (PINK_P2, PINK_W2),
                3 => (PINK_P3, PINK_W3),
                4 => (PINK_P4, PINK_W4),
                5 => (PINK_P5, PINK_W5),
                _ => unreachable!(),
            };
            let pb = &mut self.pink_b[i];
            *pb = Simd::splat(p).mul_add(*pb, Simd::splat(wt) * w);
        }
        let sum = self.pink_b.iter().copied().reduce(|a, b| a + b).unwrap()
            + Simd::splat(PINK_W6_FACTOR) * w
            + Simd::splat(PINK_FINAL_WHITE_FACTOR) * w;
        sum * Simd::splat(PINK_OUTPUT_SCALE)
    }
    #[inline(always)]
    fn pink_scalar(&mut self) -> f32 {
        let w = self.white_scalar();
        for i in 0..6 {
            let (p, wt) = match i {
                0 => (PINK_P0, PINK_W0),
                1 => (PINK_P1, PINK_W1),
                2 => (PINK_P2, PINK_W2),
                3 => (PINK_P3, PINK_W3),
                4 => (PINK_P4, PINK_W4),
                5 => (PINK_P5, PINK_W5),
                _ => unreachable!(),
            };
            self.pink_b_scalar[i] = p.mul_add(self.pink_b_scalar[i], wt * w);
        }
        let sum = self.pink_b_scalar.iter().copied().sum::<f32>()
            + PINK_W6_FACTOR * w
            + PINK_FINAL_WHITE_FACTOR * w;
        sum * PINK_OUTPUT_SCALE
    }

    #[inline(always)]
    fn brown_simd(&mut self) -> f32x4 {
        let w = self.white_simd();
        self.brown_state = Simd::splat(BROWN_DECAY)
            .mul_add(self.brown_state, Simd::splat(BROWN_WHITE_INPUT_SCALE) * w);
        self.brown_state * Simd::splat(BROWN_OUTPUT_SCALE)
    }
    #[inline(always)]
    fn brown_scalar(&mut self) -> f32 {
        let w = self.white_scalar();
        self.brown_state_scalar =
            BROWN_DECAY.mul_add(self.brown_state_scalar, BROWN_WHITE_INPUT_SCALE * w);
        self.brown_state_scalar * BROWN_OUTPUT_SCALE
    }

    #[inline(always)]
    fn normalized_cutoff_to_alpha_simd(n: f32x4) -> f32x4 {
        (n * n).simd_clamp(Simd::splat(0.0), Simd::splat(Self::MAX_FILTER_ALPHA))
    }
    #[inline(always)]
    fn normalized_cutoff_to_alpha_scalar(n: f32) -> f32 {
        (n * n).clamp(0.0, Self::MAX_FILTER_ALPHA)
    }

    #[inline(always)]
    fn apply_filter_simd(&mut self, input: f32x4, alpha: f32x4) -> f32x4 {
        let a = alpha.simd_clamp(Simd::splat(0.0), Simd::splat(Self::MAX_FILTER_ALPHA));
        self.lp_state = a.mul_add(input, (Simd::splat(1.0) - a) * self.lp_state);
        self.lp_state
    }
    #[inline(always)]
    fn apply_filter_scalar(&mut self, input: f32, alpha: f32) -> f32 {
        let a = alpha.clamp(0.0, Self::MAX_FILTER_ALPHA);
        self.lp_state_scalar = a.mul_add(input, (1.0 - a) * self.lp_state_scalar);
        self.lp_state_scalar
    }

    // Right channel versions
    #[inline(always)]
    fn pink_simd_r(&mut self) -> f32x4 {
        let w = self.white_simd();
        for i in 0..6 {
            let (p, wt) = match i {
                0 => (PINK_P0, PINK_W0),
                1 => (PINK_P1, PINK_W1),
                2 => (PINK_P2, PINK_W2),
                3 => (PINK_P3, PINK_W3),
                4 => (PINK_P4, PINK_W4),
                5 => (PINK_P5, PINK_W5),
                _ => unreachable!(),
            };
            let pb = &mut self.pink_b_r[i];
            *pb = Simd::splat(p).mul_add(*pb, Simd::splat(wt) * w);
        }
        let sum = self.pink_b_r.iter().copied().reduce(|a, b| a + b).unwrap()
            + Simd::splat(PINK_W6_FACTOR) * w
            + Simd::splat(PINK_FINAL_WHITE_FACTOR) * w;
        sum * Simd::splat(PINK_OUTPUT_SCALE)
    }
    #[inline(always)]
    fn pink_scalar_r(&mut self) -> f32 {
        let w = self.white_scalar();
        for i in 0..6 {
            let (p, wt) = match i {
                0 => (PINK_P0, PINK_W0),
                1 => (PINK_P1, PINK_W1),
                2 => (PINK_P2, PINK_W2),
                3 => (PINK_P3, PINK_W3),
                4 => (PINK_P4, PINK_W4),
                5 => (PINK_P5, PINK_W5),
                _ => unreachable!(),
            };
            self.pink_b_scalar_r[i] = p.mul_add(self.pink_b_scalar_r[i], wt * w);
        }
        let sum = self.pink_b_scalar_r.iter().copied().sum::<f32>()
            + PINK_W6_FACTOR * w
            + PINK_FINAL_WHITE_FACTOR * w;
        sum * PINK_OUTPUT_SCALE
    }

    #[inline(always)]
    fn brown_simd_r(&mut self) -> f32x4 {
        let w = self.white_simd();
        self.brown_state_r = Simd::splat(BROWN_DECAY)
            .mul_add(self.brown_state_r, Simd::splat(BROWN_WHITE_INPUT_SCALE) * w);
        self.brown_state_r * Simd::splat(BROWN_OUTPUT_SCALE)
    }
    #[inline(always)]
    fn brown_scalar_r(&mut self) -> f32 {
        let w = self.white_scalar();
        self.brown_state_scalar_r =
            BROWN_DECAY.mul_add(self.brown_state_scalar_r, BROWN_WHITE_INPUT_SCALE * w);
        self.brown_state_scalar_r * BROWN_OUTPUT_SCALE
    }

    #[inline(always)]
    fn apply_filter_simd_r(&mut self, input: f32x4, alpha: f32x4) -> f32x4 {
        let a = alpha.simd_clamp(Simd::splat(0.0), Simd::splat(Self::MAX_FILTER_ALPHA));
        self.lp_state_r = a.mul_add(input, (Simd::splat(1.0) - a) * self.lp_state_r);
        self.lp_state_r
    }
    #[inline(always)]
    fn apply_filter_scalar_r(&mut self, input: f32, alpha: f32) -> f32 {
        let a = alpha.clamp(0.0, Self::MAX_FILTER_ALPHA);
        self.lp_state_scalar_r = a.mul_add(input, (1.0 - a) * self.lp_state_scalar_r);
        self.lp_state_scalar_r
    }

    /// Core block-processing entry.
    pub fn process_block<'a>(
        &mut self,
        inputs: &Inputs<'a>,
        outputs: &mut Outputs<'_>,
        buffer_size: usize,
    ) {
        if !self.enabled {
            if let Some(buf) = outputs.get_mut(&PortId::AudioOutput0) {
                buf[..buffer_size].fill(0.0);
            }
            if let Some(buf) = outputs.get_mut(&PortId::AudioOutput1) {
                buf[..buffer_size].fill(0.0);
            }
            return;
        }

        // Check that we have at least one output
        let has_out0 = outputs.contains_key(&PortId::AudioOutput0);
        let has_out1 = outputs.contains_key(&PortId::AudioOutput1);
        if !has_out0 && !has_out1 {
            return;
        }

        self.ensure_scratch(buffer_size);

        // 1) Accumulate modulation
        let cs = inputs.get(&PortId::CutoffMod);
        let gs = inputs.get(&PortId::GainMod);

        Self::accumulate_modulations_inplace(
            buffer_size,
            cs,
            &mut self.scratch_cutoff_add,
            &mut self.scratch_cutoff_mult,
        );

        Self::accumulate_modulations_inplace(
            buffer_size,
            gs,
            &mut self.scratch_gain_add,
            &mut self.scratch_gain_vca,
        );

        if self.is_clean {
            self.process_clean(outputs, buffer_size, cs.is_some_and(|s| !s.is_empty()));
            return;
        }

        // 2) Combine
        // Combine cutoff:
        for i in 0..buffer_size {
            let base = self.base_cutoff_normalized + self.scratch_cutoff_add[i];
            let m = self.scratch_cutoff_mult[i];
            self.scratch_cutoff_mult[i] = base * m;
        }

        // Combine gain:
        for i in 0..buffer_size {
            let base = self.base_gain + self.scratch_gain_add[i];
            let vca = self.scratch_gain_vca[i];
            self.scratch_gain_vca[i] = base * vca * self.makeup;
        }

        // 3) Pick noise fns once for left and right
        let (n4_l, n1_l, n4_r, n1_r): (
            fn(&mut _) -> f32x4,
            fn(&mut _) -> f32,
            fn(&mut _) -> f32x4,
            fn(&mut _) -> f32,
        ) = match self.noise_type {
            NoiseType::White => (
                Self::white_simd,
                Self::white_scalar,
                Self::white_simd,
                Self::white_scalar,
            ),
            NoiseType::Pink => (
                Self::pink_simd,
                Self::pink_scalar,
                Self::pink_simd_r,
                Self::pink_scalar_r,
            ),
            NoiseType::Brownian => (
                Self::brown_simd,
                Self::brown_scalar,
                Self::brown_simd_r,
                Self::brown_scalar_r,
            ),
        };

        // Initialize output buffers
        if let Some(buf) = outputs.get_mut(&PortId::AudioOutput0) {
            buf[..buffer_size].fill(0.0);
        }
        if let Some(buf) = outputs.get_mut(&PortId::AudioOutput1) {
            buf[..buffer_size].fill(0.0);
        }

        // 4) SIMD loop - process left and right channels
        let lanes = 4;
        let chunks = buffer_size / lanes;
        let dc4 = Simd::splat(self.dc_offset);

        for i in 0..chunks {
            let idx = i * lanes;
            let cut_v = Simd::from_slice(&self.scratch_cutoff_mult[idx..][..lanes])
                .simd_clamp(Simd::splat(0.0), Simd::splat(1.0));
            let gain_v =
                Simd::from_slice(&self.scratch_gain_vca[idx..][..lanes]).simd_max(Simd::splat(0.0));
            let alpha = Self::normalized_cutoff_to_alpha_simd(cut_v);

            // Left channel
            let noise_l = n4_l(self);
            let filt_l = self.apply_filter_simd(noise_l, alpha) + dc4;
            let outv_l = filt_l * gain_v;

            // Right channel
            let noise_r = n4_r(self);
            let filt_r = self.apply_filter_simd_r(noise_r, alpha) + dc4;
            let outv_r = filt_r * gain_v;

            if let Some(buf) = outputs.get_mut(&PortId::AudioOutput0) {
                outv_l.copy_to_slice(&mut buf[idx..][..lanes]);
            }
            if let Some(buf) = outputs.get_mut(&PortId::AudioOutput1) {
                outv_r.copy_to_slice(&mut buf[idx..][..lanes]);
            }
        }

        // 5) Remainder
        let start = chunks * lanes;
        for i in start..buffer_size {
            let cut = self.scratch_cutoff_mult[i].clamp(0.0, 1.0);
            let gain = self.scratch_gain_vca[i].max(0.0);
            let alpha = Self::normalized_cutoff_to_alpha_scalar(cut);

            // Left channel
            let noise_l = n1_l(self);
            let filt_l = self.apply_filter_scalar(noise_l, alpha) + self.dc_offset;
            let out_l = filt_l * gain;

            // Right channel
            let noise_r = n1_r(self);
            let filt_r = self.apply_filter_scalar_r(noise_r, alpha) + self.dc_offset;
            let out_r = filt_r * gain;

            if let Some(buf) = outputs.get_mut(&PortId::AudioOutput0) {
                buf[i] = out_l;
            }
            if let Some(buf) = outputs.get_mut(&PortId::AudioOutput1) {
                buf[i] = out_r;
            }
        }

        // A cutoff modulation that was no number must not stay in the filters.
        let sum = (self.lp_state + self.lp_state_r).reduce_sum();
        if !(sum + self.lp_state_scalar + self.lp_state_scalar_r).is_finite() {
            self.reset_noise_state();
        }
    }
}

/// What makes white noise pink, by Paul Kellet: poles and weights that fall 3 dB
/// an octave to within 0.05 dB from 9 Hz up at 44.1 kHz. A slope that is the same
/// everywhere stays when a higher rate moves the poles up.
const PINK_POLES: [f32; 6] = [PINK_P0, PINK_P1, PINK_P2, PINK_P3, PINK_P4, PINK_P5];
const PINK_WEIGHTS: [f32; 6] = [PINK_W0, PINK_W1, PINK_W2, PINK_W3, PINK_W4, -PINK_W5];

/// Below here brown noise stops growing: it would only push speakers around.
const BROWN_CORNER_HZ: f32 = 20.0;
/// The level of brown noise at any rate, RMS: its peaks just reach 1.
const BROWN_RMS: f32 = 0.25;
/// The RMS of numbers spread evenly over -1 to 1.
const UNIFORM_RMS: f32 = 0.577_350_3;

/// One side's noise in the clean quality.
struct Side {
    rng: kit::Rng,
    pink: [f32; 6],
    /// The white sample before.
    before: f32,
    brown: f32,
    low: f32,
}

impl Side {
    /// A side that sounds as if it had been running forever: started from silence,
    /// the low end of a note's noise would come in late.
    fn new(seed: u64) -> Side {
        let mut rng = kit::Rng::new(seed);
        let pink = std::array::from_fn(|k| {
            let (p, w) = (PINK_POLES[k], PINK_WEIGHTS[k]);
            rng.bipolar() * w / (1.0 - p * p).sqrt()
        });
        let brown = rng.bipolar() * BROWN_RMS / UNIFORM_RMS;
        Side {
            rng,
            pink,
            before: 0.0,
            brown,
            low: 0.0,
        }
    }
}

/// The noise of the clean quality.
struct CleanNoise {
    sample_rate: f32,
    stream: u64,
    sides: [Side; 2],
    position: f32,
    /// The cutoff position and the gain at the end of the last block, if there was
    /// one.
    last: Option<(f32, f32)>,
    /// Per sample: the filter's coefficient, then the gain.
    open: Vec<f32>,
    gain: Vec<f32>,
}

impl CleanNoise {
    fn new(sample_rate: f32) -> CleanNoise {
        CleanNoise {
            sample_rate,
            stream: 0,
            sides: [Side::new(1), Side::new(2)],
            position: 1.0,
            last: None,
            open: vec![1.0; 128],
            gain: vec![1.0; 128],
        }
    }

    fn set_stream(&mut self, stream: u64) {
        if self.stream != stream {
            self.stream = stream;
            self.sides = [Side::new(stream), Side::new(!stream)];
        }
    }

    /// Renders a side through the filter: `next` makes a sample of its noise.
    #[inline(always)]
    fn render(
        side: &mut Side,
        open: &[f32],
        gain: &[f32],
        dc: f32,
        out: &mut [f32],
        mut next: impl FnMut(&mut Side) -> f32,
    ) {
        let mut low = side.low;
        for ((out, open), gain) in out.iter_mut().zip(open).zip(gain) {
            low += open * (next(side) - low);
            *out = (low + dc) * gain;
        }
        side.low = low;
        kit::flush(std::slice::from_mut(&mut side.low));
    }

    fn render_side(&mut self, side: usize, kind: NoiseType, dc: f32, out: &mut [f32]) {
        let (open, gain) = (&self.open[..out.len()], &self.gain[..out.len()]);
        let side = &mut self.sides[side];
        // As much noise per Hz at any rate: pink is by its nature, white spreads its
        // power over the band there is, and brown is set to its level below.
        let white = (self.sample_rate / 48_000.0).sqrt();
        match kind {
            NoiseType::White => {
                Self::render(side, open, gain, dc, out, |s| s.rng.bipolar() * white)
            }
            NoiseType::Pink => Self::render(side, open, gain, dc, out, |s| {
                let w = s.rng.bipolar();
                let mut sum = w * PINK_FINAL_WHITE_FACTOR + s.before * PINK_W6_FACTOR;
                for k in 0..6 {
                    s.pink[k] = PINK_POLES[k] * s.pink[k] + PINK_WEIGHTS[k] * w;
                    sum += s.pink[k];
                }
                s.before = w;
                sum * PINK_OUTPUT_SCALE
            }),
            NoiseType::Brownian => {
                let keep = (-std::f32::consts::TAU * BROWN_CORNER_HZ / self.sample_rate).exp();
                let add = BROWN_RMS / UNIFORM_RMS * (1.0 - keep * keep).sqrt();
                Self::render(side, open, gain, dc, out, |s| {
                    s.brown = keep * s.brown + add * s.rng.bipolar();
                    s.brown
                })
            }
        }
    }

    /// The coefficient of a one-pole low-pass (`y += c * (x - y)`) that is 3 dB down
    /// at `position`: exactly there, also near Nyquist, where the usual formula is
    /// an octave off.
    #[inline(always)]
    fn coefficient(position: f32, sample_rate: f32) -> f32 {
        // NaN is 0.
        #[allow(clippy::manual_clamp)]
        let position = position.max(0.0).min(1.0);
        let hz = 20.0 * kit::exp2(position * 9.965_784);
        let s = kit::sin_cycle((hz / sample_rate).min(0.5) * 0.5);
        // c - 1 for c = 2 - cos w.
        let c = 2.0 * s * s;
        let closed = (c * (c + 2.0)).sqrt() - c;
        // Over the last twentieth the filter goes away.
        let away = (position * 20.0 - 19.0).max(0.0);
        closed + (1.0 - closed) * away
    }
}

impl NoiseGenerator {
    /// The block in the clean quality; the modulation is in the scratch buffers.
    fn process_clean(&mut self, outputs: &mut Outputs<'_>, size: usize, cutoff_moves: bool) {
        let clean = &mut self.clean;
        for buffer in [&mut clean.open, &mut clean.gain] {
            if buffer.len() < size {
                buffer.resize(size, 1.0);
            }
        }
        let to = (clean.position, self.base_gain);
        let from = clean.last.replace(to).unwrap_or(to);
        let step = 1.0 / size.max(1) as f32;
        let rate = clean.sample_rate;
        let open = &mut clean.open[..size];
        if !cutoff_moves && from.0 == to.0 {
            open.fill(CleanNoise::coefficient(to.0, rate));
        } else {
            let moved = self
                .scratch_cutoff_add
                .iter()
                .zip(&self.scratch_cutoff_mult);
            for (i, (open, (add, mult))) in open.iter_mut().zip(moved).enumerate() {
                let setting = from.0 + (to.0 - from.0) * ((i + 1) as f32 * step);
                *open = CleanNoise::coefficient((setting + add) * mult, rate);
            }
        }
        let gain = &mut clean.gain[..size];
        let moved = self.scratch_gain_add.iter().zip(&self.scratch_gain_vca);
        for (i, (gain, (add, vca))) in gain.iter_mut().zip(moved).enumerate() {
            let setting = from.1 + (to.1 - from.1) * ((i + 1) as f32 * step);
            *gain = ((setting + add) * vca).max(0.0);
        }
        for (side, port) in [PortId::AudioOutput0, PortId::AudioOutput1]
            .into_iter()
            .enumerate()
        {
            if let Some(out) = outputs.get_mut(&port) {
                clean.render_side(side, self.noise_type, self.dc_offset, &mut out[..size]);
            }
        }
    }
}

impl AudioNode for NoiseGenerator {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        [
            (PortId::AudioOutput0, true),
            (PortId::AudioOutput1, true),
            (PortId::CutoffMod, false),
            (PortId::GainMod, false),
        ]
        .iter()
        .copied()
        .collect()
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        self.process_block(inputs, outputs, buffer_size);
    }

    fn is_endless(&self) -> bool {
        true
    }

    fn reset(&mut self) {
        // The clean noise has no start to go back to: it goes on.
        self.reset_noise_state();
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn is_active(&self) -> bool {
        self.enabled
    }
    fn set_active(&mut self, a: bool) {
        self.enabled = a;
    }
    fn name(&self) -> &'static str {
        "Noise Generator"
    }
    fn node_type(&self) -> &str {
        "noise_generator"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::ModulationSource;
    use crate::traits::AudioNode;
    use crate::PortMap;
    const SR: f32 = 44_100.0;
    const BS: usize = 1024;
    const LOOPS: usize = 50;
    const TH: f32 = 0.90;

    fn run(nt: NoiseType) -> f32 {
        let mut gen = NoiseGenerator::new(SR);
        gen.update(NoiseUpdate {
            noise_type: nt,
            cutoff: SR * NoiseGenerator::MAX_FREQUENCY_HZ_FACTOR,
            gain: 1.0,
            enabled: true,
        });
        let mut buf = vec![0.0f32; BS];
        let inputs: PortMap<Vec<ModulationSource>> = PortMap::default();
        let mut peak: f32 = 0.0;
        for _ in 0..LOOPS {
            let mut outs: Outputs<'_> = Outputs::default();
            outs.insert(PortId::AudioOutput0, &mut buf);
            gen.process(&inputs.as_inputs(), &mut outs, BS);
            for &s in &buf {
                peak = peak.max(s.abs())
            }
        }
        peak
    }

    #[test]
    fn white_peak() {
        assert!(run(NoiseType::White) > TH);
    }
    #[test]
    fn pink_peak() {
        assert!(run(NoiseType::Pink) > TH);
    }
    #[test]
    fn brown_peak() {
        assert!(run(NoiseType::Brownian) > TH);
    }
}
