//! The hand and the instrument: what is played when, and what it does to the strings.

use super::bank::{Chunk, Drives, Edge, Lanes, GRID, TOUCHED, WIDE};
use super::hands::{Hammer, Release, Scrape};
use super::strings::{self, Make, Strings, Stroke, BODY, CHUNKS, FIRST, PARTIALS, SECOND};
use crate::modules::kit::{self, exp2, Rng};
use crate::modules::Context;
use crate::touch::adds;

pub const HAMMER: usize = 1;
pub const WIND: usize = 2;

/// The lowest note there is room for.
const LOWEST: f32 = 16.0;
/// Seconds a string that moves to another key takes to be silent first, and a ringing one is
/// held by the finger before it is plucked again.
const HUSH: f32 = 0.004;
const CATCH: f32 = 0.002;
/// Frames between two looks while a finger comes down on the string.
const QUICK: usize = 16;
/// How far a string can be stretched, where 1 is a loud note.
const MOST_STRETCHED: f32 = 4.0;
/// Seconds a finger or a damper takes to lie on the string.
const LANDING: f32 = 0.012;
/// A step of the pitch that is a finger and not a bend, and how far a finger can bend a string, in
/// semitones.
const STEP: f32 = 0.7;
const BEND: f32 = 2.3;
/// How loud a note is, against one that is plucked, that a finger comes down for and that one
/// leaves the string for.
const LANDS: f32 = 0.47;
/// How hard a string is that is struck down on a fret, whatever strikes it (it is there at once);
/// and how much harder than its plucked sound it can be on a soft string.
pub const FRET: (f32, f32) = (0.6, 0.25);
const LEAVES: f32 = 0.67;
/// And how hard the fingertip is that leaves it, at most.
const LETS: f32 = 0.4;
/// The seconds that one pushes which comes down.
const FINGERTIP: f32 = 0.0008;

/// The settings that are read at a stroke or as they are.
#[derive(Clone, Copy, Default)]
pub struct Settings {
    pub exciter: usize,
    pub vel_hardness: f32,
    pub vel_level: f32,
    pub angle: f32,
    pub noise: f32,
    pub decay: f32,
    pub decay_key: f32,
    pub release: f32,
    pub release_noise: f32,
    pub stiffness: f32,
    pub strings: usize,
    pub spread: f32,
    pub octave_below: f32,
    pub harmonic: usize,
    pub tension: f32,
    pub buzz: f32,
    pub buzz_at: f32,
    pub body: usize,
    pub amount: f32,
    pub size: f32,
    pub load: f32,
    pub knock: f32,
    pub variation: f32,
    pub prompt: f32,
    pub low_cut: f32,
    pub wound: f32,
    pub quick: f32,
    /// What a [`Touch`](crate::Touch) adds: a hand on the strings beside the "Mute" knob; the
    /// string's own pitch to the note's; where it is struck, how much harder and how hard at least,
    /// and how loud;
    /// whether fingers slide on it, and how hard one comes down on it (0: as the stroke before) and
    /// how much louder yet.
    pub palm: f32,
    pub part: f32,
    pub place: Option<f32>,
    pub harder: f32,
    pub hard: f32,
    pub force: f32,
    pub fingered: bool,
    pub finger: f32,
    pub louder: f32,
}

/// The controls over a block, a value per frame.
pub struct Controls<'a> {
    pub hz: &'a [f32],
    pub position: &'a [f32],
    pub hardness: &'a [f32],
    pub damping: &'a [f32],
    pub mute: &'a [f32],
    pub gap: &'a [f32],
    pub tremolo: &'a [f32],
    pub width: &'a [f32],
    pub gain: &'a [f32],
    pub input: Option<&'a [f32]>,
}

/// The instrument and the hand that plays it.
pub struct Core {
    pub rate: f32,
    pub rng: Rng,
    /// The noises have a chance of their own: how a block is cut up is not to be heard.
    pub grain: Rng,
    pub chunks: Box<[Chunk; CHUNKS]>,
    pub strings: Box<Strings>,
    pub edge: Edge,
    pub release: Release,
    pub hammer: Hammer,
    pub click: Scrape,
    /// The pitch the strings were made for, and what they are tuned to: the bend, the
    /// damping, the damper, the palm.
    pub made_hz: f32,
    /// The string's pitch to the note's: another for an overtone.
    pub part: f32,
    /// A finger comes down on the string, or leaves it, as soon as the pitch jumps; and where
    /// fingers slid from, in semitones, and the last fret they passed.
    pub lands: bool,
    pub slid: (f32, f32),
    /// Seconds since the string was struck, or a finger came down on it.
    pub since: f32,
    pub tuned: (f32, [f32; 3]),
    pub damper: f32,
    /// How firmly a finger holds the string before the next stroke.
    pub held: f32,
    pub grips: f32,
    pub velocity: f32,
    pub loud: f32,
    /// How far the string is stretched, 1 for a loud note.
    pub stretched: f32,
    /// A stroke that waits: its velocity, the frames, and whether the strings are to be
    /// others.
    pub waiting: Option<(f32, usize, bool)>,
    /// The part of the way to the next stroke of a tremolo that is left (the hand may speed up
    /// on it), and which way the hand goes.
    pub next: f32,
    pub up: bool,
    pub wind: Wind,
    pub slow: f32,
    pub until: usize,
}

/// The wind: how strong it is and which partials it reaches, wandering.
pub struct Wind {
    pub blows: f32,
    pub gust: f32,
    pub reach: f32,
    /// How many octaves each partial is above the first.
    octaves: [f32; PARTIALS],
}

impl Default for Wind {
    fn default() -> Wind {
        Wind {
            blows: 0.0,
            gust: 0.0,
            reach: 0.0,
            octaves: std::array::from_fn(|n| ((n + 1) as f32).log2()),
        }
    }
}

impl Core {
    pub fn new(ctx: &Context) -> Core {
        Core {
            rate: ctx.sample_rate,
            rng: Rng::new(ctx.seed),
            grain: Rng::new(ctx.seed ^ 0x6772_6169),
            chunks: Box::new([Chunk::EMPTY; CHUNKS]),
            strings: Box::new(Strings::new()),
            edge: Edge::default(),
            release: Release::default(),
            hammer: Hammer::new(ctx.sample_rate),
            click: Scrape::default(),
            made_hz: 0.0,
            part: 1.0,
            lands: false,
            slid: (0.0, 0.0),
            since: 0.0,
            tuned: (0.0, [0.0; 3]),
            damper: 0.0,
            held: 0.0,
            grips: 0.0,
            velocity: 0.0,
            loud: 0.0,
            stretched: 0.0,
            waiting: None,
            next: 0.0,
            up: false,
            wind: Wind::default(),
            slow: 0.0,
            until: 0,
        }
    }

    pub fn reset(&mut self) {
        self.hush();
        self.waiting = None;
        self.next = 0.0;
        self.until = 0;
    }

    /// Silence, at once.
    fn hush(&mut self) {
        self.chunks.iter_mut().for_each(Chunk::silence);
        self.release.stop();
        self.hammer.stop();
        self.click.stop();
        self.damper = 0.0;
        self.held = 0.0;
        self.stretched = 0.0;
        self.slow = 0.0;
        self.wind.blows = 0.0;
        self.made_hz = 0.0;
    }

    pub fn rings(&self) -> bool {
        self.wind.blows > 1e-3 || self.chunks.iter().any(|c| c.live)
    }

    fn make(&self, hz: f32, set: &Settings) -> Make {
        Make {
            hz: hz.max(LOWEST).min(0.4 * self.rate),
            decay: set.decay,
            decay_key: set.decay_key,
            damping: 0.0,
            stiffness: set.stiffness,
            strings: set.strings,
            spread: set.spread,
            octave_below: set.octave_below,
            harmonic: set.harmonic,
            release: set.release,
            body: set.body,
            size: set.size,
            amount: set.amount,
            load: set.load,
            knock: set.knock,
            edge_at: set.buzz_at,
            edge: set.buzz > 0.0,
            variation: set.variation,
            prompt: set.prompt,
            low_cut: set.low_cut,
            wound: set.wound,
            quick: set.quick,
            rate: self.rate,
        }
    }

    pub fn key_down(&mut self, at: usize, velocity: f32, set: &Settings, controls: &Controls<'_>) {
        self.next = 0.0;
        self.up = false;
        self.velocity = velocity;
        self.lands = false;
        if !self.rings() {
            self.stroke(at, velocity, set, controls);
            return;
        }
        let moved = (controls.hz[at] * set.part / self.made_hz.max(1.0) - 1.0).abs() > 0.003;
        let other = moved || !self.strings.like(&self.make(self.made_hz, set));
        if other {
            // These strings are to be another key's: they are stopped first.
            self.waiting = Some((velocity, (HUSH * self.rate) as usize, true));
            self.grip(7.0 / HUSH / 45.0, HUSH);
        } else {
            self.catch(velocity, set);
        }
    }

    /// The hand is on the string again: a finger or a plectrum stops it for a moment, a hammer
    /// just falls.
    fn catch(&mut self, velocity: f32, set: &Settings) {
        let frames = if set.exciter == HAMMER || set.exciter == WIND {
            0
        } else {
            self.grip(6.0, CATCH);
            (CATCH * self.rate) as usize
        };
        self.waiting = Some((velocity, frames, false));
    }

    /// A finger comes down for `seconds`, on average as firm as a palm times `firm`.
    fn grip(&mut self, firm: f32, seconds: f32) {
        let looks = (seconds * self.rate / QUICK as f32).max(1.0).ceil();
        self.grips = 2.0 * firm / (looks + 1.0);
        self.held = 0.0;
        self.until = 0;
    }

    fn stroke(&mut self, at: usize, velocity: f32, set: &Settings, controls: &Controls<'_>) {
        self.part = set.part;
        let make = self.make(controls.hz[at] * set.part, set);
        self.slid = (12.0 * (make.hz / self.made_hz.max(1.0)).log2(), 0.0);
        self.since = 0.0;
        if !self.rings() || self.made_hz == 0.0 {
            self.slid.0 = 0.0;
            let damping = controls.damping[at];
            let make = Make { damping, ..make };
            self.strings
                .string_up(&mut self.chunks, &make, &mut self.rng);
            self.made_hz = make.hz;
            self.tuned = (0.0, [-1.0; 3]);
            self.stretched = 0.0;
        }
        self.damper = 0.0;
        self.held = 0.0;
        let v = velocity.max(0.01);
        let vary = set.variation;
        self.loud = v.powf(2.0 * set.vel_level) * exp2(0.12 * vary * self.rng.bipolar());
        self.loud *= set.force;
        if set.exciter == WIND {
            self.wind.blows = self.wind.blows.max(2e-3);
            self.until = 0;
            return;
        }
        let harder = 3.0 * set.vel_hardness * (v / 0.7).log2();
        let hardness = controls.hardness[at] + 0.1 * harder + 0.08 * vary * self.rng.bipolar();
        // The hand goes back lighter and with the edge of the plectrum.
        let hardness = hardness + if self.up { 0.05 } else { 0.0 } + set.harder;
        let position = set.place.unwrap_or(controls.position[at]);
        let hammer = set.exciter == HAMMER;
        let stroke = Stroke {
            hammer,
            position: (position * (1.0 + 0.1 * vary * self.rng.bipolar())).min(0.5),
            hardness: hardness
                .max(set.hard.min(hardness + FRET.1))
                .max(0.0)
                .min(1.0),
            angle: (set.angle + 0.1 * vary * self.rng.bipolar())
                .max(0.0)
                .min(1.0),
            // A plectrum is through a course in less than half a millisecond. (With more, the
            // two strings are heard to cancel the lowest partials of some keys.)
            apart: if hammer {
                0.0
            } else {
                0.000_35 * exp2(-0.3 * harder) * (1.0 + 0.4 * self.rng.bipolar())
            },
        };
        let hz = self.made_hz;
        self.release = Release::of(hz, stroke.hardness, harder, self.rate);
        if stroke.hammer {
            self.hammer.finger = set.hard > 0.0;
            self.hammer
                .swing(hz, stroke.position, stroke.hardness, harder);
        }
        let make = self.make(hz, set);
        self.strings.stroke(
            &mut self.chunks,
            &make,
            &stroke,
            &self.release,
            &self.hammer,
            strings::damping(controls.damping[at]).0,
        );
        if stroke.hammer {
            self.hammer.start(self.loud);
        } else {
            // A thick wound string under the skin of a finger goes by fits and starts.
            let wound = (180.0 / hz).min(1.0) * (1.0 - 0.5 * stroke.hardness);
            self.release
                .start(self.loud, set.noise * wound, stroke.apart, self.up);
        }
        let click = 0.35 * set.noise * self.loud * self.strings.level;
        let seconds = 0.007 - 0.004 * stroke.hardness;
        let hz = 1_400.0 * exp2(2.4 * stroke.hardness + 0.5 * harder);
        self.click.start(self.rate, click, seconds, hz);
        self.chunks.iter_mut().for_each(Chunk::wake);
        self.until = 0;
    }

    pub fn key_up(&mut self, set: &Settings) {
        self.next = 0.0;
        if set.release_noise > 0.0 && self.rings() && set.exciter != WIND {
            let level = 0.12 * set.release_noise * self.loud.sqrt() * self.strings.level;
            self.click.start(self.rate, level, 0.005, 3_500.0);
        }
    }

    /// Renders the frames `from..to`, in which the gate does nothing.
    pub fn run(
        &mut self,
        from: usize,
        to: usize,
        on: bool,
        set: &Settings,
        controls: &Controls<'_>,
        outs: &mut [&mut [f32]; 2],
    ) {
        let mut at = from;
        while at < to {
            if let Some((velocity, 0, other)) = self.waiting {
                self.waiting = None;
                if other {
                    self.hush();
                }
                self.stroke(at, velocity, set, controls);
            }
            if self.until == 0 {
                self.look(at, on, set, controls);
                self.until = if self.waiting.is_some() { QUICK } else { GRID };
            }
            let mut n = self.until.min(to - at);
            if let Some((_, frames, _)) = &mut self.waiting {
                n = n.min(*frames).max(1);
                *frames = frames.saturating_sub(n);
            }
            self.sound(at, n, set, controls, outs);
            self.until -= n;
            at += n;
        }
    }

    fn driving(&self) -> bool {
        self.release.lasts() || self.hammer.lasts() || self.click.lasts()
    }

    /// Follows the pitch and the hands, and lets go of what has died away.
    fn look(&mut self, at: usize, on: bool, set: &Settings, controls: &Controls<'_>) {
        let listens = controls.input.is_some();
        if set.exciter != WIND {
            self.wind.blows = 0.0;
        }
        if listens && self.made_hz == 0.0 {
            // A sound wakes strings that nobody has struck.
            self.part = set.part;
            let make = self.make(controls.hz[at] * set.part, set);
            self.strings
                .string_up(&mut self.chunks, &make, &mut self.rng);
            self.made_hz = make.hz;
            self.tuned = (0.0, [-1.0; 3]);
        }
        let driving = self.driving();
        let mut stretched = 0.0;
        let mut grazes = 0;
        for (c, chunk) in self.chunks.iter_mut().enumerate() {
            if listens {
                chunk.live = true;
            }
            if chunk.live {
                let was = *chunk;
                stretched += chunk.settle();
                if !chunk.live && (driving || listens || c < grazes) {
                    *chunk = was;
                }
            }
            if c == 0 && chunk.live && self.edge.hard > 0.0 {
                // What the edge pushes goes into all the partials it reaches: none may sleep.
                grazes = self.strings.touched;
            }
        }
        if !stretched.is_finite() {
            self.hush();
        }
        if stretched > MOST_STRETCHED {
            // No string gives further, whoever pulls at it.
            let by = (MOST_STRETCHED / stretched).sqrt();
            self.chunks[..BODY].iter_mut().for_each(|c| c.scale(by));
        }
        self.stretched = stretched.min(MOST_STRETCHED);
        if !self.rings() {
            self.made_hz = 0.0;
            return;
        }
        let tick = GRID as f32 / self.rate;
        if self.waiting.is_none() {
            let way = if on { -4.0 } else { 1.0 };
            self.damper = (self.damper + way * tick / LANDING).max(0.0).min(1.0);
            self.held = 0.0;
        } else {
            self.held += self.grips;
        }
        // The hand that goes on and on.
        let rate = controls.tremolo[at];
        if on && rate > 0.3 && set.exciter != WIND && self.waiting.is_none() {
            if self.next <= 0.0 {
                self.next = 1.0;
            }
            self.next -= tick * rate;
            if self.next <= 0.0 {
                self.next += 1.0 + 0.12 * set.variation * self.rng.bipolar();
                self.up = !self.up;
                let less = if self.up { 0.8 } else { 0.9 };
                let uneven = 1.0 + 0.2 * set.variation * self.rng.bipolar();
                self.catch((self.velocity * less * uneven).max(0.01).min(1.0), set);
            }
        } else if self.waiting.is_none() {
            self.next = 0.0;
        }
        if set.exciter == WIND {
            self.blow(on, set, controls.hardness[at], tick);
        } else if controls.input.is_some() {
            for (c, chunk) in self.chunks[..BODY].iter_mut().enumerate() {
                let n = if c < FIRST { c } else { (c - FIRST) % TOUCHED };
                chunk.take_in(8.0 / (1.0 + n as f32) / self.rate);
            }
        }
        // The edge, for as long as the string swings wide enough to feel it.
        let gap = controls.gap[at];
        self.edge.hard = if self.stretched > 1e-6 || driving {
            set.buzz
        } else {
            0.0
        };
        if self.edge.hard > 0.0 && self.chunks[0].live {
            for chunk in &mut self.chunks[..self.strings.touched] {
                if !chunk.live {
                    chunk.live = true;
                    self.tuned.0 = 0.0;
                }
            }
        }
        self.edge.gives = 0.97;
        self.edge.gap = 0.5 * self.strings.level * gap;
        let bend = (controls.hz[at] * self.part).max(LOWEST) / self.made_hz.max(LOWEST);
        self.since += tick;
        if set.fingered && self.waiting.is_none() {
            self.finger(12.0 * bend.max(0.01).log2(), at, set, controls);
        }
        let bend = bend.max(0.01).min(100.0) * (1.0 + 0.09 * set.tension * self.stretched.min(0.6));
        let palm = controls.mute[at].max(set.palm);
        let hold = [
            strings::damping(controls.damping[at]).0,
            self.damper,
            palm * palm + self.held,
        ];
        let moved = (bend / self.tuned.0.max(1e-3) - 1.0).abs() > 8e-6 || self.tuned.1 != hold;
        if moved {
            if set.buzz > 0.0 && self.tuned.0 > 0.0 {
                // Who pulls a string up puts work into it, which its edge would turn into a
                // wider swing: it swings less far instead.
                let by = (self.tuned.0 / bend).min(1.0).sqrt();
                self.chunks[..BODY].iter_mut().for_each(|c| c.scale(by));
            }
            self.tuned = (bend, hold);
            let per_frame = 1.0 / self.rate;
            for (c, chunk) in self.chunks.iter_mut().enumerate().filter(|(_, c)| c.live) {
                if c < BODY {
                    chunk.tune(bend, hold, per_frame);
                } else {
                    chunk.tune(1.0, [0.0; 3], per_frame);
                }
            }
        }
    }

    /// What the fingers on the neck are heard to do: one that comes down on the ringing string sets
    /// it off a little, and so does one that leaves it; one that slides rubs on the winding.
    /// `to`: where the pitch is, in semitones from what the strings were made for.
    fn finger(&mut self, to: f32, at: usize, set: &Settings, controls: &Controls<'_>) {
        let way = to - self.slid.0;
        if self.lands && way.abs() > STEP {
            self.lands = false;
            self.slid = (to, 0.0);
            let hz = self.made_hz;
            let up = way > 0.0;
            let loud = if set.finger > 0.0 {
                set.finger.powf(2.0 * set.vel_level)
            } else {
                self.loud
            };
            let stroke = Stroke {
                hammer: up,
                // (What one that leaves lets go of is as far from the nut as it was.)
                position: if up {
                    0.06
                } else {
                    (1.0 - exp2(way / 12.0)).max(0.05).min(0.5)
                },
                // (Its flesh is no harder than what plucks the string.)
                hardness: controls.hardness[at].min(LETS),
                angle: set.angle,
                apart: 0.0,
            };
            self.release = Release::of(hz, stroke.hardness, 0.0, self.rate);
            if up {
                self.hammer.press((1.0 / hz).min(FINGERTIP));
            }
            let make = self.make(hz, set);
            self.strings.stroke(
                &mut self.chunks,
                &make,
                &stroke,
                &self.release,
                &self.hammer,
                strings::damping(controls.damping[at]).0,
            );
            let loud = loud * set.louder / self.strings.evens.max(0.05);
            let loud = loud * adds(std::mem::take(&mut self.since));
            if up {
                self.hammer.start(LANDS * loud);
            } else {
                self.release.start(LEAVES * loud, 0.0, 0.0, false);
            }
            self.chunks.iter_mut().for_each(Chunk::wake);
            self.tuned.0 = 0.0;
            return;
        }
        if (way - self.slid.1).abs() < 0.8 {
            return;
        }
        self.slid.1 = way.round();
        if way.abs() > BEND && set.noise > 0.0 {
            let wound = (180.0 / self.made_hz.max(1.0)).min(1.0).powi(2);
            let swings = (2.0 * self.stretched).min(1.0).sqrt();
            let level = 0.16 * set.noise * wound * swings * self.strings.level;
            self.click.start(self.rate, level, 0.016, 2_400.0);
        }
    }

    /// Wind sheds whirls behind a string as often as it is fast, and they rock the partial
    /// that is near that pitch. A stronger gust reaches a higher one (Strouhal; Lord Rayleigh,
    /// "Aeolian tones", 1915).
    fn blow(&mut self, on: bool, set: &Settings, speed: f32, tick: f32) {
        let wind = &mut self.wind;
        let goal = if on { 1.0 } else { 0.0 };
        wind.blows += (goal - wind.blows) * kit::time_coef(if on { 0.7 } else { 0.4 }, 1.0 / tick);
        let step = tick.sqrt() * (0.3 + 1.4 * set.variation);
        wind.gust += -0.6 * tick * wind.gust + 0.5 * step * self.rng.bipolar();
        wind.reach += -0.35 * tick * wind.reach + 0.6 * step * self.rng.bipolar();
        let swell = exp2(wind.gust.max(-2.0).min(1.2)) * wind.blows * self.loud;
        // (Counted in octaves above the string's own pitch: high strings are played on their
        // lowest partials, low ones on higher ones.)
        let low = 0.6 * (self.made_hz.max(LOWEST) / 300.0).log2();
        let reach = 4.4 * speed - low + 0.8 * wind.reach.max(-1.5).min(1.5);
        let reach = reach.max(0.0);
        let rough = 0.8 * set.noise;
        for (c, chunk) in self.chunks[..BODY].iter_mut().enumerate() {
            let first = WIDE * if c < FIRST { c } else { (c - FIRST) % SECOND };
            let goal = std::array::from_fn(|i| {
                let off = (wind.octaves[first + i] - reach) / 0.45;
                // (Far from there it is still.)
                if chunk.high[i] > 0.0 && off * off < 16.0 {
                    0.32 * exp2(-1.5 * off * off) * swell
                } else {
                    0.0
                }
            });
            if chunk.waft(&goal, tick, rough, &mut self.rng) {
                // (It slept while the others were tuned.)
                self.tuned.0 = 0.0;
            }
        }
    }

    /// Renders `n` frames, over which nothing changes but the push.
    fn sound(
        &mut self,
        at: usize,
        n: usize,
        set: &Settings,
        controls: &Controls<'_>,
        outs: &mut [&mut [f32]; 2],
    ) {
        let [left, right] = outs;
        let (left, right) = (&mut left[at..at + n], &mut right[at..at + n]);
        if !self.rings() {
            left.fill(0.0);
            right.fill(0.0);
            return;
        }
        let zero = Lanes::splat(0.0);
        let (mut string, mut body) = ([zero; GRID], [zero; GRID]);
        let (mut one, mut two, mut shake) = ([0.0; GRID], [0.0; GRID], [0.0; GRID]);
        let driving = self.driving();
        if driving {
            let mut hands = [&mut one[..n], &mut two[..n]];
            self.release.fill(&mut hands, &mut self.rng);
            self.hammer.fill(&mut hands);
            self.click.fill(&mut shake[..n], &mut self.grain);
        }
        let drives = Drives {
            hands: [&one[..n], &two[..n]],
            shake: &shake[..n],
        };
        let drives = driving.then_some(&drives);
        let mut air = [0.0f32; GRID];
        let mut blown = false;
        if let Some(input) = controls.input {
            blown = true;
            // The louder the strings are, the less they take: a sound at their own pitch would
            // pile up without end.
            let share = exp2(-8.0 * self.stretched.min(8.0));
            for (a, x) in air.iter_mut().zip(&input[at..at + n]) {
                *a += share * x;
            }
        }
        let air = blown.then_some(&air[..n]);
        let touched = if self.edge.hard > 0.0 && self.chunks[0].live {
            self.strings.touched
        } else {
            0
        };
        if touched > 0 {
            let chunks = &mut self.chunks[..touched];
            self.edge.run(chunks, drives, air, &mut string[..n]);
        }
        for (c, chunk) in self.chunks.iter_mut().enumerate().skip(touched) {
            if !chunk.live {
                continue;
            }
            if c < BODY {
                chunk.run(drives, air, &mut string[..n]);
            } else {
                chunk.run(drives, None, &mut body[..n]);
            }
        }
        // Where the lanes stand: the partials close together, the body's modes all round.
        let width = controls.width[at];
        let stand = |spread: f32| -> [Lanes; 2] {
            [-1.0f32, 1.0].map(|side| {
                Lanes::from_array(
                    [-0.8, 0.7, -0.6, 0.9].map(|x: f32| 1.0 + side * spread * width * x),
                )
            })
        };
        let (near, wide) = (stand(if set.strings > 1 { 0.6 } else { 0.35 }), stand(1.0));
        let gain = &controls.gain[at..at + n];
        for i in 0..n {
            let direct = 0.25 * shake[i];
            let side = |s: usize| {
                let sum = (string[i] * near[s] + body[i] * wide[s]).to_array();
                (sum[0] + sum[2]) + (sum[1] + sum[3]) + direct
            };
            left[i] = side(0) * gain[i];
            right[i] = side(1) * gain[i];
        }
    }
}
