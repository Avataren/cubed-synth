//! A state variable filter of the second order for several signals at once (Andrew Simper's
//! form of the trapezoidal one). In single precision it keeps its exactness down to a few Hz at
//! any rate, and it stays calm while its frequency moves.

#[derive(Clone, Copy, Debug)]
pub(crate) struct Svf<const LANES: usize> {
    /// The damping: the root of 2 is a Butterworth filter.
    k: f32,
    a: [f32; 3],
    /// The two integrators.
    state: [[f32; LANES]; 2],
}

/// The two outputs the filter has at hand: s and 1 over s² + ks + 1.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Taps<const LANES: usize> {
    pub band: [f32; LANES],
    pub low: [f32; LANES],
}

impl<const LANES: usize> Svf<LANES> {
    pub fn new() -> Self {
        Svf {
            k: std::f32::consts::SQRT_2,
            a: [1.0, 0.0, 0.0],
            state: [[0.0; LANES]; 2],
        }
    }

    /// (Held under half the sample rate, whatever is asked for.)
    pub fn tune(&mut self, hz: f32, k: f32, sample_rate: f32) {
        let part = (hz as f64 / sample_rate as f64).clamp(1e-6, 0.48);
        let (g, k64) = ((std::f64::consts::PI * part).tan(), k as f64);
        let a1 = 1.0 / (1.0 + g * (g + k64));
        self.k = k;
        self.a = [a1 as f32, (g * a1) as f32, (g * g * a1) as f32];
    }

    pub fn reset(&mut self) {
        self.state = [[0.0; LANES]; 2];
    }

    #[inline(always)]
    pub fn next(&mut self, x: [f32; LANES]) -> Taps<LANES> {
        let [a1, a2, a3] = self.a;
        let [one, two] = &mut self.state;
        let (mut band, mut low) = ([0.0; LANES], [0.0; LANES]);
        for i in 0..LANES {
            let v3 = x[i] - two[i];
            band[i] = a1 * one[i] + a2 * v3;
            low[i] = two[i] + a2 * one[i] + a3 * v3;
            one[i] = 2.0 * band[i] - one[i];
            two[i] = 2.0 * low[i] - two[i];
        }
        Taps { band, low }
    }

    #[inline(always)]
    pub fn high_pass(&mut self, x: [f32; LANES]) -> [f32; LANES] {
        let taps = self.next(x);
        self.high_of(x, &taps)
    }

    /// The high-pass that goes with the two outputs.
    #[inline(always)]
    pub fn high_of(&self, x: [f32; LANES], taps: &Taps<LANES>) -> [f32; LANES] {
        std::array::from_fn(|i| x[i] - self.k * taps.band[i] - taps.low[i])
    }

    /// Once a block: no denormal numbers, and nothing that is no number stays.
    pub fn flush(&mut self) {
        for state in &mut self.state {
            crate::modules::kit::flush(state);
        }
    }
}
