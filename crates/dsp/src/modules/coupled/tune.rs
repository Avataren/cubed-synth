//! How the two bodies are tuned, what their joint does to them, and how loud they are.

use super::super::kit::{exp2, sin_cycle};
use super::bank::{Each, FOURS};
use super::bodies::{Body, Loss, LOSSES, MODES};

const LOG2_E: f32 = std::f32::consts::LOG2_E;

/// One body as it is tuned just now.
pub struct Tuned {
    /// Fours in use, and the first of the twins (0 if there are none).
    pub used: usize,
    pub twins: usize,
    pub hz: Each,
    /// How many octaves each is above its body's note.
    pub octaves: Each,
    /// The squared sine of half a frame's angle, and the loss in 1/s.
    pub half2: Each,
    pub fall: Each,
    /// The hold of the other body, its length 1.
    pub joint: Each,
    /// How loud a swing of 1 is on both sides, and to a listener in the middle.
    pub ears: [Each; 2],
    pub heard: Each,
}

impl Tuned {
    fn new() -> Tuned {
        Tuned {
            used: 0,
            twins: 0,
            hz: [440.0; MODES],
            octaves: [0.0; MODES],
            half2: [0.0; MODES],
            fall: [1.0; MODES],
            joint: [0.0; MODES],
            ears: [[0.0; MODES]; 2],
            heard: [0.0; MODES],
        }
    }

    /// The modes in use.
    pub fn modes(&self) -> usize {
        4 * self.used
    }
}

/// How a body is to be tuned.
pub struct Tuning {
    pub hz: f32,
    pub stretch: f32,
    pub uneven: f32,
    pub decay: f32,
    /// How much more or less the highs lose than they do by themselves.
    pub high: f32,
    pub loss: Loss,
    /// What a damper takes, in 1/s.
    pub felt: f32,
    /// How much of a round body's own beating there is: a hand on it holds its pattern.
    pub beats: f32,
}

/// The two of them.
pub struct Both {
    pub near: Tuned,
    pub far: Tuned,
    /// The joint's turn a frame, in radians.
    pub turn: f32,
    pub rate: f32,
}

impl Both {
    pub fn new(rate: f32) -> Both {
        Both {
            near: Tuned::new(),
            far: Tuned::new(),
            turn: 0.0,
            rate,
        }
    }

    /// Tunes the first body so that the note is true with the other one holding on to it: the
    /// joint's equation solved for the note's mode, exactly, as the frames have it. What the
    /// other body has right at the note is left out, for that is the beating that is wanted.
    pub fn keep_the_note(&mut self, body: &Body, hz: f32) {
        let half = sin_cycle(0.5 * (hz / self.rate).min(0.48));
        let note = half * half;
        let sine = 2.0 * (note * (1.0 - note)).max(0.0).sqrt();
        let t = (0.5 * self.turn).tan() * 2.0;
        let t2 = t * t;
        let twin = body.main + self.near.twins;
        let mains = [body.main, twin];
        let mains = &mains[..if self.near.twins > 0 { 2 } else { 1 }];
        let mine: f32 = mains.iter().map(|m| self.near.joint[*m].powi(2)).sum();
        let admits = |side: &Tuned, leave: &[usize], own: f32| -> f32 {
            let mut sum = 0.0;
            for k in (0..side.modes()).filter(|k| !leave.contains(k)) {
                let part = side.joint[k] * side.joint[k];
                let far = 2.0 * (side.half2[k] - note);
                let blur = own
                    * sine
                    * (0.5 * t2 * mine * part + (side.fall[k] / self.rate).powi(2)).sqrt();
                sum += part * 0.5 * sine * far / (far * far + blur * blur + 1e-20);
            }
            sum
        };
        let theirs = admits(&self.far, &[], 1.4);
        let rest = admits(&self.near, mains, 0.0);
        let shift = 0.5 * mine * sine * t2 * theirs / (1.0 - t2 * rest * theirs).max(0.3);
        // (`shift` is a difference of cosines: half of it one of squared sines.)
        let to = (note + 0.5 * shift)
            .max(0.4 * note)
            .min(2.5 * note)
            .min(0.99);
        for m in mains {
            // Twins stay as far apart as they are.
            self.near.half2[*m] = (self.near.half2[*m] + to - note).max(0.2 * note).min(0.99);
        }
    }

    /// What mode `k` and a mode `j` of the other body make of each other: how wide the other
    /// swings against it, how much it loses by that in 1/s, and how far they are from a plain
    /// loss (0) to handing it to and fro (1).
    #[inline(always)]
    pub fn trade(&self, k: usize, j: usize) -> Option<[f32; 3]> {
        let hold = 0.5 * self.turn * self.rate * self.near.joint[k] * self.far.joint[j];
        let q = hold * hold;
        // Half of what the other loses and half of how far they are apart: the two slow
        // turnings of the pair are the roots of its square less the hold's.
        let re = 0.5 * (self.far.fall[j] - self.near.fall[k]).max(0.2 * self.far.fall[j]);
        let im = std::f32::consts::PI * (self.near.hz[k] - self.far.hz[j]);
        let far = re * re + im * im;
        if q < 1e-4 * far {
            return None;
        }
        let (a, b) = (re * re - im * im - q, 2.0 * re * im);
        let length = (a * a + b * b).sqrt();
        let root = [
            (0.5 * (length + a)).max(0.0).sqrt(),
            (0.5 * (length - a)).max(0.0).sqrt(),
        ];
        let lost = [re - root[0], im.abs() - root[1]];
        let wide = ((lost[0] * lost[0] + lost[1] * lost[1]) / q).min(1.0);
        Some([wide.sqrt(), lost[0].max(0.0), q / (q + far)])
    }

    /// How loud modes that are pushed this far are over a time: the root of the mean square,
    /// what the other body gives back of them with it; and the highest they could all reach.
    pub fn loudness(&self, sizes: &Each, seconds: f32) -> [f32; 2] {
        let (mut power, mut peak) = (0.0f32, 0.0f32);
        let near = &self.near;
        for k in 0..near.modes() {
            if sizes[k] == 0.0 {
                continue;
            }
            let mine = near.heard[k];
            let (mut heard, mut lost) = (mine * mine, 0.0f32);
            if near.joint[k] != 0.0 {
                for j in 0..self.far.modes() {
                    let Some([wide, loses, beats]) = self.trade(k, j) else {
                        continue;
                    };
                    let theirs = wide * self.far.heard[j];
                    // In step while the other only answers, by turns when it gives back.
                    heard += theirs * theirs + 2.0 * (1.0 - beats) * (mine * theirs).max(0.0);
                    heard *= 1.0 - 0.5 * beats;
                    lost += loses;
                }
            }
            if near.twins > 0 {
                // Two halves of a mode start as one and part as they beat.
                let twin = if k < near.twins {
                    k + near.twins
                } else {
                    k - near.twins
                };
                let apart = (near.hz[k] - near.hz[twin]) * seconds * 4.5;
                let with = near.heard[k] * near.heard[twin] * sizes[twin] / sizes[k];
                heard += with / (1.0 + apart * apart);
            }
            let size = sizes[k] * sizes[k] * heard.max(0.0);
            let x = (2.0 * seconds * (near.fall[k] + lost)).max(1e-3);
            power += 0.5 * size * (1.0 - exp2(-x * LOG2_E)) / x;
            peak += size.sqrt();
        }
        [power.sqrt(), peak]
    }

    /// What a mode loses to the other body, in 1/s.
    pub fn lost(&self, k: usize) -> f32 {
        let trades = (0..self.far.modes()).filter_map(|j| self.trade(k, j));
        trades.map(|[_, lost, _]| lost).sum()
    }
}

pub fn material(which: usize, body: &Body) -> Loss {
    match which {
        0 => body.own,
        m => LOSSES[(m - 1).min(LOSSES.len() - 1)],
    }
}

/// Works out the modes of a body.
pub fn pitch(side: &mut Tuned, body: &Body, t: &Tuning, rate: f32) {
    let paired = (body.round || t.uneven > 0.0) && 2 * body.modes.next_multiple_of(4) <= MODES;
    let count = body.modes.next_multiple_of(4).min(MODES);
    side.twins = if paired { count } else { 0 };
    side.used = (if paired { 2 * count } else { count } / 4).min(FOURS);
    let per_frame = 1.0 / rate;
    let wider = 1.0 + 0.25 * t.stretch;
    let base = t.loss.at(t.hz * 1e-3);
    let slower = 1.0 / t.decay;
    for k in 0..count {
        let octaves = body.log_ratio[k] * wider;
        side.octaves[k] = octaves;
        let hz = t.hz * exp2(octaves);
        // Unequal, as they are in a cast or hammered thing.
        let part = [1.0, 1.31, 0.83, 1.17, 1.4, 0.89, 1.23, 1.07][k % 8];
        let part = if k == body.main { 1.0 } else { part };
        let round = if body.round {
            0.0011 * hz * t.beats
        } else {
            0.0
        };
        let apart = 0.5 * (t.uneven * part + round);
        let more = t.loss.at(hz * 1e-3) * body.loss[k] - base;
        let fall = (base + more.min(0.0) + more.max(0.0) * t.high) * slower
            + t.felt * exp2(0.35 * octaves.max(0.0).min(6.0));
        for (at, hz) in [(k, hz - apart), (k + count, hz + apart)] {
            if at < 4 * side.used {
                let hz = hz.max(1.0);
                let half = sin_cycle(0.5 * (hz * per_frame).min(0.49));
                side.hz[at] = hz;
                side.half2[at] = half * half;
                side.fall[at] = fall;
            }
        }
    }
}

/// How the other body gets hold of each mode; not of what the frames cannot carry.
pub fn hold(side: &mut Tuned, body: &Body, place: f32, airy: bool) {
    let mut shape = [0.0; MODES];
    body.joint_at(place, airy, &mut shape);
    side.joint = [0.0; MODES];
    let twins = side.twins;
    for k in 0..body.modes.min(side.modes()) {
        // (Neither half of a pair stands where the joint is.)
        let part = if twins > 0 { 0.707 } else { 1.0 };
        for at in [k, k + twins] {
            side.joint[at] = 0.0;
            if at < side.modes() && side.half2[at] < 0.97 {
                side.joint[at] = part * shape[k];
            }
        }
    }
}

/// How well each mode is heard on each side, with the body `above` the note by so many
/// octaves.
pub fn ears(
    side: &mut Tuned,
    body: &Body,
    gain: f32,
    tilt: f32,
    above: f32,
    width: f32,
    rate: f32,
) {
    // Nobody hears the ones on top, and they would fold back.
    let top = (0.45 * rate).min(19_000.0);
    let fade = 1.0 / (0.15 * top);
    let (twins, modes) = (side.twins, side.modes());
    side.ears = [[0.0; MODES]; 2];
    side.heard = [0.0; MODES];
    for at in 0..modes {
        let k = if twins > 0 && at >= twins {
            at - twins
        } else {
            at
        };
        if k >= body.modes {
            continue;
        }
        let seen = ((top - side.hz[at]) * fade).max(0.0).min(1.0);
        let octaves = (above + side.octaves[k]).max(-1.0);
        let level = gain * body.level[k] * seen * exp2((tilt * octaves).min(3.0));
        // The bodies are heard from where they are joined, so that one that answers the other
        // is in step with it.
        let level = level.copysign(side.joint[at]);
        let lean = width * body.pan[k];
        for (ear, sign) in side.ears.iter_mut().zip([-1.0f32, 1.0]) {
            ear[at] = level
                * if twins == 0 {
                    1.0 + sign * lean
                } else {
                    // Around a round thing the halves are heard by turns; of two bars each
                    // stands on its side.
                    let middle = if body.round { 0.1 } else { 0.125 };
                    let angle = middle + sign * (0.05 * width + 0.04 * lean);
                    let quarter = if at < twins { 0.25 } else { 0.0 };
                    1.414 * sin_cycle(angle + quarter)
                };
        }
        let [l, r] = [side.ears[0][at], side.ears[1][at]];
        // The head makes what is above 1.5 kHz some 4 dB louder (as loudness is measured).
        let high = (side.hz[at] * (1.0 / 1_500.0)).powi(2);
        let head = (1.0 + 2.5 * high) / (1.0 + high);
        let sign = if l + r < 0.0 { -1.0 } else { 1.0 };
        side.heard[at] = (0.5 * (l * l + r * r) * head).sqrt() * sign;
    }
}
