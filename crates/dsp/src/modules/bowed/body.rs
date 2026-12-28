//! What the strings are on: bodies of violins, violas, cellos and basses, whose resonances stay
//! where they are while the note and its vibrato move over them.

use cubed_simd::f32x4;

use super::players::DESKS;
use super::room::Room;
use crate::modules::kit::exp2;

/// Modes that stand by themselves: of each desk's body, and of the first of them that are
/// written down. One player alone has all four desks' worth in one body.
const MODES: usize = 12;
const FIRST: usize = 6;

/// The mean of the instruments of one kind.
struct Instrument {
    /// Where it stops radiating below: Hz and how sharp.
    low: [f32; 2],
    /// How much higher that and its wood are for one that plays alone. (A contrabass by itself
    /// is all second and third partial at the bottom; several move the air of the hall.)
    alone: [f32; 2],
    /// Its wood, the hollow above that, the hill of its bridge (Hz, how sharp, dB), and where
    /// it falls off.
    wood: [f32; 3],
    hollow: [f32; 3],
    hill: [f32; 3],
    top: f32,
    /// What gets past that at the very top.
    past: f32,
    /// The note in the middle of its range.
    middle: f32,
    /// Its air, its corpus and the first of its plates, in Hz.
    modes: [f32; FIRST],
    /// Below this many Hz it sends as much to every side: the wave is longer than its body.
    /// (0 for the bass: none of its notes comes out hollow.)
    around: f32,
}

/// From the basses up. The modes are where measurements of good instruments have them: the
/// violin's in Bissinger, "Structural acoustics of good and bad violins" (2008), and Jansson's
/// admittances (1997, with the hill of the bridge); the bass's in Askenfelt, "Eigenmodes and tone
/// quality of the double bass" (1982); viola and cello lie between, as their sizes do.
/// The broad ones (wood, hollow, hill, top) are set by measure, until single notes over the whole
/// range had about the mean colour of recorded ones.
const INSTRUMENTS: [Instrument; 4] = [
    Instrument {
        low: [30.0, 0.7],
        alone: [2.5, 1.6],
        wood: [91.0, 1.0, 7.6],
        hollow: [280.0, 0.7, 1.3],
        hill: [745.0, 1.2, 7.0],
        top: 2280.0,
        past: 0.006,
        middle: 36.0,
        modes: [62.0, 104.0, 138.0, 172.0, 224.0, 300.0],
        around: 0.0,
    },
    Instrument {
        low: [154.0, 1.0],
        alone: [1.0, 1.0],
        wood: [180.0, 2.0, 0.3],
        hollow: [1460.0, 2.0, -0.5],
        hill: [1500.0, 1.5, 7.2],
        top: 3240.0,
        past: 0.094,
        middle: 50.0,
        modes: [102.0, 146.0, 184.0, 219.0, 302.0, 410.0],
        around: 460.0,
    },
    Instrument {
        low: [152.0, 1.0],
        alone: [1.0, 1.0],
        wood: [327.0, 1.2, -3.6],
        hollow: [1330.0, 1.8, -3.6],
        hill: [2350.0, 1.2, 4.6],
        top: 5650.0,
        past: 0.159,
        middle: 62.0,
        modes: [226.0, 325.0, 372.0, 445.0, 590.0, 760.0],
        around: 700.0,
    },
    Instrument {
        low: [221.0, 1.0],
        alone: [1.0, 1.0],
        wood: [496.0, 1.0, -2.2],
        hollow: [1420.0, 1.5, -6.6],
        hill: [2850.0, 1.1, 7.6],
        top: 13080.0,
        past: 0.085,
        middle: 74.0,
        modes: [275.0, 405.0, 468.0, 545.0, 710.0, 880.0],
        around: 800.0,
    },
];

/// How sharp the modes are, and what each adds at its middle to what the rest of the body
/// lets through: neighbours swing against each other.
const SHARP: [f32; FIRST] = [12.0, 22.0, 26.0, 28.0, 24.0, 26.0];
const ADDS: [f32; FIRST] = [0.6, -0.4, 0.8, 0.5, -0.45, 0.8];

/// The lowest key of the cellos, the violas and the violins, and how far off that each desk
/// changes over: there is a key where two of the four are violins already.
const CHANGE: [f32; 3] = [41.0, 54.5, 62.5];
const SEAT: [f32; DESKS] = [-1.5, 4.5, -4.5, 1.5];

/// The lowest string of each instrument.
const LOWEST: [f32; 4] = [28.0, 36.0, 48.0, 55.0];

/// No two desks have the same wood: their bodies' size, and how far each mode of a desk is
/// from where the size alone would have it.
const BUILD: [f32; DESKS] = [0.96, 1.05, 1.0, 0.92];
const GRAIN: f32 = 0.05;

const STAGES: usize = 4;
const HILL: usize = 3;

/// How wide the corner of the tops is (the inverse of its sharpness).
const DAMP: f32 = 1.6;

/// How many partials tell how loud a note is, and how many of them where its players begin.
const PARTIALS: usize = 10;
pub const FIRSTS: usize = 3;

/// A mode of the one body of a single player: Hz, how sharp, and what it adds. After the six
/// that are written down they lie as dense as those of plates do, evenly over the notes, up to
/// where nothing stands by itself any more.
fn one_body(it: &Instrument, m: usize) -> [f32; 3] {
    // Each is in one of four that sound together.
    let share = 3.0;
    if m < FIRST {
        return [it.modes[m], SHARP[m], ADDS[m] * share];
    }
    let grain = |step: f32| (m as f32 * step).fract() * 2.0 - 1.0;
    let part = (m - FIRST) as f32 / (DESKS * MODES - FIRST) as f32;
    let hz = it.modes[3] * 1.18 * exp2(3.4 * part + 0.05 * grain(0.618_034));
    let sign = if grain(0.754_878) > 0.0 { 1.0 } else { -1.0 };
    let adds = sign * (0.75 + 0.35 * grain(0.569_84));
    [hz, 28.0 + 6.0 * grain(0.381_966), adds * share]
}

/// A second-order filter for each desk.
#[derive(Clone, Copy)]
struct Stage {
    b0: f32x4,
    b1: f32x4,
    b2: f32x4,
    a1: f32x4,
    a2: f32x4,
}

/// A resonance for each desk: a band-pass, whose third number is the first turned round.
#[derive(Clone, Copy)]
struct Mode {
    b0: f32x4,
    a1: f32x4,
    a2: f32x4,
}

#[derive(Clone, Copy)]
enum Shape {
    High,
    Bell(f32),
}

/// Robert Bristow-Johnson's filters: b0, b1, b2, a1, a2.
fn design(shape: Shape, hz: f32, q: f32, sample_rate: f32) -> [f32; 5] {
    let w = std::f32::consts::TAU * (hz / sample_rate).min(0.45);
    let (sin, cos) = w.sin_cos();
    let alpha = sin / (2.0 * q);
    let (b, a) = match shape {
        Shape::High => {
            let b = 0.5 * (1.0 + cos);
            ([b, -2.0 * b, b], [1.0 + alpha, -2.0 * cos, 1.0 - alpha])
        }
        Shape::Bell(db) => {
            let a = exp2(db * 0.083_048_2);
            (
                [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
            )
        }
    };
    let scale = 1.0 / a[0];
    [b[0], b[1], b[2], a[1], a[2]].map(|c| c * scale)
}

/// How loud a note is at each desk before the room.
pub struct Voice {
    pub level: [f32; DESKS],
    /// The power of all partials before that, and the first ones by themselves (real and
    /// imaginary part).
    pub power: [f32; DESKS],
    pub first: [[f32x4; 2]; FIRSTS],
    /// Below this many Hz both ears hear the same echoes; 0 is nowhere.
    pub around: f32,
}

impl Default for Voice {
    fn default() -> Voice {
        Voice {
            level: [1.0; DESKS],
            power: [1.0; DESKS],
            first: [[f32x4::splat(0.0); 2]; FIRSTS],
            around: 0.0,
        }
    }
}

/// A complex product, for each desk.
pub fn times([a, b]: [f32x4; 2], [c, d]: [f32x4; 2]) -> [f32x4; 2] {
    [a * c - b * d, a * d + b * c]
}

/// What the desks' filters do to a sine: real and imaginary part. `wave`: cosine and sine of its
/// angle and of twice that.
fn answer(c: &[f32x4; 5], [c1, s1, c2, s2]: [f32x4; 4]) -> [f32x4; 2] {
    let [b0, b1, b2, a1, a2] = *c;
    let (nr, ni) = (b0 + b1 * c1 + b2 * c2, b1 * s1 + b2 * s2);
    let (dr, di) = (f32x4::splat(1.0) + a1 * c1 + a2 * c2, a1 * s1 + a2 * s2);
    let size = f32x4::splat(1.0) / (dr * dr + di * di);
    [(nr * dr + ni * di) * size, (nr * di - ni * dr) * size]
}

/// Where the players sit and what is around them.
#[derive(Clone, Copy, Debug)]
pub struct Stand {
    pub hz: f32,
    /// One player, who has all desks' modes in one body.
    pub alone: bool,
    /// 0: by the note. 1 to 4: a violin, a viola, a cello, a bass.
    pub kind: usize,
    pub size: f32,
    pub depth: f32,
    /// How much harder than usual the note is played: that sharpens the corner of the wave.
    pub edge: f32,
    /// How loud all is.
    pub gain: f32,
    pub width: f32,
    pub room: f32,
    pub room_size: f32,
}

pub struct Body {
    sample_rate: f32,
    /// Who has each desk, how large, how deep its colour is and whether it is all of one body;
    /// and the filters that make that, each with its five numbers for every desk.
    made: [(usize, f32, f32, bool); DESKS],
    coefs: [[[f32; DESKS]; 5]; STAGES + MODES],
    stages: [Stage; STAGES],
    held: [[f32x4; 2]; STAGES],
    alone: bool,
    /// How many modes of each desk there are.
    many: usize,
    modes: [Mode; MODES],
    rings: [[f32x4; 2]; MODES],
    last: [f32x4; 2],
    /// Where each desk falls off, in Hz, and the filter that does it.
    top: [f32; DESKS],
    past: [f32; DESKS],
    turn: f32x4,
    slow: [f32x4; 2],
    voice: Voice,
    pub room: Room,
    /// What the force changes in two samples, and what the bodies make of it.
    scratch: [Vec<f32x4>; 2],
}

impl Body {
    pub fn new(sample_rate: f32, tick: usize) -> Body {
        let v = f32x4::splat;
        let zero = v(0.0);
        let through = Stage {
            b0: v(1.0),
            b1: zero,
            b2: zero,
            a1: zero,
            a2: zero,
        };
        let still = Mode {
            b0: zero,
            a1: zero,
            a2: zero,
        };
        Body {
            sample_rate,
            made: [(usize::MAX, 0.0, 0.0, false); DESKS],
            coefs: [[[0.0; DESKS]; 5]; STAGES + MODES],
            stages: [through; STAGES],
            held: [[zero; 2]; STAGES],
            alone: false,
            many: FIRST,
            modes: [still; MODES],
            rings: [[zero; 2]; MODES],
            last: [zero; 2],
            top: [4000.0; DESKS],
            past: [0.0; DESKS],
            turn: v(0.2),
            slow: [zero; 2],
            voice: Voice::default(),
            room: Room::new(sample_rate, tick),
            scratch: std::array::from_fn(|_| vec![zero; tick]),
        }
    }

    pub fn stop(&mut self) {
        let zero = f32x4::splat(0.0);
        self.held = [[zero; 2]; STAGES];
        self.rings = [[zero; 2]; MODES];
        self.last = [zero; 2];
        self.slow = [zero; 2];
        self.room.stop();
    }

    /// Seats the players of a note: who plays it, on what.
    pub fn seat(&mut self, stand: &Stand) {
        self.alone = stand.alone;
        self.many = if stand.alone { MODES } else { FIRST };
        let rate = self.sample_rate;
        let key = 69.0 + 12.0 * (stand.hz.max(8.0) * (1.0 / 440.0)).log2();
        for desk in 0..DESKS {
            let coefs = &mut self.coefs;
            let mut put = |filter: usize, design: [f32; 5]| {
                for (to, c) in coefs[filter].iter_mut().zip(design) {
                    to[desk] = c;
                }
            };
            // Smaller bodies are for higher notes: so is the place where they change.
            let (seat, build) = if stand.alone {
                (0.0, 1.0)
            } else {
                (SEAT[desk], BUILD[desk])
            };
            let at = key + seat - 12.0 * stand.size.log2();
            let who = match stand.kind {
                0 => CHANGE.iter().filter(|change| at >= **change).count(),
                kind => 4 - kind.min(4),
            };
            let it = &INSTRUMENTS[who];
            // A note under its lowest string is given a larger one.
            let under = (LOWEST[who] - at).max(0.0);
            let scale = build / stand.size * exp2(under * (-0.8 / 12.0));
            let bell =
                |[hz, q, db]: [f32; 3]| design(Shape::Bell(db * stand.depth), hz * scale, q, rate);
            // (Several bodies in a room are heard from all over it.)
            self.voice.around = if stand.alone { it.around * scale } else { 0.0 };
            // High on a violin most of the partials lie beyond the hill, and the note itself on
            // it would be all one hears: there the hill moves on with the note.
            let along = exp2((key - 80.0).max(0.0) * (1.1 / 12.0));
            let [hill, q, db] = it.hill;
            put(HILL, bell([hill * along, q, db + 6.0 * stand.edge]));
            // The rest is what it was for the last note, unless somebody else has the desk now.
            let made = (who, scale, stand.depth, stand.alone);
            if std::mem::replace(&mut self.made[desk], made) != made {
                let alone = if stand.alone { it.alone } else { [1.0; 2] };
                let deep = it.low[0] * scale * alone[0];
                put(0, design(Shape::High, deep, it.low[1], rate));
                put(1, bell([it.wood[0] * alone[1], it.wood[1], it.wood[2]]));
                put(2, bell(it.hollow));
                for m in 0..self.many {
                    let [hz, q, adds] = if stand.alone {
                        one_body(it, desk + DESKS * m)
                    } else {
                        // (Any fixed row of numbers without a pattern will do.)
                        let grain = ((m * 7 + desk * 5) as f32 * 0.618_034).fract() * 2.0 - 1.0;
                        [it.modes[m] * (1.0 + GRAIN * grain), SHARP[m], ADDS[m]]
                    };
                    let w = std::f32::consts::TAU * (hz * scale / rate).min(0.45);
                    let alpha = w.sin() / (2.0 * q);
                    let b = alpha * adds * stand.depth;
                    let mode = [b, 0.0, -b, -2.0 * w.cos(), 1.0 - alpha];
                    put(STAGES + m, mode.map(|c| c / (1.0 + alpha)));
                }
            }
            // Higher notes of an instrument are brighter ones: its corner is as round as the
            // string is short.
            self.top[desk] = it.top * scale * exp2((key - it.middle) * (0.5 / 12.0));
            self.past[desk] = it.past;
        }
        let coefs = self.coefs.map(|filter| filter.map(f32x4::from_array));
        for (stage, [b0, b1, b2, a1, a2]) in self.stages.iter_mut().zip(coefs) {
            *stage = Stage { b0, b1, b2, a1, a2 };
        }
        for (mode, [b0, _, _, a1, a2]) in self.modes.iter_mut().zip(coefs[STAGES..].iter().copied())
        {
            *mode = Mode { b0, a1, a2 };
        }
        self.weigh(stand.hz, &coefs);
        self.room.spread(stand, &self.voice);
    }

    /// Makes every note as loud as the others, wherever its partials fall between the
    /// resonances: what is left of them is the colour.
    fn weigh(&mut self, hz: f32, coefs: &[[f32x4; 5]; STAGES + MODES]) {
        let v = f32x4::splat;
        let mut heard = [[v(0.0); 2]; PARTIALS];
        let open = std::f32::consts::PI / self.sample_rate;
        let top = f32x4::from_array(self.top.map(|top| 1.0 / (top * open).min(1.25).tan()));
        let below = (0.45 * self.sample_rate / hz.max(1.0)) as usize;
        // The angle of every partial is one step on from that of the last. (In f64: the filters
        // of the lowest notes live on the small difference of a cosine to one.)
        let step = (std::f64::consts::TAU * (hz / self.sample_rate) as f64).sin_cos();
        let mut angle = step;
        for (partial, heard) in heard[..PARTIALS.min(below)].iter_mut().enumerate() {
            let at = hz * (partial + 1) as f32;
            let (s1, c1) = (angle.0 as f32, angle.1 as f32);
            angle = (
                angle.0 * step.1 + angle.1 * step.0,
                angle.1 * step.1 - angle.0 * step.0,
            );
            let wave = [c1, s1, 2.0 * c1 * c1 - 1.0, 2.0 * s1 * c1].map(v);
            // As an ear weighs them: more of what is above 1.5 kHz, less of the deepest.
            let high = at * at / (at * at + 2.2e6);
            let deep = at * at / (at * at + 1500.0);
            let weight = deep * (1.0 + 1.5 * high).sqrt() / (partial + 1) as f32;
            // The low pass: one over 1 - x^2 + jkx.
            let x = v(s1 / (1.0 + c1)) * top;
            let (re, im) = (v(1.0) - x * x, v(DAMP) * x);
            let size = v(weight) / (re * re + im * im);
            let mut all = [re * size, v(0.0) - im * size];
            for stage in &coefs[..STAGES] {
                all = times(all, answer(stage, wave));
            }
            let mut modes = [v(1.0), v(0.0)];
            let ([c1, s1, c2, s2], one) = (wave, v(1.0));
            for [b0, _, _, a1, a2] in &coefs[STAGES..][..self.many] {
                // (As `answer`, with nothing in the middle of the upper half and what is on
                // either side of it alike.)
                let (nr, ni) = (*b0 - *b0 * c2, v(0.0) - *b0 * s2);
                let (dr, di) = (one + *a1 * c1 + *a2 * c2, *a1 * s1 + *a2 * s2);
                let size = one / (dr * dr + di * di);
                modes[0] += (nr * dr + ni * di) * size;
                modes[1] += (nr * di - ni * dr) * size;
            }
            *heard = times(all, modes);
        }
        // The four parts of one body are heard as one, those of four bodies each for itself.
        let mut power = v(1e-6);
        for [re, im] in heard {
            let [re, im] = if self.alone {
                [re, im].map(|x| v(0.25 * x.to_array().iter().sum::<f32>()))
            } else {
                [re, im]
            };
            power += re * re + im * im;
        }
        let power = power.to_array();
        // The lowest strings are the weakest: 3 dB down an octave under the cellos' lowest.
        // High on the violins a line soars: 1.5 dB up an octave over the staff. (And a note below
        // all resonances stays quiet: 12 dB is the most.)
        let deep = (hz * (1.0 / 70.0)).min(1.0).sqrt();
        let soar = (hz * (1.0 / 600.0)).max(1.0).min(5.0).sqrt().sqrt();
        for (desk, power) in power.into_iter().enumerate() {
            self.voice.level[desk] = deep * soar * (1.0 / power.sqrt()).min(4.0);
            self.voice.power[desk] = power;
        }
        self.voice.first.copy_from_slice(&heard[..FIRSTS]);
    }

    /// Once a tick: opens or closes the tops by `octaves`.
    pub fn look(&mut self, octaves: f32) {
        let open = exp2(octaves) * std::f32::consts::PI / self.sample_rate;
        self.turn = f32x4::from_array(self.top.map(|hz| {
            let w = (hz * open).min(1.25);
            // The tangent, within a thousandth up to there.
            let w2 = w * w;
            w * (15.0 - w2) / (15.0 - 6.0 * w2)
        }));
    }

    /// The force on the bridges of the desks through their bodies and the room to both sides.
    pub fn play(&mut self, desks: &mut [f32x4], left: &mut [f32], right: &mut [f32]) {
        let v = f32x4::splat;
        let (one, two) = (v(1.0), v(2.0));
        let n = desks.len();
        if self.alone {
            for x in desks.iter_mut() {
                *x = v(x.to_array()[0]);
            }
        }
        // The top, and where the body stops below: a state variable filter, written as what its
        // two states make of themselves and of what comes. (Here and below the sums stand so
        // that what the next frame waits for comes last.)
        let g = self.turn;
        let a1 = one / (one + g * (g + v(DAMP)));
        let a2 = g * a1;
        let a3 = g * a2;
        let past = f32x4::from_array(self.past);
        let (keeps, turns, falls) = (two * a1 - one, two * a2, one - two * a3);
        let (goes, stays) = (two * a3, one - a3);
        let [mut s0, mut s1] = self.slow;
        for x in desks.iter_mut() {
            let out = (a3 * *x + a2 * s0) + stays * s1;
            let next = (turns * *x + keeps * s0) - turns * s1;
            s1 = (goes * *x + falls * s1) + turns * s0;
            s0 = next;
            *x = out - past * *x;
        }
        self.slow = [s0, s1];
        let [a, b, c, d] = self.stages;
        let [[mut a0, mut a1], [mut b0, mut b1], [mut c0, mut c1], [mut d0, mut d1]] = self.held;
        for x in desks.iter_mut() {
            let first = *x;
            let y = a.b0 * first + a0;
            a0 = (a.b1 * first + a1) - a.a1 * y;
            a1 = a.b2 * first - a.a2 * y;
            // (The bells have one number twice, so what comes and what goes may share it.)
            let z = b.b0 * y + b0;
            b0 = b.a1 * (y - z) + b1;
            b1 = b.b2 * y - b.a2 * z;
            let y = c.b0 * z + c0;
            c0 = c.a1 * (z - y) + c1;
            c1 = c.b2 * z - c.a2 * y;
            let z = d.b0 * y + d0;
            d0 = d.a1 * (y - z) + d1;
            d1 = d.b2 * y - d.a2 * z;
            *x = z;
        }
        self.held = [[a0, a1], [b0, b1], [c0, c1], [d0, d1]];
        let [sum, changes] = &mut self.scratch;
        let (sum, changes) = (&mut sum[..n], &mut changes[..n]);
        // All modes are driven by what the force changes in two samples.
        let [mut x1, mut x2] = self.last;
        for (change, x) in changes.iter_mut().zip(desks.iter()) {
            *change = *x - x2;
            (x2, x1) = (x1, *x);
        }
        self.last = [x1, x2];
        sum.copy_from_slice(desks);
        for (three, rings) in self.modes[..self.many]
            .as_chunks::<3>()
            .0
            .iter()
            .zip(self.rings.as_chunks_mut::<3>().0)
        {
            let (p, q, r) = (three[0], three[1], three[2]);
            let ([mut p1, mut p2], [mut q1, mut q2]) = (rings[0], rings[1]);
            let [mut r1, mut r2] = rings[2];
            for (sum, x) in sum.iter_mut().zip(changes.iter()) {
                let y = (p.b0 * *x - p.a2 * p2) - p.a1 * p1;
                (p2, p1) = (p1, y);
                let z = (q.b0 * *x - q.a2 * q2) - q.a1 * q1;
                (q2, q1) = (q1, z);
                let w = (r.b0 * *x - r.a2 * r2) - r.a1 * r1;
                (r2, r1) = (r1, w);
                *sum += y + z + w;
            }
            rings[0] = [p1, p2];
            rings[1] = [q1, q2];
            rings[2] = [r1, r2];
        }
        self.room.play(sum, left, right);
    }

    /// Keeps what has died away out of the denormals, and garbage out of all.
    pub fn flush(&mut self) {
        use crate::modules::kit::flush;
        let lanes = self.held.iter_mut().chain(&mut self.rings);
        for lane in lanes.flatten().chain(&mut self.slow).chain(&mut self.last) {
            flush(lane.as_mut_array());
        }
        self.room.flush();
    }
}
