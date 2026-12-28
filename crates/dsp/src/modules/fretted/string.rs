//! One string with the hands on it: how a note starts, goes on in the next one, and ends.

use super::frets::FRETS;
use super::hand::{Hand, Rasp, Stroke};
use super::line::{Line, Two, LOWEST, SIDE, TICK};
use super::neck::{
    along, at_first, fret, harmonic, heavy, stiff, stretch, Ears, Losses, Settings, Sound,
};
use crate::modules::kit::{exp2, sin_cycle, Rng};
use crate::modules::wood::{ear, Wood};
use crate::touch::adds;

/// So that a gain of 0.5 is about as loud as the other generators.
const LEVEL: f32 = 0.56;
/// Below this power a string is at rest.
const SILENT: f32 = 1e-13;
/// How far a finger bends a string, in octaves: what goes further is a slide.
const BEND: f32 = 2.3 / 12.0;

/// Turns of a guitar's winding a metre, over a string of 0.65 m, for a finger that slides over
/// them. (A bass has fewer, and a longer string: it comes to about the same.)
const WINDING: f32 = 2_600.0;
const LONG: f32 = 0.65;
/// A slide as fast as most, in metres a second.
const SLIDES: f32 = 0.5;
/// The seat of the palm, on an open string.
const PALM: f32 = 0.035;
/// The power of a string that is plucked as hard as it can be.
const FULL: f32 = 0.16;
/// How fast a string dies that the fretting hand lies on, in seconds to -60 dB, where on it, and
/// how firmly.
const DEAD: f32 = 0.24;
const FLAT: (f32, f32) = (0.31, 0.06);
/// The same for the palm of a [`Touch`](crate::Touch): by the bridge it hardly meets the lowest
/// partial, and a bass would hum on under it. It is for the notes below a pitch, in Hz.
const CHUG: (f32, f32) = (2.2, 75.0);
/// How loud a note is, against one that is plucked, that a finger comes down for and that one
/// leaves the string for, where a tab asks for it; and one that is tapped on a string at rest.
const HAMMERED: f32 = 0.5;
const PULLED: f32 = 0.8;
const TAPPED: f32 = 0.55;
/// Where a finger comes down on the string: right behind its end.
const DOWN: f32 = 0.96;
/// How firmly a finger touches the string for a harmonic, and for how many trips along it.
const FINGER: (f32, f32) = (0.4, 5.0);

/// What the moving controls say at one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Now {
    pub hz: f32,
    pub position: f32,
    pub hardness: f32,
    pub action: f32,
    pub mute: f32,
    pub feed: f32,
    pub blend: f32,
    pub tone: f32,
    pub peak: f32,
    pub clatter: f32,
    pub near: f32,
}

impl Now {
    pub fn q(&self) -> f32 {
        0.6 + 5.0 * self.peak * self.peak
    }

    /// How loud and how quick a stroke of `velocity` is, and its slip in seconds.
    fn stroke(&self, set: &Settings, hz: f32, velocity: f32) -> (f32, f32) {
        let v = velocity.max(0.008).min(1.0);
        let loud = v.powf(2.0 * set.velocity);
        // Flesh rolls off the string in two or three thousandths of a second, a plectrum is gone
        // in a tenth of one; harder is quicker, and a thick string slower.
        let slow = 0.0034 * exp2(-5.2 * self.hardness) * exp2(-1.1 * set.vel_hardness * v.log2());
        let slip = slow * (110.0 / hz).max(0.1).powf(0.35);
        (loud, slip.max(5e-5).min(0.45 / hz))
    }
}

/// How fast things follow, per tick.
#[derive(Clone, Copy)]
pub struct Pace {
    pub rate: f32,
    pub pitch: f32,
    pub hand: f32,
}

pub struct Str {
    pub line: Line,
    pub hand: Hand,
    /// The winding on the frets that the string hits.
    rasp: Rasp,
    /// Where it is on the string.
    at: f32,
    pub sounds: bool,
    /// Its pitch to the note's.
    pub ratio: f32,
    /// What makes a note as loud as the next, now and wanted.
    pub level: f32,
    pub level_goal: f32,
    /// The pitch it is at, without what the tension adds, and the partial of it that is the note.
    period: f32,
    harmonic: usize,
    fret: f32,
    /// Where the pitch was when the note began, in octaves, and the last fret passed since.
    from: f32,
    passed: f32,
    /// The pitch at the last look, and how fast it moves, in octaves a second: the finger that
    /// slides.
    was: f32,
    pace: f32,
    /// What the losses and the stiffness delay, and the period that is for.
    filters: (f32, f32),
    /// How much of its way the tension takes off it, how much of that beats with the swing, and
    /// the least power the string had since it was let go.
    tight: f32,
    beats: f32,
    least: f32,
    /// How far the way changes a frame, if that is too fast for one look a tick.
    slide: f32,
    /// How far the hand has let go, now and wanted.
    letting: f32,
    pub letting_goal: f32,
    /// How firmly a finger touches the string for a harmonic, for how many trips, and the ticks
    /// that are left of them.
    finger: f32,
    /// Where it lies, if not on a node.
    lies: Option<f32>,
    trips: f32,
    ticks: f32,
    /// The mean square of the swing over the pickup.
    swing: f32,
    quiet: usize,
    /// Seconds since it was struck, or a finger came down on it.
    since: f32,
}

/// The seconds a finger takes to push the string down on a fret: on a short one it is there
/// before the wave is back.
fn down_in(hz: f32) -> f32 {
    (0.3 / hz).min(0.0012)
}

impl Str {
    pub fn new(rate: f32) -> Str {
        Str {
            line: Line::new(rate),
            hand: Hand::default(),
            rasp: Rasp::default(),
            at: 0.2,
            sounds: false,
            ratio: 1.0,
            level: 1.0,
            level_goal: 1.0,
            period: 100.0,
            harmonic: 1,
            fret: 0.0,
            from: 0.0,
            passed: 0.0,
            was: 0.0,
            pace: 0.0,
            filters: (0.0, 0.0),
            tight: 0.0,
            beats: 1.0,
            least: 0.0,
            slide: 0.0,
            letting: 0.0,
            letting_goal: 0.0,
            finger: 0.0,
            lies: None,
            trips: FINGER.1,
            ticks: 0.0,
            swing: 0.0,
            quiet: 0,
            since: 0.0,
        }
    }

    /// Whether the note is played on a wound string.
    pub fn wound(&self, set: &Settings) -> f32 {
        // (The two highest of six are plain; all four of a bass are wound.)
        let key = 69.0 + 12.0 * (self.from - 440f32.log2());
        (1.0 - 0.12 * (key - set.low - 14.0)).max(0.15).min(1.0)
    }

    /// How wide it swings, against one that is plucked as hard as can be.
    pub fn swings(&self) -> f32 {
        (self.line.power / FULL).min(1.0).sqrt()
    }

    /// Where the right hand is: for a harmonic never further in than its first belly.
    fn place(&self, now: &Now) -> f32 {
        let place = along(now.position, self.fret);
        if self.harmonic > 1 {
            place.min(0.55 / self.harmonic as f32)
        } else {
            place
        }
    }

    /// The string's own pitch for a note.
    fn own(&self, hz: f32, set: &Settings) -> f32 {
        let own = hz * self.ratio / self.harmonic as f32;
        own / stretch(own, self.fret, set.stiffness, self.harmonic)
    }

    pub fn start(
        &mut self,
        now: &Now,
        set: &Settings,
        velocity: f32,
        wood: Option<&Wood>,
        pace: Pace,
        rng: &mut Rng,
    ) {
        let rate = pace.rate;
        self.harmonic = harmonic(now.hz, set.harmonic);
        self.fret = if self.harmonic > 1 {
            0.0
        } else {
            fret(now.hz, set.low)
        };
        self.from = now.hz.log2();
        self.passed = 0.0;
        (self.was, self.pace) = (self.from, 0.0);
        let hz = self.own(now.hz, set).max(LOWEST);
        self.period = rate / hz;
        let (stages, delay) = stiff(hz, self.fret, set.stiffness, rate, None);
        self.lay(set, now.hz);
        self.letting = self.letting_goal;
        let losses = Losses::at(set, hz, now.mute, self.letting);
        (self.quiet, self.slide, self.beats) = (0, 0.0, 1.0);
        self.since = 0.0;

        // No finger lands on quite the same place twice.
        let place = self.place(now) * (1.0 + 0.05 * rng.bipolar());
        let (loud, slip) = now.stroke(set, hz, velocity);
        let (place, slip) = if set.tap {
            (DOWN, down_in(hz))
        } else {
            (place, slip)
        };
        let loud = loud * exp2(0.06 * rng.bipolar());
        let loud = if set.tap {
            // (As a finger that comes down on a string that rings.)
            TAPPED * loud * self.as_plucked(now, set, wood, (hz, 1.0 - DOWN, slip, 1.0))
        } else {
            loud
        };
        let (up, side) = (
            sin_cycle(0.25 * set.angle),
            sin_cycle(0.25 * set.angle + 0.25),
        );
        let pulls = loud * (1.0 - set.strike);
        let slaps = if set.tap { loud } else { loud * set.strike };
        let hold: Two = [pulls * up, pulls * side];
        // Held aside it is as tight as when it is let go.
        self.tight = tighter(set, place * (1.0 - place) * pulls * pulls);
        let way = losses.way(set, hz, rate);
        self.line
            .string_up(self.period, self.tight, stages, delay, way);
        self.filters = (self.line.filters(self.period), self.period);
        self.listen(now, set, true);
        (self.line.hand, self.at) = (self.line.hand_at(place), place);
        self.line.pull(self.line.hand, hold, self.period);
        self.fit(now, set, hz, true);
        self.line.settle_swing();
        self.swing = 0.5 * self.line.swing[0] * self.line.swing[0];
        self.hand.start(
            &Stroke {
                hold,
                blow: [-slaps, 0.2 * slaps],
                period: self.period,
                slip,
                scratch: loud * set.scratch * (0.7 + 2.3 * self.wound(set)),
                turns: 900.0 * exp2(1.6 * now.hardness + 0.5 * velocity),
                soft: false,
            },
            rate,
        );
        self.rasp.start(set, rate);
        // The finger that touches the string leaves it when the other partials are gone.
        // (A finger close to the bridge or the nut has less to hold: it is firmer and stays.)
        let hold = sin_cycle(0.5 / self.harmonic as f32);
        let more = (0.5 / (hold * hold).max(0.1)).max(1.0);
        self.trips = FINGER.1 * more.sqrt();
        self.finger = if self.harmonic > 1 {
            (FINGER.0 * more).min(0.8) * set.touch
        } else if set.dead {
            FLAT.1
        } else {
            0.0
        };
        self.ticks = self.trips * self.period / TICK as f32;
        // (Where it really is, on a string of so many rows.)
        let (is, meant) = (self.line.hand, self.line.place(place));
        let off = (is.b - is.a) as f32 / ((meant.b - meant.a) as f32).max(1.0);
        let off = if set.tap { 1.0 } else { off };
        self.level_goal = self.wanted(now, set, hz, wood, off) * self.missed();
        if set.blow != 0.0 {
            self.level_goal *= exp2(set.blow);
        }
        self.level = self.level_goal;
        self.sounds = true;
    }

    /// The finger on a harmonic lies on a whole row, and on a short string that is a little beside
    /// the node: what this takes of the note by the time it leaves, to be given back.
    fn missed(&self) -> f32 {
        if self.harmonic < 2 {
            return 1.0;
        }
        let node = self.line.touch[1].0;
        let x = (node.b - node.a) as f32 / self.period;
        let beside = sin_cycle(0.5 * self.harmonic as f32 * x);
        let trips = self.trips + 2.5 * TICK as f32 / self.period;
        exp2(2.9 * self.finger * beside * beside * trips).min(3.0)
    }

    /// The gain at which this note is as loud as any other. `off`: how far from its place the
    /// hand is.
    fn wanted(&self, now: &Now, set: &Settings, hz: f32, wood: Option<&Wood>, off: f32) -> f32 {
        // (At a good stroke: that a harder one is louder and brighter is to be heard.)
        let (_, seconds) = now.stroke(set, hz, 0.75);
        let place = (self.place(now) * off).min(0.5);
        self.evens(now, set, hz, wood, (place, seconds, set.strike))
    }

    /// The same for a stroke at a place, that takes so long, and is so much of a blow.
    fn evens(
        &self,
        now: &Now,
        set: &Settings,
        hz: f32,
        wood: Option<&Wood>,
        (place, seconds, strike): (f32, f32, f32),
    ) -> f32 {
        let sound = Sound {
            hz,
            losses: Losses::at(set, hz, 0.0, 0.0),
            place,
            seconds,
            strike,
            upright: 1.0,
        };
        // A finger on a harmonic leaves the partials that have a node under it, and little else.
        let every = self.harmonic as f32;
        let rings = |n: f32| if n % every == 0.0 { 1.0 } else { 0.03 };
        let ears = Ears {
            coils: [
                (along(set.pickup, self.fret), 1.0 - now.blend),
                (along(set.second, self.fret), now.blend),
            ],
            wide: wide(set),
            tone: (now.tone, now.q()),
        };
        let level = match wood {
            Some(wood) => {
                let (of_wood, bare) = (set.body * set.body, (1.0 - set.body) * (1.0 - set.body));
                sound.level(|n, f| {
                    let power = if n < 7.0 {
                        wood.power(f)
                    } else {
                        wood.power_about(f)
                    };
                    let bridge = f / heavy(set.body_size);
                    let power = 1.2 * power * ear(f) / (1.0 + bridge * bridge);
                    rings(n) * (of_wood * power + bare * ears.power(n, f))
                })
            }
            None => sound.level(|n, f| rings(n) * ears.power(n, f)),
        };
        // The coils hear a little of what goes sideways, too.
        let up = sin_cycle(0.25 * set.angle) + SIDE * sin_cycle(0.25 * set.angle + 0.25);
        let up = 0.82 * up * (1.0 - strike) + strike;
        LEVEL / (level * up).max(0.05)
    }

    /// Puts the pickups where the note has them.
    fn listen(&mut self, now: &Now, set: &Settings, fresh: bool) {
        let half = 0.5 * wide(set);
        for (p, x) in [set.pickup, set.second].into_iter().enumerate() {
            let x = along(x, self.fret);
            self.line.put_coil(p, 0, x - half.min(0.8 * x), fresh);
            if half > 0.0 {
                self.line.put_coil(p, 1, x + half, fresh);
            }
        }
        self.line.twin = half > 0.0;
        self.line.blend = [1.0 - now.blend, now.blend];
        // (A swing is counted in rows of the line, and high on the neck the string is shorter.)
        self.line.near = 5.0 * now.near * now.near * exp2(-self.fret / 12.0) / self.period;
    }

    /// Puts the frets, the palm and the finger where the note has them.
    fn fit(&mut self, now: &Now, set: &Settings, hz: f32, fresh: bool) {
        // As far as a string swings that is pulled with all force, at the least height nothing.
        let gap = 0.04 * exp2(6.3 * now.action);
        // From a rubber pad to steel. (Corners in the wave of a very high note are no longer
        // heard as what they are.)
        let hold = 0.5 * (exp2(10.0 * (now.clatter - 1.0)) - exp2(-10.0));
        let hold = hold * (1_500.0 / hz).min(1.0).powi(2);
        let (hold, back) = if set.wood {
            (0.3 * hold, 0.6)
        } else {
            (hold, 0.95)
        };
        let hold = hold * 48_000.0 / self.line.rate;
        let palm = 4.0 * now.mute * now.mute;
        let seat = along(PALM * (1.0 + now.mute), self.fret);
        self.line.touch[0] = (self.line.place(seat), palm / (1.0 + palm));
        // (As far from the bridge as a player has it from the nut: to the partials it is the same,
        // and what the finger's end of a short line takes is out of the way.)
        let node = self.lies.unwrap_or(1.0 / self.harmonic as f32);
        self.line.touch[1] = (self.line.place(node), self.finger);
        let last = 0.28 * exp2(self.fret / 12.0);
        for k in 0..FRETS {
            let x = if set.wood {
                [0.975, 0.93, 0.85, 0.72][k]
            } else {
                // The next frets, one further on, and the last of all.
                [0.944, 0.84, 0.63, last][k]
            };
            let hold = if x > 0.95 && !set.wood { 0.0 } else { hold };
            self.line.put_fret(k, x, gap, hold, back, set.impact, fresh);
        }
    }

    /// A hand lies on the string, or does not.
    fn lay(&mut self, set: &Settings, hz: f32) {
        self.letting_goal = if set.dead {
            set.release / DEAD
        } else if set.palm {
            let low = (CHUG.1 / hz).min(1.0);
            set.release / CHUG.0 * low * low
        } else {
            0.0
        };
        self.lies = set.dead.then_some(FLAT.0);
    }

    /// A finger comes down on the ringing string or leaves it: the next note of a phrase.
    pub fn stop_at(
        &mut self,
        now: &Now,
        set: &Settings,
        velocity: f32,
        wood: Option<&Wood>,
        pace: Pace,
    ) {
        let rate = pace.rate;
        self.harmonic = 1;
        self.fret = fret(now.hz, set.low);
        self.from = now.hz.log2();
        self.passed = 0.0;
        (self.was, self.pace) = (self.from, 0.0);
        self.finger = if set.dead { FLAT.1 } else { 0.0 };
        self.lay(set, now.hz);
        let hz = self.own(now.hz, set).max(LOWEST);
        let was = std::mem::replace(&mut self.period, rate / hz);
        let (stages, delay) = stiff(hz, self.fret, set.stiffness, rate, None);
        self.line.restage(stages, delay);
        let losses = Losses::at(set, hz, now.mute, self.letting);
        self.line.set_losses(losses.way(set, hz, rate), true);
        self.filters = (self.line.filters(self.period), self.period);
        if set.fingered {
            // (As tight as it is, or it would be another row long as soon as the finger pulls.)
            let way = self.period * (1.0 - self.tight.min(0.3)) - self.filters.0;
            self.line.press_at(way, self.filters.0);
        } else {
            self.line.stop_at(self.period - self.filters.0);
        }
        self.slide = 0.0;
        self.listen(now, set, true);
        let velocity = if set.force > 0.0 { set.force } else { velocity };
        let (loud, _) = now.stroke(set, hz, velocity);
        // The more the string swings already, the less the finger adds.
        let loud = loud / (1.0 + self.line.power / FULL);
        let down = self.period < was;
        self.level_goal = self.wanted(now, set, hz, wood, 1.0);
        let stroke = if set.fingered {
            let loud = if set.force > 0.0 {
                loud * set.louder
            } else {
                loud
            };
            let loud = loud * adds(std::mem::take(&mut self.since));
            self.meant(now, set, wood, (hz, was, loud))
        } else if down {
            (self.line.hand, self.at) = (self.line.place(DOWN), DOWN);
            Stroke {
                hold: [0.0; 2],
                blow: [-0.65 * loud, 0.2 * loud],
                period: self.period,
                slip: 0.0012,
                scratch: 0.0,
                turns: 1_500.0,
                soft: false,
            }
        } else {
            self.at = was / self.period;
            self.line.hand = self.line.hand_at(self.at);
            let hold = [0.2 * loud, 0.3 * loud];
            self.line.pull(self.line.hand, hold, self.period);
            Stroke {
                hold,
                blow: [0.0; 2],
                period: self.period,
                slip: 0.0006,
                scratch: 0.9 * loud * set.scratch * self.wound(set),
                turns: 1_500.0,
                soft: false,
            }
        };
        self.hand.start(&stroke, rate);
        self.fit(now, set, hz, true);
    }

    /// The same for a note that a tab asks for: it is heard, however long the string is.
    /// `was`: the round trip before.
    fn meant(
        &mut self,
        now: &Now,
        set: &Settings,
        wood: Option<&Wood>,
        (hz, was, loud): (f32, f32, f32),
    ) -> Stroke {
        let mut stroke = Stroke {
            hold: [0.0; 2],
            blow: [0.0; 2],
            period: self.period,
            slip: down_in(hz),
            scratch: 0.0,
            turns: 1_500.0,
            soft: true,
        };
        if self.period < was {
            let even = self.as_plucked(now, set, wood, (hz, 1.0 - DOWN, stroke.slip, 1.0));
            let blow = HAMMERED * loud * even;
            stroke.blow = [-blow, 0.2 * blow];
            (self.line.hand, self.at) = (self.line.place(DOWN), DOWN);
        } else {
            let at = was / self.period;
            stroke.slip = (0.5 / hz).min(0.001);
            let from = at.min(1.0 - at);
            let even = self.as_plucked(now, set, wood, (hz, from, stroke.slip, 1.0));
            let pull = PULLED * loud * even;
            // (Out of the way it swings already, not back against that.)
            let hand = self.line.hand_at(at);
            let pull = if self.line.height(hand) < 0.0 {
                -pull
            } else {
                pull
            };
            stroke.blow = [pull, 0.2 * pull];
            (self.line.hand, self.at) = (hand, at);
        }
        stroke
    }

    /// How much harder than a plucked note one is to be started at `place`, over `slip` seconds, and
    /// with so much of a blow, to be as loud.
    fn as_plucked(
        &self,
        now: &Now,
        set: &Settings,
        wood: Option<&Wood>,
        (hz, place, slip, strike): (f32, f32, f32, f32),
    ) -> f32 {
        let goal = self.wanted(now, set, hz, wood, 1.0);
        (self.evens(now, set, hz, wood, (place, slip, strike)) / goal).min(20.0)
    }

    /// Where everything goes in the next [`TICK`] frames. `hz` is the note's, `moved` whether
    /// any control has.
    pub fn tick(
        &mut self,
        now: &Now,
        set: &Settings,
        hz: Option<f32>,
        moved: bool,
        wood: Option<&Wood>,
        pace: Pace,
        rng: &mut Rng,
    ) {
        let rate = pace.rate;
        let frames = TICK as f32;
        self.since += frames / rate;
        let goal = match hz {
            Some(hz) => rate / self.own(hz, set).max(LOWEST).min(0.1 * rate),
            None => self.period,
        };
        let far = goal - self.period;
        let bends = far != 0.0;
        self.period = if far.abs() < 1e-5 * goal {
            goal
        } else {
            self.period + (far * pace.pitch).max(-0.4 * frames).min(0.4 * frames)
        };
        let own = rate / self.period;

        // The hand that leaves the string.
        let lets = self.letting != self.letting_goal;
        if lets {
            self.letting += pace.hand * (self.letting_goal - self.letting);
            if (self.letting - self.letting_goal).abs() < 0.01 * self.letting_goal {
                self.letting = self.letting_goal;
            }
        }
        if moved || lets || bends {
            let losses = Losses::at(set, own, now.mute, self.letting);
            self.line.set_losses(losses.way(set, own, rate), false);
            self.filters.1 = 0.0;
        }
        if self.filters.1 != self.period {
            self.filters = (self.line.filters(self.period), self.period);
        }

        self.line.kept = if set.prompt > 0.0 {
            1.0 - (at_first(set.prompt, self.swings()) / own).min(0.5)
        } else {
            1.0
        };

        // A string that swings wide is tight, tightest twice in each swing.
        let swing = self.line.swing[0] * self.line.swing[0];
        self.swing += 3.0 * frames / self.period.max(3.0 * frames) * 0.1 * (swing - self.swing);
        let beat = (swing / self.swing.max(1e-9)).min(3.0);
        // (A length that beats with the swing can feed it, as a child does a swing by bending its
        // knees. A string that nobody plays gains nothing: it beats less until that is so.)
        if self.hand.busy() || now.feed > 0.0 {
            self.least = self.line.power;
        } else {
            self.least = self.least.min(self.line.power);
            if self.line.power > 1.1 * self.least {
                self.beats *= 0.95;
            }
        }
        if !self.hand.busy() {
            // (On a high note that is quicker than the looks at it.)
            let depth = 0.4 * self.beats * (1.0 - 7.0 * frames / self.period).max(0.0);
            self.tight = tighter(set, self.line.power) * (1.0 + depth * (beat - 1.0));
        }
        let from = self.line.way();
        let to = self.period * (1.0 - self.tight.min(0.3)) - self.filters.0;
        let to = to
            .max(9.0)
            .max(from - 0.45 * frames)
            .min(from + 0.45 * frames);
        let step = to - from;
        self.slide = if step.abs() > 1.2 { step / frames } else { 0.0 };
        if self.slide == 0.0 {
            // (Less than a sixth of a cent waits until it is more.)
            let to = if step.abs() < 1e-4 * from { from } else { to };
            if to != from || !self.line.rests() {
                self.line.aim(from, to, TICK);
            }
        }
        let shifted = self.line.follow();
        if shifted {
            self.line.hand = if self.hand.busy() {
                self.line.hand_at(self.at)
            } else {
                self.line.place(self.at)
            };
        }

        if self.finger > 0.0 && self.lies.is_none() {
            self.ticks -= 1.0;
            if self.ticks < 0.0 {
                self.finger = if self.finger > 0.01 {
                    0.6 * self.finger
                } else {
                    0.0
                };
            }
        }
        if moved || shifted || self.finger > 0.0 {
            self.fit(now, set, own, false);
        }
        if moved || shifted || self.line.way() != from {
            self.listen(now, set, false);
        }
        if let Some(hz) = hz {
            self.slid(now, set, hz.log2(), wood, pace, rng);
        }
        self.level += 0.12 * (self.level_goal - self.level);
        self.held_up(now, set, own, hz.is_some());
    }

    /// A finger that slides along the neck: the frets go by under it, and the string is as loud
    /// on each of them as if it were plucked there. (A bend or a vibrato passes none.)
    fn slid(
        &mut self,
        now: &Now,
        set: &Settings,
        octave: f32,
        wood: Option<&Wood>,
        pace: Pace,
        rng: &mut Rng,
    ) {
        let way = octave - self.from;
        let pace_now = (octave - self.was).abs() * pace.rate / TICK as f32;
        self.was = octave;
        self.pace += 0.1 * (pace_now - self.pace);
        if (12.0 * way - self.passed).abs() < 0.8 {
            return;
        }
        self.passed = (12.0 * way).round();
        if way.abs() < BEND {
            return;
        }
        let hz = self.own(now.hz, set).max(LOWEST);
        self.level_goal = self.wanted(now, set, hz, wood, 1.0) * self.missed();
        // (As many all-passes as before: one more or less would be heard as a click.)
        let delay = stiff(
            hz,
            self.fret,
            set.stiffness,
            pace.rate,
            Some(self.line.stages),
        );
        self.line.restage(self.line.stages, delay.1);
        self.filters.1 = 0.0;
        if set.scratch > 0.0 {
            let level = 1.8 * set.scratch * self.wound(set) * self.swings();
            if set.scratch_speed {
                // The turns that go by under the finger in a second, from this fret to the next.
                let along = LONG * exp2(-(self.fret / 12.0 + way).max(0.0).min(2.0));
                let speed = std::f32::consts::LN_2 * self.pace * along;
                let turns = (WINDING * speed).max(250.0).min(4_000.0) * exp2(0.1 * rng.bipolar());
                let level = level * (speed / SLIDES).max(0.25).min(1.6);
                // (The whole way is rough, and as loud in all as a short scrape on every fret.)
                let length = (0.1 / self.pace.max(0.5)).max(0.012).min(0.08);
                let level = level * (0.012 / length).sqrt();
                self.hand.scrape(level, length, turns, pace.rate);
            } else {
                let turns = 1_300.0 * exp2(0.4 * rng.bipolar());
                self.hand.scrape(level, 0.012, turns, pace.rate);
            }
        }
    }

    /// The amplifier (or the electric bow) that keeps one partial going: it pushes as hard as it
    /// takes to bring it to its level, and no harder.
    fn held_up(&mut self, now: &Now, set: &Settings, hz: f32, held: bool) {
        if now.feed <= 0.0 || !held {
            self.line.feed.goal = 0.0;
            return;
        }
        let n = (set.feed_partial * self.harmonic).max(1);
        let f = n as f32 * hz;
        if f > 0.2 * self.line.rate {
            self.line.feed.goal = 0.0;
            return;
        }
        self.line.tune_feed(f);
        let x = along(set.pickup, self.fret);
        let here = sin_cycle(0.5 * n as f32 * x);
        let here = (here * here).max(0.04);
        let losses = Losses::at(set, hz, 0.0, 0.0);
        let wave = 0.22 * now.feed;
        let wanted = 2.0 * wave * wave * here;
        let more = (1.0 - self.line.feed.power / wanted).max(-3.0);
        let grows = 6.908 * losses.rate(f) + 3.0 / set.bloom * more;
        self.line.feed.goal = (grows / (4.0 * here * hz)).max(-0.2).min(0.4);
    }

    pub fn run(
        &mut self,
        n: usize,
        heard: &mut [f32; TICK],
        bridge: Option<&mut [f32; TICK]>,
        rng: &mut Rng,
    ) {
        let mut push = [[0.0; 2]; TICK];
        let mut busy = self.hand.busy();
        if busy {
            self.hand.fill(n, &mut push, rng);
        }
        if self.rasp.sounds() {
            self.rasp.add(&mut push[..n], rng);
            busy = true;
        }
        let mut own = [0.0f32; TICK];
        let mut pull = [0.0f32; TICK];
        let push = busy.then_some(&push);
        if self.slide == 0.0 {
            self.line
                .run(0, n, push, &mut own, bridge.is_some().then_some(&mut pull));
            self.rasp.hear(self.line.pressed(n));
        } else {
            // The reading runs along the line too fast for one straight step.
            let mut done = 0;
            while done < n {
                let part = (n - done).min(2);
                let from = self.line.way();
                self.line.aim(from, from + self.slide * part as f32, part);
                self.line.run(
                    done,
                    part,
                    push,
                    &mut own,
                    bridge.is_some().then_some(&mut pull),
                );
                self.rasp.hear(self.line.pressed(part));
                done += part;
            }
        }
        for (heard, own) in heard[..n].iter_mut().zip(own) {
            *heard += self.level * own;
        }
        if let Some(bridge) = bridge {
            for (bridge, pull) in bridge[..n].iter_mut().zip(pull) {
                *bridge += self.level * pull;
            }
        }
        self.quiet = if self.line.loudest > SILENT || self.hand.busy() {
            0
        } else {
            self.quiet + n
        };
        if self.quiet as f32 > 2.0 * self.period || !self.line.sane() {
            self.sounds = false;
        }
    }
}

/// What the tension of a swing of `power` takes off the round trip.
fn tighter(set: &Settings, power: f32) -> f32 {
    0.06 * set.tension * set.tension * (power / FULL).min(1.5)
}

/// How far apart the two coils are, on an open string.
fn wide(set: &Settings) -> f32 {
    0.032 * set.humbucker
}
