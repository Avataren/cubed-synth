//! The song's beat, as the nodes and effects of a patch are told it before every block: how
//! fast it goes, where in the song the block begins, and whether a song runs at all.
//!
//! A beat is a quarter note. What follows the tempo works out its place from the numbers here
//! and never adds up what it has played, so nothing drifts, however long the song is and
//! however it is cut into blocks. The host knows of a change before the block is rendered: a
//! row with another tempo, a loop that goes back or the start of the song in the middle of a
//! block is a [turn](Beat::then) on its own frame.
//!
//! While no song runs the beat goes on at the tempo that is set, from where the song was left,
//! so that what stands on the beat has one all the same, and all voices the same one. It says
//! that it [does not run](Beat::runs), for what would rather start with the key then.

/// The tempo where nobody has set one.
pub const DEFAULT_BPM: f64 = 120.0;

/// The note values a step, a cycle or an echo can last: one list for every node that has a
/// choice of them, so that the choice looks the same everywhere. A patch keeps the index: the
/// list may only grow at its end.
///
/// A bar has four quarters here, as it has in the names: a whole note is `1/1`, whatever the
/// meter of the song.
pub const NOTE_VALUES: &[&str] = &[
    "8 bars",
    "4 bars",
    "2 bars",
    "1/1",
    "1/1 dotted",
    "1/1 triplet",
    "1/2",
    "1/2 dotted",
    "1/2 triplet",
    "1/4",
    "1/4 dotted",
    "1/4 triplet",
    "1/8",
    "1/8 dotted",
    "1/8 triplet",
    "1/16",
    "1/16 dotted",
    "1/16 triplet",
    "1/32",
    "1/32 dotted",
    "1/32 triplet",
];

/// The index of `1/16` in [`NOTE_VALUES`].
pub const SIXTEENTH: usize = 15;
/// The index of `1/8`.
pub const EIGHTH: usize = 12;
/// The index of `1/8 dotted`.
pub const DOTTED_EIGHTH: usize = 13;
/// The index of `1/1`: a bar.
pub const WHOLE: usize = 3;

/// How many beats a note value lasts, by its index in [`NOTE_VALUES`].
pub fn beats_of(value: usize) -> f64 {
    match value.min(NOTE_VALUES.len() - 1) {
        0 => 32.0,
        1 => 16.0,
        2 => 8.0,
        value => {
            let (halvings, kind) = ((value - WHOLE) / 3, (value - WHOLE) % 3);
            let plain = 4.0 / (1u32 << halvings) as f64;
            plain * [1.0, 1.5, 2.0 / 3.0][kind]
        }
    }
}

/// How long an echo of a note value takes to come, in seconds, on a line that is no longer than
/// `longest`: a note that is longer is halved until it fits, so that its echoes still fall on the
/// beat.
pub fn echo_seconds(value: usize, bpm: f64, longest: f64) -> f64 {
    let mut seconds = beats_of(value) * 60.0 / bpm;
    // (By a thousandth it may be longer: a tempo is not always written to the last digit.)
    while seconds > longest * 1.001 {
        seconds *= 0.5;
    }
    seconds.min(longest)
}

/// The song's beat over a block. See the module's docs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beat {
    now: Stretch,
    /// What it is from a later frame of the block on.
    turn: Option<(u32, Stretch)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Stretch {
    bpm: f64,
    /// The part of a beat that a frame lasts.
    pace: f64,
    /// Beats from the start of the song to the first frame.
    place: f64,
    /// The place is one that was worked out: who only says a tempo leaves it open, and it goes
    /// on from where it was.
    placed: bool,
    runs: bool,
}

impl Stretch {
    fn new(bpm: f64, place: f64, rate: f32, runs: bool) -> Stretch {
        let bpm = if bpm.is_finite() && bpm > 0.0 {
            bpm.clamp(1.0, 2000.0)
        } else {
            DEFAULT_BPM
        };
        Stretch {
            bpm,
            // (`max` also turns NaN into 1.)
            pace: bpm / (60.0 * (rate as f64).max(1.0)),
            place: if place.is_finite() { place } else { 0.0 },
            placed: runs,
            runs,
        }
    }

    fn after(self, frames: usize) -> Stretch {
        Stretch {
            place: self.place + frames as f64 * self.pace,
            ..self
        }
    }
}

impl Default for Beat {
    fn default() -> Beat {
        Beat::standing(DEFAULT_BPM, 48_000.0)
    }
}

impl Beat {
    /// A song runs: `place` beats from its start at the block's first frame, at `bpm` beats a
    /// minute as they are heard, of which there are `rate` frames a second.
    pub fn running(bpm: f64, place: f64, rate: f32) -> Beat {
        Beat {
            now: Stretch::new(bpm, place, rate, true),
            turn: None,
        }
    }

    /// No song runs, and this is the tempo that is set. The place is left open: it goes on from
    /// where it was (see [`BeatClock`]).
    pub fn standing(bpm: f64, rate: f32) -> Beat {
        Beat {
            now: Stretch::new(bpm, 0.0, rate, false),
            turn: None,
        }
    }

    /// What a node goes by until it is told a beat.
    pub(crate) fn untold(rate: f32) -> Beat {
        Beat::standing(DEFAULT_BPM, rate)
    }

    /// From this frame of the block on it is `next`, whose place is counted there. One turn
    /// fits in a block: the first one asked for stays.
    pub fn then(mut self, frame: usize, next: Beat) -> Beat {
        if frame == 0 {
            return next;
        }
        self.turn = self.turn.or(Some((frame as u32, next.now)));
        self
    }

    fn at(&self, frame: usize) -> (usize, &Stretch) {
        match &self.turn {
            Some((from, next)) if frame >= *from as usize => (*from as usize, next),
            _ => (0, &self.now),
        }
    }

    /// Beats a minute at a frame of the block.
    pub fn bpm(&self, frame: usize) -> f64 {
        self.at(frame).1.bpm
    }

    /// Whether a song runs there.
    pub fn runs(&self, frame: usize) -> bool {
        self.at(frame).1.runs
    }

    /// Beats from the start of the song to a frame of the block.
    pub fn place(&self, frame: usize) -> f64 {
        let (from, stretch) = self.at(frame);
        stretch.after(frame - from).place
    }

    /// The part of a beat that a frame lasts there.
    pub fn pace(&self, frame: usize) -> f64 {
        self.at(frame).1.pace
    }

    /// The next frame after `frame` from which it is something else, if there is one.
    pub fn next_turn(&self, frame: usize) -> Option<usize> {
        let at = self.turn.map(|(at, _)| at as usize);
        at.filter(|at| *at > frame)
    }

    /// The beat of the block that begins `frames` frames later.
    pub fn after(&self, frames: usize) -> Beat {
        let (from, stretch) = self.at(frames);
        Beat {
            now: stretch.after(frames - from),
            turn: (self.next_turn(frames).zip(self.turn))
                .map(|(at, (_, next))| ((at - frames) as u32, next)),
        }
    }

    /// The beat of the block that began `frames` frames ago, if it was all along what it is at
    /// the first frame.
    pub fn before(&self, frames: usize) -> Beat {
        let place = self.now.place - frames as f64 * self.now.pace;
        Beat {
            now: Stretch { place, ..self.now },
            turn: None,
        }
    }

    /// Whether another beat begins where this one does and as fast: if not, something turned
    /// between two blocks.
    pub fn begins_as(&self, other: &Beat) -> bool {
        let (a, b) = (self.now, other.now);
        let placed = a.placed && b.placed;
        a.bpm == b.bpm && a.runs == b.runs && !(placed && (a.place - b.place).abs() > SAME_PLACE)
    }

    /// This over the first `frames` frames, and then `next`: the beat of two blocks as one. Where
    /// `next` only goes on there is no turn between them.
    pub fn and_then(self, frames: usize, next: Beat) -> Beat {
        if !self.after(frames).begins_as(&next) {
            return self.then(frames, next);
        }
        match next.turn {
            Some((at, turn)) if self.turn.is_none() => Beat {
                turn: Some((at + frames as u32, turn)),
                ..self
            },
            _ => self,
        }
    }

    /// The beat as numbers, for a host that has to send it somewhere: beats a minute, the place, 1
    /// if a song runs, and the same behind the frame of the turn, or that frame as 0 if there is
    /// none.
    pub fn to_words(&self) -> [f64; BEAT_WORDS] {
        let of = |s: &Stretch| [s.bpm, s.place, s.runs as u8 as f64];
        let [bpm, place, runs] = of(&self.now);
        let (at, turn) = self.turn.unwrap_or((0, self.now));
        let [then, there, goes] = of(&turn);
        [bpm, place, runs, at as f64, then, there, goes]
    }

    /// What [`to_words`](Self::to_words) made, for `rate` frames a second.
    pub fn from_words(words: &[f64; BEAT_WORDS], rate: f32) -> Beat {
        let [bpm, place, runs, at, then, there, goes] = *words;
        let of = |bpm, place, runs: f64| {
            let mut beat = Beat::running(bpm, place, rate);
            beat.now.runs = runs != 0.0;
            beat
        };
        let beat = of(bpm, place, runs);
        match at as u32 {
            0 => beat,
            at => beat.then(at as usize, of(then, there, goes)),
        }
    }

    /// The same block at `factor` times the frames a second.
    pub(crate) fn at_factor(mut self, factor: usize) -> Beat {
        self.now.pace /= factor as f64;
        if let Some((at, turn)) = &mut self.turn {
            *at *= factor as u32;
            turn.pace /= factor as f64;
        }
        self
    }

    /// The same without a song running.
    fn left(mut self) -> Beat {
        self.now.runs = false;
        self
    }
}

/// How many numbers a beat is ([`Beat::to_words`]).
pub const BEAT_WORDS: usize = 7;

/// Places nearer than this are the same: a hundred thousandth of a beat is less than a frame.
const SAME_PLACE: f64 = 1e-5;

/// Counts the beat on while no song says where it is. A host of several synths has one for all of
/// them, so that they agree; an engine has one of its own for a host that says nothing.
#[derive(Clone, Copy, Debug)]
pub struct BeatClock {
    next: Beat,
}

impl BeatClock {
    /// From a place of 0 at 120 beats a minute, for a host of `rate` frames a second.
    pub fn new(rate: f32) -> BeatClock {
        let next = Beat::running(DEFAULT_BPM, 0.0, rate).left();
        BeatClock { next }
    }

    /// The beat of the next `frames` frames: what is said; where only a tempo is said, on from
    /// where it was; and where nothing is, at the last tempo too.
    pub fn tell(&mut self, told: Option<Beat>, frames: usize) -> Beat {
        let mut beat = told.unwrap_or(self.next);
        if !beat.now.placed {
            beat.now.place = self.next.now.place;
            beat.now.placed = true;
        }
        if let Some((at, turn)) = &mut beat.turn {
            if !turn.placed {
                turn.place = beat.now.after(*at as usize).place;
                turn.placed = true;
            }
        }
        self.next = beat.after(frames).left();
        beat
    }

    /// The beat of the block that comes next, as far as is known.
    pub fn next(&self) -> Beat {
        self.next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    #[test]
    fn the_note_values_are_what_their_names_say() {
        for (i, name) in NOTE_VALUES.iter().enumerate() {
            let (value, kind) = name.split_once(' ').unwrap_or((name, ""));
            let beats = match value.split_once('/') {
                Some((one, of)) => 4.0 * one.parse::<f64>().unwrap() / of.parse::<f64>().unwrap(),
                None => 4.0 * value.parse::<f64>().unwrap(),
            };
            let beats = beats
                * match kind {
                    "" | "bars" => 1.0,
                    "dotted" => 1.5,
                    "triplet" => 2.0 / 3.0,
                    _ => panic!("{name}"),
                };
            assert!((beats_of(i) - beats).abs() < 1e-12, "{name}");
        }
        assert_eq!(NOTE_VALUES[SIXTEENTH], "1/16");
        assert_eq!(NOTE_VALUES[DOTTED_EIGHTH], "1/8 dotted");
        assert_eq!(NOTE_VALUES[WHOLE], "1/1");
        assert_eq!(beats_of(1000), beats_of(NOTE_VALUES.len() - 1));
    }

    #[test]
    fn a_place_is_the_same_however_the_time_is_cut() {
        let beat = Beat::running(120.0, 3.0, RATE).then(100, Beat::running(60.0, 8.0, RATE));
        assert_eq!(beat.place(0), 3.0);
        assert!((beat.place(96) - 3.004).abs() < 1e-12);
        assert_eq!(beat.place(100), 8.0);
        assert_eq!((beat.bpm(99), beat.bpm(100)), (120.0, 60.0));
        assert_eq!((beat.next_turn(0), beat.next_turn(100)), (Some(100), None));
        for cut in [1, 64, 99, 100, 101, 200] {
            let rest = beat.after(cut);
            for frame in [0, 7, 40, 300] {
                let (a, b) = (rest.place(frame), beat.place(cut + frame));
                assert!((a - b).abs() < 1e-12, "{cut} and {frame}: {a}, {b}");
                assert_eq!(rest.bpm(frame), beat.bpm(cut + frame));
            }
        }
        let twice = beat.at_factor(2);
        assert_eq!(twice.place(200), 8.0);
        assert_eq!(twice.place(190), beat.place(95), "the same time");
    }

    #[test]
    fn without_a_song_the_beat_goes_on_from_where_it_was() {
        let mut clock = BeatClock::new(RATE);
        assert_eq!(clock.tell(None, 24_000).place(0), 0.0);
        let beat = clock.tell(None, 24_000);
        assert_eq!((beat.place(0), beat.bpm(0)), (1.0, 120.0));
        assert!(!beat.runs(0));
        // The song has the say, and leaves the beat where it stops.
        clock.tell(Some(Beat::running(60.0, 32.0, RATE)), 48_000);
        let beat = clock.tell(Some(Beat::standing(90.0, RATE)), 48_000);
        assert_eq!((beat.place(0), beat.bpm(0)), (33.0, 90.0));
        assert_eq!(clock.tell(None, 128).place(0), 34.5);
        // A song that ends in the middle of a block, and one clock's word taken by another.
        let ends = Beat::running(120.0, 7.0, RATE).then(24_000, Beat::standing(60.0, RATE));
        let beat = clock.tell(Some(ends), 48_000);
        assert_eq!((beat.place(24_000), beat.runs(24_000)), (8.0, false));
        assert_eq!(clock.next().place(0), 8.5);
        let other = BeatClock::new(RATE).tell(Some(clock.next()), 128);
        assert_eq!(other.place(0), 8.5);
    }

    #[test]
    fn the_beats_of_two_blocks_are_one() {
        let first = Beat::running(120.0, 4.0, RATE);
        let same = first.and_then(128, first.after(128));
        assert_eq!(same, first);
        // The turn of the second is the turn of both.
        let turns = first.after(128).then(30, Beat::running(90.0, 9.0, RATE));
        let both = first.and_then(128, turns);
        assert_eq!((both.next_turn(0), both.place(158)), (Some(158), 9.0));
        assert_eq!(Beat::from_words(&both.to_words(), RATE), both);
        assert_eq!(Beat::from_words(&first.to_words(), RATE), first);
        // One that begins elsewhere is a turn itself.
        let back = first.and_then(128, Beat::running(120.0, 0.0, RATE));
        assert_eq!((back.next_turn(0), back.place(128)), (Some(128), 0.0));
        assert!((first.after(500).before(500).place(0) - 4.0).abs() < 1e-12);
    }

    #[test]
    fn nonsense_from_a_host_is_the_default() {
        for bpm in [f64::NAN, f64::INFINITY, 0.0, -3.0] {
            assert_eq!(Beat::running(bpm, 0.0, RATE).bpm(0), DEFAULT_BPM);
        }
        assert_eq!(Beat::running(1e9, f64::NAN, RATE).place(0), 0.0);
        assert_eq!(Beat::running(1e9, 0.0, RATE).bpm(0), 2000.0);
    }
}
