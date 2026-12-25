//! Who sings, and what each does from one look to the next.

use super::super::kit::{exp2, one_pole, sin_cycle, time_coef, Rng};
use super::kernel::{All, Course};
use super::throat::{resonance, Line, Voice, Vowel, BEND, BRIGHT, FORMANTS, LOW};
use super::{Now, Settings, LEVEL, MAX, TICK};

/// What is drawn by lot, and what wanders while a note lasts. The lots go from -1 to 1
/// unless it says otherwise.
pub struct People {
    /// From the lowest voice to the highest, from the flattest to the sharpest, from left
    /// to right: evenly spread, in an order of its own each.
    kind: All,
    tuning: All,
    place: All,
    /// The size of the throat, and what its lowest two formants are off that.
    size: All,
    mouth: [All; 2],
    /// How bright the voice is.
    metal: All,
    /// The vibrato's rate and depth beside the others', and where it is in its cycle.
    rate: All,
    depth: All,
    shake: All,
    /// How far below the note each begins and how fast that goes, 0 to 1.
    scoop: All,
    slow: All,
    /// How late each is, 0 to 1.
    late: All,
    /// Slow and quick wandering of the pitch, the level's, the mouth's: around 1 RMS.
    drift: All,
    jitter: All,
    swell: All,
    chew: All,
    /// How loud each sings, 0 to 1, with half a step ahead of it.
    level: All,
    lead: All,
    /// What makes a throat as loud as any other.
    even: All,
    /// The lowest partials of each as loud as that makes them, see [`Voice::weigh`].
    lines: [[Line; LOW]; MAX],
    /// Whose turn it is to have that worked out.
    turn: usize,
    /// Seconds since the note began, and since it was let go (0: it was not).
    age: f32,
    gone: f32,
}

/// The gain of what lies above the formants.
const AIR: f32 = 2.0;

/// How much louder a syllable begins.
const PUSH: f32 = 1.0;

/// Where the level of one who breathes out is heading: a little below nothing, so that it
/// gets there.
const END: f32 = -3e-4;

/// How much of a group's coming and going is taken away, 0 to 1.
const TOGETHER: f32 = 0.7;

/// `count` places evenly from -1 to 1 in no order.
fn spread(count: usize, rng: &mut Rng) -> All {
    let mut places = [0.0; MAX];
    for (i, place) in places[..count].iter_mut().enumerate() {
        *place = (2 * i + 1) as f32 / count as f32 - 1.0;
    }
    for i in (1..count).rev() {
        places.swap(i, rng.next_u32() as usize % (i + 1));
    }
    places
}

/// The higher of the two, with the corner rounded.
fn above(x: f32, least: f32) -> f32 {
    let way = least - x;
    x + 0.5 * (way + (way * way + 0.01).sqrt())
}

/// 0 to 1 without a corner.
fn smooth(x: f32) -> f32 {
    let x = x.max(0.0).min(1.0);
    x * x * (3.0 - 2.0 * x)
}

impl People {
    pub fn new(rng: &mut Rng) -> People {
        let mut lots = || std::array::from_fn(|_| rng.bipolar());
        People {
            kind: [0.0; MAX],
            tuning: [0.0; MAX],
            place: [0.0; MAX],
            size: lots(),
            mouth: [lots(), lots()],
            metal: lots(),
            rate: lots(),
            depth: lots(),
            shake: lots(),
            scoop: [0.0; MAX],
            slow: [0.0; MAX],
            late: [0.0; MAX],
            drift: [0.0; MAX],
            jitter: [0.0; MAX],
            swell: [0.0; MAX],
            chew: [0.0; MAX],
            level: [0.0; MAX],
            lead: [0.0; MAX],
            even: [1.0; MAX],
            lines: [[Line::default(); LOW]; MAX],
            turn: 0,
            age: 0.0,
            gone: 0.0,
        }
    }

    /// They come together for a note after a silence.
    pub fn gather(&mut self, count: usize, rng: &mut Rng) {
        self.kind = spread(count, rng);
        self.place = spread(count, rng);
        self.metal = spread(count, rng);
        self.shake = std::array::from_fn(|_| rng.unit());
        self.level = [0.0; MAX];
        self.lead = [0.0; MAX];
        for wander in [
            &mut self.drift,
            &mut self.jitter,
            &mut self.swell,
            &mut self.chew,
        ] {
            *wander = std::array::from_fn(|_| rng.bipolar());
        }
    }

    /// Where in the cycle each begins. By plain chance a partial would now be missing from
    /// the first tenth of a second and now stand out; with phases that grow with the square
    /// of the number, every partial adds up to about its share.
    pub fn phases(&self, count: usize, rng: &mut Rng) -> All {
        if count == 1 {
            return [0.0; MAX];
        }
        let from = rng.unit();
        std::array::from_fn(|i| {
            let x = from + (i * i) as f32 / (2 * count) as f32 + 0.06 * rng.bipolar();
            x - x.floor()
        })
    }

    /// The note begins.
    pub fn start(&mut self, count: usize, rng: &mut Rng) {
        self.tuning = spread(count, rng);
        for tuning in &mut self.tuning[..count] {
            *tuning += 0.4 / count as f32 * rng.bipolar();
        }
        // The first to begin is there with the key.
        self.late = spread(count, rng).map(|x| 0.5 + 0.5 * x);
        self.scoop = std::array::from_fn(|_| rng.unit());
        self.slow = std::array::from_fn(|_| rng.unit());
        self.age = 0.0;
        self.gone = 0.0;
    }

    /// The key is let go.
    pub fn stop(&mut self) {
        self.gone = self.gone.max(1e-6);
    }

    /// The key is up and they are not silent yet.
    pub fn are_leaving(&self) -> bool {
        self.gone > 0.0
    }

    /// The next tick: writes where the sound is to be at its end; false once all are silent.
    pub fn look(
        &mut self,
        set: &Settings,
        now: &Now,
        seconds: f32,
        first: bool,
        rng: &mut Rng,
        phase: &All,
        to: &mut Course,
    ) -> bool {
        let tick = TICK as f32 * seconds;
        let count = set.singers;
        let vowel = Vowel::at(now.vowel);
        // One alone is not off anybody else.
        let odd = if count == 1 { 0.0 } else { 1.0 };
        // The one in front stands in the middle, in tune; the others step back.
        let back = 1.0 - set.lead;
        let part = 1.0 / (1.0 + (count - 1) as f32 * back * back).sqrt();

        let rise = time_coef(set.attack / 3.9, 1.0 / tick);
        let fall = time_coef(set.release / 9.2, 1.0 / tick);
        let toss = |seconds: f32| {
            let keep = (1.0 - tick / seconds).max(0.0);
            // (An even lot from -1 to 1 has a third of the power of 1.)
            (keep, (3.0 * (1.0 - keep * keep)).sqrt())
        };
        let [slow, quick, swell, chew] = [0.5, 0.03, 0.3, 0.7].map(toss);

        let pitch = now.hz.max(20.0).log2();
        let middle_c = 8.031_36;
        let men = set.voice + set.follow * (pitch - middle_c);
        // A throat that follows the note is a machine's: the same sound on every key.
        // (From the lowest key of a piano to the highest.)
        let follows = set.track * (pitch.max(4.78).min(12.1) - middle_c);
        let scale = exp2(follows);
        let settle = exp2(-tick * 14.0);
        let hiss = (1.0 / (48_000.0 * seconds)).sqrt() / 2_147_483_648.0;
        let mut loudest = 0.0f32;

        for i in 0..count {
            let (loud, aside) = if i == 0 { (1.0, back) } else { (back, 1.0) };
            let late = aside * self.late[i] * set.stagger;
            let on = self.gone == 0.0 && self.age >= late;
            let off = self.gone > 0.5 * late;
            if on || off {
                let (goal, way) = if on { (1.0, rise) } else { (END, fall) };
                self.lead[i] += way * (goal - self.lead[i]);
                self.level[i] += way * (self.lead[i] - self.level[i]);
                self.level[i] = self.level[i].max(0.0);
            }
            // The tongue leaves the palate: a breath, the second formant on its way down to
            // where the vowel has it, and a little push.
            let tongue = set.onset * exp2(-18.0 * (self.age - late).max(0.0));
            let level = self.level[i];
            loudest = loudest.max(level).max(self.lead[i]);

            let mut wander = |x: &mut f32, (keep, push): (f32, f32)| {
                *x = *x * keep + push * rng.bipolar();
                set.human * *x
            };
            let drift = wander(&mut self.drift[i], slow);
            let jitter = wander(&mut self.jitter[i], quick);
            let swell = wander(&mut self.swell[i], swell);
            let chew = wander(&mut self.chew[i], chew);

            // The pitch, in semitones off the note's.
            let rate = set.vibrato_rate * (1.0 + 0.1 * odd * self.rate[i] + 0.05 * drift);
            self.shake[i] += tick * rate;
            if self.shake[i] >= 1.0 {
                self.shake[i] -= 1.0;
            }
            // One comes to it sooner, one later.
            let since = self.age - set.vibrato_delay * (1.0 + 0.6 * odd * self.mouth[0][i]);
            let depth = now.vibrato * smooth(1.6 * since) * (1.0 + 0.5 * odd * self.depth[i]);
            self.scoop[i] *= exp2(-tick * 14.0 * self.slow[i]) * settle;
            let own = 0.01 * odd * aside * set.detune * self.tuning[i];
            let cents = depth * sin_cycle(self.shake[i]) + 6.0 * drift + 3.5 * jitter;
            let off = own + 0.01 * cents - set.scoop * self.scoop[i];
            let octaves = (set.tune + off) * (1.0 / 12.0);
            let hz = now.hz * exp2(octaves);
            to.step[i] = (hz * seconds).max(1e-6).min(0.4);
            // A note above what the sample rate carries is none.
            let carried = (20.0 * (0.46 - hz * seconds)).max(0.0).min(1.0);

            // The cords.
            let kind = (men + 0.45 * odd * set.variation * self.kind[i])
                .max(0.0)
                .min(1.0);
            // Some have more metal in the voice than others: they are the ones a listener can
            // tell from the crowd.
            let metal = 1.0 + 0.6 * odd * set.variation * self.metal[i];
            let effort = (now.effort * metal - 0.35 * (1.0 - level))
                .max(0.0)
                .min(1.0);
            let open = 0.80 - 0.34 * effort + 0.05 * kind;
            let tilt = 450.0 * exp2(6.4 * effort) * vowel.lips * scale;
            to.open[i] = 1.0 / open;
            to.tilt[i] = one_pole(tilt, 1.0 / seconds).max(1e-5);
            // (A voice that shines hisses no more than another.)
            let breath = (1.5 * now.breath * now.breath * (1.5 - effort) + 0.8 * tongue * tongue)
                / now.shine.max(1.0);
            to.breath[i] = breath * hiss;

            // The throat.
            let size = follows + set.shift / 12.0 + 0.07 * set.variation * self.size[i];
            let pull = vowel.pull * smooth((hz - 400.0) * (1.0 / 300.0));
            let mut formants = [0.0; FORMANTS];
            let mut widths = [0.0; FORMANTS];
            // As far up as a throat goes along, a little above a piano's highest key.
            let note = (pitch + octaves).min(12.3);
            let mut below = note + 0.02 - 0.35;
            for k in 0..FORMANTS {
                let mut at = vowel.octaves(k, kind) + size;
                if k < 2 {
                    at += 0.06 * set.variation * self.mouth[k][i];
                    at += [0.03, -0.02][k] * chew;
                }
                if k == 0 {
                    // Who sings louder opens the mouth.
                    at += 0.15 * (effort - 0.5);
                }
                if k == 1 {
                    at += pull * (note + 1.0 - at).max(0.0);
                }
                // The lowest never falls below the note: a singer opens the mouth until it
                // is on it. Nor do two of them meet.
                at = above(at, below + 0.35);
                below = at;
                // One that would lie above what the sample rate can carry stays below that and
                // gets so wide that it is none.
                let wanted = exp2(at);
                let hz_k = wanted.min(0.42 / seconds);
                let own = scale * vowel.width[k] * (1.3 - 0.5 * effort);
                let wide = (own * own + 0.0144 * hz.min(5_000.0).powi(2)).sqrt() / set.resonance;
                let wide = (wide + 4.0 * (wanted - hz_k)).min(0.5 / seconds);
                formants[k] = hz_k;
                widths[k] = wide;
                let from = match k {
                    // (Nor does this one ever fall below the note.)
                    0 => (0.5 * hz_k.min(400.0) + 0.5 * hz_k).max(hz_k.min(1.05 * hz)),
                    1 => hz_k.max(1_900.0),
                    _ => hz_k,
                };
                let ring = resonance(hz_k + tongue * (from - hz_k), widths[k], seconds);
                to.ring[k][0][i] = ring[0];
                to.ring[k][1][i] = ring[1];
            }

            // What a throat passes above the lowest two formants falls with them
            // (and rises with them, up to a point: high notes are not all breath)...
            let sunk = (formants[0] * formants[1] / (750_000.0 * scale * scale)).min(4.0);
            let dark = (1.0 - sunk).max(0.0);
            // ... and who sings an "oo" makes up for some of that, as everybody does who
            // sings louder: the cords close harder. On a round vowel that is heard only
            // well above it.
            let lift = (1.0 + 3.0 * effort * effort) * (1.0 + dark) - 1.0;
            let shine = now.shine * exp2(5.0 * dark * (effort - 0.5));
            let air = AIR * sunk * vowel.lips * shine;
            let shine = (1.0 + lift) * (shine - 1.0);
            let bright = BRIGHT * scale;
            let bend = BEND * scale * sunk.min(1.0).sqrt();
            to.lift[i] = lift;
            to.shine[i] = shine;
            to.bright[i] = one_pole(bright, 1.0 / seconds);
            to.bend[i] = one_pole(bend, 1.0 / seconds);
            to.air[i] = air;
            to.top[i] = one_pole(1.3 * formants[FORMANTS - 1], 1.0 / seconds);

            if first || self.turn == i {
                let voice = Voice {
                    end: 0.5 / seconds,
                    hz: now.hz * exp2(set.tune / 12.0 + own / 12.0),
                    open,
                    tilt,
                    lift,
                    bend,
                    shine,
                    bright,
                    formants,
                    widths,
                };
                // Not all of it: a note whose partial lies on a formant is a little louder.
                let (power, lines) = voice.weigh();
                // The hiss, roughly: next to nothing beside a voice, unless it is all there is.
                let power = power + 0.1 * (breath * (1.0 + air)).powi(2);
                // (A note no throat or sample rate carries stays faint: others need 3 at most.)
                let even = power.max(1e-9).powf(-0.43).min(8.0);
                self.even[i] = even;
                self.lines[i] = lines.map(|Line(a, b)| Line(even * a, even * b));
            }

            let gain =
                LEVEL * part * loud * level * carried * (1.0 + PUSH * tongue) * exp2(0.17 * swell);
            let angle = 0.125 * (1.0 + odd * aside * set.width * self.place[i]);
            to.gain[0][i] = gain * sin_cycle(angle + 0.25);
            to.gain[1][i] = gain * sin_cycle(angle);
        }
        let together = if count == 1 {
            1.0
        } else {
            self.together(count, phase, to)
        };
        for gain in &mut to.gain {
            for (gain, even) in gain[..count].iter_mut().zip(&self.even) {
                *gain *= even * together;
            }
            gain[count..].fill(0.0);
        }

        self.turn = (self.turn + 1) % count;
        self.age += tick;
        if self.gone > 0.0 {
            self.gone += tick;
        }
        self.gone == 0.0 || loudest > 0.0
    }

    /// Singers listen to each other. Where the lowest partials of all of them happen to
    /// meet or to cancel, a few voices on a round vowel would swell and vanish, which no
    /// group does that hears itself: the gain that takes most of that away.
    fn together(&self, count: usize, phase: &All, to: &Course) -> f32 {
        let (mut alone, mut sum) = (0.0f32, [[Line::default(); LOW]; 2]);
        for i in 0..count {
            let at = phase[i] + TICK as f32 * to.step[i];
            let at = at - at.floor();
            let turn = Line(sin_cycle(at + 0.25), sin_cycle(at));
            let mut way = turn;
            for n in 0..LOW {
                let line = self.lines[i][n].times(way);
                for side in 0..2 {
                    let gain = to.gain[side][i];
                    sum[side][n].0 += gain * line.0;
                    sum[side][n].1 += gain * line.1;
                    alone += gain * gain * (line.0 * line.0 + line.1 * line.1);
                }
                way = way.times(turn);
            }
        }
        let all: f32 = sum.iter().flatten().map(|x| x.0 * x.0 + x.1 * x.1).sum();
        if alone < 1e-20 {
            return 1.0;
        }
        (all / alone).max(0.1).min(10.0).powf(-0.5 * TOGETHER)
    }
}
