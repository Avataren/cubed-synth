//! Eight levels in time: an envelope with as many corners as it takes, or a row of
//! steps.
//!
//! *Envelope*: from where the output is, to `level1` in `time1`, on to `level2` in
//! `time2`, up to `count`, each on its own `curve`. While the key is down it stays at
//! stage `sustain`, or goes round from `loop_start` to `loop_end`; let go, it leaves
//! by the stages after that. With `sustain` at 0 it plays through once whatever the
//! key does. What a sound does before and after its plain attack and decay: the
//! first bend of a drum's pitch and the slow rest, a swell with a dip in it, the
//! bursts of a clap, a bell that rings twice and waits.
//!
//! *Steps*: `count` levels at `rate` a second, for a sequence of pitches, chopped
//! chords, sample-and-hold by hand. The times are not used then; `glide` is the part
//! of a step that it takes to get there (on the step's curve), `length` the part it
//! stays before it falls to zero.
//!
//! With `tempo_sync` a step lasts a note value (`division`) at the song's tempo, whatever that
//! does, and `rate` counts for nothing. With `restart` the row begins with the key; without
//! it stands on the song's beat: the first step is where the song begins, and again after
//! every `count` steps, so that all keys, a loop and a seek agree on where it is. (While no
//! song runs a key begins a step, and the row goes on from the one before.)
//!
//! The second output is a pulse at the start of each stage or step.

use super::kit::{self, exp2, Edge, Gate, Lane, Rng};
use super::steps::{any_but_the_last, pace_at, steps_at, EARLY, NEAR};
use super::{Context, VoiceModule};
use crate::beat::{Beat, NOTE_VALUES, SIXTEENTH};
use crate::catalog::{control_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Note, Outputs, PortId};

const MODE: usize = 1;
const COUNT: usize = 2;
const SUSTAIN: usize = 3;
const LOOP: usize = 4;
const LOOP_START: usize = 5;
const LOOP_END: usize = 6;
const TIME_SCALE: usize = 7;
const RATE: usize = 8;
const GLIDE: usize = 9;
const LENGTH: usize = 10;
const ORDER: usize = 11;
const RESTART: usize = 12;
const ON_RELEASE: usize = 13;
const VELOCITY: usize = 14;
const GAIN: usize = 15;
const LEVEL: usize = 16;
const TIME: usize = 24;
const CURVE: usize = 32;
const SYNC: usize = 40;
const DIVISION: usize = 41;
const PARAMS: usize = 42;

const STAGES: usize = 8;
/// The parameters with a control input, in the order of [`Stages::lanes`].
const LANES: [usize; 5] = [TIME_SCALE, RATE, GLIDE, LENGTH, GAIN];
/// The controls are looked at this often, counted from the note's start.
const TICK: usize = 16;

/// `mode`
const STEPS: f32 = 1.0;
/// `order`
const BACKWARD: f32 = 1.0;
const BACK_AND_FORTH: f32 = 2.0;
const RANDOM: f32 = 3.0;
/// `on_release`
const HOLD: f32 = 1.0;
const PLAY_ON: f32 = 2.0;

/// The fastest a step moves, the pulse's length, and how fast a note without a stage
/// to end on ends, in seconds.
const EDGE: f32 = 0.001;
const PULSE: f32 = 0.001;
const FADE: f32 = 0.01;

const fn level(key: &'static str, label: &'static str, default: f64) -> ParamSpec {
    ParamSpec::float(key, label, -1.0, 1.0, default)
}

const fn time(key: &'static str, label: &'static str, default: f64) -> ParamSpec {
    ParamSpec::float(key, label, 0.0005, 20.0, default)
        .unit("s")
        .log()
}

/// Above 0 it starts fast and settles, as whatever is let go of does; below, it
/// starts slowly.
const fn curve(key: &'static str, label: &'static str) -> ParamSpec {
    ParamSpec::float(key, label, -10.0, 10.0, 3.0)
}

pub struct Stages {
    lanes: [Lane; LANES.len()],
    gate: Gate,
    core: Core,
    out: Vec<f32>,
    pulses: Vec<f32>,
}

/// What it is doing.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Now {
    /// Nothing: the value stays.
    Rest,
    /// On the way to a stage's level.
    Stage,
    /// At a stage's level, following it if it is turned.
    Stay,
    /// To zero, after the last stage.
    Fade,
    Step,
}

/// The way from one level to another: `(1 - e^(-kx)) / (1 - e^(-k))`.
#[derive(Clone, Copy, Default)]
struct Line {
    from: f32,
    to: f32,
    /// `k` for a power of two, and 0 for a straight line.
    bend: f32,
    span: f32,
}

impl Line {
    fn new(from: f32, to: f32, curve: f32) -> Line {
        // (So close to straight, the difference of two near ones would be noise.)
        let straight = curve.abs() < 0.05;
        let bend = if straight {
            0.0
        } else {
            curve * std::f32::consts::LOG2_E
        };
        let span = if straight {
            to - from
        } else {
            (to - from) / (1.0 - exp2(-bend))
        };
        Line {
            from,
            to,
            bend,
            span,
        }
    }

    #[inline(always)]
    fn at(&self, x: f32) -> f32 {
        let x = x.min(1.0);
        if self.bend == 0.0 {
            self.from + self.span * x
        } else {
            self.from + self.span * (1.0 - exp2(-self.bend * x))
        }
    }

    /// The frames from `x` on, `step` further each.
    fn draw(&self, out: &mut [f32], x: f64, step: f64) {
        if x >= 1.0 {
            out.fill(self.to);
            return;
        }
        let (x, step) = (x as f32, step as f32);
        for (i, out) in out.iter_mut().enumerate() {
            *out = self.at(x + step * i as f32);
        }
    }
}

impl VoiceModule for Stages {
    const SPEC: NodeSpec = NodeSpec::module(
        "stages",
        "Stages",
        Category::Modulator,
        &[
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::GainMod, "Amount"),
            modulated(PortId::ParamMod1, "Time"),
            modulated(PortId::ParamMod2, "Rate"),
            modulated(PortId::ParamMod3, "Glide"),
            modulated(PortId::ParamMod4, "Step length"),
        ],
        &[
            control_out(PortId::AudioOutput0, "Out"),
            control_out(PortId::AudioOutput1, "Pulse"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::enumeration("mode", "Mode", &["Envelope", "Steps"], 0),
            ParamSpec::int("count", "Stages", 1.0, 8.0, 3.0),
            ParamSpec::int("sustain", "Sustain stage", 0.0, 8.0, 2.0),
            ParamSpec::boolean("loop", "Loop", false),
            ParamSpec::int("loop_start", "Loop from", 1.0, 8.0, 1.0),
            ParamSpec::int("loop_end", "Loop to", 1.0, 8.0, 2.0),
            ParamSpec::float("time_scale", "Time", 0.05, 20.0, 1.0)
                .unit("x")
                .log()
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("rate", "Step rate", 0.1, 40.0, 6.0)
                .unit("Hz")
                .log()
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("glide", "Step glide", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod3),
            ParamSpec::float("length", "Step length", 0.05, 1.0, 1.0)
                .modulated_by(PortId::ParamMod4),
            ParamSpec::enumeration(
                "order",
                "Step order",
                &["Forward", "Backward", "Back and forth", "Random"],
                0,
            ),
            ParamSpec::boolean("restart", "Restart steps", true),
            ParamSpec::enumeration(
                "on_release",
                "On release",
                &["Release", "Hold", "Play on"],
                0,
            ),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 0.0),
            ParamSpec::float("gain", "Amount", 0.0, 1.0, 1.0).modulated_by(PortId::GainMod),
            level("level1", "Level 1", 1.0),
            level("level2", "Level 2", 0.6),
            level("level3", "Level 3", 0.0),
            level("level4", "Level 4", 0.0),
            level("level5", "Level 5", 0.0),
            level("level6", "Level 6", 0.0),
            level("level7", "Level 7", 0.0),
            level("level8", "Level 8", 0.0),
            time("time1", "Time 1", 0.005),
            time("time2", "Time 2", 0.25),
            time("time3", "Time 3", 0.3),
            time("time4", "Time 4", 0.2),
            time("time5", "Time 5", 0.2),
            time("time6", "Time 6", 0.2),
            time("time7", "Time 7", 0.2),
            time("time8", "Time 8", 0.2),
            curve("curve1", "Curve 1"),
            curve("curve2", "Curve 2"),
            curve("curve3", "Curve 3"),
            curve("curve4", "Curve 4"),
            curve("curve5", "Curve 5"),
            curve("curve6", "Curve 6"),
            curve("curve7", "Curve 7"),
            curve("curve8", "Curve 8"),
            ParamSpec::boolean("tempo_sync", "Sync to the tempo", false).fresh(1.0),
            ParamSpec::enumeration("division", "A step is", NOTE_VALUES, SIXTEENTH),
        ],
    );

    fn new(ctx: &Context) -> Self {
        Stages {
            lanes: LANES.map(|index| Lane::of(&Self::SPEC, index, ctx)),
            gate: Gate::default(),
            core: Core::new(ctx),
            out: vec![0.0; ctx.block_size],
            pulses: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        self.core.set[index] = value;
        if let Some(lane) = LANES.iter().position(|l| *l == index) {
            self.lanes[lane].set(value);
        }
    }

    fn note(&mut self, note: &Note<'_>) {
        self.core.follow_beat(note.beat);
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.out.len());
        let mut edge = self.gate.next(inputs, PortId::CombinedGate, 0, frames);
        let core = &mut self.core;
        if core.now == Now::Rest && core.value == 0.0 && core.pulse == 0 {
            if edge.is_none() {
                super::silence(outputs, frames);
                return;
            }
            // What was set meanwhile is there at once.
            self.lanes.iter_mut().for_each(Lane::snap);
        }
        let knobs = self.lanes.each_mut().map(|lane| lane.fill(inputs, frames));
        let (out, pulses) = (&mut self.out[..frames], &mut self.pulses[..frames]);
        let mut at = 0;
        loop {
            let to = edge.map_or(frames, |(i, _)| i);
            core.run_on(&knobs, out, pulses, at, to);
            at = to;
            let Some((i, what)) = edge else { break };
            match what {
                Edge::On => core.note_on(&knobs, i, kit::velocity(inputs, i)),
                Edge::Off => core.note_off(),
            }
            edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
        }
        core.beat = core.beat.after(frames);
        if let Some(port) = outputs.get_mut(&PortId::AudioOutput0) {
            for ((port, out), gain) in port.iter_mut().zip(&*out).zip(knobs[4]) {
                *port = out * gain;
            }
        }
        if let Some(port) = outputs.get_mut(&PortId::AudioOutput1) {
            for (port, pulse) in port.iter_mut().zip(&*pulses) {
                *port = *pulse;
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.core.reset();
    }

    /// A release that passes through zero comes back.
    fn keeps_sounding(&self) -> bool {
        self.core.has_more()
    }
}

/// The controls, in the order of [`LANES`].
type Knobs<'a> = [&'a [f32]; LANES.len()];

struct Core {
    rate: f32,
    rng: Rng,
    set: [f32; PARAMS],
    now: Now,
    held: bool,
    /// The output before `gain`, and before what the velocity makes of it.
    value: f32,
    force: f32,
    line: Line,
    /// How far through the stage or the step it is, 0 to 1, how far a frame gets, and
    /// the part of a frame the last one ended too late.
    through: f64,
    pace: f64,
    late: f64,
    /// The stage or step, from 0, and which way the steps go.
    index: usize,
    upwards: bool,
    /// Where in the step the line begins, and the part of the step it takes.
    begins: f64,
    way: f64,
    /// Whether the step has reached the end of its `length`, and where that is.
    cut: bool,
    length: f64,
    /// Frames until the controls are looked at again.
    left: usize,
    /// Frames the pulse still lasts, and whether it has to let go first: another was
    /// still on.
    pulse: usize,
    again: bool,
    /// How much nearer a frame gets to a level it follows.
    follow: f32,
    /// Where the song's beat is, and the number of the step from the start of the song while
    /// the row stands on it.
    beat: Beat,
    number: Option<i64>,
}

impl Core {
    fn new(ctx: &Context) -> Core {
        Core {
            rate: ctx.sample_rate,
            rng: Rng::new(ctx.seed),
            set: std::array::from_fn(|i| Stages::SPEC.params[i].default as f32),
            now: Now::Rest,
            held: false,
            value: 0.0,
            force: 1.0,
            line: Line::default(),
            through: 0.0,
            pace: 0.0,
            late: 0.0,
            index: STAGES,
            upwards: true,
            begins: 0.0,
            way: 1.0,
            cut: false,
            length: 1.0,
            left: 0,
            pulse: 0,
            again: false,
            follow: kit::time_coef(0.005, ctx.sample_rate),
            beat: Beat::untold(ctx.sample_rate),
            number: None,
        }
    }

    fn reset(&mut self) {
        self.now = Now::Rest;
        self.held = false;
        self.value = 0.0;
        self.index = STAGES;
        self.upwards = true;
        self.left = 0;
        self.pulse = 0;
        self.again = false;
        self.number = None;
    }

    fn count(&self) -> usize {
        (self.set[COUNT] as usize).clamp(1, STAGES)
    }

    /// The first and the last stage of the loop, from 0.
    fn round(&self) -> Option<(usize, usize)> {
        let last = (self.set[LOOP_END] as usize).clamp(1, self.count()) - 1;
        let first = (self.set[LOOP_START] as usize).clamp(1, last + 1) - 1;
        (self.set[LOOP] != 0.0).then_some((first, last))
    }

    /// The stage a held note stays at, from 0.
    fn sustain(&self) -> Option<usize> {
        let stage = (self.set[SUSTAIN] as usize).min(self.count());
        stage.checked_sub(1)
    }

    fn stays_on(&self) -> bool {
        self.held || self.set[ON_RELEASE] == PLAY_ON
    }

    fn note_on(&mut self, knobs: &Knobs, i: usize, velocity: f32) {
        self.held = true;
        let force = 1.0 - self.set[VELOCITY] * (1.0 - velocity);
        // The output goes on from where it is, whatever the new note's force.
        self.value = if force > 1e-3 {
            self.value * self.force / force
        } else {
            0.0
        };
        self.force = force;
        self.through = 0.0;
        self.late = 0.0;
        if self.set[MODE] == STEPS {
            self.number = None;
            if let Some(steps) = self.steps_of_song(i) {
                self.stand(knobs, i, steps, EARLY);
                return;
            }
            if self.set[RESTART] != 0.0 {
                self.index = STAGES;
                self.upwards = true;
            }
            self.step(knobs, i);
        } else {
            self.stage(0);
        }
    }

    fn note_off(&mut self) {
        self.held = false;
        if self.set[ON_RELEASE] == HOLD {
            self.now = Now::Rest;
            return;
        }
        if self.set[ON_RELEASE] == PLAY_ON {
            return;
        }
        if self.now == Now::Step {
            self.fade();
            return;
        }
        // Out of the loop or on from the stage it stays at, unless it is past it.
        let last = match self.round() {
            Some((_, last)) => last,
            None => match self.sustain() {
                Some(last) => last,
                None if self.now == Now::Stage => return,
                None => STAGES,
            },
        };
        if self.now == Now::Stage && self.index > last {
            return;
        }
        self.through = 0.0;
        if last + 1 < self.count() {
            self.stage(last + 1);
        } else {
            self.fade();
        }
    }

    /// Sets out for a stage's level.
    fn stage(&mut self, index: usize) {
        self.index = index;
        self.line = Line::new(self.value, self.set[LEVEL + index], self.set[CURVE + index]);
        self.now = Now::Stage;
        self.left = 0;
        // (It ends before the next one begins.)
        let half = 0.5 * self.set[TIME + index] * self.set[TIME_SCALE];
        self.beat(half.min(PULSE));
    }

    fn fade(&mut self) {
        self.now = if self.value == 0.0 {
            Now::Rest
        } else {
            Now::Fade
        };
        self.line = Line::new(self.value, 0.0, 3.0);
        self.through = 0.0;
        self.left = 0;
    }

    /// The end of a stage.
    fn arrive(&mut self) {
        self.value = self.line.to;
        self.through = 0.0;
        let on = self.stays_on();
        match (self.round(), self.sustain()) {
            (Some((first, last)), _) if on && self.index == last => return self.stage(first),
            (None, Some(stage)) if self.held && self.index == stage => {
                if self.set[ON_RELEASE] != PLAY_ON {
                    self.now = Now::Stay;
                    return;
                }
            }
            _ => {}
        }
        if self.index + 1 < self.count() {
            self.stage(self.index + 1);
        } else if on {
            self.now = Now::Stay;
        } else {
            self.fade();
        }
    }

    /// The next step begins.
    fn step(&mut self, knobs: &Knobs, i: usize) {
        if self.set[MODE] != STEPS {
            return self.stage(0);
        }
        let count = self.count();
        let order = self.set[ORDER];
        // (Beyond the last one: none has been played.)
        let first = self.index >= count;
        self.index = if order == RANDOM {
            // Any but the last.
            let others = if first { count } else { (count - 1).max(1) };
            let to = self.rng.next_u32() as usize % others;
            let skip = !first && count > 1 && to >= self.index;
            to + skip as usize
        } else if order == BACKWARD {
            if first || self.index == 0 {
                count - 1
            } else {
                self.index - 1
            }
        } else if first {
            0
        } else if order == BACK_AND_FORTH {
            if self.index + 1 >= count {
                self.upwards = false;
            } else if self.index == 0 {
                self.upwards = true;
            }
            if self.upwards {
                self.index + 1
            } else {
                self.index.saturating_sub(1)
            }
        } else {
            (self.index + 1) % count
        };
        self.set_out(knobs, i, 0.0);
    }

    /// The beat of the block that comes next, which went on from the last one or turned.
    fn follow_beat(&mut self, beat: Beat) {
        if self.is_synced() && !self.beat.begins_as(&beat) {
            self.left = 0;
        }
        self.beat = beat;
    }

    /// Steps last a note value.
    fn is_synced(&self) -> bool {
        self.set[SYNC] != 0.0 && self.set[MODE] == STEPS
    }

    /// How many steps there are before frame `i` from the start of the song, if the row stands
    /// on the song's beat.
    fn steps_of_song(&self, i: usize) -> Option<f64> {
        let stands = self.is_synced() && self.set[RESTART] == 0.0 && self.beat.runs(i);
        stands.then(|| steps_at(&self.beat, i, self.set[DIVISION] as usize))
    }

    /// Goes to the step that the song is in, or that begins within the part `early` of one.
    fn stand(&mut self, knobs: &Knobs, i: usize, steps: f64, early: f64) {
        let number = (steps + early).floor();
        let through = steps - number;
        let index = self.place_of(number as i64);
        // (A song that went round and is just as far in the same step again.)
        let same = self.number.is_some()
            && index == self.index
            && (through - self.through).abs() < NEAR
            && through > NEAR;
        self.number = Some(number as i64);
        self.through = through;
        self.late = 0.0;
        if !same {
            self.index = index;
            self.set_out(knobs, i, through);
        }
    }

    /// Which level the step with this number has.
    fn place_of(&mut self, number: i64) -> usize {
        let count = self.count();
        let round = |of: usize| number.rem_euclid(of as i64) as usize;
        let order = self.set[ORDER];
        if order == RANDOM {
            any_but_the_last(number, count)
        } else if order == BACKWARD {
            count - 1 - round(count)
        } else if order == BACK_AND_FORTH {
            let there_and_back = (2 * (count - 1)).max(1);
            let at = round(there_and_back);
            self.upwards = at + 1 < count;
            at.min(there_and_back - at)
        } else {
            round(count)
        }
    }

    /// Looks where the song is: in the step that is on, or in another.
    fn follow_song(&mut self, knobs: &Knobs, i: usize) {
        let Some(steps) = self.steps_of_song(i) else {
            // (It stopped: the steps go on by themselves.)
            self.number = None;
            return;
        };
        let near = NEAR * pace_at(&self.beat, i, self.set[DIVISION] as usize);
        match self.number {
            Some(number) if (-EARLY - near..1.0 - near).contains(&(steps - number as f64)) => {
                self.through = steps - number as f64;
                self.late = 0.0;
            }
            _ => self.stand(knobs, i, steps, near),
        }
    }

    /// On to the level of the step, from this far through it.
    fn set_out(&mut self, knobs: &Knobs, i: usize, from: f64) {
        let to = self.set[LEVEL + self.index];
        self.line = Line::new(self.value, to, self.set[CURVE + self.index]);
        self.now = Now::Step;
        self.cut = false;
        self.left = 0;
        self.begins = from;
        self.way = if self.is_synced() {
            let a_second = pace_at(&self.beat, i, self.set[DIVISION] as usize) * self.rate as f64;
            (knobs[2][i] as f64).max(EDGE as f64 * a_second)
        } else {
            knobs[2][i].max(EDGE * knobs[1][i]) as f64
        };
        self.beat(PULSE);
    }

    /// Looks at the controls, every [`TICK`].
    fn look(&mut self, knobs: &Knobs, i: usize) {
        if self.now == Now::Stay && self.held && self.set[MODE] == STEPS {
            self.step(knobs, i);
        }
        let synced = self.is_synced();
        if synced && self.now == Now::Step {
            self.follow_song(knobs, i);
        }
        self.pace = match self.now {
            Now::Stage => {
                let seconds = self.set[TIME + self.index] * knobs[0][i];
                1.0 / (seconds * self.rate).max(1.0) as f64
            }
            Now::Fade => 1.0 / (FADE * self.rate) as f64,
            Now::Step if synced => pace_at(&self.beat, i, self.set[DIVISION] as usize),
            Now::Step => (knobs[1][i] / self.rate) as f64,
            Now::Rest | Now::Stay => 0.0,
        };
        self.through += self.late * self.pace;
        self.late = 0.0;
        self.length = knobs[3][i] as f64;
        self.left = TICK;
    }

    fn beat(&mut self, seconds: f32) {
        self.again = self.pulse > 0;
        self.pulse = ((seconds * self.rate) as usize).max(1);
    }

    /// Whether, with the key up, it has yet to go somewhere other than zero; or, with the key down,
    /// whether its row in time with the song comes to such a level again, after however many bars.
    fn has_more(&self) -> bool {
        if self.held && self.is_synced() {
            let levels = &self.set[LEVEL..LEVEL + self.count()];
            return levels.iter().any(|level| *level != 0.0);
        }
        if self.held || !matches!(self.now, Now::Stage) {
            return false;
        }
        let round = self.set[ON_RELEASE] == PLAY_ON && self.round().is_some();
        let to_come = &self.set[LEVEL + self.index..LEVEL + self.count().max(self.index + 1)];
        !round && to_come.iter().any(|level| *level != 0.0)
    }

    /// Renders frames `at..to`, and looks at the song anew where it turns.
    fn run_on(&mut self, knobs: &Knobs, out: &mut [f32], pulses: &mut [f32], at: usize, to: usize) {
        let mut at = at;
        while self.is_synced() {
            let Some(turn) = self.beat.next_turn(at).filter(|turn| *turn < to) else {
                break;
            };
            self.run(knobs, out, pulses, at, turn);
            self.left = 0;
            at = turn;
        }
        self.run(knobs, out, pulses, at, to);
    }

    /// Renders frames `at..to`.
    fn run(&mut self, knobs: &Knobs, out: &mut [f32], pulses: &mut [f32], at: usize, to: usize) {
        let mut at = at;
        let synced = self.is_synced();
        while at < to {
            if self.is_still() {
                out[at..to].fill(self.value * self.force);
                let on = self.pulse.min(to - at);
                pulses[at..at + on].fill(1.0);
                pulses[at + on..to].fill(0.0);
                self.pulse -= on;
                return;
            }
            if self.left == 0 {
                self.look(knobs, at);
            }
            let mut n = self.left.min(to - at);
            let mut ends = false;
            let moving = matches!(self.now, Now::Stage | Now::Fade | Now::Step);
            if moving {
                let mut goal = 1.0;
                let near = if synced { NEAR } else { 0.0 };
                if self.now == Now::Step && !self.cut && self.length < 1.0 {
                    if self.through + near * self.pace >= self.length {
                        self.cut = true;
                        self.line = Line::new(self.value, 0.0, 3.0);
                        self.begins = self.through;
                        self.way = EDGE as f64 * self.pace * self.rate as f64;
                    } else {
                        goal = self.length;
                    }
                }
                let frames = ((goal - self.through) / self.pace - near).ceil().max(1.0);
                ends = goal == 1.0 && frames <= n as f64;
                n = n.min(frames as usize);
            }
            let piece = &mut out[at..at + n];
            match self.now {
                Now::Rest => piece.fill(self.value),
                Now::Stay => self.follow(piece),
                Now::Stage | Now::Fade => self.line.draw(piece, self.through, self.pace),
                Now::Step => {
                    let x = (self.through - self.begins) / self.way;
                    self.line.draw(piece, x, self.pace / self.way);
                }
            }
            self.value = piece[n - 1];
            if self.force != 1.0 {
                piece.iter_mut().for_each(|out| *out *= self.force);
            }
            pulses[at..at + n].fill(0.0);
            let off = self.again as usize;
            let on = self.pulse.min(n - off);
            pulses[at + off..at + off + on].fill(1.0);
            self.again = false;
            self.pulse -= on;
            self.left -= n;
            self.through += self.pace * n as f64;
            at += n;
            if ends && self.number.is_some() {
                // (Where the next one begins the song knows.)
                self.left = 0;
            } else if ends {
                self.late = (self.through - 1.0) / self.pace;
                if !synced {
                    self.late = self.late.max(0.0);
                }
                self.through = 0.0;
                match self.now {
                    Now::Stage => self.arrive(),
                    Now::Step => self.step(knobs, at.min(knobs[1].len() - 1)),
                    _ => {
                        self.value = 0.0;
                        self.now = Now::Rest;
                    }
                }
            }
        }
    }

    /// Nothing moves until the key does.
    fn is_still(&self) -> bool {
        match self.now {
            Now::Rest => !self.again,
            Now::Stay => {
                let there = self.value == self.set[LEVEL + self.index];
                there && !self.again && (self.set[MODE] != STEPS || !self.held)
            }
            _ => false,
        }
    }

    /// Stays at the stage's level, wherever that is turned to.
    fn follow(&self, out: &mut [f32]) {
        let to = self.set[LEVEL + self.index];
        let mut value = self.value;
        for out in out {
            value += self.follow * (to - value);
            if (to - value).abs() < 1e-5 {
                value = to;
            }
            *out = value;
        }
    }
}

#[cfg(test)]
mod on_beat_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use crate::modules::{self, ModuleNode};
    use crate::seed::with_deterministic;

    const RATE: f32 = 48_000.0;

    /// The node with `settings` ("key=value ..."), its gate opened and closed at
    /// `gate`'s frames by turns.
    #[derive(Clone)]
    struct Take<'a> {
        settings: &'a str,
        frames: usize,
        gate: &'a [usize],
        rate: f32,
        block: usize,
        velocity: &'a [f32],
        /// Into [`PortId::ParamMod1`]: the time.
        time: f32,
        /// Settings that change while it plays: when, which and to what.
        moves: &'a [(usize, &'a str, f32)],
    }

    const TAKE: Take<'static> = Take {
        settings: "",
        frames: 48_000,
        gate: &[0],
        rate: RATE,
        block: 128,
        velocity: &[1.0],
        time: 0.0,
        moves: &[],
    };

    struct Course {
        out: Vec<f32>,
        /// The frames where a pulse begins.
        pulses: Vec<usize>,
        /// Whether, after each block, there was more to come.
        more: Vec<bool>,
    }

    impl Take<'_> {
        fn play(&self) -> Course {
            let mut node = with_deterministic(7, || {
                modules::build("stages", self.rate, self.block).unwrap()
            });
            for word in self.settings.split_whitespace() {
                let (key, value) = word.split_once('=').unwrap();
                set(node.as_module().unwrap(), key, value.parse().unwrap());
            }
            let (mut gate, mut velocity) = (vec![0.0; self.frames], vec![1.0; self.frames]);
            for (i, at) in self.gate.iter().enumerate() {
                let open = i % 2 == 0;
                gate[*at..].fill(open as u8 as f32);
                if open {
                    velocity[*at..].fill(self.velocity[(i / 2).min(self.velocity.len() - 1)]);
                }
            }
            let time = vec![self.time; self.block];
            let (mut out, mut pulse) = (vec![0.0; self.frames], vec![0.0; self.frames]);
            let mut more = Vec::new();
            for at in (0..self.frames).step_by(self.block) {
                let block = at..(at + self.block).min(self.frames);
                for (when, key, value) in self.moves {
                    if block.contains(when) {
                        set(node.as_module().unwrap(), key, *value);
                    }
                }
                let gate = [source(&gate[block.clone()])];
                let velocity = [source(&velocity[block.clone()])];
                let time = [source(&time)];
                let mut inputs = Inputs::new();
                inputs.insert(PortId::CombinedGate, &gate);
                inputs.insert(PortId::GlobalVelocity, &velocity);
                if self.time != 0.0 {
                    inputs.insert(PortId::ParamMod1, &time);
                }
                let mut outputs = Outputs::new();
                outputs.insert(PortId::AudioOutput0, &mut out[block.clone()]);
                outputs.insert(PortId::AudioOutput1, &mut pulse[block.clone()]);
                node.process(&inputs, &mut outputs, block.len());
                more.push(node.keeps_sounding());
            }
            let begins = |i: &usize| pulse[*i] > 0.5 && (*i == 0 || pulse[i - 1] < 0.5);
            let pulses = (0..self.frames).filter(begins).collect();
            Course { out, pulses, more }
        }
    }

    fn source(buffer: &[f32]) -> ModulationSource<'_> {
        ModulationSource {
            buffer,
            amount: 1.0,
            mod_type: ModulationType::Additive,
            transformation: ModulationTransformation::None,
        }
    }

    fn set(module: &mut dyn ModuleNode, key: &str, value: f32) {
        let index = module.spec().param_index(key);
        module.set_param(index.unwrap_or_else(|| panic!("no {key}")), value);
    }

    fn largest_step(x: &[f32]) -> f32 {
        let steps = x.windows(2).map(|x| (x[1] - x[0]).abs());
        steps.fold(0.0, f32::max)
    }

    #[test]
    fn as_it_comes_it_is_an_envelope() {
        let Course { out, more, .. } = Take {
            gate: &[1_000, 25_000],
            ..TAKE
        }
        .play();
        let at = |seconds: f32| out[1_000 + (seconds * RATE) as usize];
        assert!(out[..1_000].iter().all(|x| *x == 0.0));
        assert!(at(0.001) > 0.2 && at(0.001) < 0.6, "{}", at(0.001));
        assert!((at(0.005) - 1.0).abs() < 2e-3);
        assert!((at(0.05) - 0.8).abs() < 0.05, "{}", at(0.05));
        assert_eq!(at(0.26), 0.6);
        assert_eq!(out[24_990], 0.6);
        assert!(out[25_000 + 14_000] < 0.01);
        assert!(out[25_000 + 14_402..].iter().all(|x| *x == 0.0));
        // On its way to zero for good, it does not keep the voice.
        assert!(more.iter().all(|more| !more));
    }

    #[test]
    fn every_corner_is_there_on_time_at_any_rate() {
        let settings = "count=4 sustain=0 level1=0.9 time1=0.0123 curve1=-6 level2=-0.4 \
             time2=0.0711 curve2=0 level3=0.55 time3=0.2 curve3=10 level4=-1 time4=0.031 \
             curve4=-10";
        for rate in [44_100.0, 48_000.0, 96_000.0] {
            for block in [1, 64, 509] {
                let take = Take {
                    settings,
                    frames: (0.4 * rate) as usize,
                    gate: &[333],
                    rate,
                    block,
                    ..TAKE
                };
                let Course { out, pulses, .. } = take.play();
                let (mut then, mut from) = (0.0, 0.0);
                for (time, level, curve) in [
                    (0.0123, 0.9, -6.0),
                    (0.0711, -0.4, 0.0),
                    (0.2, 0.55, 10.0),
                    (0.031, -1.0, -10.0f64),
                ] {
                    // In the middle of each and at its end.
                    let x = 0.5;
                    let shape = if curve == 0.0 {
                        x
                    } else {
                        (1.0 - (-curve * x).exp()) / (1.0 - (-curve).exp())
                    };
                    let i = 333.0 + (then + 0.5 * time) * rate as f64;
                    let (a, b) = (out[i as usize] as f64, out[i as usize + 1] as f64);
                    let found = a + (b - a) * (i - i.floor());
                    let due = from + (level - from) * shape;
                    assert!(
                        (found - due).abs() < 3e-4,
                        "{rate}, {level}: {found}, {due}"
                    );
                    then += time;
                    from = level;
                    let i = (333.0 + then * rate as f64).ceil() as usize;
                    let steepest = 11.0 * 1.4 / (0.0123 * rate as f64);
                    assert!((out[i] as f64 - level).abs() < steepest);
                }
                let starts = [0.0, 0.0123, 0.0834, 0.2834];
                assert_eq!(pulses.len(), 4, "{pulses:?}");
                for (found, due) in pulses.iter().zip(starts) {
                    let late = *found as f64 - 333.0 - due * rate as f64;
                    assert!((-0.01..1.01).contains(&late), "{late} frames");
                }
                assert_eq!(*out.last().unwrap(), -1.0);
            }
        }
    }

    #[test]
    fn a_loop_keeps_time_and_lets_go() {
        // Two stages of 33.3 and 16.7 ms: 20 a second, for ten seconds.
        let settings = "count=3 loop=1 loop_start=1 loop_end=2 level1=1 time1=0.033333333 \
             level2=-1 time2=0.016666667 level3=0 time3=0.1";
        let Course { out, pulses, .. } = Take {
            settings,
            frames: 528_000,
            gate: &[0, 480_010],
            ..TAKE
        }
        .play();
        // 200 rounds of two, the start of the next, and the release.
        assert_eq!(pulses.len(), 402);
        let off = pulses[400] as f32 - 480_000.0;
        assert!(off.abs() < 6.0, "{off} frames late after ten seconds");
        assert!(out[480_010 + 4_802..].iter().all(|x| *x == 0.0));
    }

    #[test]
    fn a_new_note_goes_on_from_where_it_is() {
        for (settings, velocity) in [
            ("time1=0.01", [1.0, 1.0]),
            ("time1=0.01 velocity=1", [0.9, 0.3]),
            ("time1=0.01 velocity=1", [0.3, 0.9]),
            ("time1=0.01 velocity=1", [1.0, 0.05]),
            ("mode=1 rate=5 count=2", [1.0, 1.0]),
        ] {
            let Course { out, .. } = Take {
                settings,
                gate: &[0, 9_000, 10_000, 11_000, 11_500],
                velocity: &velocity,
                ..TAKE
            }
            .play();
            let step = largest_step(&out[8_000..14_000]);
            assert!(step < 0.07, "{settings}: {step}");
        }
    }

    #[test]
    fn steps_come_in_their_order() {
        let levels = "mode=1 rate=20 count=4 level1=0.1 level2=0.2 level3=0.3 level4=0.4";
        let row = |more: &str, gate: &[usize]| {
            let settings = format!("{levels} {more}");
            let course = Take {
                settings: &settings,
                gate,
                ..TAKE
            }
            .play();
            // In the middle of each twentieth of a second.
            let steps = (0..16).map(|i| course.out[2_400 * i + 1_200]);
            steps
                .map(|x| (10.0 * x).round() as i32)
                .collect::<Vec<i32>>()
        };
        let whole = [0, 40_000];
        let forward = row("", &whole);
        assert_eq!(forward[..9], [1, 2, 3, 4, 1, 2, 3, 4, 1]);
        assert_eq!(row("order=1", &whole)[..6], [4, 3, 2, 1, 4, 3]);
        assert_eq!(row("order=2", &whole)[..9], [1, 2, 3, 4, 3, 2, 1, 2, 3]);
        let random = row("order=3", &whole);
        assert!(random.windows(2).all(|x| x[0] != x[1]), "{random:?}");
        assert!((1..5).all(|step| random.contains(&step)), "{random:?}");
        // The next note starts over, or takes the next step.
        let twice = [0, 4_700, 7_200, 11_900];
        assert_eq!(row("", &twice)[..5], [1, 2, 0, 1, 2]);
        assert_eq!(row("restart=0", &twice)[..5], [1, 2, 0, 3, 4]);
        assert_eq!(row("on_release=1", &twice)[..6], [1, 2, 2, 1, 2, 2]);
        assert_eq!(row("on_release=2", &twice)[..5], [1, 2, 3, 1, 2]);
    }

    #[test]
    fn a_step_glides_and_ends_where_it_should() {
        let settings = "mode=1 rate=10 count=2 level1=1 level2=0.5 glide=0.5 length=0.8 \
             curve1=0 curve2=0";
        let Course { out, .. } = Take { settings, ..TAKE }.play();
        // Half of its 4800 frames on the way, then there, and silent from 3840 on.
        assert!((out[1_200] - 0.5).abs() < 1e-3, "{}", out[1_200]);
        assert_eq!(out[2_500], 1.0);
        assert_eq!(out[3_839], 1.0);
        assert!(out[3_900] < 0.1 && out[3_889] == 0.0 || out[3_889] < 1e-6);
        assert!((out[4_800 + 1_200] - 0.25).abs() < 1e-3);
        // However short, no step jumps.
        let settings = "mode=1 rate=40 count=2 level1=1 level2=-1";
        let Course { out, .. } = Take { settings, ..TAKE }.play();
        assert!(largest_step(&out) < 0.15, "{}", largest_step(&out));
    }

    #[test]
    fn it_ends_as_it_is_told_to() {
        let levels = "count=4 sustain=2 level1=1 time1=0.01 level2=0.5 time2=0.01 level3=0 \
             time3=0.1 level4=0.7 time4=0.1";
        let play = |more: &str, gate: &[usize]| {
            let settings = format!("{levels} {more}");
            let take = Take {
                settings: &settings,
                gate,
                ..TAKE
            };
            take.play()
        };
        let key = [0, 4_800];
        // Released: through zero, back up, and as that was the last, to zero.
        let course = play("", &key);
        assert_eq!(course.out[4_700], 0.5);
        assert!(course.out[9_600].abs() < 1e-3 && course.out[14_390] > 0.69);
        assert_eq!(course.out[15_000], 0.0);
        // The voice waits for it as long as that takes.
        let more = |frame: usize| course.more[frame / 128];
        assert!(!more(4_000) && more(5_000) && more(9_600) && more(14_000) && !more(15_200));
        // Held: it stays where the key left it.
        let course = play("on_release=1", &key);
        assert!(course.out[4_800..].iter().all(|x| *x == 0.5));
        // Played on: the key was never asked.
        let on = play("on_release=2", &key).out;
        for (more, gate) in [("on_release=2", [0, 100]), ("sustain=0", [0, 47_999])] {
            let same = play(more, &gate).out;
            assert!(on[..47_000]
                .iter()
                .zip(&same)
                .all(|(a, b)| (a - b).abs() < 1e-5));
        }
        assert_eq!(*on.last().unwrap(), 0.7);
        // Without a stage to leave by, it is over at once but does not click.
        let out = play("count=2", &key).out;
        assert!(out[5_290] < 0.01 && largest_step(&out[4_700..]) < 0.01);
    }

    #[test]
    fn velocity_time_and_live_settings() {
        let soft = Take {
            settings: "velocity=0.5",
            velocity: &[0.4],
            ..TAKE
        };
        let level = *soft.play().out.last().unwrap();
        assert!((level - 0.6 * 0.7).abs() < 1e-6, "{level}");

        // A quarter of the control's range: a factor of 400^(1/4).
        let settings = "count=1 level1=1 time1=0.02 curve1=0 sustain=1";
        let slower = Take {
            settings,
            time: 0.25,
            ..TAKE
        };
        let out = slower.play().out;
        let half = out.iter().position(|x| *x >= 0.5).unwrap() as f32 / RATE;
        let due = 0.01 * 400f32.powf(0.25);
        assert!((half / due - 1.0).abs() < 0.01, "{half} s, {due} due");

        // The sustain level can be turned while it is held.
        let turned = Take {
            moves: &[(24_000, "level2", -0.5)],
            ..TAKE
        };
        let out = turned.play().out;
        assert_eq!(*out.last().unwrap(), -0.5);
        assert!(largest_step(&out[20_000..]) < 0.01);
    }

    /// Everything as short as it gets, everything as steep, and round and round.
    #[test]
    fn it_survives_its_own_extremes() {
        let mut settings = "count=8 loop=1 loop_end=8 time_scale=0.05".to_string();
        for i in 1..9 {
            let up = if i % 2 == 0 { 1 } else { -1 };
            settings += &format!(" level{i}={up} time{i}=0.0005 curve{i}={}", 10 * up);
        }
        let course = Take {
            settings: &settings,
            ..TAKE
        }
        .play();
        assert!(course.out.iter().all(|x| x.abs() <= 1.0));
        assert!(largest_step(&course.out[..100]) > 1.0);
    }

    /// A setting turned while nothing moves is there when the next note starts, not
    /// on its way.
    #[test]
    fn what_is_turned_at_rest_is_there_for_the_next_note() {
        let play = |settings, moves| {
            Take {
                settings,
                gate: &[0, 4_800, 40_000],
                moves,
                ..TAKE
            }
            .play()
            .out[40_000..]
                .to_vec()
        };
        let turned = play("time_scale=0.05", &[(30_000, "time_scale", 20.0)]);
        let set = play("time_scale=20 time3=0.0005", &[]);
        for (i, (turned, set)) in turned.iter().zip(&set).enumerate() {
            assert!((turned - set).abs() < 1e-4, "{i}: {turned} for {set}");
        }
    }
}
