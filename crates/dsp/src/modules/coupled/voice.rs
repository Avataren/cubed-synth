//! What a player does to the two bodies, and what is heard of them: their pitches, the joint,
//! the blow, the rubbing hand, the balance.

use super::super::kit::{self, exp2, sin_cycle, Rng};
use super::super::Context;
use super::bank::{Each, Hiss, Loose, Pair, Push, Ringing, GRID};
use super::bodies::{self, Body, MODES};
use super::hand::{Hand, BREATH, HINGE};
use super::tune::{ears, hold, material, pitch, Both, Tuned, Tuning};
use super::{Controls, Knobs};

const PLUCK: usize = 1;
const NOTHING: usize = 2;

/// The loudness of a full blow over its first fifth of a second.
pub const LEVEL: f32 = 0.3;
/// The highest peak a full blow is let have, and the most its loudest mode is pushed.
const PEAK: f32 = 1.4;
pub const MOST: f32 = 12.0;
/// Beyond this it is held back; it cannot get to twice as loud.
const CALM: f32 = 2.0;
/// What a blow leaves of the ring of the last one on the same pitch.
const KEEP: f32 = 0.6;
/// The pitch of a body that does not follow the key: middle C.
const MIDDLE: f32 = 261.626;
/// The strongest joint, in parts of the note's angle: the two tones an octave apart.
const STRONGEST: f32 = 0.7;

/// The settings that are read as they are.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Set {
    pub body: usize,
    pub material: usize,
    pub damping: f32,
    pub stretch: f32,
    pub uneven: f32,
    pub swing: f32,
    pub strike: usize,
    pub noise: f32,
    pub rub_with: usize,
    pub buzz: f32,
    pub joined: Option<usize>,
    pub joined_material: usize,
    pub joined_tune: f32,
    pub joined_follow: f32,
    pub joined_decay: f32,
    pub joint_place: f32,
    pub vel_level: f32,
    pub vel_hardness: f32,
    pub variation: f32,
    pub release: f32,
    pub width: f32,
}

pub struct Voice {
    pub set: Set,
    pub held: bool,
    pub rate: f32,
    /// Every kind of body.
    kinds: &'static [Body],
    pub rng: Rng,
    pub pair: Pair,
    pub both: Both,
    /// What the tuning and the ears were last worked out for.
    tuned: Option<(Knobs, bool, [f32; 2])>,
    /// What a push that lasts leaves in the ears of a creaking body: a step a frame.
    lazy: f32,
    /// The balance and the brightness that the ears are for.
    heard: [f32; 2],
    gliding: bool,

    /// What rang when a blow on another pitch came, fading under it.
    ghost: Pair,
    ghost_left: usize,
    ghost_length: usize,

    pub push: Push,
    pub push_size: f32,
    struck_hz: f32,
    /// How well a blow or what comes in gets hold of each mode, and where that was.
    pub hold: Each,
    pub held_at: Option<f32>,
    /// The noise of the mallet, its swell.
    hiss: Hiss,
    thud: Push,
    thud_size: f32,
    /// A full swing of the note's mode, and how hard the last blow was.
    full: f32,
    pub velocity: f32,
    /// How far the swing has raised the pitch, in parts of it.
    pub raised: f32,

    pub hand: Hand,
    loose: Loose,

    /// How much of what comes in is let in.
    let_in: f32,
    let_in_step: f32,
    in_size: f32,

    until: usize,
}

impl Voice {
    pub fn new(ctx: &Context) -> Voice {
        Voice {
            set: Set::default(),
            held: false,
            rate: ctx.sample_rate,
            kinds: bodies::bodies(),
            rng: Rng::new(ctx.seed),
            pair: Pair::new(),
            both: Both::new(ctx.sample_rate),
            tuned: None,
            lazy: kit::one_pole(90.0, ctx.sample_rate),
            heard: [0.0; 2],
            gliding: false,
            ghost: Pair::new(),
            ghost_left: 0,
            ghost_length: ((0.005 * ctx.sample_rate) as usize).max(1),
            push: Push::default(),
            push_size: 0.0,
            struck_hz: 0.0,
            hold: [0.0; MODES],
            held_at: None,
            hiss: Hiss::default(),
            thud: Push::default(),
            thud_size: 0.0,
            full: 1.0,
            velocity: 1.0,
            raised: 0.0,
            hand: Hand::new(),
            loose: Loose::default(),
            let_in: 1.0,
            let_in_step: 0.0,
            in_size: 0.0,
            until: 0,
        }
    }

    pub fn reset(&mut self) {
        self.pair.silence();
        self.ghost_left = 0;
        self.held = false;
        self.tuned = None;
        self.gliding = false;
        self.push = Push::default();
        self.thud = Push::default();
        self.struck_hz = 0.0;
        self.held_at = None;
        self.raised = 0.0;
        self.hand = Hand::new();
        self.loose.rest();
        self.let_in = 1.0;
        self.let_in_step = 0.0;
        self.until = 0;
    }

    /// Other settings: another body starts from rest.
    pub fn change(&mut self, set: Set) {
        if set == self.set {
            return;
        }
        if set.body != self.set.body || set.joined != self.set.joined {
            self.pair.silence();
            self.struck_hz = 0.0;
        }
        self.set = set;
        self.tuned = None;
        self.held_at = None;
    }

    pub fn look_now(&mut self) {
        self.until = 0;
    }

    pub fn is_struck(&self) -> bool {
        self.push.lasts()
    }

    pub fn body(&self) -> &'static Body {
        &self.kinds[self.set.body]
    }

    fn joined(&self) -> Option<&'static Body> {
        self.set.joined.map(|j| &self.kinds[j])
    }

    /// Renders the frames `from..to`, in which the gate does nothing.
    pub fn run(
        &mut self,
        from: usize,
        to: usize,
        controls: &Controls<'_>,
        outs: &mut [&mut [f32]; 2],
    ) {
        let mut at = from;
        while at < to {
            if self.until == 0 {
                self.look(&controls.at(at), controls.fed.is_some());
                self.until = GRID;
            }
            let n = self.until.min(to - at);
            self.sound(at, n, controls, outs);
            self.until -= n;
            at += n;
        }
    }

    /// Follows the pitch and the controls.
    fn look(&mut self, knobs: &Knobs, fed: bool) {
        self.push.settle();
        self.thud.settle();
        let hand = self.hand(knobs);
        let pushes = fed || hand || self.push.lasts() || self.set.buzz > 0.0;
        let awake = self.pair.awake(pushes);
        if !awake && !fed && !hand && !self.push.lasts() {
            // At rest: whatever moves meanwhile is looked up at the next blow.
            self.tuned = None;
            return;
        }
        let body = self.body();
        self.raised = if self.set.swing > 0.0 && body.sharpens != 0.0 {
            // A stretched skin is stiffer, by the square of its swing.
            let swing = self.pair.near.swings()[body.main] / (self.full * self.full);
            let most = self.velocity * self.velocity;
            0.07 * self.set.swing * body.sharpens * (swing * most).min(1.5)
        } else {
            0.0
        };
        if hand && self.set.rub_with != HINGE {
            self.listen(knobs);
        }
        self.follow(knobs, if awake { GRID } else { 0 });
        if fed || (hand && self.set.rub_with == BREATH) {
            self.open(knobs.place);
        }
        if hand {
            self.press(knobs);
        }
        self.loosen();
    }

    /// Works out the modes, the joint and the ears if anything they hang on has moved, and
    /// goes to the new ears over so many frames.
    fn follow(&mut self, knobs: &Knobs, frames: usize) {
        let damped = !self.held && self.set.release < 29.9;
        let now = Knobs {
            // These two move no mode.
            hardness: 0.0,
            rub: 0.0,
            place: 0.0,
            // And these only what is heard of them.
            balance: 0.0,
            brightness: 0.0,
            ..*knobs
        };
        let key = Some((now, damped, [self.raised + self.hand.lean(), self.hand.on]));
        let heard = [knobs.balance, knobs.brightness];
        if self.tuned != key || self.heard != heard {
            if self.tuned != key {
                self.tune(knobs, damped);
            }
            self.tuned = key;
            self.heard = heard;
            self.balance(knobs);
            for (side, ringing) in [
                (&self.both.near, &mut self.pair.near),
                (&self.both.far, &mut self.pair.far),
            ] {
                ringing.hear(&side.ears[0], &side.ears[1], frames);
            }
            self.gliding = frames > 0;
        } else if self.gliding {
            for (side, ringing) in [
                (&self.both.near, &mut self.pair.near),
                (&self.both.far, &mut self.pair.far),
            ] {
                ringing.hear(&side.ears[0], &side.ears[1], 0);
            }
            self.gliding = false;
        }
    }

    fn tune(&mut self, knobs: &Knobs, damped: bool) {
        let set = self.set;
        let body = self.body();
        let felt = if damped { 6.9 / set.release } else { 0.0 };
        let high = exp2((set.damping - 0.5) * 6.0);
        let hz = knobs.hz * (1.0 + self.raised + self.hand.lean());
        let tuning = Tuning {
            hz,
            stretch: set.stretch,
            uneven: set.uneven,
            decay: knobs.decay,
            high,
            loss: material(set.material, body),
            felt,
            beats: 1.0 - self.hand.on,
        };
        pitch(&mut self.both.near, body, &tuning, self.rate);
        let near_used = self.both.near.used;
        self.pair.near.used = near_used;
        self.pair.twins = self.both.near.twins / 4;
        self.pair.far.used = 0;
        self.both.far.used = 0;
        self.both.turn = 0.0;
        let place = bodies::place(body.joint, set.joint_place);
        let airy = self.joined().is_some_and(|joined| joined.airy);
        hold(&mut self.both.near, body, place, airy);
        let near = one_long(&mut self.both.near, &mut self.pair.near);
        if let Some(joined) = self.joined() {
            let base =
                MIDDLE * (hz / MIDDLE).powf(set.joined_follow) * exp2(set.joined_tune / 12.0);
            let tuning = Tuning {
                hz: base.max(4.0),
                stretch: 0.0,
                uneven: 0.0,
                decay: set.joined_decay,
                high,
                loss: material(set.joined_material, joined),
                felt,
                beats: 1.0,
            };
            pitch(&mut self.both.far, joined, &tuning, self.rate);
            self.pair.far.used = self.both.far.used;
            // How each gets hold of the other.
            hold(&mut self.both.far, joined, joined.joint, body.airy);
            let far = one_long(&mut self.both.far, &mut self.pair.far);
            // From a trace to the strongest, evenly to the ear.
            let strength = if knobs.joint > 0.0 {
                STRONGEST * exp2((knobs.joint - 1.0) * 11.0) * (40.0 * knobs.joint).min(1.0)
            } else {
                0.0
            };
            let angle = std::f32::consts::TAU * hz / self.rate;
            self.both.turn = (strength * angle * near.min(4.0) * far.min(4.0)).min(1.2);
            self.both.keep_the_note(body, hz);
        }
        for (side, ringing) in [
            (&self.both.near, &mut self.pair.near),
            (&self.both.far, &mut self.pair.far),
        ] {
            let mut keep = [0.0; MODES];
            for (keep, fall) in keep.iter_mut().zip(&side.fall) {
                let x = fall / self.rate;
                // exp(-x), never negative.
                *keep = 1.0 / (1.0 + x * (1.0 + x * (0.5 + x * (1.0 / 6.0))));
            }
            ringing.turn(&side.half2, &keep);
        }
        self.pair.join(self.both.turn);
        self.pair.trades = 0.0;
        if set.swing > 0.0 && body.feeds > 0.0 && near_used > 1 {
            let angle = std::f32::consts::TAU * hz / self.rate;
            let force = 0.03 * set.swing * body.feeds * self.velocity;
            self.pair.trades = (force * angle / self.full.max(1e-6)).min(100.0);
        }
    }

    /// Works out how well each mode is heard on each side.
    fn balance(&mut self, knobs: &Knobs) {
        let set = self.set;
        let tilt = (knobs.brightness - 0.5) * 3.0;
        let (near, far) = (2.0 - 2.0 * knobs.balance, 2.0 * knobs.balance);
        let (body, joined) = (self.body(), self.joined());
        let (rate, width) = (self.rate, set.width);
        ears(
            &mut self.both.near,
            body,
            near.min(1.0),
            tilt,
            0.0,
            width,
            rate,
        );
        if let Some(joined) = joined {
            let above = set.joined_tune / 12.0
                + (set.joined_follow - 1.0) * (knobs.hz / MIDDLE).max(1e-3).log2();
            ears(
                &mut self.both.far,
                joined,
                far.min(1.0),
                tilt,
                above,
                width,
                rate,
            );
        }
    }

    /// How far a push that reaches the modes like this is to go for one full blow.
    fn full_blow(&self, reach: impl Fn(f32) -> f32) -> f32 {
        let mut sizes = [0.0; MODES];
        let mut most = 0.0f32;
        for k in 0..self.both.near.modes() {
            sizes[k] = self.hold[k] * reach(self.both.near.half2[k]);
            most = most.max(sizes[k].abs());
        }
        let [loud, peak] = self.both.loudness(&sizes, 0.2);
        let size = (LEVEL / loud.max(1e-9)).min(PEAK / (0.7 * peak).max(1e-9));
        size.min(MOST / most.max(1e-9))
    }

    /// Lays the mallet, or what comes in, to a place: how well it gets hold of each mode.
    fn lay(&mut self, setting: f32) {
        let body = self.body();
        let place = bodies::place(body.usual, setting.max(0.0).min(1.0));
        let mut shape = [0.0; MODES];
        body.shape_at(place, &mut shape);
        if self.set.strike == PLUCK {
            // A pluck sets a body aside and lets go: the slow modes go the farthest.
            for (shape, log) in shape.iter_mut().zip(&body.log_ratio) {
                *shape *= exp2(-log);
            }
        }
        let share = if body.round { 0.35 } else { 0.785 };
        self.hold = self.spread(&shape, |_| [f32::cos(share), f32::sin(share)]);
        self.held_at = Some(setting);
    }

    /// Shares what is done to a mode among its twins; what nobody could hear is left alone.
    pub fn spread(&self, shape: &Each, share: impl Fn(usize) -> [f32; 2]) -> Each {
        let near = &self.both.near;
        let mut out = [0.0; MODES];
        let count = if near.twins > 0 {
            near.twins
        } else {
            near.modes()
        };
        for k in 0..count.min(self.body().modes) {
            let there = |k: usize| near.hz[k] < 0.45 * self.rate;
            let both = if near.twins > 0 { share(k) } else { [1.0, 0.0] };
            if there(k) {
                out[k] = shape[k] * both[0];
            }
            if near.twins > 0 && there(k + near.twins) {
                out[k + near.twins] = shape[k] * both[1];
            }
        }
        out
    }

    /// The mallet comes down, or the finger lets go; or the key is only held.
    pub fn strike(&mut self, knobs: &Knobs, velocity: f32) {
        let set = self.set;
        let ringing = self.pair.awake(true);
        let same = (knobs.hz / self.struck_hz.max(1.0) - 1.0).abs() < 0.03;
        self.struck_hz = knobs.hz;
        if ringing && !same {
            self.ghost.clone_from(&self.pair);
            self.ghost_left = self.ghost_length;
            self.pair.silence();
        } else if ringing && set.strike != NOTHING {
            self.pair.near.quieten(KEEP);
        }
        self.velocity = velocity;
        self.raised = 0.0;
        self.hand.leans *= (same && ringing) as u8 as f32;
        self.tuned = None;
        self.follow(knobs, if ringing && same { GRID } else { 0 });
        let some = set.variation;
        // No two blows are quite alike.
        let mut chance = |size: f32| some * size * self.rng.bipolar();
        let place = knobs.place + chance(0.08);
        let hardness = knobs.hardness + set.vel_hardness * 0.7 * (velocity - 1.0) + chance(0.1);
        let loud = kit::db_gain(chance(1.2));
        let angle = chance(0.25);
        let odd: [f32; 8] = std::array::from_fn(|_| 1.0 + chance(0.15));
        self.lay(place);
        for (k, hold) in self.hold.iter_mut().enumerate() {
            *hold *= odd[k % 8];
        }
        if self.both.near.twins > 0 && angle != 0.0 {
            let (sin, cos) = angle.sin_cos();
            for k in 0..self.both.near.twins {
                let (a, b) = (self.hold[k], self.hold[k + self.both.near.twins]);
                self.hold[k] = cos * a - sin * b;
                self.hold[k + self.both.near.twins] = sin * a + cos * b;
            }
        }
        self.held_at = Some(knobs.place);
        self.pair.near.strike(&self.hold);
        self.level(velocity);
        if set.strike == NOTHING {
            if knobs.rub > 0.0 && set.rub_with != HINGE {
                self.land(knobs.rub);
            }
            self.pair.join(self.both.turn);
            return;
        }

        // Hertz: a heavier or softer mallet stays longer, a faster one a little less long;
        // and small bars get small mallets, though not in step with their pitch.
        let body = self.body();
        let seconds = body.contact
            * 1e-3
            * exp2((0.5 - hardness) * 6.0)
            * exp2(-0.2 * velocity.max(0.01).log2())
            * exp2(-0.35 * (knobs.hz / 220.0).log2());
        // (A mallet as soft as a pillow would wake nothing at all.)
        let seconds = seconds.max(0.000_05);
        let seconds = (seconds / (1.0 + 0.5 * seconds * knobs.hz)).min(0.03);
        let mut push = Push::default();
        push.start(seconds, 0.04 + 0.14 * velocity, self.rate);
        let size = self.full_blow(|half2| push.reach(half2));
        // The new push takes the place of one that was not over.
        self.push = push;
        let level = loud * loudness_of(velocity, set.vel_level);
        self.push_size = size * level;
        let main = body.main;
        self.full = (size * self.hold[main] * self.push.reach(self.both.near.half2[main]))
            .abs()
            .max(1e-6);
        if set.swing > 0.0 {
            // How far it stiffens hangs on how far it swings.
            self.tuned = None;
            self.follow(knobs, if ringing && same { GRID } else { 0 });
        }
        self.pair.join(self.both.turn);

        let noise = (1.6 * seconds).max(0.002);
        self.hiss
            .tune((0.9 / seconds).max(250.0).min(9_000.0), self.rate);
        self.thud = Push::default();
        self.thud.start(noise, 0.0, self.rate);
        // (The height of its swell is brought to 1.)
        self.thud_size = set.noise * level * LEVEL * 4.4 * noise * self.rate / (6.0 * 0.224);
    }

    /// What is known of the loudness before anything is heard.
    fn level(&mut self, velocity: f32) {
        self.hand.speed = loudness_of(velocity, self.set.vel_level);
    }

    /// What lies loose on the second body (or the first, if it is alone).
    fn loosen(&mut self) {
        if self.set.buzz <= 0.0 {
            return;
        }
        let main = self.body().main;
        // How fast a full stroke moves it there.
        let mut speed = self.full * self.both.near.joint[main].abs().max(0.2);
        if let Some(joined) = self.joined() {
            let j = joined.main;
            let wide = self
                .both
                .trade(main, j)
                .map_or(0.05, |[wide, ..]| wide.max(0.05));
            speed = self.full * wide * self.both.far.joint[j].abs().max(0.2);
        }
        let angle = std::f32::consts::TAU * self.both.near.hz[main] / self.rate;
        self.loose.falls = speed * angle * exp2(-0.5 - 6.5 * self.set.buzz);
        self.loose.light = 25.0;
        let turn = (2_300.0 / self.rate).min(0.3);
        let keep = 1.0 - kit::time_coef(0.000_35, self.rate);
        self.loose.cos = keep * sin_cycle(turn + 0.25);
        self.loose.sin = keep * sin_cycle(turn);
        self.loose.most = 4.0 * speed;
        // (A note that nothing can carry has no buzz either.)
        let some = (speed > 1e-5) as u8 as f32;
        self.loose.loud = some * 0.55 * LEVEL * self.set.buzz.sqrt() / speed.max(1e-9);
    }

    /// The mean square of what is heard just now.
    pub fn power(&self) -> f32 {
        let of = |side: &Tuned, ringing: &Ringing| -> f32 {
            let swings = ringing.swings();
            (0..side.modes())
                .map(|k| 0.5 * swings[k] * side.heard[k] * side.heard[k])
                .sum()
        };
        of(&self.both.near, &self.pair.near) + of(&self.both.far, &self.pair.far)
    }

    /// What comes in pushes the body as the mallet does: a click of full height and a fifth of
    /// a millisecond is a full blow. A sound that goes on would pile up in a body that rings
    /// for long, so less of it is let in the louder the body is.
    fn open(&mut self, place: f32) {
        if !self.held_at.is_some_and(|at| (at - place).abs() < 0.02) {
            self.lay(place);
            self.pair.near.strike(&self.hold);
            self.pair.join(self.both.turn);
            self.in_size = 0.0;
        }
        if self.in_size == 0.0 {
            self.in_size = self.full_blow(|_| 1.0) / (0.000_2 * self.rate).max(1.0);
        }
        let power = self.power();
        let full = power / (LEVEL * LEVEL);
        let let_in = 1.0 / (1.0 + full * full);
        if let_in < 0.5 * self.let_in {
            self.let_in = let_in;
        }
        self.let_in_step = (let_in - self.let_in) / GRID as f32;
    }

    /// Up to [`GRID`] frames between two looks.
    fn sound(&mut self, at: usize, n: usize, controls: &Controls<'_>, outs: &mut [&mut [f32]; 2]) {
        let mut ears = [[0.0f32; GRID]; 2];
        let (mut blow, mut aside) = ([0.0f32; GRID], [0.0f32; GRID]);
        let mut rubbed = [0.0f32; GRID];
        let pushing = self.push.lasts();
        if pushing {
            let to = if self.set.strike == PLUCK {
                &mut aside
            } else {
                &mut blow
            };
            self.push.add(&mut to[..n], self.push_size);
        }
        if let Some(fed) = controls.fed {
            let most = 4.0;
            for (blow, fed) in blow[..n].iter_mut().zip(&fed[at..]) {
                self.let_in += self.let_in_step;
                *blow += fed.max(-most).min(most) * self.let_in * self.in_size;
            }
        }
        let rubbing = self.hand.on > 0.0;
        let breath = rubbing && self.set.rub_with == BREATH;
        if breath {
            for blow in &mut blow[..n] {
                *blow += self.hand.blows * self.hand.breath.next(&mut self.rng);
            }
        }
        if pushing || rubbing || controls.fed.is_some() || self.tuned.is_some() {
            let rub = rubbing.then_some(&mut self.hand.rub);
            let loose = (self.set.buzz > 0.0).then_some(&mut self.loose);
            let blows = [&blow[..n], &aside[..n]];
            self.pair
                .ring(self.gliding, blows, rub, loose, &mut rubbed[..n], &mut ears);
        }
        if self.thud.lasts() {
            let mut swell = [0.0f32; GRID];
            self.thud.add(&mut swell[..n], self.thud_size);
            for i in 0..n {
                let noise = swell[i] * self.hiss.next(&mut self.rng);
                ears[0][i] += noise;
                ears[1][i] += noise;
            }
        }
        if rubbing && self.hand.rasp > 0.0 {
            for i in 0..n {
                let rough = rubbed[i].abs() * self.hand.rasp;
                let noise = rough * self.hand.breath.next(&mut self.rng);
                ears[0][i] += noise;
                ears[1][i] += noise;
            }
        }
        if self.ghost_left > 0 {
            self.fade_ghost(n, &mut ears);
        }
        if self.set.rub_with == HINGE {
            // What a load pushes slowly to and fro nobody hears.
            for (ear, low) in ears.iter_mut().zip(&mut self.hand.load) {
                for x in &mut ear[..n] {
                    *low += self.lazy * (*x - *low);
                    *x -= *low;
                }
            }
        }
        // The last resort, for settings that nobody could foresee the loudness of.
        for ear in &mut ears {
            if ear[..n].iter().any(|x| x.abs() > CALM) {
                for x in &mut ear[..n] {
                    let over = (x.abs() - CALM).max(0.0);
                    *x -= (over - over / (1.0 + over / CALM)).copysign(*x);
                }
            }
        }
        let gain = &controls.gain()[at..at + n];
        for (out, ears) in outs.iter_mut().zip(&ears) {
            if let Some(out) = out.get_mut(at..at + n) {
                for i in 0..n {
                    out[i] = gain[i] * ears[i];
                }
            }
        }
    }

    /// Adds what rang before the blow, on its way out.
    fn fade_ghost(&mut self, n: usize, ears: &mut [[f32; GRID]; 2]) {
        const NONE: [f32; GRID] = [0.0; GRID];
        let (mut old, mut rubbed) = ([[0.0f32; GRID]; 2], NONE);
        let still = [&NONE[..n], &NONE[..n]];
        self.ghost
            .ring(false, still, None, None, &mut rubbed[..n], &mut old);
        for i in 0..n {
            let x = self.ghost_left as f32 / self.ghost_length as f32;
            let fade = x * x * (3.0 - 2.0 * x);
            for side in 0..2 {
                ears[side][i] += fade * old[side][i];
            }
            self.ghost_left = self.ghost_left.saturating_sub(1);
        }
    }
}

fn loudness_of(velocity: f32, vel_level: f32) -> f32 {
    exp2(2.0 * vel_level * velocity.max(1e-3).log2())
}

/// Brings the hold of the joint to a length of 1 and hands it to what rings; how long it was.
fn one_long(side: &mut Tuned, ringing: &mut Ringing) -> f32 {
    let length = ringing.join(&side.joint);
    let scale = 1.0 / length.max(1e-6);
    side.joint.iter_mut().for_each(|j| *j *= scale);
    length
}
