//! The loudness of a programme: the mean of its blocks without the quiet ones, and the
//! range between its quiet and its loud parts.

use super::lufs;

/// Under this nothing counts (BS.1770-5, Tech 3342).
pub(super) const SILENCE: f64 = -70.0;
/// Blocks this much under the mean of the others do not count for the loudness.
const QUIET: f64 = -10.0;
/// Nor these for the range.
const FAR: f64 = -20.0;

/// The blocks a loudness or a range is made of, sorted by how loud they are into drawers of
/// 0.02 dB. So it takes the same memory and time after an hour as after a second. Each
/// drawer knows the power it holds, so only which blocks are over a gate is rounded.
#[derive(Clone, Debug)]
pub(super) struct Blocks {
    drawers: Box<[Drawer]>,
    /// The drawers in use are in this range.
    used: (usize, usize),
}

#[derive(Clone, Copy, Debug, Default)]
struct Drawer {
    count: u32,
    power: f64,
}

const DRAWERS_PER_DB: f64 = 50.0;
/// The loudest there is a drawer for; a block over it goes into the last.
const LOUDEST: f64 = 30.0;

impl Blocks {
    pub fn new() -> Blocks {
        let count = ((LOUDEST - SILENCE) * DRAWERS_PER_DB) as usize;
        Blocks {
            drawers: vec![Drawer::default(); count].into(),
            used: (count, 0),
        }
    }

    pub fn clear(&mut self) {
        self.drawers.fill(Drawer::default());
        self.used = (self.drawers.len(), 0);
    }

    pub fn add(&mut self, power: f64) {
        let loudness = lufs(power);
        // (False for the logarithm of nothing, and for no number.)
        if loudness > SILENCE {
            let drawer = ((loudness - SILENCE) * DRAWERS_PER_DB) as usize;
            let drawer = drawer.min(self.drawers.len() - 1);
            self.used = (self.used.0.min(drawer), self.used.1.max(drawer + 1));
            self.drawers[drawer].count += 1;
            self.drawers[drawer].power += power;
        }
    }

    fn over(&self, gate: f64) -> impl Iterator<Item = &Drawer> {
        let used = self.used.0.min(self.used.1)..self.used.1;
        self.drawers[used]
            .iter()
            .filter(move |d| d.count > 0 && lufs(d.power / d.count as f64) > gate)
    }

    /// The loudness of the mean of what is over `gate`.
    fn mean(&self, gate: f64) -> Option<f64> {
        let add = |(count, power), d: &Drawer| (count + d.count as u64, power + d.power);
        let (count, power) = self.over(gate).fold((0, 0.0), add);
        (count > 0).then(|| lufs(power / count as f64))
    }

    /// The integrated loudness, for blocks of 0.4 s.
    pub fn integrated(&self) -> Option<f64> {
        self.mean(self.mean(SILENCE)? + QUIET)
    }

    /// The loudness range, for blocks of 3 s: from the 10th to the 95th percentile.
    pub fn range(&self) -> Option<f64> {
        let gate = self.mean(SILENCE)? + FAR;
        let count: u64 = self.over(gate).map(|d| d.count as u64).sum();
        let at = |part: f64| {
            let place = ((count.max(1) - 1) as f64 * part).round() as u64;
            let mut before = 0;
            self.over(gate)
                .find(|d| {
                    before += d.count as u64;
                    before > place
                })
                .map(|d| lufs(d.power / d.count as f64))
        };
        Some(at(0.95)? - at(0.10)?)
    }
}
