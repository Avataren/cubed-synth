//! What can ring: bars, tongues, strings, tubes, skins, plates, bowls, gongs, pans, boxes, air.
//!
//! A body is its modes. Each has a pitch, a loss, a shape (how far each place of the body
//! moves in it: that is how well a blow, a finger or another body there gets hold of it) and
//! how well it is heard. The numbers are Euler's bar and Bessel's skin where theory is right,
//! and what makers file and tuners measure where it is not.

use super::bank::Climb;
use std::f64::consts::PI;
use std::sync::OnceLock;

use super::super::modal::{bar_ratio, bessel, free_bar, free_plate, tongue as held_bar};

/// The most modes a body has, its twins among them.
pub const MODES: usize = 32;
/// Points of the tables of shapes, from the middle to the edge.
const PLACES: usize = 17;

/// A skin's modes from the lowest on: where Bessel's function of the order `m` is nought for
/// the `n`th time, m, n.
const SKINS: [(f64, usize, usize); 24] = [
    (2.404826, 0, 1),
    (3.831706, 1, 1),
    (5.135622, 2, 1),
    (5.520078, 0, 2),
    (6.380162, 3, 1),
    (7.015587, 1, 2),
    (7.588342, 4, 1),
    (8.417244, 2, 2),
    (8.653728, 0, 3),
    (8.771484, 5, 1),
    (9.761023, 3, 2),
    (9.936110, 6, 1),
    (10.173468, 1, 3),
    (11.064709, 4, 2),
    (11.086370, 7, 1),
    (11.619841, 2, 3),
    (11.791534, 0, 4),
    (12.225092, 8, 1),
    (12.338604, 5, 2),
    (13.015201, 3, 3),
    (13.323692, 1, 4),
    (13.589290, 6, 2),
    (14.372537, 4, 3),
    (14.795952, 2, 4),
];

pub const BODIES: &[&str] = &[
    "Marimba bar",
    "Vibraphone bar",
    "Xylophone bar",
    "Free bar",
    "Tongue",
    "Tooth of a comb",
    "String",
    "Open tube",
    "Closed tube",
    "Skin",
    "Plate",
    "Bowl",
    "Glass",
    "Gong",
    "Steel pan",
    "Wooden box",
    "Air in a vessel",
    "Row of notes",
    "Steel drum",
];
/// The same as the other body: it may also be missing.
pub const JOINED: &[&str] = &[
    "Nothing",
    "Marimba bar",
    "Vibraphone bar",
    "Xylophone bar",
    "Free bar",
    "Tongue",
    "Tooth of a comb",
    "String",
    "Open tube",
    "Closed tube",
    "Skin",
    "Plate",
    "Bowl",
    "Glass",
    "Gong",
    "Steel pan",
    "Wooden box",
    "Air in a vessel",
    "Row of notes",
    "Steel drum",
];

pub const MATERIALS: &[&str] = &[
    "Own",
    "Wood",
    "Bamboo",
    "Steel",
    "Bronze",
    "Aluminium",
    "Glass",
    "Stone",
    "Ice",
    "Plastic",
];

/// How fast a material eats a mode at `f` kHz: `a + b f + c f^2`, in 1/s of amplitude (6.9
/// of them are 60 dB): what holds it, friction inside it, and what grows faster still.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loss(pub f32, pub f32, pub f32);

impl Loss {
    #[inline(always)]
    pub fn at(self, khz: f32) -> f32 {
        self.0 + khz * (self.1 + khz * self.2)
    }
}

/// The materials after "Own".
pub const LOSSES: [Loss; 9] = [
    Loss(0.4, 5.5, 2.2),
    Loss(4.0, 14.0, 3.0),
    Loss(0.2, 0.45, 0.35),
    Loss(0.12, 0.35, 0.5),
    Loss(0.12, 0.4, 0.85),
    Loss(0.35, 0.9, 0.35),
    Loss(3.0, 5.0, 0.9),
    Loss(5.0, 3.0, 1.6),
    Loss(8.0, 22.0, 4.0),
];

/// How a mode moves over its body.
#[derive(Clone, Copy)]
enum Shape {
    /// A bar free at both ends, its `n`th mode.
    Bar(usize),
    /// A tongue held at one end.
    Tongue(usize),
    /// A string's `n`th partial, from its middle to its end.
    String(usize),
    /// A round skin with nodal lines and circles.
    Skin(usize, usize),
    /// A free plate, along a line from its middle to near a corner.
    Plate(usize, usize),
    /// A vessel between its foot and its lip, with so many circles that stand still.
    Rim(usize),
    /// A thin vessel from its foot to its lip: the more parts its lip swings in, the less of
    /// that goes down the wall. (Against the first, which a hand can get hold of anywhere.)
    Lip(usize),
    /// Moves alike everywhere.
    Whole,
}

impl Shape {
    /// Where a skin's edge lies on its Bessel function.
    fn zero(self) -> f64 {
        match self {
            Shape::Skin(m, n) => {
                let known = SKINS.iter().find(|s| (s.1, s.2) == (m, n));
                known.map_or(0.0, |s| s.0)
            }
            _ => 0.0,
        }
    }

    /// What brings a skin's movement to a mean square of 1.
    fn norm(self, zero: f64) -> f64 {
        match self {
            Shape::Skin(0, _) => bessel(1, zero).abs(),
            Shape::Skin(m, _) => bessel(m + 1, zero).abs() * 0.5f64.sqrt(),
            _ => 1.0,
        }
    }

    /// The movement at `place`, 0 the middle and 1 the edge, its mean square over the body 1.
    /// `zero` and `norm` are the shape's own.
    fn at(self, place: f64, zero: f64, norm: f64) -> f64 {
        match self {
            Shape::Bar(n) => free_bar(n + 1, 0.5 - 0.5 * place),
            Shape::Tongue(n) => held_bar(n, 0.35 + 0.65 * place),
            Shape::String(n) => 2f64.sqrt() * (n as f64 * PI * (0.5 - 0.47 * place)).sin(),
            // Even a blow "on the rim" lands on the skin.
            Shape::Skin(m, _) => bessel(m, zero * 0.96 * place) / norm,
            Shape::Plate(m, n) => free_bar(m, 0.5 - 0.47 * place) * free_bar(n, 0.5 - 0.41 * place),
            Shape::Rim(circles) => (0.5 * PI * (1 + 2 * circles) as f64 * (0.25 + 0.75 * place))
                .sin()
                .abs()
                .max(0.05),
            Shape::Lip(n) => (0.4 + 0.6 * place).powi(n as i32),
            Shape::Whole => 1.0,
        }
    }

    /// How much air it moves as a whole, which is how it gets hold of a tube or a vessel: a
    /// skin's modes with nodal lines pump it from side to side and move none.
    fn air(self, zero: f64) -> Option<f64> {
        match self {
            Shape::Skin(0, n) => Some(if n % 2 == 1 { 3.0 } else { -3.0 } / zero),
            Shape::Skin(..) => Some(0.0),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Mode {
    /// Of the body's pitch.
    ratio: f32,
    /// How well it is heard.
    level: f32,
    /// Its loss, times the material's.
    loss: f32,
    shape: Shape,
}

const fn mode(ratio: f32, level: f32, loss: f32, shape: Shape) -> Mode {
    Mode {
        ratio,
        level,
        loss,
        shape,
    }
}

/// A body with everything looked up: what the voices read while they play.
pub struct Body {
    pub modes: usize,
    pub own: Loss,
    /// The mode that is the note.
    pub main: usize,
    /// Whether its modes come in pairs of a pitch, as they do in all that is round.
    pub round: bool,
    /// Whether what it joins is moved by its air.
    pub airy: bool,
    /// How much a wide swing feeds its overtones, and how much it raises the pitch.
    pub feeds: f32,
    pub sharpens: f32,
    /// Which mode feeds which, if not each is fed by the one below it.
    pub climbs: &'static [Climb],
    /// Where it is usually struck and where it is usually joined: 0 its middle, 1 its edge.
    pub usual: f32,
    pub joint: f32,
    /// How long its usual mallet touches it at the hardness of a half, in ms.
    pub contact: f32,
    pub log_ratio: [f32; MODES],
    pub level: [f32; MODES],
    pub loss: [f32; MODES],
    /// Which side a mode leans to, -1 to 1.
    pub pan: [f32; MODES],
    air: [Option<f32>; MODES],
    shape: [[f32; MODES]; PLACES],
}

impl Body {
    fn new(modes: &[Mode], own: Loss) -> Body {
        let modes = &modes[..modes.len().min(MODES)];
        let mut body = Body {
            modes: modes.len(),
            own,
            main: 0,
            round: false,
            airy: false,
            feeds: 0.0,
            sharpens: 0.0,
            climbs: &[],
            usual: 0.3,
            joint: 0.0,
            contact: 1.0,
            log_ratio: [0.0; MODES],
            level: [0.0; MODES],
            loss: [1.0; MODES],
            pan: [0.0; MODES],
            air: [None; MODES],
            shape: [[0.0; MODES]; PLACES],
        };
        body.main = modes
            .iter()
            .position(|m| (m.ratio - 1.0).abs() < 2e-3)
            .unwrap_or(0);
        for (k, m) in modes.iter().enumerate() {
            body.log_ratio[k] = m.ratio.log2();
            body.level[k] = m.level;
            body.loss[k] = m.loss;
            let zero = m.shape.zero();
            let norm = m.shape.norm(zero);
            body.air[k] = m.shape.air(zero).map(|x| x as f32);
            if k != body.main {
                body.pan[k] = [-0.55, 0.7, -0.8, 0.45, -0.65, 0.85, -0.4, 0.6][k % 8];
            }
            for (place, row) in body.shape.iter_mut().enumerate() {
                row[k] = m.shape.at(place as f64 / (PLACES - 1) as f64, zero, norm) as f32;
            }
        }
        body
    }

    /// Struck and joined at these places, by a mallet that stays on it for so many ms.
    fn touched(mut self, usual: f32, joint: f32, contact: f32) -> Body {
        (self.usual, self.joint, self.contact) = (usual, joint, contact);
        self
    }

    fn round(mut self) -> Body {
        self.round = true;
        self
    }

    fn airy(mut self) -> Body {
        self.airy = true;
        self
    }

    fn swings(mut self, feeds: f32, sharpens: f32) -> Body {
        (self.feeds, self.sharpens) = (feeds, sharpens);
        self
    }

    fn climbs(mut self, climbs: &'static [Climb]) -> Body {
        self.climbs = climbs;
        self
    }

    /// The modes' movement at `place`, 0 to 1.
    pub fn shape_at(&self, place: f32, out: &mut [f32; MODES]) {
        let at = place.max(0.0).min(1.0) * (PLACES - 1) as f32;
        let i = (at as usize).min(PLACES - 2);
        let f = at - i as f32;
        let (a, b) = (&self.shape[i], &self.shape[i + 1]);
        for k in 0..MODES {
            out[k] = a[k] + f * (b[k] - a[k]);
        }
    }

    /// The hold that another body has on it at `place`; one that is `airy` holds a skin by the
    /// air it moves.
    pub fn joint_at(&self, place: f32, airy: bool, out: &mut [f32; MODES]) {
        self.shape_at(place, out);
        if airy {
            for (out, air) in out.iter_mut().zip(&self.air) {
                *out = air.unwrap_or(*out);
            }
        }
    }
}

/// A setting from 0 to 1 as a place on a body: a half is the `usual` one.
pub fn place(usual: f32, setting: f32) -> f32 {
    if setting < 0.5 {
        usual * 2.0 * setting
    } else {
        usual + (1.0 - usual) * (2.0 * setting - 1.0)
    }
}

/// How the high modes of a steel drum grow out of the note: the note turns into its octave, that
/// into the one above, and these two with the note into 5, 6 and 8 times it.
const CLIMBS: [Climb; 5] = [
    Climb {
        modes: [0, 4, 0],
        much: 3.9,
    },
    Climb {
        modes: [4, 12, 4],
        much: 7.3,
    },
    Climb {
        modes: [12, 11, 12],
        much: 6.3,
    },
    Climb {
        modes: [12, 6, 0],
        much: 0.97,
    },
    Climb {
        modes: [12, 7, 4],
        much: 0.052,
    },
];

/// The bodies of [`BODIES`], built once for all voices.
pub fn bodies() -> &'static [Body] {
    static TABLES: OnceLock<Vec<Body>> = OnceLock::new();
    TABLES.get_or_init(build)
}

/// A bar cut into an arch: the maker files the first overtones into tune, the rest fall where
/// they do.
fn filed(ratios: &[f32], levels: &[f32], losses: &[f32]) -> Vec<Mode> {
    let modes = ratios.iter().zip(levels).zip(losses).enumerate();
    modes
        .map(|(k, ((ratio, level), loss))| mode(*ratio, *level, *loss, Shape::Bar(k + 1)))
        .collect()
}

fn build() -> Vec<Body> {
    use Shape::*;
    // Losses as measured on instruments that ring in a hall: rosewood at 520 Hz takes two
    // seconds for 60 dB and a twelfth of that two octaves up, aluminium thirteen.
    // Nobody hits a bar on its middle line, so it twists as well, and wood stops that at once:
    // the knock in the stroke.
    let twists = |mut bar: Vec<Mode>, twists: [f32; 2]| {
        bar.extend(twists.map(|ratio| mode(ratio, 0.6, 3.0, Whole)));
        bar
    };
    let marimba = filed(
        &[1.0, 4.0, 9.9, 18.6, 29.5, 42.0],
        &[1.0, 0.9, 0.9, 0.7, 0.5, 0.35],
        &[1.0, 1.0, 1.1, 1.2, 1.2, 1.2],
    );
    let marimba = twists(marimba, [5.3, 11.9]);
    // (The cord that a vibraphone's bars hang on holds the two modes that are in tune where
    // they stand still, and the others where they do not.)
    let vibraphone = filed(
        &[1.0, 4.0, 10.0, 17.7, 24.2, 33.6],
        &[1.0, 0.7, 0.6, 0.45, 0.35, 0.3],
        &[1.0, 1.1, 4.5, 5.0, 5.0, 5.0],
    );
    let xylophone = filed(
        &[1.0, 3.0, 6.2, 11.4, 17.1, 23.4],
        &[1.0, 1.0, 1.0, 0.8, 0.6, 0.5],
        &[1.0, 1.0, 1.0, 1.1, 1.1, 1.1],
    );
    let xylophone = twists(xylophone, [8.5, 14.9]);
    let free: Vec<Mode> = (1..=12)
        .map(|n| mode(bar_ratio(n), bar_ratio(n).powf(-0.2), 1.0, Bar(n)))
        .collect();
    let tongue = [
        mode(1.0, 1.0, 1.0, Tongue(1)),
        mode(6.0, 0.6, 1.6, Tongue(2)),
        mode(16.2, 0.45, 1.8, Tongue(3)),
        mode(31.0, 0.25, 1.8, Tongue(4)),
    ];
    // A music box's tooth has lead under its tip, which draws the overtones down to near the
    // note's second and third octave.
    let tooth = [
        mode(1.0, 1.0, 1.0, Tongue(1)),
        mode(4.02, 0.8, 1.0, Tongue(2)),
        mode(8.1, 0.7, 0.9, Tongue(3)),
        mode(14.6, 0.4, 1.0, Tongue(4)),
    ];
    let string: Vec<Mode> = (1..=MODES)
        .map(|n| {
            let (k, stiff) = (n as f32, 0.000_12);
            let ratio = k * ((1.0 + stiff * k * k) / (1.0 + stiff)).sqrt();
            mode(ratio, k.powf(-0.15), 1.0, String(n))
        })
        .collect();
    // Air in a tube: its end gives the highs away sooner. One closed at the end has every
    // other harmonic; those of the tube under a bar are short of breath above the fourth.
    let tube = |step: usize, count: usize| -> Vec<Mode> {
        (0..count)
            .map(|k| {
                let n = (1 + step * k) as f32;
                mode(n, n.powf(0.3), 1.0, Whole)
            })
            .collect()
    };
    let skin: Vec<Mode> = SKINS
        .iter()
        .map(|&(zero, m, n)| {
            let (level, loss) = match m {
                0 => (1.0, 1.25),
                1 => (0.6, 1.0),
                _ => (0.7 / m as f32, 0.9),
            };
            mode((zero / SKINS[0].0) as f32, level, loss, Skin(m, n))
        })
        .collect();
    let mut plates: Vec<(f64, usize, usize)> = (0..12)
        .flat_map(|m| (0..12).map(move |n| (free_plate(m, n, 1.37), m, n)))
        .filter(|(f, _, _)| *f > 0.0)
        .collect();
    plates.sort_by(|a, b| a.0.total_cmp(&b.0));
    let plate: Vec<Mode> = plates
        .iter()
        .take(MODES)
        .map(|&(f, m, n)| {
            let ratio = (f / plates[0].0) as f32;
            mode(ratio, ratio.powf(-0.2), 1.0, Plate(m, n))
        })
        .collect();
    // A thick bowl of bronze, and a thin glass, whose lips swing in four parts, six, eight.
    let rims = |modes: &[(f32, f32)]| -> Vec<Mode> {
        let rims = modes.iter();
        rims.enumerate()
            .map(|(n, &(ratio, level))| mode(ratio, level, 1.0, Lip(n)))
            .collect()
    };
    let bowl = rims(&[
        (1.0, 1.0),
        (2.77, 0.9),
        (5.18, 0.6),
        (8.16, 0.4),
        (11.66, 0.28),
        (15.64, 0.2),
        (19.99, 0.14),
        (24.8, 0.1),
    ]);
    let glass = rims(&[
        (1.0, 1.0),
        (2.32, 0.8),
        (4.25, 0.6),
        (6.63, 0.45),
        (9.38, 0.3),
        (12.6, 0.22),
        (16.2, 0.15),
        (20.3, 0.1),
    ]);
    // A gong with a boss: the note, its octave near by, and a crowd that the swing feeds. The
    // modes four apart are the note apart, so that its swing goes from one to the next.
    let gong: Vec<Mode> = (0..MODES)
        .map(|k| {
            let (row, lane) = ((k / 4) as f32, k % 4);
            // Fixed, scattered: no law fits a hammered plate.
            let scatter = ((k * 37 % 29) as f32 / 29.0 - 0.5) * 0.12;
            let ratio = [1.0, 1.52, 1.74, 1.31][lane] + row + if k == 0 { 0.0 } else { scatter };
            match k {
                0 => mode(1.0, 1.0, 1.0, Rim(0)),
                4 => mode(2.0, 0.9, 1.1, Rim(0)),
                _ => mode(ratio, 0.55 * ratio.powf(-0.35), 1.3, Rim(k % 3)),
            }
        })
        .collect();
    // A pan's note is hammered until its first modes are harmonics, in the first of each four;
    // beside them the shell and its other notes, which answer.
    let pan = [
        mode(1.0, 1.0, 1.0, Whole),
        mode(1.498, 0.12, 0.8, Whole),
        mode(3.55, 0.07, 1.8, Skin(3, 1)),
        mode(4.72, 0.06, 2.0, Skin(4, 1)),
        mode(2.002, 1.0, 0.8, Skin(1, 1)),
        mode(2.52, 0.06, 1.2, Whole),
        mode(5.02, 0.16, 1.8, Skin(2, 1)),
        mode(6.03, 0.15, 2.0, Skin(3, 1)),
        mode(3.006, 0.22, 1.1, Skin(1, 1)),
        mode(6.9, 0.06, 2.0, Skin(3, 1)),
        mode(8.04, 0.14, 2.1, Skin(2, 2)),
        mode(9.3, 0.05, 2.2, Skin(3, 2)),
        mode(4.02, 1.0, 1.0, Skin(2, 1)),
        mode(7.45, 0.05, 2.2, Skin(4, 1)),
        mode(10.4, 0.05, 2.3, Skin(5, 1)),
        mode(12.2, 0.05, 2.4, Skin(3, 2)),
        // (What sizzles in the stroke is steel that belongs to no note.)
        mode(14.3, 0.09, 2.2, Skin(1, 3)),
        mode(16.9, 0.08, 2.2, Skin(2, 3)),
        mode(19.4, 0.08, 2.0, Skin(4, 2)),
        mode(22.7, 0.07, 2.0, Skin(0, 3)),
        mode(26.1, 0.07, 1.8, Skin(3, 3)),
        mode(30.8, 0.06, 1.8, Skin(5, 2)),
        mode(35.5, 0.05, 1.6, Skin(1, 4)),
        mode(41.2, 0.05, 1.6, Skin(6, 1)),
    ];
    // The same out of an oil drum, played with rubber. Its octave and the one above that are
    // hardly struck: the note's own swing feeds them (CLIMBS), so they bloom after the stroke
    // and are gone before the note. What belongs to no octave is soft; a loud fifth would be
    // heard as the melody. (In the first of each four: 1, 2, 3 and 4 times the note.)
    let drum = [
        mode(1.0, 1.0, 0.91, Whole),
        mode(1.498, 0.0026, 7.0, Whole),
        mode(2.31, 0.018, 0.3, Skin(1, 1)),
        mode(2.57, 0.004, 2.8, Skin(1, 1)),
        mode(2.001, 1.1, 1.7, Skin(1, 1)),
        mode(0.81, 0.004, 1.9, Whole),
        mode(5.01, 1.0, 4.6, Skin(2, 1)),
        mode(6.01, 0.0073, 1.2, Skin(3, 1)),
        mode(2.985, 0.32, 0.47, Skin(1, 1)),
        mode(4.6, 0.037, 2.0, Skin(2, 1)),
        mode(7.0, 0.032, 7.0, Skin(3, 1)),
        mode(8.03, 0.21, 3.0, Skin(2, 2)),
        mode(4.004, 0.73, 2.0, Skin(2, 1)),
        mode(9.0, 0.15, 0.81, Skin(3, 2)),
        mode(10.4, 0.011, 0.95, Skin(5, 1)),
        mode(12.2, 0.06, 0.97, Skin(3, 2)),
        mode(13.9, 0.1, 0.3, Skin(1, 3)),
        mode(17.9, 0.0094, 0.68, Skin(2, 3)),
    ];
    // A box: the air in it breathes through its hole, then the top and the back, then a crowd.
    let wooden = [
        (1.0, 1.0, 1.0),
        (1.92, 1.0, 1.0),
        (2.25, 0.7, 1.1),
        (3.1, 0.6, 1.0),
        (3.74, 0.5, 1.1),
        (4.52, 0.6, 1.0),
        (5.13, 0.45, 1.0),
        (5.95, 0.5, 1.1),
        (6.88, 0.4, 1.0),
        (7.71, 0.45, 1.1),
        (8.94, 0.4, 1.0),
        (10.3, 0.35, 1.0),
        (11.9, 0.3, 1.0),
        (13.8, 0.28, 1.0),
        (16.1, 0.24, 1.0),
        (18.9, 0.2, 1.0),
    ]
    .map(|(ratio, level, loss)| mode(ratio, level, loss, Whole));
    // A vessel's neck and belly, and the first standing waves in it.
    let vessel = [
        mode(1.0, 1.0, 1.0, Whole),
        mode(4.6, 0.35, 2.0, Whole),
        mode(6.3, 0.25, 2.0, Whole),
        mode(9.7, 0.15, 2.0, Whole),
    ];
    // Other notes on the same shell: a scale without half steps, an octave down to one up.
    let row = [
        -12.0, -5.0, -2.0, 0.0, 2.0, 3.0, 5.0, 7.0, 10.0, 12.0, 14.0, 19.0,
    ]
    .map(|key: f32| {
        // (The note itself is there as well, a hair away from in tune.)
        let ratio = ((key + if key == 0.0 { 0.03 } else { 0.0 }) / 12.0).exp2();
        mode(ratio, 1.0, 1.0, Whole)
    });

    // In the order of BODIES.
    vec![
        Body::new(&marimba, Loss(0.4, 5.5, 2.2)).touched(0.17, 0.0, 0.44),
        Body::new(&vibraphone, Loss(0.12, 0.4, 0.85)).touched(0.17, 0.0, 0.4),
        Body::new(&xylophone, Loss(0.4, 4.8, 0.9)).touched(0.2, 0.0, 0.16),
        Body::new(&free, Loss(0.2, 0.45, 0.35)).touched(0.12, 0.0, 0.12),
        Body::new(&tongue, Loss(0.8, 1.6, 1.0)).touched(0.9, 0.05, 0.2),
        Body::new(&tooth, Loss(0.9, 0.12, 0.02)).touched(0.9, 0.05, 0.14),
        Body::new(&string, Loss(0.5, 0.9, 0.35))
            .touched(0.72, 0.94, 0.24)
            .swings(0.15, 1.0),
        Body::new(&tube(1, 8), Loss(9.0, 22.0, 9.0))
            .touched(0.5, 0.5, 0.32)
            .airy(),
        Body::new(&tube(2, 4), Loss(9.0, 22.0, 9.0))
            .touched(0.5, 0.5, 0.32)
            .airy(),
        Body::new(&skin, Loss(3.0, 9.0, 5.0))
            .touched(0.35, 0.0, 0.64)
            .swings(0.3, 1.0),
        Body::new(&plate, Loss(0.6, 0.9, 0.5))
            .touched(0.55, 0.3, 0.16)
            .swings(0.6, 0.5),
        Body::new(&bowl, Loss(0.1, 0.3, 0.45))
            .touched(0.75, 0.75, 0.56)
            .round(),
        Body::new(&glass, Loss(0.5, 0.8, 0.35))
            .touched(0.75, 0.75, 0.14)
            .round(),
        Body::new(&gong, Loss(0.16, 0.5, 0.7))
            .touched(0.75, 0.3, 1.2)
            .swings(1.0, -0.4),
        Body::new(&pan, Loss(1.8, 1.4, 0.8))
            .touched(0.35, 1.0, 0.32)
            .swings(1.0, 0.0),
        Body::new(&wooden, Loss(14.0, 26.0, 8.0)).touched(0.5, 0.5, 0.32),
        Body::new(&vessel, Loss(10.0, 40.0, 20.0))
            .touched(0.5, 0.5, 0.32)
            .airy(),
        Body::new(&row, Loss(1.2, 1.0, 0.8)).touched(0.5, 0.5, 0.32),
        Body::new(&drum, Loss(1.4, 13.0, 0.034))
            .touched(0.35, 1.0, 0.32)
            .swings(1.0, 0.0)
            .climbs(&CLIMBS),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_body_has_its_note_and_moves_where_it_is_touched() {
        assert_eq!(bodies().len(), BODIES.len());
        assert_eq!(JOINED[1..], *BODIES);
        assert_eq!(LOSSES.len() + 1, MATERIALS.len());
        for (zero, m, n) in SKINS {
            assert!(bessel(m, zero).abs() < 1e-6, "{m} {n}");
        }
        for (body, name) in bodies().iter().zip(BODIES) {
            assert!(body.log_ratio[body.main].abs() < 0.01, "{name}");
            let mut shape = [0.0; MODES];
            body.shape_at(body.usual, &mut shape);
            assert!(shape[body.main].abs() > 0.3, "{name}: {}", shape[body.main]);
            for airy in [false, true] {
                body.joint_at(body.joint, airy, &mut shape);
                assert!(shape[body.main].abs() > 0.1, "{name}: joint");
            }
            assert!(shape.iter().all(|x| x.is_finite()));
        }
    }
}
