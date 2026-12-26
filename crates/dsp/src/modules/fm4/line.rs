//! One operator through a run of samples, its eight waves, and how coarsely the chip counts.

use super::super::kit;
use super::voice::INNER;

/// 0, 1, 2, ...
const COUNT: [f32; INNER] = {
    let mut c = [0.0; INNER];
    let mut i = 0;
    while i < INNER {
        c[i] = i as f32;
        i += 1;
    }
    c
};

/// Into which steps phases and outputs fall. It costs next to nothing, so it is worked out for
/// an exact operator as well, with steps too small to matter.
#[derive(Clone, Copy)]
pub struct Grain {
    /// A number that is added and taken away again: what does not fit behind it is lost.
    phase: f32,
    floor: f32,
    level: f32,
    /// The digits of an output that are kept.
    digits: u32,
}

impl Grain {
    pub const FINE: Grain = Grain {
        phase: 0.0,
        floor: 0.0,
        level: 0.0,
        digits: !0,
    };
    /// The YM2414's, by the study of its die (nukeykt): 4,096 places in a cycle, levels in steps
    /// of a 1,024th of an octave, whose error ten digits of an output have too, and 32,768 steps
    /// up to full.
    pub const CHIP: Grain = Grain {
        phase: 1.5 * 2_048.0,
        floor: 1.5 * 256.0,
        level: 1.5 * 32_768.0,
        digits: !0 << 13,
    };

    #[inline(always)]
    fn place(&self, phase: f32) -> f32 {
        phase + self.phase - self.phase
    }

    /// Octaves that an operator is down: the chip counts them in steps of a 256th.
    pub fn level(&self, down: f32) -> f32 {
        down + self.level - self.level
    }

    #[inline(always)]
    fn output(&self, x: f32) -> f32 {
        f32::from_bits(x.to_bits() & self.digits) + self.floor - self.floor
    }
}

/// One operator as it begins a run: where in its cycle, how far it goes a sample, and its
/// level with what is added to that.
pub struct Line {
    pub phase: f32,
    pub step: f32,
    pub amp: (f32, f32),
    pub grain: Grain,
}

impl Line {
    /// Its wave `W`, pushed about by the modulators' sum.
    #[inline(always)]
    pub fn run<const W: usize>(&self, push: &[f32], link: (f32, f32), out: &mut [f32]) {
        for ((x, push), i) in out.iter_mut().zip(push).zip(&COUNT) {
            let at = self.phase + self.step * i + push * (link.0 + link.1 * i);
            let y = wave::<W>(self.grain.place(at)) * (self.amp.0 + self.amp.1 * i);
            *x = self.grain.output(y);
        }
    }

    /// Its wave `W`, pushed about by itself: by the mean of the chip's last two samples, which
    /// are `lag` of ours apart. `heard` begins with the last four.
    #[inline(always)]
    pub fn looped<const W: usize>(&self, feedback: (f32, f32), lag: usize, heard: &mut [f32]) {
        let lag = lag.min(2);
        for (n, i) in (4..heard.len()).zip(&COUNT) {
            let mean = 0.5 * (heard[n - lag] + heard[n - 2 * lag]);
            let at = self.phase + self.step * i + mean * (feedback.0 + feedback.1 * i);
            let y = wave::<W>(self.grain.place(at)) * (self.amp.0 + self.amp.1 * i);
            heard[n] = self.grain.output(y);
        }
    }
}

/// The eight waves over a phase in cycles, each at full level: a sine, its square with the
/// sine's sign, the upper half of both with silence for the other, the same two at twice the
/// speed within the first half, and those with both their halves up.
#[inline(always)]
fn wave<const W: usize>(at: f32) -> f32 {
    let s = kit::sin_cycle(at);
    let half = s.max(0.0);
    match W {
        0 => return s,
        1 => return s * s.abs(),
        2 => return half,
        3 => return half * half,
        _ => {}
    }
    let t = kit::sin_cycle(2.0 * at);
    let x = match W {
        4 => t,
        5 => t * t.abs(),
        6 => t.abs(),
        _ => t * t,
    };
    if s >= 0.0 {
        x
    } else {
        0.0
    }
}

/// Adds a wave to `out`, times a level on its way.
#[inline(always)]
pub fn add(out: &mut [f32], wave: &[f32], gain: (f32, f32)) {
    for ((o, x), i) in out.iter_mut().zip(wave).zip(&COUNT) {
        *o += x * (gain.0 + gain.1 * i);
    }
}
