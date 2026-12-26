//! What a beast does with its throat: a call is a row of poses, from one to the next.
//!
//! Half of what tells a wolf from a dog is not in its throat but in how breath, pitch and
//! mouth go: a howl leaps up, stands and sinks, a bark is over before the ear has a pitch of
//! it. Each pose here says how hard it blows, how far it is from the note, and where the
//! mouth is from where the settings have it. A key that is held keeps the call at its
//! `hold`, where it wavers; one that is let go goes on to its end from wherever it is, which
//! makes a short howl a bark by itself. The times and arches were read off recordings.

/// The parts of a pose.
pub const PUSH: usize = 0;
pub const PITCH: usize = 1;
pub const MOUTH: usize = 2;
pub const TONGUE: usize = 3;
pub const ARCH: usize = 4;
pub const LIPS: usize = 5;
pub const RASP: usize = 6;
pub const THIN: usize = 7;
pub const PRESS: usize = 8;
pub const SHAKE: usize = 9;
pub const NOSE: usize = 10;
pub const SHUT: usize = 11;
pub const PLACE: usize = 12;
pub const PARTS: usize = 13;

pub type Pose = [f32; PARTS];
pub const REST: Pose = [0.0; PARTS];

/// How the way to a pose is gone: evenly eased, or at once and then slowly.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Way {
    Eased,
    Fast,
}

/// A pose and the seconds it takes to get there.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub time: f32,
    pub pose: Pose,
    pub way: Way,
}

/// `time` seconds to a push of `push` (1 is all the setting has), `pitch` semitones from the note.
pub const fn to(time: f32, push: f32, pitch: f32) -> Key {
    let mut pose = REST;
    pose[PUSH] = push;
    pose[PITCH] = pitch;
    Key {
        time,
        pose,
        way: Way::Eased,
    }
}

macro_rules! parts {
    ($($name:ident $part:ident),*) => {
        $(pub const fn $name(mut self, x: f32) -> Key {
            self.pose[$part] = x;
            self
        })*
    };
}

impl Key {
    parts! {
        mouth MOUTH, tongue TONGUE, arch ARCH, lips LIPS, rasp RASP, thin THIN, press PRESS,
        shake SHAKE, nose NOSE
    }
    /// The way is shut by so much, `place` from the larynx (0) to the lips (1).
    pub const fn shut(mut self, shut: f32, place: f32) -> Key {
        self.pose[SHUT] = shut;
        self.pose[PLACE] = place;
        self
    }
    pub const fn fast(mut self) -> Key {
        self.way = Way::Fast;
        self
    }
}

/// A call. `hold` is the key it stays at while the note is held, for `stay` seconds when it
/// goes through by itself.
pub struct Call {
    pub keys: &'static [Key],
    pub hold: usize,
    pub stay: f32,
    /// Seconds to the next one, and how that differs: semitones, and times as hard.
    pub gap: f32,
    pub next: (f32, f32),
    /// Shakes a second, for keys that shake.
    pub rate: f32,
    /// How far pitch (semitones) and push waver.
    pub waver: (f32, f32),
}

/// The names, in the order of the setting.
pub const NAMES: &[&str] = &[
    "Held note",
    "Howl",
    "Bark",
    "Growl",
    "Roar",
    "Whinny",
    "Caw",
    "Gull",
    "Hoot",
    "Bird song",
    "Croak",
    "Squeak",
    "Whale",
    "Grunt",
    "Moan",
    "Breathing",
    "Laugh",
    "Cry",
    "Scream",
    "Talk",
    "Meow",
];
pub const SONG: usize = 9;
pub const TALK: usize = 19;

const fn call(keys: &'static [Key], hold: usize, stay: f32, gap: f32) -> Call {
    Call {
        keys,
        hold,
        stay,
        gap,
        next: (0.0, 1.0),
        rate: 6.0,
        waver: (0.05, 0.05),
    }
}

/// By number; bird song and talk make theirs up as they go.
pub static CALLS: [Call; 21] = [
    call(
        &[
            to(0.0, 0.25, -0.3),
            to(0.07, 1.0, 0.0).fast(),
            to(0.12, 0.0, -0.4),
        ],
        1,
        0.8,
        0.25,
    ),
    // Up to a low note, a leap over the break, long and level, and down again.
    Call {
        waver: (0.35, 0.08),
        ..call(
            &[
                to(0.0, 0.25, -8.0).mouth(-0.35).lips(-0.3).thin(0.2),
                to(0.16, 0.7, -5.0).mouth(-0.2).lips(-0.2).rasp(0.12),
                to(0.05, 0.85, -0.5).lips(-0.1).thin(0.35),
                to(0.45, 1.0, 0.6).mouth(0.05).thin(0.2),
                to(0.5, 0.95, 0.0).thin(0.2),
                to(0.8, 0.8, -1.2).mouth(-0.1).lips(-0.1).thin(0.25),
                to(0.55, 0.45, -5.0).mouth(-0.25).lips(-0.25).thin(0.4),
                to(0.18, 0.0, -9.0).mouth(-0.35).lips(-0.3).thin(0.6),
            ],
            4,
            1.6,
            1.2,
        )
    },
    // The jaw snaps open and shut; the pitch goes over an arch.
    Call {
        next: (0.3, 1.0),
        ..call(
            &[
                to(0.0, 0.2, -5.0).mouth(-0.45).rasp(0.3),
                to(0.018, 1.15, 3.0).mouth(0.05).rasp(0.45).fast(),
                to(0.04, 1.2, 4.0).mouth(0.3).rasp(0.35),
                to(0.055, 0.9, -1.0).mouth(0.1).rasp(0.4),
                to(0.05, 0.3, -7.0).mouth(-0.25).rasp(0.3),
                to(0.04, 0.0, -9.0).mouth(-0.45),
            ],
            2,
            0.0,
            0.3,
        )
    },
    // Behind shut teeth, on and on.
    Call {
        waver: (0.9, 0.22),
        ..call(
            &[
                to(0.0, 0.2, -3.0).mouth(-0.2).rasp(0.2),
                to(0.35, 0.8, 0.0).mouth(-0.1).rasp(0.4),
                to(0.5, 1.0, 1.5).mouth(0.05).rasp(0.5),
                to(0.45, 0.3, -2.0).mouth(-0.15).rasp(0.35),
                to(0.2, 0.0, -4.0).mouth(-0.25),
            ],
            2,
            0.7,
            0.6,
        )
    },
    // The mouth opens into it, the voice breaks up at the height, and all sinks back.
    Call {
        next: (-1.0, 0.92),
        waver: (0.7, 0.12),
        ..call(
            &[
                to(0.0, 0.25, -5.0).mouth(-0.4).lips(-0.2).rasp(0.1),
                to(0.22, 0.9, 2.0).mouth(0.0).rasp(0.3),
                to(0.22, 1.2, 5.0).mouth(0.35).lips(0.2).rasp(0.65),
                to(0.45, 1.1, 1.0).mouth(0.3).lips(0.1).rasp(0.75),
                to(0.55, 0.8, -4.0).mouth(0.05).rasp(0.6),
                to(0.45, 0.35, -8.0).mouth(-0.25).lips(-0.2).rasp(0.35),
                to(0.2, 0.0, -11.0).mouth(-0.4),
            ],
            3,
            0.35,
            0.7,
        )
    },
    // A scream that sinks in shudders and ends in breath.
    Call {
        rate: 12.5,
        waver: (0.4, 0.08),
        ..call(
            &[
                to(0.0, 0.3, -7.0).mouth(-0.2).rasp(0.2),
                to(0.09, 1.1, 1.0).mouth(0.15).rasp(0.12).fast(),
                to(0.3, 1.15, 2.0).mouth(0.25).rasp(0.1).shake(0.1),
                to(0.55, 1.05, -0.5).mouth(0.2).rasp(0.18).shake(0.7),
                to(0.7, 0.85, -5.0).mouth(0.05).rasp(0.25).shake(0.95),
                to(0.5, 0.6, -10.0)
                    .mouth(-0.1)
                    .rasp(0.3)
                    .shake(1.0)
                    .nose(0.3),
                to(0.35, 0.35, -13.0)
                    .mouth(-0.25)
                    .press(-0.25)
                    .shake(0.8)
                    .nose(0.5),
                to(0.25, 0.0, -15.0)
                    .mouth(-0.3)
                    .press(-0.4)
                    .shake(0.4)
                    .nose(0.6),
            ],
            3,
            0.15,
            0.8,
        )
    },
    // Out at once, level and hoarse, and down at the end.
    Call {
        next: (-0.15, 1.0),
        ..call(
            &[
                to(0.0, 0.4, -4.0).mouth(-0.3).rasp(0.35),
                to(0.03, 1.1, 1.0).mouth(0.1).rasp(0.3).fast(),
                to(0.12, 1.1, 1.0).mouth(0.25).rasp(0.35),
                to(0.13, 0.95, -0.7).mouth(0.15).rasp(0.4),
                to(0.06, 0.4, -4.0).mouth(-0.15).rasp(0.4),
                to(0.03, 0.0, -6.0).mouth(-0.3),
            ],
            2,
            0.05,
            0.26,
        )
    },
    // One long call, then a row of short ones that hurry and sink: each a hook.
    Call {
        next: (-0.35, 0.98),
        ..call(
            &[
                to(0.0, 0.3, -6.0).mouth(-0.25).rasp(0.1),
                to(0.05, 1.0, 1.0).mouth(0.05).rasp(0.06).fast(),
                to(0.07, 1.1, 3.0).mouth(0.25).rasp(0.08),
                to(0.09, 0.8, -2.0).mouth(0.05).rasp(0.12),
                to(0.06, 0.0, -9.0).mouth(-0.25),
            ],
            2,
            0.0,
            0.1,
        )
    },
    // Round and hollow; the second half trembles.
    Call {
        rate: 9.0,
        waver: (0.08, 0.05),
        ..call(
            &[
                to(0.0, 0.2, -1.5).mouth(-0.3).lips(-0.3).thin(0.4),
                to(0.09, 1.0, 0.0).mouth(-0.25).lips(-0.3).thin(0.4),
                to(0.35, 0.9, 0.25).mouth(-0.25).lips(-0.3).thin(0.4),
                to(0.16, 0.0, -1.6).mouth(-0.3).lips(-0.35).thin(0.6),
            ],
            2,
            0.12,
            0.22,
        )
    },
    call(&[to(0.0, 0.0, 0.0)], 0, 0.0, 0.3),
    // A row of clicks that climbs through the pouch.
    Call {
        ..call(
            &[
                to(0.0, 0.4, -5.0).mouth(-0.3).rasp(0.2),
                to(0.03, 1.1, -3.0).mouth(-0.1).rasp(0.2).fast(),
                to(0.24, 1.15, 5.0).mouth(0.15).tongue(0.15).rasp(0.25),
                to(0.03, 0.0, 6.0).mouth(-0.2),
            ],
            2,
            0.0,
            0.32,
        )
    },
    // Small, quick and never the same way twice.
    Call {
        next: (0.0, 1.0),
        waver: (0.6, 0.2),
        ..call(
            &[
                to(0.0, 0.3, -3.0).thin(0.3),
                to(0.018, 1.0, 1.0).thin(0.2).fast(),
                to(0.035, 1.0, 2.5).thin(0.2),
                to(0.03, 0.5, -1.0).thin(0.4),
                to(0.012, 0.0, -4.0).thin(0.5),
            ],
            2,
            0.01,
            0.07,
        )
    },
    // Whole breaths long: a moan that climbs, turns and dies in a sigh.
    Call {
        next: (2.0, 1.0),
        waver: (0.5, 0.12),
        rate: 5.0,
        ..call(
            &[
                to(0.0, 0.2, -5.0).mouth(-0.2).thin(0.3),
                to(0.7, 0.85, -2.0).mouth(-0.1).thin(0.2),
                to(0.9, 1.0, 4.0).mouth(0.1).tongue(0.2).thin(0.15),
                to(0.5, 0.95, 7.0).mouth(0.15).tongue(0.35).thin(0.3),
                to(1.1, 0.75, 1.0).mouth(0.0).thin(0.2).shake(0.15),
                to(0.8, 0.35, -7.0).mouth(-0.2).thin(0.2).rasp(0.15),
                to(0.4, 0.0, -10.0).mouth(-0.3),
            ],
            3,
            0.5,
            0.5,
        )
    },
    // A push from the belly against shut lips.
    Call {
        next: (-0.7, 0.95),
        ..call(
            &[
                to(0.0, 0.3, -2.0)
                    .mouth(-0.35)
                    .lips(-0.2)
                    .rasp(0.3)
                    .nose(0.5),
                to(0.035, 1.15, 2.5).mouth(-0.05).rasp(0.45).fast(),
                to(0.08, 1.0, 1.0).mouth(0.1).rasp(0.5),
                to(0.13, 0.55, -3.5).mouth(-0.15).rasp(0.45).nose(0.3),
                to(0.09, 0.0, -6.0).mouth(-0.35).nose(0.5),
            ],
            2,
            0.06,
            0.3,
        )
    },
    // Slack all over: the jaw hangs, the breath runs out over dry folds.
    Call {
        next: (0.0, 1.0),
        waver: (0.8, 0.16),
        ..call(
            &[
                to(0.0, 0.15, -3.0).mouth(-0.35).lips(-0.2).press(-0.2),
                to(0.35, 0.7, 0.0).mouth(-0.15).lips(-0.15).rasp(0.12),
                to(0.5, 1.0, 1.8).mouth(0.15).tongue(-0.1).rasp(0.25),
                to(0.7, 0.85, -0.5).mouth(0.05).tongue(0.1).rasp(0.3),
                to(0.7, 0.45, -4.0).mouth(-0.2).rasp(0.4),
                to(0.4, 0.0, -6.0).mouth(-0.35).press(-0.3),
            ],
            2,
            0.5,
            0.7,
        )
    },
    // In through the nose, and out.
    Call {
        waver: (0.6, 0.15),
        ..call(
            &[
                to(0.0, 0.05, -2.0).mouth(-0.3).nose(0.5),
                to(0.55, 0.75, 1.0).mouth(-0.1).nose(0.5).press(0.1),
                to(0.75, 1.0, 2.0).mouth(0.05).nose(0.4).press(0.15),
                to(0.18, 0.05, -1.0).mouth(-0.1).nose(0.3),
                to(0.3, 0.06, 0.0).mouth(-0.1).nose(0.2).press(-0.5),
                to(0.4, 0.75, -2.0).mouth(0.1).lips(-0.2).press(-0.5),
                to(1.1, 0.3, -4.0).mouth(-0.05).lips(-0.3).press(-0.5),
                to(0.3, 0.0, -4.0).mouth(-0.2).press(-0.5),
            ],
            2,
            0.0,
            0.45,
        )
    },
    // Ha: breath first, then the folds, and shut again.
    Call {
        next: (-0.55, 0.94),
        ..call(
            &[
                to(0.0, 0.35, -1.0).mouth(-0.1).press(-0.45),
                to(0.035, 0.9, 2.0).mouth(0.1).press(-0.25),
                to(0.03, 1.1, 2.5).mouth(0.2).rasp(0.06),
                to(0.05, 0.8, 0.0).mouth(0.1),
                to(0.045, 0.3, -2.5).press(-0.4),
                to(0.02, 0.12, -3.0).mouth(-0.1).press(-0.5),
            ],
            2,
            0.0,
            0.03,
        )
    },
    // An arch of a second out of a wide mouth, with a catch of breath after it.
    Call {
        next: (0.4, 1.0),
        waver: (0.5, 0.1),
        ..call(
            &[
                to(0.0, 0.3, -5.0).mouth(-0.2).nose(0.3),
                to(0.13, 0.95, 0.5).mouth(0.15).rasp(0.05),
                to(0.35, 1.1, 2.0).mouth(0.35).tongue(0.05).rasp(0.12),
                to(0.35, 0.9, 0.0).mouth(0.2).rasp(0.12),
                to(0.16, 0.3, -5.0).mouth(-0.1).nose(0.2),
                to(0.05, 0.0, -6.0).mouth(-0.2),
            ],
            2,
            0.3,
            0.32,
        )
    },
    // All at once, over the edge, and held there.
    Call {
        waver: (0.6, 0.1),
        ..call(
            &[
                to(0.0, 0.5, -6.0).mouth(-0.1).rasp(0.2),
                to(0.06, 1.15, 1.0).mouth(0.3).rasp(0.15).fast(),
                to(0.25, 1.25, 3.0).mouth(0.45).rasp(0.3),
                to(0.5, 1.2, 2.0).mouth(0.4).rasp(0.38),
                to(0.45, 0.9, -3.0).mouth(0.2).rasp(0.35),
                to(0.2, 0.0, -9.0).mouth(-0.1),
            ],
            3,
            0.3,
            0.5,
        )
    },
    call(&[to(0.0, 0.0, 0.0)], 0, 0.0, 0.4),
    // The mouth opens from ee to ah and shuts to oo.
    Call {
        waver: (0.3, 0.06),
        ..call(
            &[
                to(0.0, 0.25, -4.0)
                    .mouth(-0.35)
                    .tongue(0.4)
                    .arch(0.3)
                    .nose(0.6),
                to(0.12, 0.8, -0.5)
                    .mouth(-0.2)
                    .tongue(0.35)
                    .arch(0.25)
                    .nose(0.1),
                to(0.22, 1.0, 2.0).mouth(0.3).tongue(0.0),
                to(0.3, 0.9, 0.5).mouth(0.15).tongue(-0.2),
                to(0.28, 0.5, -3.0)
                    .mouth(-0.25)
                    .tongue(-0.25)
                    .arch(0.1)
                    .lips(-0.35),
                to(0.08, 0.0, -5.0).mouth(-0.35).lips(-0.4),
            ],
            2,
            0.15,
            0.6,
        )
    },
];
