//! One note: its gate, pitch and level, written sample by sample into the lanes
//! the synth engine reads.
//!
//! A voice is written up to the frame of an event before the event changes it,
//! so a note starts, slides and ends on its own sample. Every note starts on a
//! voice that is at rest: a voice taken from another note is faded out and reset
//! first (see [`part`](super::part)), so nothing of the old note is heard in the
//! new one, and the velocity, which the engine takes once a block, never changes
//! under a note. (But for an instrument whose one voice remembers the last note,
//! [`Voice::again`], and for one that is blown, whose notes go on from one another:
//! [`Voice::go_on`].)

use cubed_dsp::{AutomationFrame, Beat, Touch};

use super::bank::Vibrato;
use super::ending::Presence;
use super::lines::Breathing;
use super::recordings::{Head, Key};
use super::strip::{Strip, MACROS};
use super::BLOCK;

/// How fast a voice follows the pitch wheel, and a new level or aftertouch of
/// its key: time constants.
const PITCH_SECONDS: f32 = 0.002;
const LEVEL_SECONDS: f32 = 0.004;
/// The shortest time a gate is open. An envelope has to see it.
const SHORTEST_GATE_SECONDS: f32 = 0.001;
/// How long a program's own vibrato takes to come in.
const VIBRATO_RISE_SECONDS: f32 = 0.25;
/// What the vibrato controllers add at the end of their travel: semitones, and
/// seconds of delay.
const VIBRATO_DEPTH_REACH: f32 = 0.5;
const VIBRATO_DELAY_REACH: f32 = 1.0;
/// A gate that stays open until the key comes up.
pub(crate) const HELD: u32 = u32::MAX;

/// The rates of a voice's glides, for a sample rate, and the song's beat.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pace {
    pub rate: f32,
    pitch_keep: f32,
    level_keep: f32,
    /// `level_keep` for a block.
    block_keep: f32,
    pub shortest_gate: u32,
    /// Where the song's beat is in the block that is rendered next.
    pub beat: Beat,
    /// How much faster than written the song goes.
    pub speed: f32,
}

impl Pace {
    pub(crate) fn new(rate: f32) -> Pace {
        Pace {
            rate,
            pitch_keep: (-1.0 / (PITCH_SECONDS * rate)).exp(),
            level_keep: (-1.0 / (LEVEL_SECONDS * rate)).exp(),
            block_keep: (-(BLOCK as f32) / (LEVEL_SECONDS * rate)).exp(),
            shortest_gate: (SHORTEST_GATE_SECONDS * rate).ceil() as u32,
            beat: Beat::default(),
            speed: 1.0,
        }
    }

    pub(crate) fn frames(&self, seconds: f32) -> f32 {
        (seconds * self.rate).max(1.0)
    }
}

/// A note to start, everything about it decided.
#[derive(Clone, Copy, Debug)]
pub(crate) struct NoteStart {
    pub key: u8,
    /// The MIDI note it sounds at, tuned.
    pub note: f32,
    /// What the patch is told of how hard it was struck, 0-1.
    pub velocity: f32,
    pub level: f32,
    /// How far from `note` it starts, in semitones, and how long it takes to get
    /// there.
    pub glide: f32,
    pub glide_frames: f32,
    /// Plays to its end; its key's coming up means nothing.
    pub one_shot: bool,
    /// The exclusive group of a drum, or 0.
    pub group: u8,
    /// How many notes of this key may sound at once.
    pub per_key: usize,
    /// Frames until the gate closes by itself, or [`HELD`].
    pub gate: u32,
    /// Heard whatever is muted, by itself: neither a key nor a group ends it.
    pub preview: bool,
    /// Played by hand on a song's track: heard whatever is muted, and a note as any other.
    pub live: bool,
    /// The string of its instrument it is on, 1 the thinnest; 0: none is said. A string has one
    /// note, and leaves those on the others alone.
    pub string: u8,
    /// What the hands do to it.
    pub touch: Touch,
    /// Where it starts, in semitones from `note`, for one with a [`Course`] of its own.
    pub away: f32,
}

/// The places of a block that a [`Course`] has.
pub(crate) const PLACES: usize = 5;
/// The frames from one to the next.
pub(crate) const PLACE: usize = BLOCK / (PLACES - 1);

/// Where the finger on the string takes the note in a block, this voice's alone: semitones from
/// its pitch, and how loud, at every [`PLACE`] frames and in straight lines between.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Course {
    pub pitch: [f32; PLACES],
    pub level: [f32; PLACES],
}

impl Course {
    /// Calls `f` with the place of each frame from `from` on and what `lane` is there.
    fn along<'a>(
        lane: &[f32; PLACES],
        from: usize,
        out: impl Iterator<Item = &'a mut f32>,
        f: impl Fn(&mut f32, f32),
    ) {
        for (i, x) in out.enumerate() {
            let at = from + i;
            let (k, part) = (at / PLACE, (at % PLACE) as f32 / PLACE as f32);
            f(x, lane[k] + (lane[k + 1] - lane[k]) * part);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    /// At rest, for any note to take.
    Free,
    /// The gate is open.
    Open,
    /// The gate is closed and the sound dies away.
    Released,
}

/// Where a voice's sound comes from.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum Source {
    /// Its patch.
    #[default]
    Live,
    /// Its patch, which a [`Library`](super::recordings::Library) keeps as the take of this
    /// number, for as long as the note stays what it began as.
    Kept(u32, Key),
    /// A take. Its patch stays at rest.
    Played(Head, Key),
}

#[derive(Clone, Debug)]
pub(crate) struct Voice {
    pub stage: Stage,
    pub start: NoteStart,
    pub source: Source,
    /// The frame of this block its gate closed at: [`BLOCK`] for the first of the next.
    pub closed_at: Option<usize>,
    /// A played voice is off the pitch it began at: its frequency lane holds how many times as
    /// high it is.
    pub bent: bool,
    /// Counts up over all notes of the synth: which is older.
    pub order: u64,
    /// Frames since the start.
    pub age: u32,
    /// It began in this block: nothing of it has been played yet.
    pub fresh: bool,
    /// Only a pedal holds it.
    pub pedalled: bool,
    /// The recent peak, for choosing which voice to give up.
    pub loud: f32,
    /// Frames it has been inaudible for with its gate open.
    pub silent_for: u32,
    /// Whether it is still heard in the mix.
    pub(super) presence: Presence,
    /// A note waiting for this voice to have faded out.
    pub next: Option<(NoteStart, u64)>,

    /// 1, on its way to 0 once the voice is given up.
    fade: f32,
    fade_step: f32,
    filled: usize,
    /// The gate is down for the next frame: a note begins on a voice that sounds.
    gap: bool,
    /// Frames the gate stays open for.
    gate_left: u32,
    level: f32,
    /// The frequency of `start.note`.
    base: f32,
    /// Where the pitch is from there, in semitones: the channel's part, and what
    /// is left of a glide.
    bend: f32,
    /// The frequency and the bend it began with.
    first: (f32, f32),
    glide: f32,
    glide_step: f32,
    vibrato_phase: f32,
    /// The key's own aftertouch at both ends of this block, and where it is going.
    pressure: (f32, f32),
    pub pressure_target: f32,
    /// The macro values in the engine's lanes, where they are the same all along.
    written: [f32; MACROS],
    /// What the finger on its string does; most notes have none.
    course: Option<Course>,
    /// How far the breath gives way between notes that are joined.
    pub breath: Breathing,
    /// Frames until the pitch leaves the note before, which the breath gives way to first.
    lingers: u32,
}

const AT_REST: NoteStart = NoteStart {
    key: 0,
    note: 69.0,
    velocity: 0.0,
    level: 0.0,
    glide: 0.0,
    glide_frames: 1.0,
    one_shot: false,
    group: 0,
    per_key: 1,
    gate: HELD,
    preview: false,
    live: false,
    string: 0,
    touch: Touch::NONE,
    away: 0.0,
};

impl Voice {
    pub(crate) fn new() -> Voice {
        Voice {
            stage: Stage::Free,
            start: AT_REST,
            source: Source::Live,
            closed_at: None,
            bent: false,
            order: 0,
            age: 0,
            fresh: false,
            pedalled: false,
            loud: 0.0,
            silent_for: 0,
            presence: Presence::default(),
            next: None,
            fade: 1.0,
            fade_step: 0.0,
            filled: 0,
            gap: false,
            gate_left: HELD,
            level: 0.0,
            base: 440.0,
            bend: 0.0,
            first: (440.0, 0.0),
            glide: 0.0,
            glide_step: 0.0,
            vibrato_phase: 0.0,
            pressure: (0.0, 0.0),
            pressure_target: 0.0,
            written: [f32::NAN; MACROS],
            course: None,
            breath: Breathing::default(),
            lingers: 0,
        }
    }

    /// Sounding, and not on its way out.
    pub(crate) fn is_sounding(&self) -> bool {
        self.stage != Stage::Free && self.fade_step == 0.0
    }

    pub(crate) fn is_fading(&self) -> bool {
        self.stage != Stage::Free && self.fade_step != 0.0
    }

    /// Its note begins at this frame of the block.
    pub(crate) fn begins_at(&self, frame: usize) -> bool {
        self.fresh && self.age == 0 && self.filled >= frame
    }

    /// Faded out: it can be reset.
    pub(crate) fn is_spent(&self) -> bool {
        self.fade <= 0.0
    }

    pub(crate) fn is_open(&self) -> bool {
        self.stage == Stage::Open
    }

    /// Open until something ends it: not let go already, and only waiting for the
    /// shortest gate to be over.
    pub(crate) fn is_held(&self) -> bool {
        self.stage == Stage::Open && self.gate_left == HELD
    }

    pub(crate) fn level(&self) -> f32 {
        self.level
    }

    pub(crate) fn is_played(&self) -> bool {
        matches!(self.source, Source::Played(..))
    }

    /// Whether its patch still does what it did when the note began: no glide, no bend, no
    /// aftertouch.
    pub(crate) fn holds_still(&self) -> bool {
        self.glide == 0.0 && (self.base, self.bend) == self.first && !self.is_pressed()
    }

    /// Whether aftertouch of its key does something.
    pub(crate) fn is_pressed(&self) -> bool {
        self.pressure != (0.0, 0.0) || self.pressure_target != 0.0
    }

    /// Starts a note on a voice at rest.
    pub(crate) fn begin(
        &mut self,
        v: usize,
        frame: usize,
        start: NoteStart,
        order: u64,
        strip: &Strip,
        pace: &Pace,
        lanes: &mut AutomationFrame,
    ) {
        let written = self.written;
        *self = Voice {
            stage: Stage::Open,
            start,
            order,
            fresh: true,
            loud: start.level,
            filled: frame,
            gate_left: match start.gate {
                HELD => HELD,
                frames => frames.max(pace.shortest_gate),
            },
            level: start.level,
            base: frequency(start.note),
            bend: strip.pitch_now(),
            first: (frequency(start.note), strip.pitch_now()),
            glide: start.glide,
            glide_step: start.glide.abs() / start.glide_frames.max(1.0),
            written,
            ..Voice::new()
        };
        let at = v * BLOCK;
        lanes.gates_mut()[at..at + frame].fill(0.0);
        lanes.gain_lane_mut(v)[..frame].fill(0.0);
        let first = self.base * exp2((self.bend + self.glide + start.away) / 12.0);
        lanes.frequencies_mut()[at..at + frame].fill(first);
        lanes.velocities_mut()[v] = start.velocity;
        lanes.strike(v, start.note);
        if start.touch != Touch::NONE {
            lanes.touch(v, start.touch);
        }
    }

    /// Starts a note at `frame` on a voice that may still sound, without a rest in between: what
    /// its patch remembers of the last one stays. The gate is down for a frame first.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn again(
        &mut self,
        v: usize,
        frame: usize,
        start: NoteStart,
        order: u64,
        strip: &Strip,
        vibrato: &Vibrato,
        pace: &Pace,
        lanes: &mut AutomationFrame,
    ) {
        self.fill(v, frame, strip, vibrato, pace, lanes);
        *self = Voice {
            stage: Stage::Open,
            start,
            order,
            loud: start.level.max(self.loud),
            filled: self.filled,
            gap: true,
            gate_left: match start.gate {
                HELD => HELD,
                frames => frames.max(pace.shortest_gate),
            },
            level: self.level,
            base: frequency(start.note),
            bend: self.bend,
            first: (frequency(start.note), self.bend),
            glide: start.glide,
            glide_step: start.glide.abs() / start.glide_frames.max(1.0),
            vibrato_phase: self.vibrato_phase,
            written: self.written,
            ..Voice::new()
        };
        lanes.velocities_mut()[v] = start.velocity;
        lanes.strike(v, start.note);
    }

    /// Carries the note on to another key without a new attack.
    pub(crate) fn slide(&mut self, to: &NoteStart) {
        // The pitch goes on from where it is.
        let from = self.start.note + self.glide - to.note;
        self.start = NoteStart {
            velocity: self.start.velocity,
            ..*to
        };
        self.base = frequency(to.note);
        self.glide = if to.glide_frames > 1.0 { from } else { 0.0 };
        self.glide_step = self.glide.abs() / to.glide_frames.max(1.0);
        self.pressure_target = 0.0;
        self.pedalled = false;
        self.course = None;
    }

    /// As [`slide`](Self::slide), for a note that is as good as a new one but for its beginning:
    /// it has its own velocity, and its vibrato begins anew.
    pub(crate) fn go_on(
        &mut self,
        to: &NoteStart,
        dip: Option<(f32, f32)>,
        order: u64,
        pace: &Pace,
    ) {
        let away = self.start.note + self.glide - to.note;
        self.slide(to);
        self.start.velocity = to.velocity;
        (self.order, self.age, self.fresh) = (order, 0, false);
        self.gate_left = HELD;
        self.lingers = self.breath.arrive(self.filled, dip, pace.rate);
        if self.lingers > 0 && to.glide_frames <= 1.0 {
            (self.glide, self.glide_step) = (away, away.abs());
        }
    }

    /// Closes the gate so many frames from now, if nothing else is said until then.
    pub(crate) fn close_after(&mut self, frames: u32) {
        self.gate_left = frames.max(1);
    }

    /// Where the finger takes the note, from the frame on that it is written up to.
    pub(crate) fn set_course(&mut self, course: Course) {
        self.course = Some(course);
    }

    /// Goes to another level, softly unless the note starts at this frame. What the patch made
    /// of the velocity stays.
    pub(crate) fn set_level(&mut self, level: f32, frame: usize) {
        self.start.level = level;
        if self.begins_at(frame) {
            self.level = level;
        }
    }

    /// Closes the gate, once it has been open for long enough to be a note.
    pub(crate) fn release(&mut self, pace: &Pace) {
        if self.stage == Stage::Open {
            let left = pace.shortest_gate.saturating_sub(self.age);
            self.gate_left = self.gate_left.min(left);
            if left == 0 {
                self.stage = Stage::Released;
                self.closed_at = Some(self.filled);
            }
        }
    }

    /// Fades the voice out, after which it is free. A faster fade under way goes on.
    pub(crate) fn give_up(&mut self, frames: f32) {
        if self.stage != Stage::Free {
            self.fade_step = self.fade_step.max(1.0 / frames.max(1.0));
        }
    }

    pub(crate) fn press(&mut self, pressure: u8) {
        self.pressure_target = pressure as f32 / 127.0;
    }

    /// The voice is at rest: its lanes stay as they are written here.
    pub(crate) fn rest(&mut self, v: usize, lanes: &mut AutomationFrame) {
        self.stage = Stage::Free;
        self.source = Source::Live;
        self.fade = 1.0;
        self.fade_step = 0.0;
        self.filled = 0;
        let at = v * BLOCK;
        lanes.gates_mut()[at..at + BLOCK].fill(0.0);
        lanes.gain_lane_mut(v).fill(0.0);
    }

    pub(crate) fn next_block(&mut self, pace: &Pace) {
        self.filled = 0;
        self.fresh = false;
        self.closed_at = None;
        self.bent = false;
        if let Some(course) = &mut self.course {
            // (It stays where it was left, while the note dies away.)
            course.pitch = [course.pitch[PLACES - 1]; PLACES];
            course.level = [course.level[PLACES - 1]; PLACES];
        }
        let now = self.pressure.1;
        let next = self.pressure_target + (now - self.pressure_target) * pace.block_keep;
        self.pressure = (now, if next < 1e-5 { 0.0 } else { next });
    }

    /// The key's aftertouch at a frame of this block.
    fn pressed(&self, frame: usize) -> f32 {
        let (from, to) = self.pressure;
        from + (to - from) * frame as f32 / BLOCK as f32
    }

    /// Writes the voice's lanes up to `to`. The strip's are written that far.
    pub(crate) fn fill(
        &mut self,
        v: usize,
        to: usize,
        strip: &Strip,
        vibrato: &Vibrato,
        pace: &Pace,
        lanes: &mut AutomationFrame,
    ) {
        let from = self.filled;
        if from >= to || self.stage == Stage::Free {
            return;
        }
        debug_assert!(strip.filled >= to);
        self.filled = to;
        let at = v * BLOCK;
        if self.is_played() {
            // The patch must not hear the gate.
            self.open_for(from, to - from);
            let pitch = &mut lanes.frequencies_mut()[at..at + to];
            self.fill_ratio(from, pitch, strip, pace);
        } else {
            self.fill_gate(from, &mut lanes.gates_mut()[at + from..at + to]);
            let pitch = &mut lanes.frequencies_mut()[at + from..at + to];
            self.fill_pitch(from, pitch, strip, vibrato, pace);
        }
        self.fill_gain(from, &mut lanes.gain_lane_mut(v)[from..to], strip, pace);
        self.age = self.age.saturating_add((to - from) as u32);
    }

    fn fill_gate(&mut self, from: usize, gate: &mut [f32]) {
        let open = self.open_for(from, gate.len());
        gate[..open].fill(1.0);
        gate[open..].fill(0.0);
        if std::mem::take(&mut self.gap) {
            gate[0] = 0.0;
        }
    }

    /// How many of the next frames the gate is open for, which are over then.
    fn open_for(&mut self, from: usize, frames: usize) -> usize {
        let open = match (self.stage, self.gate_left) {
            (Stage::Open, HELD) => frames,
            (Stage::Open, left) => frames.min(left as usize),
            _ => 0,
        };
        if self.stage == Stage::Open && self.gate_left != HELD {
            self.gate_left -= open as u32;
            if self.gate_left == 0 {
                self.stage = Stage::Released;
                self.closed_at = Some(from + open);
            }
        }
        open
    }

    fn fill_gain(&mut self, from: usize, gain: &mut [f32], strip: &Strip, pace: &Pace) {
        if self.level == self.start.level {
            gain.fill(self.level);
        } else {
            for x in gain.iter_mut() {
                self.level = self.start.level + (self.level - self.start.level) * pace.level_keep;
                *x = self.level;
            }
            if (self.level - self.start.level).abs() < 1e-5 {
                self.level = self.start.level;
            }
        }
        if !self.start.preview && !self.start.live {
            for (x, audible) in gain.iter_mut().zip(&strip.audible.at[from..]) {
                *x *= audible;
            }
        }
        if let Some(strip_gain) = strip.gain(from, from + gain.len()) {
            for (x, strip_gain) in gain.iter_mut().zip(strip_gain) {
                *x *= strip_gain;
            }
        }
        if let Some(course) = self.course.filter(|c| c.level != [1.0; PLACES]) {
            Course::along(&course.level, from, gain.iter_mut(), |x, level| *x *= level);
        }
        if self.fade_step != 0.0 {
            for x in gain {
                self.fade = (self.fade - self.fade_step).max(0.0);
                *x *= self.fade;
            }
        }
    }

    /// How many times as high as at its start a played note is by now, over the block up to the
    /// end of `ratio`; nothing is written while it is where it began. (The program's own vibrato
    /// is in the take.)
    fn fill_ratio(&mut self, from: usize, ratio: &mut [f32], strip: &Strip, pace: &Pace) {
        let bends = &strip.pitch[from..ratio.len()];
        let still = self.glide == 0.0 && bends.iter().all(|b| *b == self.bend);
        let (first, first_bend) = self.first;
        if still && (self.base, self.bend) == self.first {
            if self.bent {
                ratio[from..].fill(1.0);
            }
            return;
        }
        if !self.bent {
            ratio[..from].fill(1.0);
            self.bent = true;
        }
        let base = self.base / first;
        for (x, target) in ratio[from..].iter_mut().zip(bends) {
            self.bend = target + (self.bend - target) * pace.pitch_keep;
            self.glide -= self.glide.clamp(-self.glide_step, self.glide_step);
            *x = base * exp2((self.bend - first_bend + self.glide) / 12.0);
        }
        let last = bends[bends.len() - 1];
        if (self.bend - last).abs() < 1e-4 {
            self.bend = last;
        }
    }

    fn fill_pitch(
        &mut self,
        from: usize,
        pitch: &mut [f32],
        strip: &Strip,
        vibrato: &Vibrato,
        pace: &Pace,
    ) {
        let n = pitch.len();
        let bends = &strip.pitch[from..from + n];
        let mut away = [0.0f32; BLOCK];
        let away = &mut away[..n];
        let still = self.glide == 0.0 && bends.iter().all(|b| *b == self.bend);
        if still {
            away.fill(self.bend);
        } else {
            for (x, target) in away.iter_mut().zip(bends) {
                self.bend = target + (self.bend - target) * pace.pitch_keep;
                if self.lingers > 0 {
                    self.lingers -= 1;
                } else {
                    self.glide -= self.glide.clamp(-self.glide_step, self.glide_step);
                }
                *x = self.bend + self.glide;
            }
            // Within a hundredth of a cent.
            if (self.bend - bends[n - 1]).abs() < 1e-4 {
                self.bend = bends[n - 1];
            }
        }
        if let Some(course) = &self.course {
            Course::along(&course.pitch, from, away.iter_mut(), |x, off| *x += off);
        }
        let shaken = self.shake(from, away, strip, vibrato, pace);
        if still && !shaken && self.course.is_none() {
            pitch.fill(self.base * exp2(self.bend / 12.0));
        } else {
            for (x, away) in pitch.iter_mut().zip(away.iter()) {
                *x = self.base * exp2(away / 12.0);
            }
        }
    }

    /// Adds the vibrato; false if there is none now.
    fn shake(
        &mut self,
        from: usize,
        away: &mut [f32],
        strip: &Strip,
        vibrato: &Vibrato,
        pace: &Pace,
    ) -> bool {
        let n = away.len();
        let step = vibrato.rate * exp2(strip.vibrato_rate) / pace.rate;
        let phase = self.vibrato_phase;
        self.vibrato_phase = (phase + step * n as f32).fract();

        // The program's own, after its delay.
        let depth = vibrato.depth / 100.0 + strip.vibrato_depth * VIBRATO_DEPTH_REACH;
        let delay = vibrato.delay + strip.vibrato_delay * VIBRATO_DELAY_REACH;
        let risen = |age: u32| {
            let since = age as f32 / pace.rate - delay.max(0.0);
            depth.max(0.0) * (since / VIBRATO_RISE_SECONDS).clamp(0.0, 1.0)
        };
        let (own, own_end) = (risen(self.age), risen(self.age.saturating_add(n as u32)));
        let own_step = (own_end - own) / n as f32;

        // The wheel's and the aftertouch's.
        let reach = strip.vibrato_reach * vibrato.wheel;
        let wheel = &strip.macros[0];
        let at_rest = wheel.is_flat(from, from + n) && wheel.at[from] == 0.0;
        let wheeling = reach != 0.0 && (!at_rest || self.pressure != (0.0, 0.0));
        if own_end == 0.0 && own == 0.0 && !wheeling {
            return false;
        }
        for (i, x) in away.iter_mut().enumerate() {
            let wheel = wheel.at[from + i].max(self.pressed(from + i));
            let depth = own + own_step * i as f32 + reach * wheel;
            *x += depth * sine(phase + step * i as f32);
        }
        true
    }

    /// Writes how far the breath is down over the block.
    pub(crate) fn fill_breath(&mut self, v: usize, pace: &Pace, lanes: &mut AutomationFrame) {
        let open = self.stage == Stage::Open;
        let (from, to) = self.breath.block(open, pace);
        lanes.breathe(v, from, to);
    }

    /// Writes the macros of the whole block, once the strip's lanes are.
    pub(crate) fn fill_macros(&mut self, v: usize, strip: &Strip, lanes: &mut AutomationFrame) {
        for (m, lane) in strip.macros.iter().enumerate() {
            let keyed = m == 0 && self.pressure != (0.0, 0.0);
            let flat = !keyed && lane.is_flat(0, BLOCK);
            if flat && lane.at[0] == self.written[m] {
                continue;
            }
            let at = (v * MACROS + m) * BLOCK;
            let out = &mut lanes.macro_buffers_mut()[at..at + BLOCK];
            out.copy_from_slice(&lane.at);
            if keyed {
                for (i, x) in out.iter_mut().enumerate() {
                    *x = x.max(self.pressed(i));
                }
            }
            self.written[m] = if flat { lane.at[0] } else { f32::NAN };
        }
    }
}

/// The frequency of a MIDI note, 69 being 440 Hz.
pub(crate) fn frequency(note: f32) -> f32 {
    (440.0 * ((note as f64 - 69.0) / 12.0).exp2()) as f32
}

/// 2^x, to a thousandth of a cent, for |x| below 100: a loop of these becomes
/// vector code, which the library's does not.
pub(crate) fn exp2(x: f32) -> f32 {
    // Adding this leaves the nearest whole number in the low bits.
    const SHIFT: f32 = 12_582_912.0;
    let shifted = x + SHIFT;
    let whole = shifted.to_bits().wrapping_sub(SHIFT.to_bits()) as i32;
    let f = x - (shifted - SHIFT);
    let power = f32::from_bits((whole.wrapping_add(127) as u32) << 23);
    power
        * (1.0
            + f * (std::f32::consts::LN_2
                + f * (0.240_226_5
                    + f * (0.055_504_11
                        + f * (0.009_618_129 + f * (0.001_333_355_8 + f * 0.000_154_035_3))))))
}

/// A sine of `phase` turns (0 to 2), to a thousandth.
fn sine(phase: f32) -> f32 {
    let phase = if phase >= 1.0 { phase - 1.0 } else { phase };
    let x = 1.0 - 2.0 * phase;
    let y = 4.0 * x * (1.0 - x.abs());
    y + 0.225 * (y * y.abs() - y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quick_maths_is_close_enough() {
        for i in -4000..4000 {
            let x = i as f32 * 0.0123;
            let cents = 1200.0 * (exp2(x) as f64 / (x as f64).exp2()).log2();
            assert!(cents.abs() < 0.002, "2^{x} is off by {cents} cents");
        }
        for i in 0..200 {
            let phase = i as f32 / 100.0;
            let exact = (phase as f64 * std::f64::consts::TAU).sin() as f32;
            assert!((sine(phase) - exact).abs() < 0.0015, "sine at {phase}");
        }
    }
}
