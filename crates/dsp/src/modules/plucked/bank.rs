//! Many decaying sines at once: a string's partials and a body's modes.
//!
//! Each is a place and a speed: the speed is pulled back by the place and both lose a little
//! every frame. That is exact at any pitch, cannot grow, and costs two multiplications.

use cubed_simd::f32x4;
use cubed_simd::num::SimdFloat;

use super::super::kit::{sin_cycle, Rng};

/// Modes of a chunk, which run together and end together.
pub const WIDE: usize = 16;
pub const LANES: usize = 4;
const FOURS: usize = WIDE / LANES;
/// The most frames between two looks at the controls.
pub const GRID: usize = 32;
/// The chunks that the bridge's bend can touch: as many of the string's partials.
pub const TOUCHED: usize = 4;

/// Below this swing a chunk has ended (some 95 dB under a full note).
const SILENT: f32 = 6e-6;

pub type Lanes = f32x4;
type Row = [f32; WIDE];

/// What drives a chunk: the two hands (or the two strings a plectrum passes), and what shakes
/// the body beside them.
pub struct Drives<'a> {
    pub hands: [&'a [f32]; 2],
    pub shake: &'a [f32],
}

/// Sixteen modes.
#[derive(Clone, Copy)]
pub struct Chunk {
    pub live: bool,
    place: Row,
    speed: Row,
    keep: Row,
    pull: Row,
    /// What a place and what a swing a quarter behind it add to the speed.
    lean: Row,
    turn: Row,
    /// Hz, and the loss of amplitude in 1/s: the mode's own; for each step of damping; under a
    /// damper; under the palm.
    pub hz: Row,
    pub loss: Row,
    pub high: Row,
    pub felt: Row,
    pub palm: Row,
    /// What a push of each hand starts, as a complex swing, and what a shake does.
    pub push: [[Row; 2]; 2],
    pub shake: Row,
    /// What of a sound that comes in goes into each.
    pub air: Row,
    /// How far a swing stretches the string.
    pub stretch: Row,
    /// The string's height over the bridge's edge that a place is worth, and what a push
    /// there does.
    pub read: Row,
    pub kick: Row,
}

impl Chunk {
    pub const EMPTY: Chunk = Chunk {
        live: false,
        place: [0.0; WIDE],
        speed: [0.0; WIDE],
        keep: [0.0; WIDE],
        pull: [1.0; WIDE],
        lean: [0.0; WIDE],
        turn: [1.0; WIDE],
        hz: [100.0; WIDE],
        loss: [100.0; WIDE],
        high: [0.0; WIDE],
        felt: [0.0; WIDE],
        palm: [0.0; WIDE],
        push: [[[0.0; WIDE]; 2]; 2],
        shake: [0.0; WIDE],
        air: [0.0; WIDE],
        stretch: [0.0; WIDE],
        read: [0.0; WIDE],
        kick: [0.0; WIDE],
    };

    pub fn silence(&mut self) {
        self.live = false;
        self.place = [0.0; WIDE];
        self.speed = [0.0; WIDE];
    }

    /// Runs it from now on, if a stroke starts anything in it.
    pub fn wake(&mut self) {
        let pushes = self.push.iter().flatten().flatten();
        let most = pushes.fold(0.0f32, |most, p| most.max(p.abs()));
        self.live |= most > SILENT;
    }

    /// Tunes the modes: their pitch times `bend`, with `[damping, damper, palm]`.
    pub fn tune(&mut self, bend: f32, [damping, damper, palm]: [f32; 3], per_frame: f32) {
        for i in 0..WIDE {
            let cycles = self.hz[i] * bend * per_frame;
            let half = sin_cycle(0.5 * cycles.min(0.48));
            let loss =
                self.loss[i] + damping * self.high[i] + damper * self.felt[i] + palm * self.palm[i];
            // (What is bent up out of what can be played is gone at once.)
            let x = (loss * per_frame + 30.0 * (cycles - 0.43).max(0.0)).min(4.0);
            // exp(-x), never negative.
            let left = 1.0 / (1.0 + x * (1.0 + x * (0.5 + x * (1.0 / 6.0))));
            let lost = 1.0 - left;
            // One frame back in a swing, `1 - e^(x - i angle)`: what the speed is of it.
            let back = 1.0 / left;
            let lean = 1.0 - (1.0 - 2.0 * half * half) * back;
            let turn = 2.0 * half * (1.0 - half * half).sqrt() * back;
            // The swing goes on as wide as it was.
            let behind = (self.speed[i] - self.place[i] * self.lean[i]) / self.turn[i];
            self.speed[i] = self.place[i] * lean + behind * turn;
            (self.lean[i], self.turn[i]) = (lean, turn.max(1e-9));
            self.keep[i] = left * left;
            self.pull[i] = lost * lost + 4.0 * left * half * half;
        }
    }

    /// The swing as wide as `by` times what it was.
    pub fn scale(&mut self, by: f32) {
        for x in self.place.iter_mut().chain(&mut self.speed) {
            *x *= by;
        }
    }

    /// Whether anything is left to hear, and how far the string is stretched; puts the chunk
    /// to rest if not.
    pub fn settle(&mut self) -> f32 {
        let zero = Lanes::splat(0.0);
        let (mut most, mut stretched) = (zero, zero);
        for g in 0..FOURS {
            let load = |of: &Row| Lanes::from_slice(&of[g * LANES..]);
            let place = load(&self.place);
            let behind = (load(&self.speed) - place * load(&self.lean)) / load(&self.turn);
            let swing = place * place + behind * behind;
            most = most.simd_max(swing);
            stretched += swing * load(&self.stretch);
            if swing.reduce_min() < 1e-28 {
                // (Some are gone long before their neighbours: no denormals.)
                for (i, swing) in swing.to_array().into_iter().enumerate() {
                    if swing < 1e-28 {
                        self.place[g * LANES + i] = 0.0;
                        self.speed[g * LANES + i] = 0.0;
                    }
                }
            }
        }
        let (most, stretched) = (most.reduce_max(), stretched.reduce_sum());
        let sounds = most > SILENT * SILENT && most < 1e6;
        if !sounds {
            self.silence();
            return 0.0;
        }
        stretched
    }

    /// The chunk's `air` for a sound at the bridge, which rocks the strings by `share` a frame.
    pub fn take_in(&mut self, share: f32) {
        for i in 0..WIDE {
            let sounds = if self.high[i] > 0.0 { share } else { 0.0 };
            // (What is slower than anything one hears is not to follow it like a sail.)
            self.air[i] = sounds * self.turn[i] * (200.0 * self.turn[i]).min(1.0);
        }
    }

    /// The wind keeps the modes swinging as wide as `goal`: it gives back what they lose and a
    /// little more, for as long as they fall short of it. `rough` is how uneven it is.
    /// (`tick` is the time since the last such look.) Whether it woke the chunk.
    pub fn waft(&mut self, goal: &Row, tick: f32, rough: f32, rng: &mut Rng) -> bool {
        let slept = !self.live;
        for i in 0..WIDE {
            let goal = goal[i];
            if goal < SILENT {
                continue;
            }
            self.live = true;
            let behind = (self.speed[i] - self.place[i] * self.lean[i]) / self.turn[i];
            let swing = (self.place[i] * self.place[i] + behind * behind).sqrt();
            let short = (1.0 - swing / goal).max(-1.0);
            let lost = (0.5 * (1.0 - self.keep[i]) * GRID as f32).min(0.5);
            let more =
                1.0 + lost * (1.0 + 4.0 * short).max(0.0).min(1.0) + 3.0 * tick * short.max(0.0);
            self.place[i] *= more;
            self.speed[i] *= more;
            // What it starts from, and what makes it tremble.
            let push = 0.02 * short.max(0.0) + rough * tick.sqrt();
            self.speed[i] += rng.bipolar() * push * goal * self.turn[i];
        }
        slept && self.live
    }

    /// Runs the modes for `sums.len()` frames and adds them up, lane by lane.
    #[inline(always)]
    fn ring<const DRIVEN: bool, const AIR: bool>(
        &mut self,
        drives: Option<&Drives<'_>>,
        air: &[f32],
        sums: &mut [Lanes],
    ) {
        let load = |of: &Row| -> [Lanes; FOURS] {
            std::array::from_fn(|g| Lanes::from_slice(&of[g * LANES..]))
        };
        let (keep, pull) = (load(&self.keep), load(&self.pull));
        let (mut place, mut speed) = (load(&self.place), load(&self.speed));
        let zero = [[[Lanes::splat(0.0); FOURS]; 2]; 2];
        let (mut push, mut shaken) = (zero, zero[0][0]);
        if DRIVEN {
            // A swing `a + ib` that starts now has the place `a`; its speed is what it would
            // have moved since the frame before.
            let (lean, turn) = (load(&self.lean), load(&self.turn));
            for (push, of) in push.iter_mut().zip(&self.push) {
                let [re, im] = [load(&of[0]), load(&of[1])];
                for g in 0..FOURS {
                    push[0][g] = re[g];
                    push[1][g] = re[g] * lean[g] - im[g] * turn[g];
                }
            }
            shaken = load(&self.shake);
        }
        let breath = if AIR { load(&self.air) } else { zero[0][0] };
        for (i, sum) in sums.iter_mut().enumerate() {
            let hand = |h: usize| match drives {
                Some(d) if DRIVEN => Lanes::splat(d.hands[h][i]),
                _ => Lanes::splat(0.0),
            };
            let shake = match drives {
                Some(d) if DRIVEN => Lanes::splat(d.shake[i]),
                _ => Lanes::splat(0.0),
            };
            let (one, two) = (hand(0), hand(1));
            let blow = Lanes::splat(if AIR { air[i] } else { 0.0 });
            for g in 0..FOURS {
                speed[g] = keep[g] * speed[g] - pull[g] * place[g];
                place[g] += speed[g];
                if DRIVEN {
                    place[g] += push[0][0][g] * one + push[1][0][g] * two;
                    speed[g] += push[0][1][g] * one + push[1][1][g] * two + shaken[g] * shake;
                }
                if AIR {
                    speed[g] += breath[g] * blow;
                }
                *sum += place[g];
            }
        }
        for g in 0..FOURS {
            self.place[g * LANES..][..LANES].copy_from_slice(&place[g].to_array());
            self.speed[g * LANES..][..LANES].copy_from_slice(&speed[g].to_array());
        }
    }

    pub fn run(&mut self, drives: Option<&Drives<'_>>, air: Option<&[f32]>, sums: &mut [Lanes]) {
        match (drives.is_some(), air) {
            (false, None) => self.ring::<false, false>(None, &[], sums),
            (true, None) => self.ring::<true, false>(drives, &[], sums),
            (false, Some(air)) => self.ring::<false, true>(None, air, sums),
            (true, Some(air)) => self.ring::<true, true>(drives, air, sums),
        }
    }
}

/// The edge that the string grazes, near one of its ends.
///
/// Where it is, the string cannot go below it: whenever it moves further down there, it is
/// pushed so that it moves up instead, and that push goes into all partials at once. No push
/// gives more than it takes, whatever the numbers (Moreau's impulses), so nothing can build
/// up. A string that lies on the edge is held up by it: it lifts off when it swings wide,
/// which is what buzzes, longer and higher up the partials as the swing gets smaller, until it
/// lies still there and rings clean (van Walstijn, Bridges and Mehes, "A real-time synthesis
/// oriented tanpura model", DAFx 2016).
#[derive(Clone, Copy, Debug, Default)]
pub struct Edge {
    /// How hard it is, 0 to 1, and what a hard one gives back.
    pub hard: f32,
    pub gives: f32,
    /// How far below the string at rest it is; below 0 for one that holds it up.
    pub gap: f32,
}

impl Edge {
    /// Runs the chunks that it touches, adding up what they give. All partials feel each
    /// push, so they go frame by frame together.
    pub fn run(
        &self,
        chunks: &mut [Chunk],
        drives: Option<&Drives<'_>>,
        air: Option<&[f32]>,
        sums: &mut [Lanes],
    ) {
        if drives.is_some() || air.is_some() {
            self.graze::<true>(chunks, drives, air, sums);
        } else {
            self.graze::<false>(chunks, None, None, sums);
        }
    }

    #[inline(always)]
    fn graze<const DRIVEN: bool>(
        &self,
        chunks: &mut [Chunk],
        drives: Option<&Drives<'_>>,
        air: Option<&[f32]>,
        sums: &mut [Lanes],
    ) {
        const MOST: usize = TOUCHED * FOURS;
        let zero = [Lanes::splat(0.0); MOST];
        let count = (chunks.len() * FOURS).min(MOST);
        let gather = |of: fn(&Chunk) -> &Row, chunks: &[Chunk]| {
            let mut all = zero;
            for (c, chunk) in chunks.iter().take(TOUCHED).enumerate() {
                for g in 0..FOURS {
                    all[c * FOURS + g] = Lanes::from_slice(&of(chunk)[g * LANES..]);
                }
            }
            all
        };
        let (keep, pull) = (gather(|c| &c.keep, chunks), gather(|c| &c.pull, chunks));
        let (read, kick) = (gather(|c| &c.read, chunks), gather(|c| &c.kick, chunks));
        let mut place = gather(|c| &c.place, chunks);
        let mut speed = gather(|c| &c.speed, chunks);
        let (re, im) = (
            gather(|c| &c.push[0][0], chunks),
            gather(|c| &c.push[0][1], chunks),
        );
        let (lean, turn) = (gather(|c| &c.lean, chunks), gather(|c| &c.turn, chunks));
        let mut push = zero;
        let (mut mass, mut free, mut bends) = (zero[0], zero[0], zero[0]);
        for g in 0..count {
            push[g] = re[g] * lean[g] - im[g] * turn[g];
            let gives = read[g] * kick[g];
            mass += gives * keep[g];
            free += gives;
            bends += gives * keep[g] / pull[g];
        }
        let breath = gather(|c| &c.air, chunks);
        // (Under a firm hand little of a push is left a frame later.)
        let mass = mass.reduce_sum().max(0.05 * free.reduce_sum()).max(1e-9);
        // What the edge pushes in a frame while the string only lies there.
        let holds = self.hard * (-self.gap).max(0.0) / bends.reduce_sum().max(1e-9);
        let least = holds * mass;
        let below = -self.gap.max(0.0);
        let once = 1.0 / mass;
        let bounce = self.hard * (1.0 + self.gives) * once;
        // `speed` is always that of the frame to come.
        let kicked: [Lanes; MOST] = std::array::from_fn(|g| kick[g] * keep[g]);
        let mut height = zero[0];
        for g in 0..count {
            height += read[g] * place[g];
            speed[g] = keep[g] * speed[g] - pull[g] * place[g];
        }
        let mut height = height.reduce_sum();
        for (i, sum) in sums.iter_mut().enumerate() {
            let mut was = height;
            if DRIVEN {
                let hand = Lanes::splat(drives.map_or(0.0, |d| d.hands[0][i]));
                let blow = Lanes::splat(air.map_or(0.0, |air| air[i]));
                let mut jumps = zero[0];
                for g in 0..count {
                    // (What starts now was where its speed says that it was.)
                    let faster = push[g] * hand + breath[g] * blow;
                    place[g] += re[g] * hand - faster;
                    speed[g] += faster;
                    jumps += read[g] * (re[g] * hand - faster);
                }
                was += jumps.reduce_sum();
            }
            let (mut now, mut moves, mut all) = (zero[0], zero[0], zero[0]);
            for g in 0..count {
                place[g] += speed[g];
                speed[g] = keep[g] * speed[g] - pull[g] * place[g];
                now += read[g] * place[g];
                moves += read[g] * speed[g];
                all += place[g];
            }
            *sum += all;
            height = now.reduce_sum();
            // Where it goes, and how fast that is.
            let goes = height + moves.reduce_sum();
            let climbs = 0.5 * (goes - was);
            let on = height < below;
            let push = if on && climbs < 0.0 {
                -bounce * climbs
            } else if goes > least {
                -holds
            } else if holds > 0.0 && was > 0.0 {
                // It lands within the frame, and is missed only as far as that.
                let far = was - goes;
                -0.5 * once * ((far * far + 4.0 * least * was).sqrt() - far)
            } else if goes > 0.0 {
                // What holds it is more than what lifts it.
                -goes * once
            } else {
                0.0
            };
            if push != 0.0 {
                let push = Lanes::splat(push);
                for g in 0..count {
                    speed[g] += kicked[g] * push;
                }
            }
        }
        let tiny = Lanes::splat(1e-6);
        for g in 0..count {
            speed[g] = (speed[g] + pull[g] * place[g]) / keep[g].simd_max(tiny);
        }
        for (c, chunk) in chunks.iter_mut().take(TOUCHED).enumerate() {
            for g in 0..FOURS {
                let at = c * FOURS + g;
                chunk.place[g * LANES..][..LANES].copy_from_slice(&place[at].to_array());
                chunk.speed[g * LANES..][..LANES].copy_from_slice(&speed[at].to_array());
            }
        }
    }
}
