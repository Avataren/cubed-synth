use std::f64::consts::PI as PI64;
#[cfg(feature = "wasm")]
use wasm_bindgen::prelude::wasm_bindgen;

#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilterType {
    LowPass,
    LowShelf,
    Peaking,
    HighShelf,
    Notch,
    HighPass,
    Ladder,
    Comb,
    BandPass,
}

pub trait Filter {
    fn process(&mut self, input: f32) -> f32;
    fn reset(&mut self);
}

#[derive(Clone, Copy, Debug)]
pub struct Biquad {
    pub filter_type: FilterType,
    pub sample_rate: f32,
    pub frequency: f32,
    pub q: f32,
    pub gain_db: f32,
    /// The gain the last design had, as a factor, and its square root.
    gain: (f32, f64, f64),
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Biquad {
    pub fn new(
        filter_type: FilterType,
        sample_rate: f32,
        frequency: f32,
        q: f32,
        gain_db: f32,
    ) -> Self {
        let mut filter = Self {
            filter_type,
            sample_rate: sample_rate.max(1.0),
            frequency: frequency.clamp(10.0, sample_rate * 0.4999),
            q: q.max(0.01),
            gain_db,
            gain: (0.0, 1.0, 1.0),
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            x1: 0.0,
            x2: 0.0,
            y1: 0.0,
            y2: 0.0,
        };
        filter.update_coefficients();
        filter
    }

    #[allow(dead_code)]
    fn normalize_coeffs(&mut self) {
        let norm_factor = match self.filter_type {
            FilterType::LowPass | FilterType::Notch => {
                (self.b0 + self.b1 + self.b2) / (1.0 + self.a1 + self.a2)
            }
            FilterType::HighPass => (self.b0 - self.b1 + self.b2) / (1.0 - self.a1 + self.a2),
            _ => 1.0,
        };
        if norm_factor.abs() > 1e-8 {
            self.b0 /= norm_factor;
            self.b1 /= norm_factor;
            self.b2 /= norm_factor;
        }
    }

    /// [`update_coefficients`](Self::update_coefficients), taking them from
    /// `twin` when they are the same (the stages of a cascade, whose gains only
    /// matter to a shelf or a peak).
    pub fn update_coefficients_from(&mut self, twin: &Biquad) {
        let gain_matters = matches!(
            self.filter_type,
            FilterType::Peaking | FilterType::LowShelf | FilterType::HighShelf
        );
        if self.filter_type == twin.filter_type
            && self.sample_rate == twin.sample_rate
            && self.frequency == twin.frequency
            && self.q == twin.q
            && (!gain_matters || self.gain_db == twin.gain_db)
        {
            (self.b0, self.b1, self.b2) = (twin.b0, twin.b1, twin.b2);
            (self.a1, self.a2) = (twin.a1, twin.a2);
        } else {
            self.update_coefficients();
        }
    }

    pub fn update_coefficients(&mut self) {
        let sr64 = self.sample_rate as f64;
        let freq64 = self.frequency.clamp(1.0, self.sample_rate * 0.49999) as f64;
        let q64 = self.q.max(0.001) as f64;
        // Only the shelves and the peak have a gain.
        if self.gain_db != self.gain.0
            && matches!(
                self.filter_type,
                FilterType::Peaking | FilterType::LowShelf | FilterType::HighShelf
            )
        {
            let gain_db64 = self.gain_db as f64;
            self.gain = (
                self.gain_db,
                10.0_f64.powf(gain_db64 / 20.0),
                10.0_f64.powf(gain_db64 / 40.0),
            );
        }
        let (_, a_lin64, a_sqrt64) = self.gain;

        let omega64 = 2.0 * PI64 * freq64 / sr64;
        let (sn64, cs64) = omega64.sin_cos();
        let alpha64 = sn64 / (2.0 * q64);
        let two_cs64 = 2.0 * cs64;

        // Initialize f64 temp variables to satisfy the compiler
        let mut b0_64: f64 = 0.0;
        let mut b1_64: f64 = 0.0;
        let mut b2_64: f64 = 0.0;
        let mut a0_64: f64 = 1.0; // Initialize a0 to 1.0 to avoid division by zero if path not taken
        let mut a1_64: f64 = 0.0;
        let mut a2_64: f64 = 0.0;

        let mut use_direct_assignment = false;

        match self.filter_type {
            FilterType::LowPass => {
                let omega_half64 = omega64 / 2.0;
                let sn_half64 = omega_half64.sin();
                let a0_val = 1.0 + alpha64; // Calculate a0 for normalization factor
                if a0_val.abs() < 1e-12 {
                    // Handle error case directly, maybe set to pass-through
                    self.b0 = 1.0;
                    self.b1 = 0.0;
                    self.b2 = 0.0;
                    self.a1 = 0.0;
                    self.a2 = 0.0;
                } else {
                    let scale = 1.0 / a0_val;
                    let sn_half_sq = sn_half64 * sn_half64;
                    self.b0 = (sn_half_sq * scale) as f32;
                    self.b1 = (2.0 * sn_half_sq * scale) as f32;
                    self.b2 = (sn_half_sq * scale) as f32;
                    self.a1 = ((-two_cs64) * scale) as f32;
                    self.a2 = ((1.0 - alpha64) * scale) as f32;
                }
                use_direct_assignment = true;
            }
            FilterType::HighPass => {
                let omega_half64 = omega64 / 2.0;
                let cs_half64 = omega_half64.cos();
                let a0_val = 1.0 + alpha64; // Calculate a0 for normalization factor
                if a0_val.abs() < 1e-12 {
                    // Handle error case directly
                    self.b0 = 1.0;
                    self.b1 = 0.0;
                    self.b2 = 0.0;
                    self.a1 = 0.0;
                    self.a2 = 0.0;
                } else {
                    let scale = 1.0 / a0_val;
                    let cs_half_sq = cs_half64 * cs_half64;
                    self.b0 = (cs_half_sq * scale) as f32;
                    self.b1 = (-2.0 * cs_half_sq * scale) as f32;
                    self.b2 = (cs_half_sq * scale) as f32;
                    self.a1 = ((-two_cs64) * scale) as f32;
                    self.a2 = ((1.0 - alpha64) * scale) as f32;
                }
                use_direct_assignment = true;
            }
            FilterType::BandPass => {
                b0_64 = alpha64;
                b1_64 = 0.0;
                b2_64 = -alpha64;
                a0_64 = 1.0 + alpha64;
                a1_64 = -two_cs64;
                a2_64 = 1.0 - alpha64;
            }
            FilterType::Notch => {
                b0_64 = 1.0;
                b1_64 = -two_cs64;
                b2_64 = 1.0;
                a0_64 = 1.0 + alpha64;
                a1_64 = -two_cs64;
                a2_64 = 1.0 - alpha64;
            }
            FilterType::Peaking => {
                b0_64 = 1.0 + alpha64 * a_lin64;
                b1_64 = -two_cs64;
                b2_64 = 1.0 - alpha64 * a_lin64;
                a0_64 = 1.0 + alpha64 / a_lin64;
                a1_64 = -two_cs64;
                a2_64 = 1.0 - alpha64 / a_lin64;
            }
            FilterType::LowShelf => {
                let beta64 = 2.0 * a_sqrt64 * alpha64;
                let a_plus_1 = a_lin64 + 1.0;
                let a_minus_1 = a_lin64 - 1.0;

                b0_64 = a_lin64 * (a_plus_1 - a_minus_1 * cs64 + beta64);
                b1_64 = 2.0 * a_lin64 * (a_minus_1 - a_plus_1 * cs64);
                b2_64 = a_lin64 * (a_plus_1 - a_minus_1 * cs64 - beta64);
                a0_64 = a_plus_1 + a_minus_1 * cs64 + beta64;
                a1_64 = -2.0 * (a_minus_1 + a_plus_1 * cs64);
                a2_64 = a_plus_1 + a_minus_1 * cs64 - beta64;
            }
            FilterType::HighShelf => {
                let beta64 = 2.0 * a_sqrt64 * alpha64;
                let a_plus_1 = a_lin64 + 1.0;
                let a_minus_1 = a_lin64 - 1.0;

                b0_64 = a_lin64 * (a_plus_1 + a_minus_1 * cs64 + beta64);
                b1_64 = -2.0 * a_lin64 * (a_minus_1 + a_plus_1 * cs64);
                b2_64 = a_lin64 * (a_plus_1 + a_minus_1 * cs64 - beta64);
                a0_64 = a_plus_1 - a_minus_1 * cs64 + beta64;
                a1_64 = 2.0 * (a_minus_1 - a_plus_1 * cs64);
                a2_64 = a_plus_1 - a_minus_1 * cs64 - beta64;
            }
            FilterType::Ladder | FilterType::Comb => {
                // Set to pass-through (will be handled by the final check anyway)
                self.b0 = 1.0;
                self.b1 = 0.0;
                self.b2 = 0.0;
                self.a1 = 0.0;
                self.a2 = 0.0;
                use_direct_assignment = true; // Skip normalization path for these
            }
        }

        if !use_direct_assignment {
            if a0_64.abs() < 1e-12 {
                self.b0 = 1.0;
                self.b1 = 0.0;
                self.b2 = 0.0;
                self.a1 = 0.0;
                self.a2 = 0.0;
            } else {
                let a0_inv = 1.0 / a0_64;
                self.b0 = (b0_64 * a0_inv) as f32;
                self.b1 = (b1_64 * a0_inv) as f32;
                self.b2 = (b2_64 * a0_inv) as f32;
                self.a1 = (a1_64 * a0_inv) as f32;
                self.a2 = (a2_64 * a0_inv) as f32;
            }
        }

        // Final safety check applies to all paths
        if !self.b0.is_finite()
            || !self.b1.is_finite()
            || !self.b2.is_finite()
            || !self.a1.is_finite()
            || !self.a2.is_finite()
        {
            self.b0 = 1.0;
            self.b1 = 0.0;
            self.b2 = 0.0;
            self.a1 = 0.0;
            self.a2 = 0.0;
        }
    }

    #[inline(always)]
    pub fn process(&mut self, input: f32) -> f32 {
        let output = self.b0 * input + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1
            - self.a2 * self.y2;

        self.x2 = self.x1;
        self.x1 = input;
        self.y2 = self.y1;
        self.y1 = if output.abs() < 1e-18 { 0.0 } else { output };

        self.y1
    }

    fn reset(&mut self) {
        self.x1 = 0.0;
        self.x2 = 0.0;
        self.y1 = 0.0;
        self.y2 = 0.0;
    }

    fn coefs(&self) -> [f32; 5] {
        [self.b0, self.b1, self.b2, self.a1, self.a2]
    }

    fn state(&self) -> [f32; 4] {
        [self.x1, self.x2, self.y1, self.y2]
    }

    fn set_state(&mut self, state: [f32; 4]) {
        [self.x1, self.x2, self.y1, self.y2] = state;
    }

    /// The sum of what the filter remembers: not finite if any of it is not.
    pub(crate) fn state_sum(&self) -> f32 {
        self.state().iter().sum()
    }

    /// Whether the coefficients are those of this design, near enough.
    pub(crate) fn is_at(
        &self,
        filter_type: FilterType,
        sample_rate: f32,
        frequency: f32,
        q: f32,
        gain_db: f32,
    ) -> bool {
        self.sample_rate == sample_rate
            && near(self.frequency, frequency)
            && near(self.q, q)
            && self.filter_type == filter_type
            && near(self.gain_db, gain_db)
    }

    /// A new design, the sound going on.
    pub(crate) fn redesign(
        &mut self,
        filter_type: FilterType,
        sample_rate: f32,
        frequency: f32,
        q: f32,
        gain_db: f32,
    ) {
        self.filter_type = filter_type;
        self.sample_rate = sample_rate;
        self.frequency = frequency;
        self.q = q;
        self.gain_db = gain_db;
        self.update_coefficients();
    }

    /// [`process`](Self::process) for a block, in place.
    pub(crate) fn run(&mut self, block: &mut [f32]) {
        let (coefs, mut state) = (self.coefs(), self.state());
        for x in block {
            *x = tick(coefs, &mut state, *x);
        }
        self.set_state(state);
    }

    /// The same with a design per frame.
    pub(crate) fn run_moving(&mut self, designs: &Designs, block: &mut [f32]) {
        let mut state = self.state();
        for (i, x) in block.iter_mut().enumerate().take(DESIGN_FRAMES) {
            *x = tick(designs.at(i), &mut state, *x);
        }
        self.set_state(state);
        self.take_last(designs, block.len());
    }

    /// Ends a block of moving designs: the last one is the filter's.
    fn take_last(&mut self, designs: &Designs, frames: usize) {
        if let Some(last) = frames.min(DESIGN_FRAMES).checked_sub(1) {
            [self.b0, self.b1, self.b2, self.a1, self.a2] = designs.at(last);
            self.frequency = designs.frequency[last];
            self.q = designs.q[last];
        }
    }
}

/// A design closer to the wanted one than this (in Hz, Q and dB) is kept.
const NEAR: f32 = 1e-4;

#[inline(always)]
fn near(a: f32, b: f32) -> bool {
    // Not `<=`: a NaN leaves the design as it is.
    !((a - b).abs() > NEAR)
}

/// One sample through a direct form 1 section.
#[inline(always)]
fn tick([b0, b1, b2, a1, a2]: [f32; 5], [x1, x2, y1, y2]: &mut [f32; 4], x: f32) -> f32 {
    let output = b0 * x + b1 * *x1 + b2 * *x2 - a1 * *y1 - a2 * *y2;
    *x2 = *x1;
    *x1 = x;
    *y2 = *y1;
    *y1 = if output.abs() < 1e-18 { 0.0 } else { output };
    *y1
}

/// How many frames [`Designs`] holds.
pub(crate) const DESIGN_FRAMES: usize = 128;

/// The designs of a filter whose cutoff or resonance moves within a block, one
/// per frame: what [`Biquad::update_coefficients`] gives, to the bit, for a
/// fraction of its cost. For the types without a gain.
pub(crate) struct Designs {
    /// In: the cutoff (Hz) and the Q per frame.
    pub frequency: [f32; DESIGN_FRAMES],
    pub q: [f32; DESIGN_FRAMES],
    b0: [f32; DESIGN_FRAMES],
    a1: [f32; DESIGN_FRAMES],
    a2: [f32; DESIGN_FRAMES],
    /// b1 is so many times b0 and a1, b2 so many times b0.
    b1_of: (f32, f32),
    b2_of: f32,
}

impl Designs {
    pub fn new() -> Designs {
        Designs {
            frequency: [0.0; DESIGN_FRAMES],
            q: [0.0; DESIGN_FRAMES],
            b0: [0.0; DESIGN_FRAMES],
            a1: [0.0; DESIGN_FRAMES],
            a2: [0.0; DESIGN_FRAMES],
            b1_of: (0.0, 0.0),
            b2_of: 0.0,
        }
    }

    /// Whether [`work_out`](Self::work_out) knows the type.
    pub fn knows(filter_type: FilterType) -> bool {
        matches!(
            filter_type,
            FilterType::LowPass | FilterType::HighPass | FilterType::BandPass | FilterType::Notch
        )
    }

    #[inline(always)]
    fn at(&self, i: usize) -> [f32; 5] {
        let (b0, a1) = (self.b0[i], self.a1[i]);
        let b1 = b0 * self.b1_of.0 + a1 * self.b1_of.1;
        [b0, b1, b0 * self.b2_of, a1, self.a2[i]]
    }

    /// Works out the first `frames` designs from `frequency` and `q`.
    pub fn work_out(&mut self, filter_type: FilterType, sample_rate: f32, frames: usize) {
        let frames = frames.min(DESIGN_FRAMES);
        (self.b1_of, self.b2_of) = match filter_type {
            FilterType::HighPass => ((-2.0, 0.0), 1.0),
            FilterType::BandPass => ((0.0, 0.0), -1.0),
            FilterType::Notch => ((0.0, 1.0), 1.0),
            _ => ((2.0, 0.0), 1.0),
        };
        // b0 over 2Q is the square of the half angle's sine or cosine, alpha, or 1.
        let sure = match filter_type {
            FilterType::HighPass => {
                self.pass(sample_rate, frames, |_, cos, _, two_q| cos * cos * two_q)
            }
            FilterType::BandPass => self.pass(sample_rate, frames, |_, _, sin_w, _| sin_w),
            FilterType::Notch => self.pass(sample_rate, frames, |_, _, _, two_q| two_q),
            _ => self.pass(sample_rate, frames, |sin, _, _, two_q| sin * sin * two_q),
        };
        if !sure {
            for i in 0..frames {
                let exact =
                    Biquad::new(filter_type, sample_rate, self.frequency[i], self.q[i], 0.0);
                (self.b0[i], self.a1[i], self.a2[i]) = (exact.b0, exact.a1, exact.a2);
            }
        }
    }

    /// The cookbook's formulas over 2Q (so there is one division a frame), written
    /// to vectorize. `numerator` takes the sine and cosine of half the angle, the
    /// sine of the angle, and 2Q.
    ///
    /// The sines here and the library's differ in the last bit now and then, which
    /// only shows where a coefficient lies within that much of the middle between
    /// two `f32`s. False if one does (about one block in ten thousand).
    #[inline(always)]
    fn pass(
        &mut self,
        sample_rate: f32,
        frames: usize,
        numerator: impl Fn(f64, f64, f64, f64) -> f64,
    ) -> bool {
        /// More than ten times what the two ways can differ by.
        const DOUBT: f64 = 2e-14;
        let rate = sample_rate as f64;
        let highest = sample_rate * 0.49999;
        let mut unsure = 0;
        for i in 0..frames {
            let frequency = self.frequency[i].max(1.0).min(highest) as f64;
            let two_q = 2.0 * self.q[i].max(0.001) as f64;
            let (sin, cos) = sin_cos_quarter(2.0 * PI64 * frequency / rate / 2.0);
            let sin_w = 2.0 * sin * cos;
            let cos_w = 1.0 - 2.0 * sin * sin;
            let scale = 1.0 / (two_q + sin_w);
            let b0 = numerator(sin, cos, sin_w, two_q) * scale;
            let a1 = -2.0 * cos_w * two_q * scale;
            let a2 = (two_q - sin_w) * scale;
            let (b0_low, b0_high) = ((b0 - b0 * DOUBT) as f32, (b0 + b0 * DOUBT) as f32);
            let (a1_low, a1_high) = ((a1 - DOUBT) as f32, (a1 + DOUBT) as f32);
            let (a2_low, a2_high) = ((a2 - DOUBT) as f32, (a2 + DOUBT) as f32);
            unsure |= b0_low.to_bits() ^ b0_high.to_bits();
            unsure |= a1_low.to_bits() ^ a1_high.to_bits();
            unsure |= a2_low.to_bits() ^ a2_high.to_bits();
            (self.b0[i], self.a1[i], self.a2[i]) = (b0_low, a1_low, a2_low);
        }
        unsure == 0
    }
}

/// The sine and cosine of `x` in 0..PI/2, within an ulp or so (fdlibm's kernels,
/// the angle taken from the nearer end).
#[inline(always)]
fn sin_cos_quarter(x: f64) -> (f64, f64) {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};
    /// What PI/2 is more than its f64.
    const PI_2_REST: f64 = 6.123_233_995_736_766e-17;
    let upper = x > FRAC_PI_4;
    let y = if upper {
        (FRAC_PI_2 - x) + PI_2_REST
    } else {
        x
    };
    let z = y * y;
    let s = -2.505_076_025_340_686_3e-8 + z * 1.589_690_995_211_55e-10;
    let s = 2.755_731_370_707_006_8e-6 + z * s;
    let s = -1.984_126_982_985_795e-4 + z * s;
    let s = 8.333_333_333_322_49e-3 + z * s;
    let s = -1.666_666_666_666_663_2e-1 + z * s;
    let s = y + y * z * s;
    let c = 2.087_572_321_298_175e-9 + z * -1.135_964_755_778_819_5e-11;
    let c = -2.755_731_435_139_066_3e-7 + z * c;
    let c = 2.480_158_728_947_673e-5 + z * c;
    let c = -1.388_888_888_887_411e-3 + z * c;
    let c = 4.166_666_666_666_66e-2 + z * c;
    let c = 1.0 - 0.5 * z + z * z * c;
    if upper {
        (c, s)
    } else {
        (s, c)
    }
}

impl Filter for Biquad {
    #[inline(always)]
    fn process(&mut self, input: f32) -> f32 {
        self.process(input)
    }
    fn reset(&mut self) {
        self.reset()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CascadedBiquad {
    pub first: Biquad,
    pub second: Biquad,
}

impl CascadedBiquad {
    pub fn new(
        filter_type: FilterType,
        sample_rate: f32,
        frequency: f32,
        q: f32,
        gain_db: f32,
    ) -> Self {
        let q_stage = q.max(0.501);
        Self {
            first: Biquad::new(filter_type, sample_rate, frequency, q_stage, 0.0),
            second: Biquad::new(filter_type, sample_rate, frequency, q_stage, gain_db),
        }
    }

    pub fn new_with_gain_split(
        filter_type: FilterType,
        sample_rate: f32,
        frequency: f32,
        q: f32,
        gain_db1: f32,
        gain_db2: f32,
    ) -> Self {
        let q_stage = q.max(0.501);
        Self {
            first: Biquad::new(filter_type, sample_rate, frequency, q_stage, gain_db1),
            second: Biquad::new(filter_type, sample_rate, frequency, q_stage, gain_db2),
        }
    }
}

impl CascadedBiquad {
    /// Both stages over a block, in place. One loop: the second stage works on a
    /// sample while the first is at the next.
    pub(crate) fn run(&mut self, block: &mut [f32]) {
        let (coefs1, coefs2) = (self.first.coefs(), self.second.coefs());
        let (mut state1, mut state2) = (self.first.state(), self.second.state());
        for x in block {
            *x = tick(coefs2, &mut state2, tick(coefs1, &mut state1, *x));
        }
        self.first.set_state(state1);
        self.second.set_state(state2);
    }

    /// The same with a design per frame, one for both stages.
    pub(crate) fn run_moving(&mut self, designs: &Designs, block: &mut [f32]) {
        let (mut state1, mut state2) = (self.first.state(), self.second.state());
        for (i, x) in block.iter_mut().enumerate().take(DESIGN_FRAMES) {
            let coefs = designs.at(i);
            *x = tick(coefs, &mut state2, tick(coefs, &mut state1, *x));
        }
        self.first.set_state(state1);
        self.second.set_state(state2);
        self.first.take_last(designs, block.len());
        self.second.take_last(designs, block.len());
    }
}

impl Filter for CascadedBiquad {
    #[inline(always)]
    fn process(&mut self, input: f32) -> f32 {
        self.second.process(self.first.process(input))
    }
    fn reset(&mut self) {
        self.first.reset();
        self.second.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    const TEST_SAMPLE_RATE: f32 = 48000.0;
    const F32_EPSILON: f32 = 1e-6;

    #[test]
    fn test_biquad_coeff_update_precision() {
        let freq = 1000.0;
        let q = 0.707;
        let gain = 0.0;
        let os_factor = 16;
        let effective_sr = TEST_SAMPLE_RATE * os_factor as f32;

        let mut bq1 = Biquad::new(FilterType::LowPass, TEST_SAMPLE_RATE, freq, q, gain);
        bq1.sample_rate = TEST_SAMPLE_RATE;
        bq1.frequency = freq;
        bq1.q = q;
        bq1.gain_db = gain;
        bq1.update_coefficients();

        println!(
            "Base SR ({:.1} Hz) Coeffs for {} Hz:",
            TEST_SAMPLE_RATE, freq
        );
        println!(
            "  b0={}, b1={}, b2={}, a1={}, a2={}",
            bq1.b0, bq1.b1, bq1.b2, bq1.a1, bq1.a2
        );

        assert!(bq1.b0.is_finite(), "Base b0 NaN/Inf");
        assert!(bq1.b1.is_finite(), "Base b1 NaN/Inf");
        assert!(bq1.b2.is_finite(), "Base b2 NaN/Inf");
        assert!(bq1.a1.is_finite(), "Base a1 NaN/Inf");
        assert!(bq1.a2.is_finite(), "Base a2 NaN/Inf");
        let dc_gain = (bq1.b0 + bq1.b1 + bq1.b2) / (1.0 + bq1.a1 + bq1.a2);
        assert!(
            (dc_gain - 1.0).abs() < 0.01,
            "Base DC gain not close to 1: {}",
            dc_gain
        );

        let mut bq_os = Biquad::new(FilterType::LowPass, effective_sr, freq, q, gain);
        bq_os.sample_rate = effective_sr;
        bq_os.frequency = freq;
        bq_os.q = q;
        bq_os.gain_db = gain;
        bq_os.update_coefficients();

        println!(
            "Effective SR ({:.1} Hz) Coeffs for {} Hz:",
            effective_sr, freq
        );
        println!(
            "  b0={}, b1={}, b2={}, a1={}, a2={}",
            bq_os.b0, bq_os.b1, bq_os.b2, bq_os.a1, bq_os.a2
        );

        assert!(bq_os.b0.is_finite(), "OS b0 NaN/Inf");
        assert!(bq_os.b1.is_finite(), "OS b1 NaN/Inf");
        assert!(bq_os.b2.is_finite(), "OS b2 NaN/Inf");
        assert!(bq_os.a1.is_finite(), "OS a1 NaN/Inf");
        assert!(bq_os.a2.is_finite(), "OS a2 NaN/Inf");

        assert!(
            (bq1.b0 - bq_os.b0).abs() > F32_EPSILON,
            "b0 coeffs are unexpectedly the same"
        );
        assert!(
            (bq1.a1 - bq_os.a1).abs() > F32_EPSILON,
            "a1 coeffs are unexpectedly the same"
        );
        assert!(
            (bq1.a2 - bq_os.a2).abs() > F32_EPSILON,
            "a2 coeffs are unexpectedly the same"
        );

        let os_dc_gain = (bq_os.b0 + bq_os.b1 + bq_os.b2) / (1.0 + bq_os.a1 + bq_os.a2);
        assert!(
            (os_dc_gain - 1.0).abs() < 0.01,
            "OS DC gain not close to 1: {}",
            os_dc_gain
        );

        // Expected values for LPF, 768kHz SR, 1kHz F, 0.707 Q using the current coefficient formulas
        // Expected approx: b0=1.66e-5, b1=3.33e-5, b2=1.66e-5, a1=-1.9884, a2=0.9885
        assert!(
            bq_os.b0 > 1.5e-5 && bq_os.b0 < 1.8e-5,
            "OS b0 unexpected value: {}",
            bq_os.b0
        );
        assert!(
            bq_os.b1 > 3.1e-5 && bq_os.b1 < 3.5e-5,
            "OS b1 unexpected value: {}",
            bq_os.b1
        );
        assert!(
            bq_os.a1 < -1.98 && bq_os.a1 > -1.995,
            "OS a1 unexpected value: {}",
            bq_os.a1
        );
        assert!(
            bq_os.a2 > 0.988 && bq_os.a2 < 0.9895,
            "OS a2 unexpected value: {}",
            bq_os.a2
        );
    }

    #[test]
    fn test_biquad_process_impulse() {
        let freq = 1000.0;
        let q = 0.707;
        let mut bq = Biquad::new(FilterType::LowPass, TEST_SAMPLE_RATE, freq, q, 0.0);

        let impulse = [1.0, 0.0, 0.0, 0.0, 0.0];
        let mut output = [0.0; 5];

        for i in 0..impulse.len() {
            output[i] = bq.process(impulse[i]);
        }

        println!("Impulse Response (first 5): {:?}", output);

        assert!(
            (output[0] - bq.b0).abs() < F32_EPSILON,
            "First output sample mismatch"
        );
        assert!(
            output[1].abs() > F32_EPSILON,
            "Second output sample is zero"
        );
        assert!(
            (output[1] - output[0]).abs() > F32_EPSILON,
            "Second sample same as first"
        );
    }

    #[test]
    fn test_biquad_dc_blocking() {
        // DC signal should be blocked by highpass
        let mut bq = Biquad::new(FilterType::HighPass, TEST_SAMPLE_RATE, 100.0, 0.707, 0.0);

        // Process DC signal (constant 1.0)
        let mut output_sum = 0.0;
        for _ in 0..1000 {
            output_sum += bq.process(1.0).abs();
        }
        let avg_output = output_sum / 1000.0;

        // After settling, DC should be heavily attenuated
        assert!(
            avg_output < 0.1,
            "HighPass should block DC signal, got {}",
            avg_output
        );
    }

    #[test]
    fn test_biquad_stability() {
        // Test that filter doesn't explode with extreme inputs
        for filter_type in [
            FilterType::LowPass,
            FilterType::HighPass,
            FilterType::BandPass,
            FilterType::Notch,
        ] {
            let mut bq = Biquad::new(filter_type, TEST_SAMPLE_RATE, 1000.0, 0.707, 0.0);

            // Feed in extreme values
            for _ in 0..100 {
                let output = bq.process(100.0);
                assert!(
                    output.is_finite(),
                    "Filter {:?} produced non-finite output",
                    filter_type
                );
                assert!(
                    output.abs() < 1000.0,
                    "Filter {:?} output exploded: {}",
                    filter_type,
                    output
                );
            }

            // Reset and test with negative extreme
            bq.reset();
            for _ in 0..100 {
                let output = bq.process(-100.0);
                assert!(
                    output.is_finite(),
                    "Filter {:?} produced non-finite output with negative input",
                    filter_type
                );
                assert!(
                    output.abs() < 1000.0,
                    "Filter {:?} output exploded with negative input: {}",
                    filter_type,
                    output
                );
            }
        }
    }

    #[test]
    fn test_biquad_reset() {
        let mut bq = Biquad::new(FilterType::LowPass, TEST_SAMPLE_RATE, 1000.0, 0.707, 0.0);

        // Process some samples to build up state
        for _ in 0..10 {
            bq.process(1.0);
        }

        // Reset
        bq.reset();

        // State variables should be zero
        assert_eq!(bq.x1, 0.0);
        assert_eq!(bq.x2, 0.0);
        assert_eq!(bq.y1, 0.0);
        assert_eq!(bq.y2, 0.0);
    }

    #[test]
    fn test_biquad_frequency_clamping() {
        // Test that extreme frequencies are clamped properly
        let mut bq = Biquad::new(FilterType::LowPass, TEST_SAMPLE_RATE, 100000.0, 0.707, 0.0);
        assert!(
            bq.frequency < TEST_SAMPLE_RATE * 0.5,
            "Frequency should be clamped below Nyquist"
        );

        bq = Biquad::new(FilterType::LowPass, TEST_SAMPLE_RATE, -100.0, 0.707, 0.0);
        assert!(
            bq.frequency >= 10.0,
            "Frequency should be clamped above minimum"
        );

        // Update coefficients with extreme values
        bq.frequency = 100000.0;
        bq.update_coefficients();
        assert!(bq.b0.is_finite() && bq.b1.is_finite() && bq.b2.is_finite());
        assert!(bq.a1.is_finite() && bq.a2.is_finite());
    }

    #[test]
    fn test_biquad_q_clamping() {
        // Test that Q values are handled correctly
        let mut bq = Biquad::new(FilterType::LowPass, TEST_SAMPLE_RATE, 1000.0, -1.0, 0.0);
        assert!(bq.q > 0.0, "Q should be positive");

        bq = Biquad::new(FilterType::LowPass, TEST_SAMPLE_RATE, 1000.0, 0.0, 0.0);
        assert!(bq.q > 0.0, "Q should be positive even when set to 0");
    }

    #[test]
    fn test_biquad_all_filter_types() {
        // Ensure all filter types can be created and process without panicking
        for filter_type in [
            FilterType::LowPass,
            FilterType::HighPass,
            FilterType::BandPass,
            FilterType::Notch,
            FilterType::Peaking,
            FilterType::LowShelf,
            FilterType::HighShelf,
            FilterType::Ladder,
            FilterType::Comb,
        ] {
            let mut bq = Biquad::new(filter_type, TEST_SAMPLE_RATE, 1000.0, 0.707, 6.0);

            // Process a sine wave
            for i in 0..100 {
                let phase = 2.0 * PI * 100.0 * i as f32 / TEST_SAMPLE_RATE;
                let input = phase.sin();
                let output = bq.process(input);
                assert!(
                    output.is_finite(),
                    "Filter {:?} produced non-finite output",
                    filter_type
                );
            }
        }
    }

    #[test]
    fn test_cascaded_biquad() {
        let mut cascaded =
            CascadedBiquad::new(FilterType::LowPass, TEST_SAMPLE_RATE, 1000.0, 1.0, 0.0);

        // Process impulse
        let output1 = cascaded.process(1.0);
        let output2 = cascaded.process(0.0);

        assert!(output1.is_finite());
        assert!(output2.is_finite());

        // Reset should clear state
        cascaded.reset();
        let output_after_reset = cascaded.process(1.0);
        assert!(
            (output_after_reset - output1).abs() < F32_EPSILON,
            "Reset should restore initial state"
        );
    }

    #[test]
    fn test_biquad_gain() {
        // Test that gain affects shelving and peaking filters
        let mut bq_pos = Biquad::new(FilterType::LowShelf, TEST_SAMPLE_RATE, 1000.0, 0.707, 6.0);
        let mut bq_neg = Biquad::new(FilterType::LowShelf, TEST_SAMPLE_RATE, 1000.0, 0.707, -6.0);
        let mut bq_zero = Biquad::new(FilterType::LowShelf, TEST_SAMPLE_RATE, 1000.0, 0.707, 0.0);

        // Process low frequency signal
        let mut sum_pos = 0.0;
        let mut sum_neg = 0.0;
        let mut sum_zero = 0.0;

        for i in 0..100 {
            let phase = 2.0 * PI * 50.0 * i as f32 / TEST_SAMPLE_RATE;
            let input = phase.sin();
            sum_pos += bq_pos.process(input).abs();
            sum_neg += bq_neg.process(input).abs();
            sum_zero += bq_zero.process(input).abs();
        }

        // Positive gain should amplify, negative should attenuate
        assert!(
            sum_pos > sum_zero,
            "Positive gain should amplify low frequencies"
        );
        assert!(
            sum_neg < sum_zero,
            "Negative gain should attenuate low frequencies"
        );
    }

    #[test]
    fn test_biquad_denormal_prevention() {
        // Test that very small values are properly handled
        let mut bq = Biquad::new(FilterType::LowPass, TEST_SAMPLE_RATE, 1000.0, 0.707, 0.0);

        // Process very small values
        for _ in 0..1000 {
            let output = bq.process(1e-20);
            // Should either be zero or a small value, not accumulate denormals
            assert!(output.abs() < 1e-15 || output == 0.0);
        }
    }
}
