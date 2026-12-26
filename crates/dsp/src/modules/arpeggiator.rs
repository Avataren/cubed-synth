//! An arpeggiator: a key plays the notes of a chord one after the other.
//!
//! It sits in a voice, so the key it hears is one, and the chord is built on it: one from the
//! list, over up to four octaves, or a row of up to eight steps of one's own, any of which may
//! rest. (An arpeggio over several keys that are held has to be made where the keys are, before
//! the voices.)
//!
//! It puts out the pitch in semitones from the key, for the `Detune` of the voice's pitch, and
//! a gate for the gate mixer, which multiplies the key's by it: every note strikes the
//! envelopes again. With `gate` at 1 the notes are tied, and only the pitch moves. The third
//! output is 1 while an accented note plays and 0 otherwise, for a level, a cutoff or an
//! envelope's depth.
//!
//! A note lasts a note value (`division`) at the song's tempo, or with `tempo_sync` off a part of
//! a second (`rate`). With `restart` the first note comes with the key; without, the arpeggio
//! stands on the song's beat: which note is on follows from how many there were since the song
//! began, so that all keys, a loop and a seek agree. (While no song runs it begins with the key.)
//!
//! Where a note is due is worked out anew from the song's beat, or added up in parts of a note as
//! numbers of 64 bits, which are off by less than a thousandth of a frame after an hour.

use super::kit::{Edge, Gate, Lane, Rng};
use super::steps::{any_but_the_last, pace_at, steps_at, EARLY, NEAR};
use super::{Context, VoiceModule};
use crate::beat::{Beat, NOTE_VALUES, SIXTEENTH};
use crate::catalog::{control_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Note, Outputs, PortId};

const CHORD: usize = 1;
const OCTAVES: usize = 2;
const ORDER: usize = 3;
const SYNC: usize = 4;
const DIVISION: usize = 5;
const RATE: usize = 6;
const RESTART: usize = 7;
const GATE: usize = 8;
const SWING: usize = 9;
const ACCENT: usize = 10;
const STEPS: usize = 11;
const NOTE: usize = 12;
const ON: usize = NOTE + ROW;
const PARAMS: usize = ON + ROW;

/// The most steps of one's own, and the most places there are with four octaves of them.
const ROW: usize = 8;
const PLACES: usize = ROW * 4;

/// The parameters with a control input, in the order of [`Arpeggiator::lanes`].
const LANES: [usize; 2] = [RATE, GATE];
/// The controls are looked at this often, counted from the key.
const TICK: usize = 16;
/// How long the gate is shut before a note that strikes, at least, in seconds: long enough for
/// every envelope to see it. (My own choice.)
const GAP: f64 = 0.001;
/// How long the accent takes to come and go, in seconds: what still rings of the note before does
/// not click by it. (My own choice.)
const SLOPE: f32 = 0.002;

/// The chords, in semitones from the key. (A patch keeps a chord's place in [`CHORD_NAMES`]: what is
/// added goes behind the own steps there.)
const CHORDS: [&[i8]; 17] = [
    &[0],
    &[0, 7],
    &[0, 4, 7],
    &[0, 3, 7],
    &[0, 2, 7],
    &[0, 5, 7],
    &[0, 3, 6],
    &[0, 4, 8],
    &[0, 4, 7, 9],
    &[0, 3, 7, 9],
    &[0, 4, 7, 10],
    &[0, 4, 7, 11],
    &[0, 3, 7, 10],
    &[0, 3, 6, 10],
    &[0, 4, 7, 14],
    &[0, 4, 7, 11, 14],
    &[0, 3, 7, 10, 14],
];
const CHORD_NAMES: &[&str] = &[
    "One note",
    "Fifth",
    "Major",
    "Minor",
    "Suspended second",
    "Suspended fourth",
    "Diminished",
    "Augmented",
    "Sixth",
    "Minor sixth",
    "Seventh",
    "Major seventh",
    "Minor seventh",
    "Half diminished",
    "Added ninth",
    "Major ninth",
    "Minor ninth",
    "Own steps",
];

/// `order`
const DOWN: f32 = 1.0;
const UP_AND_DOWN: f32 = 2.0;
const RANDOM: f32 = 3.0;
const AS_WRITTEN: f32 = 4.0;

const fn note(key: &'static str, label: &'static str) -> ParamSpec {
    ParamSpec::int(key, label, -24.0, 24.0, 0.0).unit("st")
}

const fn on(key: &'static str, label: &'static str) -> ParamSpec {
    ParamSpec::boolean(key, label, true)
}

/// The own steps come behind the chords.
const _: () = assert!(CHORD_NAMES.len() == CHORDS.len() + 1);

pub struct Arpeggiator {
    lanes: [Lane; LANES.len()],
    gate: Gate,
    core: Core,
    out: Out,
}

/// What a block puts out.
struct Out {
    pitch: Vec<f32>,
    gate: Vec<f32>,
    accent: Vec<f32>,
}

impl VoiceModule for Arpeggiator {
    const SPEC: NodeSpec = NodeSpec::module(
        "arpeggiator",
        "Arpeggiator",
        Category::Modulator,
        &[
            system(PortId::GlobalGate, "Gate"),
            modulated(PortId::ParamMod1, "Rate"),
            modulated(PortId::ParamMod2, "Note length"),
        ],
        &[
            control_out(PortId::AudioOutput0, "Pitch"),
            control_out(PortId::ArpGate, "Gate"),
            control_out(PortId::AudioOutput1, "Accent"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("chord", "Chord", CHORD_NAMES, 2),
            ParamSpec::int("octaves", "Octaves", 1.0, 4.0, 2.0),
            ParamSpec::enumeration(
                "order",
                "Order",
                &["Up", "Down", "Up and down", "Random", "As written"],
                0,
            ),
            ParamSpec::boolean("tempo_sync", "Sync to the tempo", true),
            ParamSpec::enumeration("division", "A note is", NOTE_VALUES, SIXTEENTH),
            ParamSpec::float("rate", "Rate", 0.1, 40.0, 8.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod1),
            ParamSpec::boolean("restart", "Restart with the key", true),
            ParamSpec::float("gate", "Note length", 0.05, 1.0, 0.6).modulated_by(PortId::ParamMod2),
            ParamSpec::float("swing", "Swing", 0.0, 0.6, 0.0),
            ParamSpec::int("accent", "Accent every", 0.0, 16.0, 4.0),
            ParamSpec::int("steps", "Steps", 1.0, ROW as f64, 4.0),
            note("note1", "Note 1"),
            note("note2", "Note 2"),
            note("note3", "Note 3"),
            note("note4", "Note 4"),
            note("note5", "Note 5"),
            note("note6", "Note 6"),
            note("note7", "Note 7"),
            note("note8", "Note 8"),
            on("on1", "Step 1 plays"),
            on("on2", "Step 2 plays"),
            on("on3", "Step 3 plays"),
            on("on4", "Step 4 plays"),
            on("on5", "Step 5 plays"),
            on("on6", "Step 6 plays"),
            on("on7", "Step 7 plays"),
            on("on8", "Step 8 plays"),
        ],
    )
    .singleton();

    fn new(ctx: &Context) -> Self {
        let block = || vec![0.0; ctx.block_size];
        Arpeggiator {
            lanes: LANES.map(|index| Lane::of(&Self::SPEC, index, ctx)),
            gate: Gate::default(),
            core: Core::new(ctx),
            out: Out {
                pitch: block(),
                gate: block(),
                accent: block(),
            },
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        self.core.set[index] = value;
        // (Another note value or start is heard at once.)
        self.core.left = 0;
        if let Some(lane) = LANES.iter().position(|l| *l == index) {
            self.lanes[lane].set(value);
        }
    }

    fn note(&mut self, note: &Note<'_>) {
        self.core.follow_beat(note.beat);
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.out.pitch.len());
        let mut edge = self.gate.next(inputs, PortId::GlobalGate, 0, frames);
        let core = &mut self.core;
        if !core.held && edge.is_some() {
            // What was set meanwhile is there at once.
            self.lanes.iter_mut().for_each(Lane::snap);
        }
        let knobs = self.lanes.each_mut().map(|lane| lane.fill(inputs, frames));
        let mut at = 0;
        loop {
            let to = edge.map_or(frames, |(i, _)| i);
            core.run_on(&knobs, &mut self.out, at, to);
            at = to;
            let Some((i, what)) = edge else { break };
            match what {
                Edge::On => core.note_on(i),
                Edge::Off => core.note_off(),
            }
            edge = self.gate.next(inputs, PortId::GlobalGate, i + 1, frames);
        }
        core.beat = core.beat.after(frames);
        for (port, from) in [
            (PortId::AudioOutput0, &self.out.pitch),
            (PortId::ArpGate, &self.out.gate),
            (PortId::AudioOutput1, &self.out.accent),
        ] {
            if let Some(out) = outputs.get_mut(&port) {
                out[..frames].copy_from_slice(&from[..frames]);
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.reset();
    }

    /// While the key is down there is another note to come, however long the last one has been over:
    /// a host that ends a voice that has been silent for some seconds asks for this.
    fn keeps_sounding(&self) -> bool {
        self.core.held && self.core.has_notes()
    }

    /// Off, it leaves the key as it is: its pitch, and an open gate.
    fn bypass(&mut self, _inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        super::silence(outputs, frames);
        if let Some(gate) = outputs.get_mut(&PortId::ArpGate) {
            let frames = frames.min(gate.len());
            gate[..frames].fill(1.0);
        }
    }
}

/// The controls, in the order of [`LANES`].
type Knobs<'a> = [&'a [f32]; LANES.len()];

struct Core {
    rate: f64,
    rng: Rng,
    set: [f32; PARAMS],
    /// The key is down.
    held: bool,
    /// Which note is on, counted from the key or, while `stands`, from the start of the song, and
    /// how far it is from where it would be due without swing, in parts of a note.
    number: i64,
    through: f64,
    stands: bool,
    /// What a frame adds to that.
    pace: f64,
    /// What this key adds to the number for the dice.
    luck: i64,
    /// The gate is open, and whether it has to shut for a frame first: it was open before.
    open: bool,
    again: bool,
    pitch: f32,
    accent: f32,
    /// The accent as it is put out, on its way there.
    lean: f32,
    /// Frames until the controls are looked at again.
    left: usize,
    beat: Beat,
}

impl Core {
    fn new(ctx: &Context) -> Core {
        Core {
            rate: f64::from(ctx.sample_rate),
            rng: Rng::new(ctx.seed),
            set: std::array::from_fn(|i| Arpeggiator::SPEC.params[i].default as f32),
            held: false,
            number: 0,
            through: 0.0,
            stands: false,
            pace: 0.0,
            luck: 0,
            open: false,
            again: false,
            pitch: 0.0,
            accent: 0.0,
            lean: 0.0,
            left: 0,
            beat: Beat::untold(ctx.sample_rate),
        }
    }

    fn reset(&mut self) {
        self.held = false;
        self.open = false;
        self.again = false;
        self.pitch = 0.0;
        self.accent = 0.0;
        self.lean = 0.0;
        self.left = 0;
    }

    fn is_synced(&self) -> bool {
        self.set[SYNC] != 0.0
    }

    fn division(&self) -> usize {
        self.set[DIVISION] as usize
    }

    /// How much later than on an even grid the note with this number comes: every second one does,
    /// by the swing.
    fn behind(&self, number: i64) -> f64 {
        if number % 2 == 0 {
            0.0
        } else {
            f64::from(self.set[SWING])
        }
    }

    /// Where the note that is on ends, in the measure of `through`.
    fn end(&self) -> f64 {
        1.0 + self.behind(self.number + 1)
    }

    /// Where its gate shuts, if it does.
    fn shuts(&self, length: f32) -> Option<f64> {
        let (from, to) = (self.behind(self.number), self.end());
        let whole = to - from;
        let last = to - (GAP * self.rate * self.pace).min(0.5 * whole);
        (length < 1.0).then(|| (from + f64::from(length) * whole).min(last))
    }

    /// Whether anything but rests is in the row.
    fn has_notes(&self) -> bool {
        let count = (self.set[STEPS] as usize).clamp(1, ROW);
        let own = self.set[CHORD] as usize >= CHORDS.len();
        !own || self.set[ON..ON + count].iter().any(|on| *on != 0.0)
    }

    /// The pitch of the note with this number, or `None` for a rest.
    fn note_of(&self, number: i64) -> Option<f32> {
        let mut places = [None; PLACES];
        let chord = self.set[CHORD] as usize;
        let row = match CHORDS.get(chord) {
            Some(chord) => {
                for (place, note) in places.iter_mut().zip(*chord) {
                    *place = Some(f32::from(*note));
                }
                chord.len()
            }
            // The own steps.
            None => {
                let count = (self.set[STEPS] as usize).clamp(1, ROW);
                for (i, place) in places[..count].iter_mut().enumerate() {
                    *place = (self.set[ON + i] != 0.0).then_some(self.set[NOTE + i]);
                }
                count
            }
        };
        let count = row * (self.set[OCTAVES] as usize).clamp(1, PLACES / ROW);
        for i in row..count {
            places[i] = places[i - row].map(|note| note + 12.0);
        }
        let places = &mut places[..count];
        let round = |of: usize| number.rem_euclid(of as i64) as usize;
        let order = self.set[ORDER];
        if order == AS_WRITTEN {
            return places[round(count)];
        }
        // The rests stay where they are, and the notes between them take their order.
        let mut sorted = [0.0f32; PLACES];
        let mut sounding = 0;
        for note in places.iter().flatten() {
            sorted[sounding] = *note;
            sounding += 1;
        }
        let sorted = &mut sorted[..sounding];
        sorted.sort_unstable_by(f32::total_cmp);
        if order == RANDOM {
            places[round(count)]?;
            return Some(sorted[any_but_the_last(number.wrapping_add(self.luck), sounding)]);
        }
        let mut next = sorted.iter();
        for place in places.iter_mut().flatten() {
            *place = *next.next()?;
        }
        if order == DOWN {
            places.reverse();
        }
        if order == UP_AND_DOWN {
            let there_and_back = (2 * (count - 1)).max(1);
            let at = round(there_and_back);
            return places[at.min(there_and_back - at)];
        }
        places[round(count)]
    }

    fn note_on(&mut self, i: usize) {
        self.held = true;
        self.open = false;
        self.again = false;
        self.left = 0;
        self.luck = i64::from(self.rng.next_u32());
        self.stands = false;
        match self.notes_of_song(i) {
            Some(notes) => self.stand(i, notes, EARLY, false),
            None => {
                self.number = 0;
                self.through = 0.0;
                self.strike(false);
            }
        }
    }

    fn note_off(&mut self) {
        self.held = false;
        self.open = false;
        self.again = false;
    }

    /// The beat of the block that comes next, which went on from the last one or turned.
    fn follow_beat(&mut self, beat: Beat) {
        if self.is_synced() && !self.beat.begins_as(&beat) {
            self.left = 0;
        }
        self.beat = beat;
    }

    /// How many notes there are before frame `i` from the start of the song, if the arpeggio stands
    /// on its beat.
    fn notes_of_song(&self, i: usize) -> Option<f64> {
        let stands = self.is_synced() && self.set[RESTART] == 0.0 && self.beat.runs(i);
        stands.then(|| steps_at(&self.beat, i, self.division()))
    }

    /// Goes to the note that the song is in, or that begins within the part `early` of one. `tied`
    /// as in [`strike`](Self::strike).
    fn stand(&mut self, i: usize, notes: f64, early: f64, tied: bool) {
        self.pace = pace_at(&self.beat, i, self.division());
        let mut number = (notes + early).floor() as i64;
        if notes + early < number as f64 + self.behind(number) {
            // (The one before it still plays.)
            number -= 1;
        }
        let through = notes - number as f64;
        let before = (self.stands, self.through, self.pitch, self.accent);
        self.luck = 0;
        self.stands = true;
        self.number = number;
        self.through = through;
        // A song that went round and is just as far in the same note again goes on in it.
        let accent = self.is_accented();
        let same = before
            == (
                true,
                before.1,
                self.note_of(number).unwrap_or(f32::NAN),
                accent,
            )
            && (through - before.1).abs() < NEAR
            && through > NEAR;
        if !same {
            self.strike(tied);
        }
    }

    fn is_accented(&self) -> f32 {
        let every = self.set[ACCENT] as i64;
        (every > 0 && self.number.rem_euclid(every.max(1)) == 0) as u8 as f32
    }

    /// The note with the number that is on begins. `tied`: it goes on from the one before where the
    /// gate did not shut.
    fn strike(&mut self, tied: bool) {
        let note = self.note_of(self.number);
        self.accent = self.is_accented();
        self.again = self.open && !tied;
        self.open = note.is_some();
        if let Some(note) = note {
            self.pitch = note;
        }
    }

    /// Looks where the song is and at the controls, every [`TICK`].
    fn look(&mut self, knobs: &Knobs, i: usize) {
        self.left = TICK;
        self.pace = if self.is_synced() {
            pace_at(&self.beat, i, self.division())
        } else {
            f64::from(knobs[0][i]) / self.rate
        };
        let Some(notes) = self.notes_of_song(i) else {
            // (It stopped, or never ran: the notes go on by themselves.)
            self.stands = false;
            return;
        };
        let near = NEAR * self.pace;
        let through = notes - self.number as f64;
        if self.stands && (-EARLY - near..self.end() - near).contains(&through) {
            self.through = through;
        } else {
            self.stand(i, notes, near, knobs[1][i] >= 1.0);
        }
    }

    /// Renders frames `at..to`, and looks at the song anew where it turns.
    fn run_on(&mut self, knobs: &Knobs, out: &mut Out, mut at: usize, to: usize) {
        while self.is_synced() {
            let Some(turn) = self.beat.next_turn(at).filter(|turn| *turn < to) else {
                break;
            };
            self.run(knobs, out, at, turn);
            self.left = 0;
            at = turn;
        }
        self.run(knobs, out, at, to);
    }

    /// Renders frames `at..to`.
    fn run(&mut self, knobs: &Knobs, out: &mut Out, mut at: usize, to: usize) {
        while at < to {
            if !self.held {
                self.write(out, at, to);
                return;
            }
            // (First where the song is: at the end of a note it may go elsewhere than to the next.)
            if self.left == 0 {
                self.look(knobs, at);
            }
            let near = NEAR * self.pace;
            if self.through >= self.end() - near {
                self.number += 1;
                self.through -= 1.0;
                self.strike(knobs[1][at] >= 1.0);
            }
            let mut goal = self.end();
            if let Some(shuts) = self.shuts(knobs[1][at]).filter(|_| self.open) {
                if self.through >= shuts - near {
                    self.open = false;
                } else {
                    goal = shuts;
                }
            }
            let frames = ((goal - self.through) / self.pace.max(1e-12) - NEAR).ceil();
            let mut n = self.left.min(to - at).min(frames.max(1.0) as usize);
            if self.again {
                n = 1;
            }
            self.write(out, at, at + n);
            self.again = false;
            self.through += self.pace * n as f64;
            self.left -= n;
            at += n;
        }
    }

    fn write(&mut self, out: &mut Out, at: usize, to: usize) {
        out.pitch[at..to].fill(self.pitch);
        out.gate[at..to].fill((self.open && !self.again) as u8 as f32);
        if self.lean == self.accent {
            out.accent[at..to].fill(self.accent);
            return;
        }
        let step = 1.0 / (SLOPE * self.rate as f32).max(1.0);
        for out in &mut out.accent[at..to] {
            self.lean += (self.accent - self.lean).clamp(-step, step);
            *out = self.lean;
        }
    }
}

#[cfg(test)]
mod tests;
