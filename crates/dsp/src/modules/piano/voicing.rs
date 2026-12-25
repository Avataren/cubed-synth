//! What a note is made of: which partials its strings have, how loud a strike makes each,
//! how long it rings. The numbers are what recordings of concert grands (and two
//! harpsichords) come to, in round figures.

use std::f32::consts::TAU;

use super::super::kit::{db_gain, exp2, sin_cycle, Rng};
use super::bank::{Chunk, Pulse, BOARD, CHUNKS, HIGH, LOW, WIDE};

/// Partials of a chunk: each has two modes in it.
const HALF: usize = WIDE / 2;
/// Chunks for the partials, for a third string (or a choir an octave up), for the board.
const MOST: usize = 18;
const THIRD: usize = MOST;
const THIRDS: usize = 4;
const WOOD: usize = THIRD + THIRDS;
const WOODS: usize = 2;
const _: () = assert!(WOOD + WOODS <= CHUNKS);
/// Partials of a quill's strings that have two modes. Those above stand so close that one
/// choir may make the odd ones and the other the even.
const PAIRED: usize = 64;
/// Where the partials of a pair are in their chunk: neighbours stand apart on the stage,
/// and so do the two of one.
const FIRST: [usize; HALF] = [0, 2, 3, 1, 7, 5, 4, 6];
const SECOND: [usize; HALF] = [11, 9, 10, 8, 13, 15, 14, 12];
const SINGLES: [usize; WIDE] = [0, 2, 3, 1, 7, 5, 4, 6, 9, 11, 10, 8, 14, 12, 13, 15];

/// The pitch of the octave strings: a cent wide, as no tuner leaves them quite alike.
const OCTAVE: f32 = 2.001_155;
/// Nothing sounds above this.
const TOP_HZ: f32 = 16_000.0;
/// Decibels a second as a loss of amplitude in 1/s.
const DB: f32 = 0.115_129;
/// How loud a note is, before the gain.
const LEVEL: f32 = 0.3;

/// A strike, all that is known of it.
#[derive(Clone, Copy, Debug)]
pub struct Strike {
    pub hz: f32,
    pub velocity: f32,
    pub quill: bool,
    pub hardness: f32,
    pub vel_hardness: f32,
    pub position: f32,
    pub strings: usize,
    pub spread: f32,
    pub octave: f32,
    pub after: f32,
    pub decay: f32,
    pub damping: f32,
    pub stiffness: f32,
    pub body: f32,
    pub pickup: f32,
    pub knock: f32,
    pub release: f32,
    /// A string that has no damper.
    pub free: bool,
    pub variation: f32,
}

/// What the strike asks of the rest of the node.
#[derive(Clone, Copy, Debug, Default)]
pub struct Blow {
    /// Where the hammer's push stops being even, in Hz, and the board's.
    pub push_hz: f32,
    pub knock_hz: f32,
    /// Seconds the low and the high partials take to come out of the board.
    pub rise: [f32; 2],
    /// The noise it leaves: how loud, up to how many Hz, seconds to 60 dB down.
    pub haze: [f32; 3],
}

/// The value at `key` of a line through these points.
fn along(points: &[(f32, f32)], key: f32) -> f32 {
    let mut last = points[0];
    for &p in points {
        if key <= p.0 {
            let t = ((key - last.0) / (p.0 - last.0).max(1e-3)).max(0.0);
            return last.1 + t * (p.1 - last.1);
        }
        last = p;
    }
    last.1
}

/// -1 to 1, always the same for the same numbers: how this piano differs from an even one.
fn fate(a: u32, b: u32, c: u32) -> f32 {
    let mut x = a
        .wrapping_mul(0x9e37_79b1)
        .wrapping_add(b.wrapping_mul(0x85eb_ca77))
        .wrapping_add(c.wrapping_mul(0xc2b2_ae3d));
    x ^= x >> 15;
    x = x.wrapping_mul(0x2c1b_3c6d);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297a_2d39);
    x ^= x >> 15;
    x as i32 as f32 * (1.0 / 2_147_483_648.0)
}

/// How much louder (dB) the soundboard gives back a frequency than an even one would: hills
/// and valleys that stay where they are whatever is played.
fn board_db(hz: f32) -> f32 {
    let octaves = (hz / 440.0).log2();
    let hills = |per_octave: f32, salt: u32| {
        let at = octaves * per_octave;
        let i = at.floor();
        let t = at - i;
        let t = t * t * (3.0 - 2.0 * t);
        let i = i as i32 as u32;
        let (a, b) = (fate(i, salt, 1), fate(i.wrapping_add(1), salt, 1));
        a + t * (b - a)
    };
    // (The salt is one that gives most from 250 to 1300 Hz, where a piano sings.)
    2.2 * hills(2.3, 2638) + 1.8 * hills(9.0, 8)
}

/// The key a frequency belongs to, in MIDI numbers.
fn key_of(hz: f32) -> f32 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

/// How ears weigh a frequency, as a factor of its power.
fn ear(hz: f32) -> f32 {
    let (high, low) = (hz / 1500.0, 38.0 / hz);
    let (high, low) = (high * high, 1.0 + low * low);
    (1.0 + 1.5 * high / (1.0 + high)) / (low * low)
}

/// How far apart the ears hear a frequency at full width, for a mode of its own luck: the
/// long waves of the bass hardly, and the top of the keyboard has its place already.
fn apart(hz: f32, luck: f32) -> f32 {
    (0.75 + 0.2 * luck.abs()).copysign(luck) * hz / (hz + 200.0) / (1.0 + hz / 4_000.0)
}

/// What that adds to its loudness, at a middling width.
fn wider(hz: f32) -> f32 {
    let apart = 0.6 * apart(hz, 0.6);
    1.0 + apart * apart
}

/// What two sizes that die at a rate bring to the loudness of the first moment.
fn heard(a: f32, b: f32, loss: f32) -> f32 {
    let x = (loss * 0.6).max(1e-3);
    a * b * (1.0 - (-x).exp()) / x
}

/// How far two modes stay in step over that moment, by the angle a second between them.
fn together(apart: f32) -> f32 {
    let x = apart * 0.12;
    1.0 / (1.0 + x * x)
}

/// Two modes that are one partial.
struct Pair {
    size: [f32; 2],
    loss: [f32; 2],
    /// How far each is off, as an angle a second.
    off: [f32; 2],
}

/// The strings of a key and what strikes them.
struct Note<'a> {
    s: &'a Strike,
    key: f32,
    /// The nearest key, which has its own small faults.
    number: u32,
    /// The pitch of the first partial if the string were limp, and its stiffness.
    base: f32,
    bend: f32,
    /// Where it is struck, as a part of its length.
    place: f32,
    /// How far its strings are apart: an angle a second for each Hz.
    apart: f32,
    /// Where the spectrum is 10 dB under its slope; the slope (3 dB an octave for each 1).
    edge: f32,
    slope: f32,
    /// Losses in dB a second: of the first stage and what a kHz adds to it, of the second.
    quick: f32,
    quicker: f32,
    long: f32,
    highs: f32,
    slower: f32,
    /// How loud the second stage starts, in dB, and what a kHz above 2 takes from it.
    after_db: f32,
    fade: f32,
    /// What the damper takes, in 1/s.
    felt: f32,
}

impl Note<'_> {
    fn of<'a>(s: &'a Strike, force: f32, rng: &mut Rng) -> Note<'a> {
        let key = key_of(s.hz).max(0.0).min(140.0);
        let number = (key + 0.5) as u32;
        let hard = exp2((s.hardness - 0.5) * 2.5);
        // A light hammer on a short string is there for a whole swing of it, so that up
        // there every octave is weaker by far.
        let (reach, slope) = if s.quill {
            (18_000.0, 1.0)
        } else {
            let reach = [
                (24.0, 2700.0),
                (44.0, 5000.0),
                (64.0, 10_500.0),
                (84.0, 8000.0),
            ];
            let slope = [(24.0, 0.8), (44.0, 2.3), (62.0, 3.0), (80.0, 5.5)];
            let tilt = s.pickup * along(&[(30.0, 0.2), (60.0, 1.0), (84.0, 2.0)], key);
            let softer = (1.0 - force).max(-0.35) - (s.hardness - 0.5) - tilt;
            (along(&reach, key), along(&slope, key) + softer)
        };
        let stiff =
            2.5e-4 * (-0.084 * (key - 22.0)).exp() + 4.45e-4 * (0.0878 * (key - 62.0)).exp();
        // (A harpsichord's strings are long and thin.)
        let stiffness = s.stiffness * if s.quill { 0.2 } else { 1.0 };
        let bend = stiffness * stiff;
        // Octaves are tuned to beat least with stiff strings: wide.
        let stretch = [
            (24.0, -6.0),
            (40.0, -2.0),
            (56.0, 0.0),
            (70.0, 0.5),
            (84.0, 3.0),
            (96.0, 8.0),
            (108.0, 14.0),
        ];
        let stretch = along(&stretch, key) * stiffness.min(1.0);
        let apart = if s.strings > 1 { s.spread } else { 0.0 };
        let apart = apart * (0.7 + 0.5 * fate(number, 3, 11).abs());
        Note {
            s,
            key,
            number,
            base: s.hz * exp2(stretch / 1200.0) / (1.0 + bend).sqrt(),
            bend,
            place: s.position
                * along(&[(50.0, 1.0), (90.0, 0.6)], key)
                * (1.0 + 0.03 * s.variation * rng.bipolar()),
            apart: apart * (TAU * 0.5 / 1731.2),
            edge: (reach * force * hard).max(300.0),
            slope,
            quick: (1.0 - 0.35 * s.pickup)
                * along(
                    &[
                        (24.0, 4.0),
                        (40.0, 12.0),
                        (64.0, 35.0),
                        (84.0, 56.0),
                        (104.0, 78.0),
                    ],
                    key,
                ),
            quicker: along(&[(24.0, 5.0), (60.0, 9.0), (84.0, 12.0)], key),
            long: along(
                &[
                    (28.0, 2.0),
                    (52.0, 2.5),
                    (72.0, 3.2),
                    (84.0, 5.0),
                    (100.0, 9.0),
                ],
                key,
            ),
            highs: exp2((s.damping - 0.5) * 5.0) * along(&[(28.0, 0.75), (60.0, 1.0)], key),
            slower: 1.0 / s.decay,
            after_db: 24.0 * (s.after - 0.5)
                + 4.0 * s.pickup
                + along(
                    &[
                        (28.0, -2.0),
                        (50.0, -11.0),
                        (62.0, -15.5),
                        (76.0, -17.5),
                        (96.0, -18.0),
                    ],
                    key,
                ),
            // Short strings keep next to nothing of their high partials.
            fade: along(&[(48.0, 3.0), (84.0, 13.0)], key),
            // A bass string's weight carries it through the felt.
            felt: if s.free {
                0.0
            } else {
                let weight = [(24.0, 0.65), (48.0, 0.9), (64.0, 1.0), (84.0, 1.7)];
                60.0 * DB / s.release * along(&weight, key)
            },
        }
    }

    fn hz(&self, n: usize) -> f32 {
        let k = n as f32;
        self.base * k * (1.0 + self.bend * k * k).sqrt()
    }

    /// How much of a partial the place of the strike wakes, as power.
    fn swing(&self, n: usize, place: f32) -> f32 {
        let fill = if self.s.quill { 0.06 } else { 0.03 };
        let swing = sin_cycle(0.5 * n as f32 * place);
        swing * swing * (1.0 - fill) + fill
    }

    /// How loud a partial of the main strings is struck, in dB.
    fn struck_db(&self, n: usize, hz: f32) -> f32 {
        let s = self.s;
        let mut db = 10.0 * self.swing(n, self.place).log10();
        let low_cut = if s.quill {
            db += self.plucked_db(n, hz);
            140.0
        } else {
            let corner = hz / 120.0;
            db -= 1.505 * self.slope * (1.0 + corner * corner).log2();
            let over = hz / self.edge;
            db -= 10.0 * over * over / (1.0 + 0.12 * over * over);
            60.0 * (1.0 - 0.6 * s.pickup)
        };
        let low = low_cut / hz;
        db -= 4.343 * (1.0 + low * low * low * low).ln();
        // The pitch itself is as loud on every key, or nearly.
        let uneven = [0.15, 0.6, 0.8][(n - 1).min(2)];
        db + s.body
            * (1.0 - s.pickup)
            * uneven
            * (board_db(hz) + 1.5 * fate(self.number, n as u32, 1))
    }

    /// What a quill makes of a partial, but for the place it plucks.
    fn plucked_db(&self, n: usize, hz: f32) -> f32 {
        let over = hz / self.edge;
        // A harpsichord's thin board gives least where a piano's sings.
        let away = (hz / 1700.0).log2();
        -4.2 * (n as f32).log2() - 10.0 * (over * over).min(9.0) - 7.0 / (1.0 + 1.5 * away * away)
    }

    /// Losses of the first and the second stage at a frequency.
    fn losses(&self, khz: f32) -> [f32; 2] {
        let slow = self.long + self.highs * (2.0 * khz + 0.15 * khz * khz);
        let fast = self.quick + self.highs * self.quicker * khz;
        [fast, slow].map(|db| db * self.slower * DB)
    }

    /// How loud the second stage of a partial is beside the first.
    fn after(&self, khz: f32) -> f32 {
        self.after_db - self.fade * (khz - 2.0).max(0.0)
    }

    /// Two choirs of a harpsichord, each plucked by itself.
    fn choirs(&self, n: usize, hz: f32, size: f32) -> Pair {
        let id = n as u32;
        let own = 1.0 + 0.3 * fate(self.number, id, 3);
        let slow = self.losses(hz * 1e-3)[1] * own;
        let nearer = self.swing(n, self.place * 0.72 + 0.02) / self.swing(n, self.place);
        let second = if self.s.strings > 1 { 0.8 } else { 0.0 };
        let turn = self.apart * hz * (1.0 + 0.9 * fate(self.number, id, 12));
        Pair {
            size: [size, size * second * nearer.sqrt().min(4.0)],
            loss: [2.5 * slow, slow],
            off: [0.0, turn],
        }
    }

    /// Strings that share a bridge (Weinreich): in step they give it all they have and are
    /// soon done, against each other they ring on. The further they are out of tune the
    /// less they share, until each goes its own way.
    fn coupled(&self, n: usize, hz: f32, size: f32) -> Pair {
        let id = n as u32;
        let khz = hz * 1e-3;
        // What is this key's own fault, less of it for what one hears most.
        let own = |salt| [0.35, 0.55, 0.8, 1.0][(n - 1).min(3)] * fate(self.number, id, salt);
        let [fast, slow] = self.losses(khz);
        let slow = slow * (1.0 + 0.3 * own(3));
        let fast = (fast * (1.0 + 0.35 * own(2))).max(slow * 1.2);
        // Short strings lose their high partials to more than the bridge.
        let short = along(&[(66.0, 0.0), (84.0, 0.8)], self.key);
        let slow = slow + (fast - slow) * short * ((khz - 2.5) / 3.0).max(0.0).min(1.0);
        let shared = 0.5 * (fast - slow);
        // The bridge pushes back at each partial in another way, or all of them would fade
        // in a row, like a flanger.
        let turn = self.apart * hz * (1.0 + 0.9 * own(12));
        let x = turn / shared.max(1e-3);
        if x < 0.95 {
            let root = (1.0 - x * x).sqrt();
            let after = db_gain(self.after(khz) + 5.0 * own(4));
            // The first partial never fades out on the way to its second stage: that
            // would be a hole in the note.
            let sign = if n == 1 { 1.0 } else { own(5).signum() };
            let rest = sign * after - 0.5 * (1.0 / root - 1.0);
            let rest = rest.max(if n == 1 { 0.5 * after } else { -1.0 }).min(1.0);
            Pair {
                size: [size * (1.0 - rest), size * rest],
                loss: [slow + shared * (1.0 + root), slow + shared * (1.0 - root)],
                off: [0.7 * shared * fate(self.number, id, 6), 0.0],
            }
        } else {
            let root = (1.0 - 1.0 / (x * x)).max(0.1).sqrt();
            Pair {
                size: [size * (0.5 + 0.12 * fate(self.number, id, 7)), size * 0.5],
                loss: [slow + shared * 0.8, slow + shared * 0.6],
                off: [-turn * root, turn * root],
            }
        }
    }

    /// The third string of a partial whose pair is `size` loud: size, loss, how far off.
    fn third(&self, n: usize, hz: f32, size: f32) -> (f32, f32, f32) {
        let own = |salt| fate(self.number, n as u32, salt);
        let khz = hz * 1e-3;
        let [fast, slow] = self.losses(khz);
        let side = fate(self.number, 5, 32).signum();
        let off = 2.0 * self.apart * hz * (0.15 + 0.5 * own(31).abs()) * side;
        let free = (2.0 * self.apart * hz / fast).min(1.0);
        let share = db_gain(self.after(khz) - 3.0 + 5.0 * own(33));
        (
            size * (share * (1.0 - free) + 0.33 * free),
            slow * (1.1 + 0.3 * own(34)) + 0.3 * free * self.quick * self.slower * DB,
            off,
        )
    }

    /// What a damper takes from a frequency.
    fn lift(&self, hz: f32) -> f32 {
        self.felt * (1.0 + 0.5e-3 * hz)
    }
}

/// Sets the pushes of a chunk so that its modes swing as wide as they were asked to.
fn scale(chunk: &mut Chunk, gain: f32, push_hz: f32, sample_rate: f32) {
    for i in 0..WIDE {
        let turn = chunk.hz[i] / sample_rate;
        // A push of 1 at one frame makes a swing of 1 / sin of the angle.
        let there = Pulse::response(push_hz, turn, sample_rate).max(0.03);
        chunk.scale(i, gain * sin_cycle(turn.min(0.48)) / there);
    }
}

/// Sets up the modes of a note and says how it is to be struck.
pub fn strike(chunks: &mut [Chunk; CHUNKS], s: &Strike, rng: &mut Rng, sample_rate: f32) -> Blow {
    let v = s.velocity.max(0.0).min(1.0);
    // How hard the felt is for the speed it comes with; 1 at a firm stroke.
    let force = (1.0 + 3.0 * s.vel_hardness * (v - 0.62)).max(0.15);
    let note = Note::of(s, force, rng);
    let (key, number) = (note.key, note.number);
    let limit = (0.45 * sample_rate).min(TOP_HZ);
    let push_hz = if s.quill { 9000.0 } else { 0.5 * note.edge };
    // A quill is a hard thing and leaves as much of the highest as of the rest.
    let haze = if s.quill {
        [db_gain(-5.0), 8000.0, 0.9]
    } else {
        let loud = [(48.0, -21.0), (62.0, -19.0), (84.0, -16.0), (104.0, -12.0)];
        [
            db_gain(along(&loud, key)),
            1300.0 * exp2((key - 60.0) / 40.0) * force,
            0.65,
        ]
    };
    let blow = Blow {
        haze: [
            2.0 * s.knock * (1.0 - s.pickup) * LEVEL * haze[0],
            haze[1],
            haze[2],
        ],
        push_hz: push_hz.min(0.3 * sample_rate).max(200.0),
        knock_hz: (700.0 * exp2((key - 60.0) / 24.0) * force)
            .max(150.0)
            .min(6000.0),
        rise: if s.quill {
            [0.0006; 2]
        } else {
            [
                along(&[(28.0, 0.008), (60.0, 0.006), (96.0, 0.0025)], key),
                0.0015,
            ]
        },
    };

    // --- the partials, in pairs. `power` is how loud ears find them.
    let mut sizes = [0.0f32; THIRDS * WIDE];
    let mut slots = 0;
    let mut power = 1e-12f32;
    let last = if s.quill {
        2 * MOST * HALF - PAIRED
    } else {
        MOST * HALF
    };
    for n in 1..=last {
        let hz = note.hz(n);
        if hz > limit {
            break;
        }
        let db = note.struck_db(n, hz) + 0.6 * s.variation * rng.bipolar();
        // The board turns each partial its own way. (All in step they would be a click a
        // swing.)
        let size = db_gain(db) * fate(number, n as u32, 13).signum();
        let single = s.quill && n > PAIRED;
        let Pair {
            size: [a, b],
            loss,
            off,
        } = if s.quill {
            note.choirs(n, hz, size)
        } else {
            note.coupled(n, hz, size)
        };
        let ear = ear(hz) * wider(hz);
        power += ear * heard(a, a, loss[0]);
        let lift = note.lift(hz) * (1.0 + 0.5 * fate(number, n as u32, 9));
        if single && (n - PAIRED).is_multiple_of(2) {
            let i = slots - 1;
            chunks[i / HALF].mode(SECOND[i % HALF], hz, loss[0], lift, a);
            continue;
        }
        let i = slots;
        slots += 1;
        let chunk = &mut chunks[i / HALF];
        chunk.mode(FIRST[i % HALF], hz + off[0] / TAU, loss[0], lift, a);
        if single {
            chunk.no_mode(SECOND[i % HALF]);
            continue;
        }
        chunk.mode(SECOND[i % HALF], hz + off[1] / TAU, loss[1], lift, b);
        power += ear * heard(b, b, loss[1]);
        let both = heard(a, b, 0.5 * (loss[0] + loss[1]));
        power += ear * 2.0 * both * together(off[0] - off[1]);
        if let Some(size) = sizes.get_mut(i) {
            *size = a + b;
        }
    }

    // --- a third string on the low partials, or a choir an octave up
    let thirds = match (s.quill, s.octave > 0.0, s.strings > 2) {
        (true, true, _) => THIRDS * WIDE,
        (false, _, true) => WIDE,
        _ => 0,
    };
    for i in 0..thirds {
        let (chunk, lane) = (&mut chunks[THIRD + i / WIDE], SINGLES[i % WIDE]);
        let n = i + 1;
        let (hz, size, loss) = if s.quill {
            let k = n as f32;
            let hz = OCTAVE * s.hz * k * (1.0 + 2.0 * note.bend * k * k).sqrt();
            let mut db = 10.0 * note.swing(n, note.place * 1.3).log10() + note.plucked_db(n, hz);
            db += s.body * (board_db(hz) + 2.0 * fate(number, n as u32, 21));
            let size = s.octave * db_gain(db) * fate(number, n as u32, 22).signum();
            let loss = note.losses(hz * 1e-3)[1] + 0.6 * note.long * note.slower * DB;
            // It sounds with every second partial of the long strings.
            let there = sizes.get(2 * n - 1).copied().unwrap_or(0.0);
            let with = 2.0 * heard(size, there, loss) * together((OCTAVE - 2.0) * 0.5 * TAU * hz);
            power += ear(hz) * wider(hz) * (heard(size, size, loss) + with);
            (hz, size, loss)
        } else {
            let hz = note.hz(n);
            let (size, loss, off) = note.third(n, hz, sizes[i]);
            let with = 2.0 * heard(size, sizes[i], loss) * together(off);
            power += ear(hz) * wider(hz) * (heard(size, size, loss) + with);
            (hz + off / TAU, size, loss)
        };
        if hz < limit && size != 0.0 {
            chunk.mode(lane, hz, loss, note.lift(hz), size);
        } else {
            chunk.no_mode(lane);
        }
    }

    // --- even from key to key
    let balance = [
        (24.0, -1.0),
        (48.0, 0.0),
        (72.0, 0.5),
        (88.0, 1.5),
        (98.0, 1.0),
        (108.0, -3.0),
    ];
    let even = LEVEL * db_gain(along(&balance, key)) / power.sqrt();
    for i in slots..slots.next_multiple_of(HALF) {
        chunks[i / HALF].no_mode(FIRST[i % HALF]);
        chunks[i / HALF].no_mode(SECOND[i % HALF]);
    }
    for (i, chunk) in chunks[..WOOD].iter_mut().enumerate() {
        let used = if i < THIRD {
            i * HALF < slots
        } else {
            (i - THIRD) * WIDE < thirds
        };
        chunk.bus = if i == 0 || i >= THIRD { LOW } else { HIGH };
        if used {
            scale(chunk, even, blow.push_hz, sample_rate);
            for m in 0..HALF {
                // (The two modes of a partial to the same side, or some keys would be narrow.)
                let id = (i * WIDE + m) as u32;
                let luck = fate(number, id, 61);
                for (lane, salt) in [(FIRST[m], 62), (SECOND[m], 63)] {
                    let wide = apart(chunk.hz[lane], fate(number, id, salt).copysign(luck));
                    chunk.widen(lane, wide, 1.0 / sample_rate);
                }
            }
            chunk.live = true;
        } else {
            chunk.silence();
        }
    }
    board(chunks, s, &note, sample_rate);
    blow
}

/// Sets up the modes of the soundboard, which the blow shakes as well: a knock of wood that
/// is the most of what one hears of the highest keys.
fn board(chunks: &mut [Chunk; CHUNKS], s: &Strike, note: &Note<'_>, sample_rate: f32) {
    let key = note.key;
    let loud = [
        (28.0, -24.0),
        (60.0, -19.0),
        (72.0, -20.0),
        (84.0, -16.0),
        (96.0, -14.0),
        (108.0, -9.0),
    ];
    let loud = along(&loud, key).min(if s.quill { -18.0 } else { 0.0 });
    let edge = along(&[(48.0, 180.0), (84.0, 1100.0), (100.0, 1500.0)], key);
    let low_cut = along(&[(60.0, 40.0), (90.0, 200.0)], key);
    let size = 0.7 * s.knock * (1.0 - s.pickup) * LEVEL * db_gain(loud);
    for (j, chunk) in chunks[WOOD..WOOD + WOODS].iter_mut().enumerate() {
        chunk.bus = BOARD;
        if size <= 0.0 {
            chunk.silence();
            continue;
        }
        for i in 0..WIDE {
            let m = j * WIDE + i;
            // Where the blow falls on the board depends on the key.
            let place = m as f32 + 0.5 * fate(m as u32, note.number / 4, 41);
            let hz = 68.0 * exp2(0.185 * place);
            let seconds = 0.7 * (hz / 70.0).powf(-0.6);
            let (high, low) = (hz / edge, low_cut / hz);
            let db = 5.0 * fate(m as u32, 9, 42)
                - 1.8 * (1.0 + high * high).log2()
                - 4.343 * (1.0 + low * low).ln();
            chunk.mode(SINGLES[i], hz, 60.0 * DB / seconds, 0.0, db_gain(db));
        }
        scale(chunk, size, 20_000.0, sample_rate);
        chunk.live = true;
    }
}

/// How far the pull at the string's ends is heard, by its pitch: in the bass above all.
pub fn growl(hz: f32) -> f32 {
    1.5 * along(
        &[(24.0, 1.0), (40.0, 0.7), (57.0, 0.15), (76.0, 0.0)],
        key_of(hz),
    )
}

/// Which side a key is on, -1 to 1: the bass to the left, as the player hears it.
pub fn lean(hz: f32) -> f32 {
    ((key_of(hz) - 64.0) * 0.012).max(-0.5).min(0.5)
}

/// Whether the low partials of a key stand the other way round, so that the strikes do not
/// all come from one side.
pub fn mirrored(hz: f32) -> bool {
    fate((key_of(hz) + 0.5) as u32, 6, 51) < 0.0
}
