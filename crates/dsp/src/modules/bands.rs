//! Three compressors, for the lows, the middle and the highs of a whole song.

use super::kit::db_gain;
use super::{Context, EffectModule};
use crate::catalog::{Category, NodeSpec, ParamSpec};
use crate::nodes::dynamics::{step_coef, Curve, SmoothGain, STEP};
use crate::nodes::effect_kit::{ramp_frames, Ramp, CHUNK};
use crate::nodes::svf::Svf;

const LOW_HZ: usize = 1;
const HIGH_HZ: usize = 2;
/// The first of three, for the lows, the middle and the highs.
const THRESHOLDS: usize = 3;
const GAINS: usize = 6;
const RATIO: usize = 9;
const ATTACK: usize = 10;
const RELEASE: usize = 11;

const KNEE_DB: f32 = 6.0;
/// The lows take twice as long as the knobs say, the highs half as long: their waves are longer
/// and shorter.
const TIMES: [f32; 3] = [2.0, 1.0, 0.5];
const SQRT_2: f32 = std::f32::consts::SQRT_2;

/// The sound is cut at two frequencies by filters of the fourth order (Linkwitz and Riley: two
/// Butterworth filters in a row), whose parts add up to a sound with every frequency as loud as
/// it was. The lows go through what the upper cut does to the phase of the rest, or they would
/// not add up.
pub struct Bands {
    sample_rate: f32,
    low: Cut,
    high: Cut,
    /// Low, middle, high.
    bands: [Band; 3],
    ratio: Ramp,
    /// In ms.
    times: [f32; 2],
    running: bool,
}

/// One of the two cuts.
struct Cut {
    hz: Ramp,
    /// Both sides; then both sides of what is under it and of what is over it. (At the upper cut
    /// the first has four, too: the lows are turned in phase in the same pass.)
    first: Svf<4>,
    second: Svf<4>,
}

struct Band {
    threshold_db: Ramp,
    /// Linear.
    gain: Ramp,
    smooth: SmoothGain,
}

impl Cut {
    fn new(hz: f32) -> Cut {
        Cut {
            hz: Ramp::new(hz),
            first: Svf::new(),
            second: Svf::new(),
        }
    }

    fn tune(&mut self, sample_rate: f32) {
        self.first.tune(self.hz.value(), SQRT_2, sample_rate);
        self.second.tune(self.hz.value(), SQRT_2, sample_rate);
    }

    fn reset(&mut self) {
        self.first.reset();
        self.second.reset();
    }

    /// What is under the cut and over it, of the first two signals; and the other two with the
    /// phase that both have together.
    #[inline(always)]
    fn next(&mut self, x: [f32; 4]) -> [[f32; 2]; 3] {
        let taps = self.first.next(x);
        let high = self.first.high_of(x, &taps);
        let halves = [taps.low[0], taps.low[1], high[0], high[1]];
        let taps_2 = self.second.next(halves);
        let high = self.second.high_of(halves, &taps_2);
        let turned = |i: usize| x[i] - 2.0 * SQRT_2 * taps.band[i];
        [
            [taps_2.low[0], taps_2.low[1]],
            [high[2], high[3]],
            [turned(2), turned(3)],
        ]
    }
}

impl EffectModule for Bands {
    const SPEC: NodeSpec = NodeSpec::module(
        "bands",
        "Bands",
        Category::Effect,
        &[],
        &[],
        &[
            ParamSpec::boolean("active", "Enabled", true),
            ParamSpec::float("low_hz", "Low to", 60.0, 500.0, 160.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("high_hz", "High from", 1_500.0, 10_000.0, 3_500.0)
                .unit("Hz")
                .log()
                .glides(),
            ParamSpec::float("low_threshold", "Low threshold", -60.0, 0.0, -16.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("mid_threshold", "Middle threshold", -60.0, 0.0, -18.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("high_threshold", "High threshold", -60.0, 0.0, -28.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("low_gain", "Low gain", -9.0, 9.0, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("mid_gain", "Middle gain", -9.0, 9.0, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("high_gain", "High gain", -9.0, 9.0, 0.0)
                .unit("dB")
                .glides(),
            ParamSpec::float("ratio", "Ratio", 1.0, 10.0, 2.0)
                .log()
                .glides(),
            ParamSpec::float("attack_ms", "Attack", 0.5, 100.0, 15.0)
                .unit("ms")
                .log()
                .glides(),
            ParamSpec::float("release_ms", "Release", 20.0, 1_000.0, 150.0)
                .unit("ms")
                .log()
                .glides(),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let band = |threshold: f32| Band {
            threshold_db: Ramp::new(threshold),
            gain: Ramp::new(1.0),
            smooth: SmoothGain::new(ctx.sample_rate),
        };
        Bands {
            sample_rate: ctx.sample_rate,
            low: Cut::new(160.0),
            high: Cut::new(3_500.0),
            bands: [band(-16.0), band(-18.0), band(-28.0)],
            ratio: Ramp::new(2.0),
            times: [15.0, 150.0],
            running: false,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if !value.is_finite() {
            return;
        }
        let frames = if self.running {
            ramp_frames(self.sample_rate)
        } else {
            0
        };
        match index {
            LOW_HZ => {
                self.low.hz.set(value, frames);
                self.low.tune(self.sample_rate);
            }
            HIGH_HZ => {
                self.high.hz.set(value, frames);
                self.high.tune(self.sample_rate);
            }
            THRESHOLDS..GAINS => self.bands[index - THRESHOLDS]
                .threshold_db
                .set(value, frames),
            GAINS..RATIO => self.bands[index - GAINS].gain.set(db_gain(value), frames),
            RATIO => self.ratio.set(value.max(1.0), frames),
            ATTACK | RELEASE => {
                self.times[index - ATTACK] = value;
                let [attack, release] = self.times;
                for (band, times) in self.bands.iter_mut().zip(TIMES) {
                    band.smooth.attack = step_coef(attack * times, self.sample_rate);
                    band.smooth.release = step_coef(release * times, self.sample_rate);
                }
            }
            _ => {}
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.running = true;
        for band in &mut self.bands {
            band.smooth.start_block();
        }
        let mut at = 0;
        while at < left.len() {
            // While a setting moves, a step at a time.
            let most = if self.moving() { STEP } else { CHUNK };
            let to = (at + most).min(left.len());
            self.part(&mut left[at..to], &mut right[at..to]);
            at = to;
        }
        for cut in [&mut self.low, &mut self.high] {
            cut.first.flush();
            cut.second.flush();
        }
        for band in &mut self.bands {
            if !band.smooth.is_sound() {
                band.smooth.reset();
            }
        }
    }

    fn reduction_db(&self) -> f32 {
        let most = self.bands.iter().map(|band| band.smooth.most);
        most.fold(0.0, f32::max)
    }

    fn reset(&mut self) {
        for cut in [&mut self.low, &mut self.high] {
            cut.hz.snap();
            cut.reset();
            cut.tune(self.sample_rate);
        }
        for band in &mut self.bands {
            band.threshold_db.snap();
            band.gain.snap();
            band.smooth.reset();
        }
        self.ratio.snap();
        self.running = false;
    }

    fn memory_samples(&self) -> Option<usize> {
        Some(if self.moving() { usize::MAX } else { 1 })
    }

    fn skip(&mut self, samples: usize) {
        self.low.reset();
        self.high.reset();
        for band in &mut self.bands {
            let curve = Curve {
                threshold_db: band.threshold_db.value(),
                ratio: self.ratio.value(),
                knee_db: KNEE_DB,
            };
            band.smooth.skip(samples, &curve);
        }
    }
}

impl Bands {
    fn moving(&self) -> bool {
        let bands = self.bands.iter();
        let mut bands = bands.flat_map(|band| [&band.threshold_db, &band.gain]);
        self.low.hz.moving()
            || self.high.hz.moving()
            || self.ratio.moving()
            || bands.any(Ramp::moving)
    }

    /// At most [`CHUNK`] samples; the settings go on once.
    fn part(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len();
        for cut in [&mut self.low, &mut self.high] {
            if cut.hz.moving() {
                cut.hz.skip(n as u32);
                cut.tune(self.sample_rate);
            }
        }
        self.ratio.skip(n as u32);

        let mut parts = [[[0.0f32; CHUNK]; 2]; 3];
        {
            let [low, middle, high] = &mut parts;
            for i in 0..n {
                let x = [left[i], right[i]];
                // (The last two signals of the lower cut are nobody's.)
                let [under, over, _] = self.low.next([x[0], x[1], 0.0, 0.0]);
                let [m, h, l] = self.high.next([over[0], over[1], under[0], under[1]]);
                for side in 0..2 {
                    low[side][i] = l[side];
                    middle[side][i] = m[side];
                    high[side][i] = h[side];
                }
            }
        }
        left.fill(0.0);
        right.fill(0.0);
        for (band, part) in self.bands.iter_mut().zip(&parts) {
            band.threshold_db.skip(n as u32);
            let curve = Curve {
                threshold_db: band.threshold_db.value(),
                ratio: self.ratio.value(),
                knee_db: KNEE_DB,
            };
            let (part_l, part_r) = (&part[0][..n], &part[1][..n]);
            let mut gains = [1.0; CHUNK];
            let gains = &mut gains[..n];
            band.smooth.run(part_l, part_r, &curve, gains);
            if band.gain.moving() {
                gains.iter_mut().for_each(|gain| *gain *= band.gain.next());
            } else {
                let make_up = band.gain.value();
                gains.iter_mut().for_each(|gain| *gain *= make_up);
            }
            let out = left.iter_mut().zip(right.iter_mut());
            for ((l, r), ((x, y), gain)) in out.zip(part_l.iter().zip(part_r).zip(gains)) {
                *l += x * *gain;
                *r += y * *gain;
            }
        }
    }
}
