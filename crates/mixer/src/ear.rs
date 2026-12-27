//! The computer's input on its way into a synth (`Source::hear`), whose engine makes its sound in
//! steps of 128 frames whatever the host's blocks are.

/// How long the input takes to come in and to go, seconds.
const FADE: f32 = 0.01;
/// The most frames that wait: more than a step and any block a mixer has.
const ROOM: usize = 4096;

/// Keeps what is heard until the engine makes the next step, and says whether anybody wants to
/// hear it at all.
///
/// With blocks of 128 frames (a browser's) each step has the frames of its own block. Others do
/// not fit: a step that begins in a block of 57 would need frames that are still to come. Such a
/// step has the frames there are, drawn out over it, and all after it are late by the rest:
/// a few times in the beginning, by 127 frames in all at most.
pub(crate) struct Ear {
    on: bool,
    /// How much of the input is let in, 0 to 1.
    open: f32,
    /// What it changes by in a frame.
    turn: f32,
    waiting: [Vec<f32>; 2],
    /// Something was heard for the block that is rendered next.
    heard: bool,
    /// The step the engine is given, and the last frames of the one before.
    step: [Vec<f32>; 2],
    last: [f32; 2],
}

impl Ear {
    /// For steps of `step` frames; 0 is for a synth that hears nothing.
    pub fn new(step: usize, sample_rate: f32) -> Ear {
        let room = if step == 0 { 0 } else { ROOM };
        Ear {
            on: false,
            open: 0.0,
            turn: 1.0 / (FADE * sample_rate),
            waiting: std::array::from_fn(|_| Vec::with_capacity(room)),
            heard: false,
            step: std::array::from_fn(|_| vec![0.0; step]),
            last: [0.0; 2],
        }
    }

    /// Whether the synth can hear.
    pub fn is_there(&self) -> bool {
        !self.step[0].is_empty()
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// Whether anything of the input gets through: also while it fades out.
    pub fn listens(&self) -> bool {
        self.on || self.open > 0.0
    }

    pub fn turn(&mut self, on: bool) {
        self.on = on && self.is_there();
    }

    /// Takes the frames of the next block.
    pub fn hear(&mut self, left: &[f32], right: &[f32]) {
        if self.listens() {
            self.heard = true;
            for (waiting, came) in self.waiting.iter_mut().zip([left, right]) {
                let room = waiting.capacity() - waiting.len();
                waiting.extend_from_slice(&came[..came.len().min(room)]);
            }
        }
    }

    /// A block of `n` frames begins: silence, if nothing was heard for it.
    pub fn begin(&mut self, n: usize) {
        if self.listens() && !std::mem::take(&mut self.heard) {
            for waiting in &mut self.waiting {
                let room = waiting.capacity() - waiting.len();
                waiting.resize(waiting.len() + n.min(room), 0.0);
            }
        }
    }

    /// What the engine hears in its next step; `None`: nothing.
    pub fn take(&mut self) -> Option<[&[f32]; 2]> {
        if !self.listens() {
            return None;
        }
        let step = self.step[0].len();
        let there = self.waiting[0].len().min(step);
        let toward = if self.on { self.turn } else { -self.turn };
        let mut open = self.open;
        for (side, waiting) in self.waiting.iter_mut().enumerate() {
            let last = &mut self.last[side];
            let out = &mut self.step[side];
            if there == step {
                out.copy_from_slice(&waiting[..step]);
            } else {
                for (i, out) in out.iter_mut().enumerate() {
                    let at = (i + 1) as f32 * there as f32 / step as f32;
                    let k = at as usize;
                    let frame = |k: usize| if k == 0 { *last } else { waiting[k - 1] };
                    let next = frame((k + 1).min(there));
                    *out = frame(k) + (next - frame(k)) * (at - k as f32);
                }
            }
            *last = out[step - 1];
            waiting.drain(..there);
            open = self.open;
            if open < 1.0 || !self.on {
                for out in out.iter_mut() {
                    open = (open + toward).clamp(0.0, 1.0);
                    *out *= open;
                }
            }
        }
        self.open = open;
        if !self.listens() {
            // Heard to the end: the next time begins afresh.
            self.waiting.iter_mut().for_each(Vec::clear);
            self.last = [0.0; 2];
            self.heard = false;
        }
        Some([&self.step[0], &self.step[1]])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sine in blocks of these sizes, in turn, through steps of 128; what the engine hears.
    fn through(sizes: &[usize], blocks: usize) -> (Vec<f32>, usize) {
        let mut ear = Ear::new(128, 48_000.0);
        ear.turn(true);
        let (mut heard, mut frame, mut rest) = (Vec::new(), 0, 0);
        for n in sizes.iter().cycle().take(blocks) {
            let sound: Vec<f32> = (frame..frame + n)
                .map(|i| (i as f32 * 0.02).sin())
                .collect();
            frame += n;
            ear.hear(&sound, &sound);
            ear.begin(*n);
            let mut left = *n;
            while left > rest {
                left -= rest;
                rest = 128;
                heard.extend_from_slice(ear.take().unwrap()[0]);
            }
            rest -= left;
        }
        let late = ear.waiting[0].len();
        (heard, late)
    }

    #[test]
    fn a_browsers_blocks_go_through_as_they_are() {
        let (heard, late) = through(&[128], 50);
        assert_eq!(late, 0);
        for (i, x) in heard.iter().enumerate().skip(480) {
            assert_eq!(*x, (i as f32 * 0.02).sin());
        }
    }

    #[test]
    fn other_blocks_are_late_by_less_than_a_step_and_never_click() {
        for sizes in [
            &[57][..],
            &[128, 128, 128, 57],
            &[64],
            &[1, 128, 3],
            &[300, 7],
            &[96],
        ] {
            let (heard, _) = through(sizes, 900);
            let step = heard
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max);
            assert!(step < 0.0215, "{sizes:?}: {step}");
            // After the beginning every frame is there, once.
            let end = heard.len() - 128;
            let late = (0..end).find(|late| {
                let tone = |i: usize| ((i - late) as f32 * 0.02).sin();
                (end - 600..end).all(|i| (heard[i] - tone(i)).abs() < 1e-3)
            });
            assert!(late.is_some_and(|late| late < 128), "{sizes:?}: {late:?}");
        }
    }

    #[test]
    fn it_comes_in_and_goes_with_a_fade_and_hears_nothing_when_it_is_off() {
        let mut ear = Ear::new(128, 48_000.0);
        let ones = [1.0f32; 128];
        ear.hear(&ones, &ones);
        ear.begin(128);
        assert!(ear.take().is_none() && ear.waiting[0].is_empty());
        let mut last = 0.0f32;
        let mut block = |ear: &mut Ear, came: bool| {
            if came {
                ear.hear(&ones, &ones);
            }
            ear.begin(128);
            let [left, _] = ear.take()?;
            for x in left {
                assert!((x - last).abs() < 0.01, "{last} {x}");
                last = *x;
            }
            Some(last)
        };
        ear.turn(true);
        let heard: Vec<_> = (0..5).filter_map(|_| block(&mut ear, true)).collect();
        assert_eq!(heard[4], 1.0);
        ear.turn(false);
        assert!(ear.listens(), "it fades");
        let heard: Vec<_> = (0..8).map(|_| block(&mut ear, true)).collect();
        assert_eq!((heard[3], heard[4]), (Some(0.0), None));
        assert!(!ear.listens() && ear.waiting[0].is_empty());
        // A synth without an ear.
        let mut none = Ear::new(0, 48_000.0);
        none.turn(true);
        assert!(!none.listens() && none.take().is_none());
    }
}
