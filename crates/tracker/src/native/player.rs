//! The native sequencer: walks a [`NativeProgram`] row by row and tick by tick
//! and says what every track's voice is told to do, in song seconds.
//!
//! It is the another_synth DAW's playback engine for a native song, a port of
//! `engine.ts` (`scheduleAhead`: the transport, the order list, `Bxx`, `Dxx`,
//! `E6x`, `EEx`, loops) and of `row-scheduler.ts` (`scheduleRow`), with times
//! kept the way the DAW keeps them: `next_row_time += sec_per_row`, a running
//! `f64` sum, so every time equals the DAW's to the last bit. The transport
//! (`new`, `seek`, `load_pattern`, `apply_timing_for_start`,
//! `prime_instrument_latches`, `advance`, `wrap_or_finish`, `set_loop`) is
//! copied from [`Player`](crate::Player), which stays as it was; what differs is
//! the second pass of a row (the native one: macros with ramps, note-off, the
//! retrigger-last-note rule, one ramp for a row of `1xx`, `2xx` or `Axy`).
//!
//! The sequencer is pure: it owns no voice and renders no audio. It emits
//! [`NativeCommand`]s with their times to a [`NativeObserver`], and the host
//! (the mixer's voice bank) turns them into sound. Time is on the *render
//! clock*: [`play`](NativePlayer::play) at frame `f` makes the first row start
//! at `f / rate` seconds, so [`frame_at`](NativePlayer::frame_at) of any
//! reported time is an absolute frame the host can use directly.
//! [`advance_to`](NativePlayer::advance_to) runs every row and tick that
//! falls before a frame, which is how a host keeps the sequencer a little
//! ahead of the audio. Nothing here allocates after [`NativePlayer::new`]: a
//! seek, a stop, a play, a loop wrap and a live cell edit
//! ([`program_mut`](NativePlayer::program_mut)) are all allocation-free.
//!
//! What the DAW does that is kept, deliberately: the second pass reads
//! `step.midi` for a tone portamento row with no note as the carried target
//! (`NStep::target_midi`); the track's last note (`lastTrackNote`) is recorded
//! by every note-on and revived by a row that has an instrument and nothing
//! else but a macro (the stray rule, `shouldRetriggerLastNote`); a tempo or
//! speed on a row governs the whole row, its own ticks included; `Bxx` past
//! the order list stops the song without ending it (no `end_time`).

use super::program::{NStep, NativeProgram, RampKind, MAX_TRACKS};
use crate::effects::{js_round, Command, Commands, EffectState};
use crate::profile::{Effect, EffectType, ExtSub, Profile};
use crate::{Loop, PitchSource, Position, Ramp};

/// How a macro ramp's end is placed, ten microseconds off the target row so a
/// ramp and the next row's `set` never land on the same instant.
const RAMP_EPSILON: f64 = 1e-5;

/// Options for a [`NativePlayer`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeOptions {
    /// Wrap to the first order at the end instead of ending (the DAW's loop
    /// switch). A wrap cuts every note and resets every track.
    pub looped: bool,
    /// Play the pitch the pre-fix another_synth DAW played (the Amiga period
    /// table: notes from MIDI 59 up clamped to 245.22 Hz, slides and vibrato in
    /// period units), as the oracle for the fixtures' `daw` streams. Off, a
    /// note is `440 * 2^((midi - 69) / 12)` exactly.
    pub daw_pitch: bool,
}

impl Default for NativeOptions {
    fn default() -> Self {
        NativeOptions {
            looped: true,
            daw_pitch: false,
        }
    }
}

/// The transport as a plain value: where the sequencer is (not where the audio
/// is: a host that runs the sequencer ahead of its output reads the audible row
/// from its own position log).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NativeStatus {
    /// Running (false before [`NativePlayer::play`], after a stop, and once
    /// the song has finished).
    pub playing: bool,
    /// The song has played to its end, or a `Bxx` jumped past the order list
    /// (never, while it is looped and nothing jumps past the end).
    pub finished: bool,
    pub order: u16,
    pub pattern: u16,
    pub row: u16,
    /// The tick of the row playing, 0 on its first.
    pub tick: u8,
    /// Ticks per row, of the row playing (what [`timing`](NativePlayer::timing)
    /// says, while stopped or not yet started).
    pub speed: u8,
    /// Beats per minute, likewise.
    pub bpm: f64,
    /// Rows started since the player was made (a repeated row of a pattern
    /// delay included).
    pub rows_started: u32,
    /// The frame the sequencer has been advanced to.
    pub frame: u64,
}

/// A row that has just started, after its own first pass: `speed` and `bpm`
/// are what govern it (its `Fxx` commands included).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowInfo {
    /// Song seconds, the row's first tick.
    pub time: f64,
    pub order: usize,
    /// The pattern's index in the program.
    pub pattern: usize,
    pub row: usize,
    pub speed: u32,
    pub bpm: f64,
    /// A repeat of the row by a pattern delay (`EEx`): it holds the row's
    /// notes and runs only its effects again.
    pub repeat: bool,
    /// The song came back here by a loop: the first row after the last one of a looped
    /// pattern or range, or of a looped song. (A `Bxx`, a `Dxx` and an `E6x` are the song's
    /// own way and no loop, but for a `Dxx` that a looped pattern or range holds inside.)
    pub wrap: bool,
    pub sec_per_row: f64,
    pub sec_per_tick: f64,
    /// The ticks of the song before it ([`NativeProgram::ticks_to`]), those of a row that is held
    /// before it included. They go on from row to row as the song is played, and are counted anew
    /// where it goes back.
    pub ticks: u64,
}

/// Where a command comes from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeCtx {
    /// Song seconds the command takes effect at (a tick's own time for a
    /// command of a tick after the first).
    pub time: f64,
    pub order: usize,
    /// The pattern's index in the program.
    pub pattern: usize,
    pub row: usize,
    pub track: usize,
    /// The instrument slot the track plays (1-based); 0 is an id no slot has
    /// (`0A`, `00`, `131`...): nothing can play it.
    pub instrument: u8,
    /// The length of a tick of this row, seconds.
    pub tick_seconds: f64,
}

/// How a pitch change ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PitchEnd {
    /// At once, at the command's time.
    Step,
    /// A glide, exponential in frequency, from wherever the pitch is at the
    /// command's time to this frequency at `until` (song seconds): the DAW's
    /// one ramp for a row of `1xx` or `2xx`.
    Exponential { until: f64 },
}

/// How a volume change ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VolumeEnd {
    /// The DAW's unqualified volume: a linear ramp from the previous change.
    FromPrevious,
    /// At once.
    Step,
    /// A linear glide to this volume at `until` (song seconds): the DAW's one
    /// ramp for a row of `Axy`.
    Linear { until: f64 },
}

/// A macro ramp: from the macro's value at the command's time to `target`,
/// reaching it at `until` (song seconds).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MacroGlide {
    pub target: f64,
    pub until: f64,
    pub kind: RampKind,
}

/// What a track's voice is told to do. The DAW's scheduled-event handlers:
/// the commands of the effect processor plus the macro, and the ramp ends the
/// row scheduler collapses a row of slides into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativeCommand {
    /// Start a note, cutting the track's previous one. `velocity` is 0-127;
    /// `frequency` is what plays (never `midi`: the DAW's bank plays the
    /// processor's frequency); `pan` 0-1 is the row's macro 0 (the synth
    /// ignores it); `offset` is a `9xx` in sample frames.
    NoteOn {
        midi: f64,
        velocity: u8,
        frequency: f64,
        pan: Option<f64>,
        offset: Option<u32>,
    },
    /// Release the track's note. `midi` is the note a `###` row releases.
    NoteOff { midi: Option<f64> },
    /// Restart the note (`E9x`, `Rxy`).
    Retrigger {
        midi: f64,
        velocity: u8,
        frequency: f64,
    },
    Pitch {
        frequency: f64,
        source: Option<PitchSource>,
        end: PitchEnd,
    },
    /// 0-1.
    Volume { volume: f64, end: VolumeEnd },
    /// -1 (left) to 1.
    Pan { pan: f64 },
    /// `Lxx`.
    EnvelopePosition { tick: u32 },
    /// Macro `index` (0..=3) of the instrument, every voice of it, to `value`
    /// (0-1), then on to a ramp's target. `ctx.track` is the track of the row.
    Macro {
        index: u8,
        value: f64,
        ramp: Option<MacroGlide>,
    },
}

impl From<Command> for NativeCommand {
    /// The commands of the effect processor, as the row scheduler dispatches
    /// them: a volume with no ramp or a linear one is the DAW's unqualified
    /// volume (the processor never asks for a linear one), a pitch is a step.
    fn from(command: Command) -> NativeCommand {
        match command {
            Command::NoteOn {
                midi,
                velocity,
                frequency,
                pan,
                offset,
            } => NativeCommand::NoteOn {
                midi,
                velocity,
                frequency,
                pan,
                offset,
            },
            Command::NoteOff => NativeCommand::NoteOff { midi: None },
            Command::Retrigger {
                midi,
                velocity,
                frequency,
            } => NativeCommand::Retrigger {
                midi,
                velocity,
                frequency,
            },
            Command::Pitch { frequency, source } => NativeCommand::Pitch {
                frequency,
                source,
                end: PitchEnd::Step,
            },
            Command::Volume { volume, ramp } => NativeCommand::Volume {
                volume,
                end: match ramp {
                    Ramp::Step => VolumeEnd::Step,
                    Ramp::Default | Ramp::Linear => VolumeEnd::FromPrevious,
                },
            },
            Command::Pan { pan } => NativeCommand::Pan { pan },
            Command::EnvelopePosition { tick } => NativeCommand::EnvelopePosition { tick },
        }
    }
}

/// Sees what the sequencer does, as it does it. Times are song seconds.
pub trait NativeObserver {
    /// A row has started (see [`RowInfo`]); its commands follow.
    fn row(&mut self, info: &RowInfo) {
        let _ = info;
    }
    fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
        let _ = (ctx, command);
    }
    /// `Gxx` / `Hxy`, and 1.0 at a restart.
    fn global_volume(&mut self, time: f64, volume: f64) {
        let _ = (time, volume);
    }
    /// `E0x`, the Amiga LED filter (a host may ignore it).
    fn filter(&mut self, time: f64, on: bool) {
        let _ = (time, on);
    }
    /// The volume column of a row without a note, on a slot whose strikes are kept apart
    /// ([`NativePlayer::set_apart`]): the note the track holds counts as struck with this, 0-1.
    fn velocity(&mut self, ctx: &NativeCtx, velocity: f64) {
        let _ = (ctx, velocity);
    }
    /// The song looped back to its start and every note was cut.
    fn all_notes_off(&mut self, time: f64) {
        let _ = time;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PositionCommand {
    Jump(usize),
    Break(usize),
}

/// One track: the DAW's `TrackEffectState`, this row's tick work, and the last
/// note it played.
struct Track {
    fx: EffectState,
    /// The effect that has work on the ticks after the first of this row, when
    /// it is not collapsed into a ramp.
    tick_effect: Option<Effect>,
    /// What the volume column says a note is struck with, 0-255, for a slot that keeps it
    /// apart from the level.
    struck: u8,
    /// `lastTrackNote`: the midi and the 0-255 velocity of the last note-on
    /// the track made (a retrigger does not count).
    last_note: Option<(f64, u8)>,
}

impl Track {
    fn new(profile: Profile) -> Track {
        Track {
            fx: EffectState::new(profile),
            tick_effect: None,
            struck: 255,
            last_note: None,
        }
    }
}

/// Plays a [`NativeProgram`]: see the module docs.
pub struct NativePlayer {
    program: NativeProgram,
    /// By slot: the volume column is what a note is struck with and `Cxx`, `Axy` and the like
    /// are a level on top of it, instead of one volume for both.
    apart: [bool; 256],
    profile: Profile,
    rate: f64,
    options: NativeOptions,
    tracks: Vec<Track>,

    // Transport, as engine.ts keeps it.
    order: usize,
    last_row: isize,
    length: usize,
    next_row_time: f64,
    speed: u32,
    bpm: f64,
    pending_position: Option<PositionCommand>,
    loop_start: usize,
    loop_count: u8,
    loop_pending: bool,
    delay_count: u8,
    delay_repeating: bool,
    global_volume: f64,
    /// The song time the song ends at (the DAW's `pendingEndTime`, where it
    /// fires `songEnd`): the end of the order list when not looped, or a `Bxx`
    /// out of the last pattern to itself or earlier.
    end_time: Option<f64>,
    /// The song time the sequencer stopped at, by `end_time` or by a `Bxx`
    /// past the order list (which has no `end_time`: the DAW stops without
    /// `songEnd`).
    finish_time: Option<f64>,
    finished: bool,
    playing: bool,
    repeat: Loop,
    /// A seek has put the playhead on a row that has not played yet.
    fresh_seek: bool,
    /// A loop has gone back, to a row that has not started yet.
    wrap_pending: bool,
    rows_started: u32,
    wrapped_at: Option<u64>,
    /// The song's ticks before the row that starts next.
    ticks: u64,

    // The row playing.
    row: usize,
    row_time: f64,
    row_bpm: f64,
    sec_per_tick: f64,
    ticks_per_row: u32,
    next_tick: u32,
    position: Position,

    /// The frame the sequencer has been advanced to (or told to start at).
    frame: u64,
}

/// `shouldRetriggerLastNote` for a native song: a row that names an instrument
/// (its own or the pattern's sticky one) and carries nothing else but a macro
/// revives the track's last note; a volume slide only with a note.
fn should_retrigger_last_note(new_note: Option<f64>, step: &NStep) -> bool {
    if new_note.is_some() || step.instrument.is_none() || step.velocity.is_some() {
        return false;
    }
    if step.speed.is_some() || step.tempo.is_some() {
        return false;
    }
    match step.effect {
        None => true,
        Some(e) if e.kind == EffectType::VolSlide => step.midi.is_some(),
        Some(_) => false,
    }
}

/// The effects whose ticks collapse into one ramp (`RAMPABLE_EFFECTS`).
fn rampable(kind: EffectType) -> bool {
    matches!(
        kind,
        EffectType::PortaUp | EffectType::PortaDown | EffectType::VolSlide
    )
}

impl NativePlayer {
    /// A player for `program` at `sample_rate`, stopped at order 0 row 0 (call
    /// [`play`](Self::play)). Everything is allocated here.
    pub fn new(program: NativeProgram, sample_rate: f32, options: NativeOptions) -> NativePlayer {
        let profile = Profile::native(options.daw_pitch);
        let mut tracks = Vec::with_capacity(MAX_TRACKS);
        tracks.resize_with(program.tracks().min(MAX_TRACKS), || Track::new(profile));
        let mut player = NativePlayer {
            speed: program.speed().clamp(1, 255),
            bpm: program.bpm().clamp(32.0, 255.0),
            program,
            apart: [false; 256],
            profile,
            rate: sample_rate as f64,
            options,
            tracks,
            order: 0,
            last_row: -1,
            length: 64,
            next_row_time: 0.0,
            pending_position: None,
            loop_start: 0,
            loop_count: 0,
            loop_pending: false,
            delay_count: 0,
            delay_repeating: false,
            global_volume: 1.0,
            end_time: None,
            finish_time: None,
            finished: false,
            playing: false,
            repeat: Loop::None,
            fresh_seek: false,
            wrap_pending: false,
            rows_started: 0,
            wrapped_at: None,
            ticks: 0,
            row: 0,
            row_time: 0.0,
            row_bpm: 120.0,
            sec_per_tick: 0.0,
            ticks_per_row: 0,
            next_tick: 0,
            position: Position {
                order: 0,
                pattern: 0,
                row: 0,
            },
            frame: 0,
        };
        player.seek(0, 0, 0);
        player
    }

    pub fn program(&self) -> &NativeProgram {
        &self.program
    }

    /// The program, for a live cell edit ([`NativeProgram::set_cell`]): the
    /// song plays the new cell the next time it reaches it.
    pub fn program_mut(&mut self) -> &mut NativeProgram {
        &mut self.program
    }

    /// Keeps what a slot's notes are struck with apart from their level: a note's velocity is
    /// then the volume column's alone and is told again when the column changes it
    /// ([`NativeObserver::velocity`]), and every `Volume` is what `Cxx` and the effects make of
    /// it, 1 at rest. For a slot whose sound follows the velocity in a way of its own. Off,
    /// the way it always was, the two are one.
    pub fn set_apart(&mut self, slot: u8, apart: bool) {
        self.apart[slot as usize] = apart;
    }

    /// Goes on with another program of the same song in the place of this one, which is left in
    /// `program`: patterns were added, removed, moved or made longer, or the song has another start
    /// tempo or more tracks. The row that plays goes on as it began, the next one is the new
    /// program's: the playhead stays with its pattern ([`NativeProgram::order_in`]), a row past
    /// the end of a shorter pattern is its last. Tempo and speed stay unless the start tempo or
    /// speed changed. A song that has come to its end stays there. Allocates and frees nothing:
    /// the old program is the caller's to free.
    pub fn swap_program(&mut self, program: &mut NativeProgram) {
        std::mem::swap(&mut self.program, program);
        let (old, program) = (&*program, &self.program);
        self.tracks.truncate(program.tracks().min(MAX_TRACKS));
        while self.tracks.len() < program.tracks().min(MAX_TRACKS) {
            self.tracks.push(Track::new(self.profile));
        }
        self.repeat = match self.repeat {
            Loop::Pattern(order) => Loop::Pattern(old.order_in(order, program)),
            Loop::Range { order, row0, row1 } => Loop::Range {
                order: old.order_in(order, program),
                row0,
                row1,
            },
            none => none,
        };
        let order = old.order_in(self.position.order, program);
        let retimed = (old.bpm(), old.speed()) != (program.bpm(), program.speed());
        if !self.playing {
            self.seek(order, self.position.row, self.frame);
            return;
        }
        self.position.order = order;
        self.position.pattern = self.program.pattern_at(order).unwrap_or(0);
        if self.finished {
            return;
        }
        self.order = order;
        self.load_pattern();
        let last = self.length as isize - 1;
        self.position.row = self.position.row.min(last as usize);
        self.last_row = self.last_row.min(last);
        if self.loop_start > last as usize {
            self.loop_start = 0;
            self.loop_count = 0;
            self.loop_pending = false;
        }
        if retimed {
            let next = (self.last_row + 1).max(0) as usize;
            self.apply_timing_for_start(order, next);
        }
    }

    /// Two tracks have each other's places in the program that comes next
    /// ([`swap_program`](Self::swap_program)): what they remember of their notes and effects
    /// goes with them. Allocates nothing.
    pub fn swap_tracks(&mut self, a: usize, b: usize) {
        if a.max(b) >= MAX_TRACKS {
            return;
        }
        while self.tracks.len() <= a.max(b) {
            self.tracks.push(Track::new(self.profile));
        }
        self.tracks.swap(a, b);
    }

    pub fn options(&self) -> NativeOptions {
        self.options
    }

    pub fn sample_rate(&self) -> f32 {
        self.rate as f32
    }

    /// Where the sequencer is: the row it has most recently started (or, not
    /// playing, the row it will start at).
    pub fn position(&self) -> Position {
        self.position
    }

    pub fn status(&self) -> NativeStatus {
        let in_row = self.playing && !self.fresh_seek && self.ticks_per_row > 0;
        NativeStatus {
            playing: self.playing && !self.finished,
            finished: self.finished,
            order: self.position.order.min(u16::MAX as usize) as u16,
            pattern: self.position.pattern.min(u16::MAX as usize) as u16,
            row: self.position.row.min(u16::MAX as usize) as u16,
            tick: if self.playing && !self.fresh_seek {
                self.next_tick.saturating_sub(1).min(255) as u8
            } else {
                0
            },
            speed: if in_row {
                self.ticks_per_row
            } else {
                self.speed
            }
            .min(255) as u8,
            bpm: if in_row { self.row_bpm } else { self.bpm },
            rows_started: self.rows_started,
            frame: self.frame,
        }
    }

    /// Whether the song is running (false before [`play`](Self::play), after a
    /// stop).
    pub fn playing(&self) -> bool {
        self.playing
    }

    /// Starts the song at output frame `at_frame` from where it is: the
    /// position a seek or a stop left. A song that has finished starts again
    /// from the top. Does nothing while it plays.
    pub fn play(&mut self, at_frame: u64) {
        if self.playing && !self.finished {
            return;
        }
        if self.finished {
            self.seek(0, 0, at_frame);
        }
        self.playing = true;
        self.frame = at_frame;
        self.next_row_time = at_frame as f64 / self.rate;
        self.next_tick = self.ticks_per_row;
        self.wrapped_at = None;
    }

    /// Stops the song where the sequencer is. Its position stays (and
    /// [`play`](Self::play) starts from that row), which is the row the
    /// sequencer has *started*: a host that runs it ahead of its output stops
    /// with [`stop_at`](Self::stop_at) and the row it is playing.
    pub fn stop(&mut self) {
        let at = self.position;
        self.stop_at(at.order, at.row, self.frame);
    }

    /// Stops the song and puts the playhead on `order` and `row` (the row the
    /// listener is hearing, which is behind the sequencer by the look-ahead),
    /// from a clean state: a [`play`](Self::play) from here starts that row
    /// again, so no row between it and where the sequencer had got to is
    /// skipped. `at_frame` is the output frame of the stop.
    pub fn stop_at(&mut self, order: usize, row: usize, at_frame: u64) {
        self.playing = false;
        self.seek(order, row, at_frame);
    }

    /// Starts again from `order` and `row` at output frame `at_frame`, from a
    /// clean state (every track reset, the pattern loop and delay forgotten).
    /// Speed and tempo are those the song would have reached by playing there
    /// in order, and each track holds the instrument it would have held. Works
    /// while stopped (the position moves, and [`play`](Self::play) starts there)
    /// and does not change whether the song is running. Out-of-range positions
    /// are clamped.
    pub fn seek(&mut self, order: usize, row: usize, at_frame: u64) {
        let order = order.min(self.program.order_count().saturating_sub(1));
        self.reset_effect_states();
        self.order = order;
        self.load_pattern();
        let row = row.min(self.length.saturating_sub(1));
        self.last_row = row as isize - 1;
        self.frame = at_frame;
        self.next_row_time = at_frame as f64 / self.rate;
        self.next_tick = self.ticks_per_row;
        self.finished = false;
        self.end_time = None;
        self.finish_time = None;
        self.wrapped_at = None;
        self.apply_timing_for_start(order, row);
        self.prime_instrument_latches(order, row);
        self.fresh_seek = true;
        self.wrap_pending = false;
        self.ticks = self.program.ticks_to(order, row);
        self.position = Position {
            order,
            pattern: self.program.pattern_at(order).unwrap_or(0),
            row,
        };
    }

    /// Repeats a pattern or a range of rows instead of moving on (see
    /// [`Loop`]). Takes effect at the next row; it does not move the playhead.
    pub fn set_loop(&mut self, repeat: Loop) {
        self.repeat = repeat;
    }

    pub fn loop_region(&self) -> Loop {
        self.repeat
    }

    /// Wrap at the end of the song (a restart) or end it. Takes effect when
    /// the sequencer next reaches the end.
    pub fn set_looped(&mut self, looped: bool) {
        self.options.looped = looped;
    }

    /// Sets tempo and speed now (`SongControl::Timing`): beats per minute
    /// (held to 32..=255) and ticks per row (1..=255). The rows already started
    /// keep their timing, and so does the start time of the next one (it was
    /// fixed when the row before it began); the next row to start is the first
    /// timed by the new values, its own length too, as an `Fxx` on a row
    /// governs that whole row.
    pub fn set_timing(&mut self, bpm: f64, speed: u32) {
        self.set_bpm(bpm);
        self.set_speed(speed);
    }

    /// The tempo and speed the next row to start takes: `(bpm, ticks per
    /// row)`, held to 32..=255 and 1..=255 (the rows before it may have
    /// changed them with `Fxx`; [`set_timing`](Self::set_timing) sets them).
    pub fn timing(&self) -> (f64, u32) {
        (self.bpm, self.speed)
    }

    /// Runs every row and tick of the song that starts before output frame
    /// `until_frame` (a time `t` is before it when `frame_at(t) < until_frame`),
    /// telling `observer`. Does nothing while the song is not playing.
    pub fn advance_to(&mut self, until_frame: u64, observer: &mut dyn NativeObserver) {
        self.frame = self.frame.max(until_frame);
        if !self.playing {
            return;
        }
        while let Some(time) = self.next_event_time() {
            if self.frame_at(time) >= until_frame {
                break;
            }
            self.run_event(observer);
        }
    }

    /// Starts the song's next row, telling `observer`, and leaves out the ticks between: for who
    /// wants to know when the rows are. The time of the song's end once it is over.
    pub(super) fn next_row(&mut self, observer: &mut dyn NativeObserver) -> Option<f64> {
        self.advance(observer);
        self.end_time.or(self.finish_time)
    }

    /// Whether the rows that come are a further round of a pattern loop (`E6x`).
    pub(super) fn in_pattern_loop(&self) -> bool {
        self.loop_count > 0
    }

    /// The output frame a song time falls on: the first frame at or after it,
    /// with the DAW's tolerance for a time that is a rounding error above a
    /// frame.
    pub fn frame_at(&self, time: f64) -> u64 {
        (time * self.rate - 1e-6).ceil().max(0.0) as u64
    }

    /// The frame of the first wrap to the start since the last
    /// [`play`](Self::play) or [`seek`](Self::seek): the end of the order list
    /// or a `Dxx` out of the last pattern, while looped. The sequencer is on
    /// its second round from here, so a host that wants a single run ends
    /// there.
    pub fn wrapped_at(&self) -> Option<u64> {
        self.wrapped_at
    }

    /// Whether the song has played to its end or been stopped by a `Bxx` past
    /// the order list. A looped song finishes only by that jump.
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// The song time the song ends at (the DAW's `songEnd` time), when it
    /// ends: set a little before [`finished`](Self::finished), while the last
    /// row plays out. None while it plays, after a `Bxx` past the order list
    /// and while looped.
    pub fn end_time(&self) -> Option<f64> {
        self.end_time
    }

    /// The song time the sequencer stopped at (`end_time`, or the end of the
    /// row that jumped past the order list): None while it runs. A host
    /// ends its output at `frame_at` of it.
    pub fn finish_time(&self) -> Option<f64> {
        self.finish_time
    }

    /// Seconds per row at the speed and tempo now.
    pub fn sec_per_row(&self) -> f64 {
        self.ms_per_row() / 1000.0
    }

    /// Seconds per tick of the row playing.
    pub fn sec_per_tick(&self) -> f64 {
        self.sec_per_tick
    }

    fn load_pattern(&mut self) {
        let pattern = self.program.pattern_at(self.order).unwrap_or(0);
        self.length = self.program.pattern_rows(pattern).map_or(64, |r| r.max(1));
    }

    /// Speed and tempo as the last rows before `order`/`row` set them (the
    /// DAW's `applyTimingForStartPosition`): jumps in the skipped rows are
    /// ignored. A later row wins, and within a row a later track.
    fn apply_timing_for_start(&mut self, order: usize, row: usize) {
        let (mut speed, mut bpm) = (self.program.speed(), self.program.bpm());
        for index in 0..=order.min(self.program.order_count().saturating_sub(1)) {
            let Some(pattern) = self.program.pattern_at(index) else {
                continue;
            };
            if index == order {
                let rows = self.program.pattern_rows(pattern).unwrap_or(0);
                let tracks = self.program.pattern_tracks(pattern).unwrap_or(0);
                for r in 0..row.min(rows) {
                    for t in 0..tracks {
                        if let Some(step) = self.program.step(pattern, r, t) {
                            if let Some(s) = step.speed {
                                speed = s as u32;
                            }
                            if let Some(b) = step.tempo {
                                bpm = b as f64;
                            }
                        }
                    }
                }
            } else if let Some(summary) = self.program.summary(pattern) {
                if let Some((_, _, s)) = summary.last_speed {
                    speed = s as u32;
                }
                if let Some((_, _, b)) = summary.last_tempo {
                    bpm = b as f64;
                }
            }
        }
        self.set_speed(speed);
        self.set_bpm(bpm);
    }

    /// The instrument each track would hold had the song played to here (the
    /// DAW's `primeTrackInstrumentLatches`): the last step of the track that
    /// had one, in the patterns before `order` and the rows before `row` of
    /// the pattern at it. Fills a latch that is unset.
    fn prime_instrument_latches(&mut self, order: usize, row: usize) {
        if order == 0 && row == 0 {
            return;
        }
        let last_order = order.min(self.program.order_count().saturating_sub(1));
        for t in 0..self.tracks.len() {
            let mut latched: Option<u8> = None;
            for index in 0..=last_order {
                let Some(pattern) = self.program.pattern_at(index) else {
                    continue;
                };
                let found = if index == last_order {
                    let rows = self.program.pattern_rows(pattern).unwrap_or(0);
                    (0..row.min(rows))
                        .rev()
                        .find_map(|r| self.program.step(pattern, r, t).and_then(|s| s.instrument))
                } else {
                    self.program
                        .summary(pattern)
                        .and_then(|s| s.track_instrument.get(t).copied().flatten())
                        .map(|(_, instrument)| instrument)
                };
                if found.is_some() {
                    latched = found;
                }
            }
            if let Some(instrument) = latched {
                self.tracks[t].fx.instrument.get_or_insert(instrument);
            }
        }
    }

    fn set_speed(&mut self, speed: u32) {
        self.speed = speed.clamp(1, 255);
    }

    fn set_bpm(&mut self, bpm: f64) {
        self.bpm = bpm.clamp(32.0, 255.0);
    }

    /// timing-system.ts's arithmetic, in its order, so times agree with it.
    fn ms_per_row(&self) -> f64 {
        (60_000.0 / self.bpm) / 4.0 * (self.speed as f64 / 6.0)
    }

    fn reset_effect_states(&mut self) {
        let profile = self.profile;
        for track in &mut self.tracks {
            *track = Track::new(profile);
        }
        self.pending_position = None;
        self.loop_start = 0;
        self.loop_count = 0;
        self.loop_pending = false;
        self.delay_count = 0;
        self.delay_repeating = false;
        self.global_volume = 1.0;
    }

    /// The song time of the next row or tick, or None once the song is over.
    fn next_event_time(&self) -> Option<f64> {
        if self.finished {
            return None;
        }
        if self.next_tick < self.ticks_per_row {
            return Some(self.row_time + self.next_tick as f64 * self.sec_per_tick);
        }
        if let Some(end) = self.end_time {
            return Some(end);
        }
        Some(self.next_row_time)
    }

    fn run_event(&mut self, observer: &mut dyn NativeObserver) {
        if self.next_tick < self.ticks_per_row {
            let tick = self.next_tick;
            self.next_tick += 1;
            self.run_tick(tick, observer);
        } else if let Some(end) = self.end_time {
            self.finished = true;
            self.finish_time = Some(end);
        } else {
            self.advance(observer);
        }
    }

    /// One pass of `scheduleAhead`'s loop: settles where the song goes next
    /// and starts that row, or ends the song.
    fn advance(&mut self, observer: &mut dyn NativeObserver) {
        loop {
            let current = self.last_row + 1;
            let actual = (current as usize) % self.length;

            if let Some(command) = self.pending_position.filter(|_| !self.delay_repeating) {
                self.pending_position = None;
                let count = self.program.order_count();
                if let Some((first, last)) = self.loop_rows() {
                    // A looped pattern ignores a jump, and a break goes to its
                    // row in the loop.
                    if let PositionCommand::Break(target) = command {
                        let row = if (first..=last).contains(&target) {
                            target
                        } else {
                            first
                        };
                        self.go_back(row);
                    }
                    continue;
                }
                match command {
                    PositionCommand::Jump(target) => {
                        if target >= count {
                            // ProTracker stops when jumping past the order
                            // list; the DAW stops with no `songEnd`.
                            self.finished = true;
                            self.finish_time = Some(self.next_row_time);
                            return;
                        }
                        // Out of the last pattern to itself or earlier, a song
                        // that does not loop would repeat from the jump
                        // forever: it ends where the next row would have begun.
                        if !self.options.looped && self.order == count - 1 && target <= self.order {
                            self.end_time = Some(self.next_row_time);
                            return;
                        }
                        self.order = target;
                        self.load_pattern();
                        self.last_row = -1;
                        self.ticks = self.program.ticks_to(target, 0);
                    }
                    PositionCommand::Break(target) => {
                        self.order += 1;
                        if self.order >= count && !self.wrap_or_finish(observer) {
                            return;
                        }
                        self.load_pattern();
                        let row = target.min(self.length - 1);
                        self.last_row = row as isize - 1;
                        if self.wrap_pending {
                            self.ticks = self.program.ticks_to(self.order, row);
                        }
                    }
                }
                continue;
            }

            if let Some((first, last)) = self.loop_rows() {
                // The row after the loop's last goes back to its first. A row
                // sought to beyond the loop plays once first.
                if !self.fresh_seek && current > last as isize {
                    self.go_back(first);
                    self.loop_start = 0;
                    self.loop_count = 0;
                    self.loop_pending = false;
                    continue;
                }
            } else if actual == 0 && current > 0 {
                self.order += 1;
                if self.order >= self.program.order_count() && !self.wrap_or_finish(observer) {
                    return;
                }
                self.load_pattern();
                self.loop_start = 0;
                self.loop_count = 0;
                self.loop_pending = false;
                self.last_row = -1;
                continue;
            }

            let time = self.next_row_time;
            self.schedule_row(actual, time, observer);

            if self.delay_count > 0 {
                self.delay_count -= 1;
                self.delay_repeating = true;
                self.next_row_time += self.sec_per_row();
                return;
            }
            self.delay_repeating = false;

            if self.loop_pending {
                self.loop_pending = false;
                self.last_row = self.loop_start as isize - 1;
                self.ticks = self.program.ticks_to(self.order, self.loop_start);
                self.next_row_time += self.sec_per_row();
                return;
            }

            self.next_row_time += self.sec_per_row();
            self.last_row = current;
            return;
        }
    }

    /// The transport's loop goes back to a row of its pattern.
    fn go_back(&mut self, row: usize) {
        self.last_row = row as isize - 1;
        self.wrap_pending = true;
        self.ticks = self.program.ticks_to(self.order, row);
    }

    /// The rows (first and last, both played) that repeat while the song is at
    /// this order, if a loop covers it.
    fn loop_rows(&self) -> Option<(usize, usize)> {
        let last_row = self.length.saturating_sub(1);
        match self.repeat {
            Loop::Pattern(order) if order == self.order => Some((0, last_row)),
            Loop::Range { order, row0, row1 } if order == self.order => {
                let last = row1.min(last_row);
                Some((row0.min(last), last))
            }
            _ => None,
        }
    }

    /// The order list ran out: wrap to the start (a restart, with every note
    /// cut) or end the song. False when the song ends.
    fn wrap_or_finish(&mut self, observer: &mut dyn NativeObserver) -> bool {
        if self.options.looped {
            self.order = 0;
            self.ticks = 0;
            self.wrap_pending = true;
            let time = self.next_row_time;
            observer.all_notes_off(time);
            if self.wrapped_at.is_none() {
                self.wrapped_at = Some(self.frame_at(time));
            }
            self.reset_effect_states();
            observer.global_volume(time, self.global_volume);
            return true;
        }
        self.end_time = Some(self.next_row_time);
        false
    }

    /// `scheduleRow`: tick 0 of `row`, at `time`.
    fn schedule_row(&mut self, row: usize, time: f64, observer: &mut dyn NativeObserver) {
        let repeat = self.delay_repeating;
        let order = self.order;
        let pattern = self.program.pattern_at(order).unwrap_or(0);
        self.position = Position {
            order,
            pattern,
            row,
        };
        self.fresh_seek = false;
        self.rows_started = self.rows_started.wrapping_add(1);

        let track_count = self.tracks.len();
        let mut steps = [None::<NStep>; MAX_TRACKS];
        for (t, step) in steps.iter_mut().enumerate().take(track_count) {
            *step = self.program.step(pattern, row, t).copied();
        }

        // First pass: speed, tempo and flow commands, and global volume.
        // (`F00` is speed 1 and not a stop, `E6x` does not move the loop start
        // at its end, for a native song; the profile's flags say so.)
        if !repeat {
            let mut row_has_delay = false;
            for step in steps.iter().take(track_count).flatten() {
                if let Some(speed) = step.speed {
                    self.set_speed(speed as u32);
                }
                if let Some(tempo) = step.tempo {
                    self.set_bpm(tempo as f64);
                }
                let Some(effect) = step.effect else {
                    continue;
                };
                match (effect.kind, effect.sub) {
                    (EffectType::PosJump, _) => {
                        self.pending_position =
                            Some(PositionCommand::Jump(effect.param() as usize));
                    }
                    (EffectType::PatBreak, _) => {
                        // Bxx on the row wins over a Dxx.
                        if !matches!(self.pending_position, Some(PositionCommand::Jump(_))) {
                            let target = effect.x as usize * 10 + effect.y as usize;
                            self.pending_position =
                                Some(PositionCommand::Break(target + row_has_delay as usize));
                        }
                    }
                    (EffectType::ExtEffect, Some(ExtSub::PatLoop)) => {
                        let count = effect.y;
                        if count == 0 {
                            self.loop_start = row;
                        } else {
                            // One countdown, loaded by the first visit and
                            // decremented by every later one.
                            if self.loop_count == 0 {
                                self.loop_count = count;
                            } else {
                                self.loop_count -= 1;
                            }
                            self.loop_pending = self.loop_count > 0;
                            if !self.loop_pending && self.profile.pattern_loop_end_resets_start {
                                self.loop_start = row + 1;
                            }
                        }
                    }
                    (EffectType::PatDelay, _) => {
                        if effect.y > 0 && self.delay_count == 0 {
                            self.delay_count = effect.y;
                            row_has_delay = true;
                        }
                    }
                    (EffectType::SetGlobalVol, _) => {
                        self.global_volume = (effect.param() as f64).clamp(0.0, 64.0) / 64.0;
                        observer.global_volume(time, self.global_volume);
                    }
                    (EffectType::GlobalVolSlide, _) => {
                        // Once a row, up or down (the DAW's reading).
                        let (up, down) = (effect.x as f64, effect.y as f64);
                        if up > 0.0 && down == 0.0 {
                            self.global_volume = (self.global_volume + up / 64.0).min(1.0);
                        } else if down > 0.0 && up == 0.0 {
                            self.global_volume = (self.global_volume - down / 64.0).max(0.0);
                        }
                        observer.global_volume(time, self.global_volume);
                    }
                    (EffectType::ExtEffect, Some(ExtSub::FilterToggle))
                        if self.profile.filter_toggle_command =>
                    {
                        observer.filter(time, effect.y & 1 == 0);
                    }
                    _ => {}
                }
            }
        }

        // The row's duration is taken after its own speed and tempo: they
        // govern the whole row, its ticks included.
        self.ticks_per_row = self.speed;
        self.sec_per_tick = self.ms_per_row() / self.ticks_per_row as f64 / 1000.0;
        let sec_per_row = self.sec_per_row();
        self.row = row;
        self.row_time = time;
        self.row_bpm = self.bpm;
        self.next_tick = 1;
        let tpr = self.ticks_per_row;
        observer.row(&RowInfo {
            time,
            order,
            pattern,
            row,
            speed: self.speed,
            bpm: self.bpm,
            repeat,
            wrap: std::mem::take(&mut self.wrap_pending),
            sec_per_row,
            sec_per_tick: self.sec_per_tick,
            ticks: self.ticks,
        });
        self.ticks += self.speed as u64;

        // Second pass: each track's step.
        for (t, step) in steps.iter().enumerate().take(track_count) {
            self.tracks[t].tick_effect = None;
            let Some(step) = step else {
                continue;
            };
            if let Some(i) = step.instrument {
                self.tracks[t].fx.instrument = Some(i);
            }
            let Some(instrument) = self.tracks[t].fx.instrument else {
                continue;
            };

            // A macro belongs to the instrument, every voice of it.
            if let (false, Some(m)) = (repeat, step.macro_cmd) {
                let ramp = m.ramp.filter(|r| r.target_row as usize > row).map(|r| {
                    let ideal = time + (r.target_row as usize - row) as f64 * sec_per_row;
                    MacroGlide {
                        target: r.target_value,
                        until: (time + RAMP_EPSILON).max(ideal - RAMP_EPSILON),
                        kind: r.kind,
                    }
                });
                self.emit(
                    t,
                    instrument,
                    time,
                    &NativeCommand::Macro {
                        index: m.index,
                        value: m.value,
                        ramp,
                    },
                    observer,
                );
            }

            let effect = step.effect;
            let tick_effect = effect.filter(|e| e.kind.is_tick_based());

            if repeat {
                // A pattern-delay repeat holds the row's notes and runs only
                // its tick effects again, from their tick 0.
                if let Some(e) = &tick_effect {
                    let mut out = Commands::default();
                    self.tracks[t].fx.tick_n(Some(e), 0, tpr, &mut out);
                    self.dispatch(t, instrument, time, &out, observer);
                }
            } else {
                if step.note_off {
                    self.emit(
                        t,
                        instrument,
                        time,
                        &NativeCommand::NoteOff {
                            midi: step.midi.map(f64::from),
                        },
                        observer,
                    );
                    self.tracks[t].fx.has_active_voice = false;
                    // A key-off cell runs nothing more (`noteOffRowRunsCell`
                    // is false for a native song).
                    continue;
                }

                // `step.midi` of the DAW: the row's note, or a tone
                // portamento's carried target.
                let mut new_note = step.target_midi().map(f64::from);
                let mut new_velocity = step.velocity;
                if should_retrigger_last_note(new_note, step) {
                    let track = &self.tracks[t];
                    match track.last_note {
                        Some((midi, velocity)) => {
                            new_note = Some(midi);
                            new_velocity = new_velocity.or(Some(velocity));
                        }
                        None => {
                            // No note recorded yet: the track state's own.
                            new_note = Some(js_round(track.fx.current_midi));
                            if new_velocity.is_none() && !self.apart[instrument as usize] {
                                new_velocity =
                                    Some(js_round(track.fx.current_volume.clamp(0.0, 1.0) * 255.0)
                                        as u8);
                            }
                        }
                    }
                }

                // A new note resets the track's effect state, but a tone
                // portamento's note is a target, not a start.
                let tone_porta = matches!(
                    effect.map(|e| e.kind),
                    Some(EffectType::TonePorta | EffectType::TonePortaVol)
                );
                let track = &mut self.tracks[t];
                if new_note.is_some() && !tone_porta {
                    track.fx.reset_for_note(false);
                }
                // The column is what the note is struck with, and the level starts anew.
                let mut own_volume = step.velocity;
                if self.apart[instrument as usize] {
                    track.struck = new_velocity.unwrap_or(track.struck);
                    new_velocity = new_velocity.map(|_| 255);
                    own_volume = own_volume.map(|_| 255);
                }
                let mut out = Commands::default();
                track.fx.tick0(
                    effect.as_ref(),
                    new_note,
                    new_velocity,
                    None,
                    Some(tpr),
                    step.pan,
                    false,
                    false,
                    &mut out,
                );
                self.dispatch(t, instrument, time, &out, observer);
                let struck = |c: &Command| matches!(c, Command::NoteOn { .. });
                if self.apart[instrument as usize]
                    && step.velocity.is_some()
                    && !out.as_slice().iter().any(struck)
                {
                    let velocity = self.tracks[t].struck as f64 / 255.0;
                    observer.velocity(&self.context(t, instrument, time), velocity);
                }
                // The row's own volume (a `Cxx`, a volume cell, or the
                // instrument column's full volume) is an instantaneous set,
                // unless tick 0 already stated one.
                let stated = out
                    .as_slice()
                    .iter()
                    .any(|c| matches!(c, Command::Volume { .. }));
                if let (Some(v), false) = (own_volume, stated) {
                    self.emit(
                        t,
                        instrument,
                        time,
                        &NativeCommand::Volume {
                            volume: (v as f64 / 255.0).clamp(0.0, 1.0),
                            end: VolumeEnd::Step,
                        },
                        observer,
                    );
                }
            }

            // Ticks 1 and on. A slide is one ramp over the row; every other
            // effect is stepped tick by tick as the song plays.
            if let Some(e) = tick_effect {
                if rampable(e.kind) {
                    self.collapse_into_ramp(t, instrument, time, &e, observer);
                } else {
                    self.tracks[t].tick_effect = Some(e);
                }
            }
        }
        // Tracks with no step this row do nothing: a native song neither
        // restores a vibrato's pitch nor continues a tone portamento through an
        // empty cell.
    }

    /// Runs every tick of a row of `1xx`, `2xx` or `Axy` now, to keep the
    /// track's state right, and tells the observer the last pitch and the last
    /// volume as one ramp each, ending at the row's last tick (the DAW's
    /// `canUseAutomationRamp` path).
    fn collapse_into_ramp(
        &mut self,
        t: usize,
        instrument: u8,
        time: f64,
        effect: &Effect,
        observer: &mut dyn NativeObserver,
    ) {
        let tpr = self.ticks_per_row;
        let mut final_frequency = None;
        let mut final_volume = None;
        let mut out = Commands::default();
        for tick in 1..tpr {
            self.tracks[t].fx.tick_n(Some(effect), tick, tpr, &mut out);
            for command in out.as_slice() {
                match *command {
                    Command::Pitch { frequency, .. } => final_frequency = Some(frequency),
                    Command::Volume { volume, .. } => final_volume = Some(volume),
                    _ => {}
                }
            }
        }
        let until = time + (tpr as f64 - 1.0) * self.sec_per_tick;
        if let Some(frequency) = final_frequency {
            self.emit(
                t,
                instrument,
                time,
                &NativeCommand::Pitch {
                    frequency,
                    source: None,
                    end: PitchEnd::Exponential { until },
                },
                observer,
            );
        }
        if let Some(volume) = final_volume {
            self.emit(
                t,
                instrument,
                time,
                &NativeCommand::Volume {
                    volume,
                    end: VolumeEnd::Linear { until },
                },
                observer,
            );
        }
    }

    /// Tick `tick` (1 and on) of the row playing.
    fn run_tick(&mut self, tick: u32, observer: &mut dyn NativeObserver) {
        let time = self.row_time + tick as f64 * self.sec_per_tick;
        let tpr = self.ticks_per_row;
        for t in 0..self.tracks.len() {
            let track = &mut self.tracks[t];
            let (Some(instrument), Some(effect)) = (track.fx.instrument, track.tick_effect) else {
                continue;
            };
            let mut out = Commands::default();
            track.fx.tick_n(Some(&effect), tick, tpr, &mut out);
            self.dispatch(t, instrument, time, &out, observer);
        }
    }

    /// Hands a track's commands to the observer, noting its note-ons.
    fn dispatch(
        &mut self,
        t: usize,
        instrument: u8,
        time: f64,
        commands: &Commands,
        observer: &mut dyn NativeObserver,
    ) {
        let apart = self.apart[instrument as usize];
        for command in commands.as_slice() {
            let mut command = NativeCommand::from(*command);
            let struck = self.tracks[t].struck;
            if apart {
                let at = js_round(struck as f64 / 255.0 * 127.0) as u8;
                match &mut command {
                    NativeCommand::NoteOn { velocity, .. }
                    | NativeCommand::Retrigger { velocity, .. } => *velocity = at,
                    _ => {}
                }
            }
            if let NativeCommand::NoteOn { midi, velocity, .. } = command {
                // `lastTrackNote`, on the 0-255 scale the volume cell uses.
                let column = js_round(velocity as f64 / 127.0 * 255.0).clamp(0.0, 255.0) as u8;
                self.tracks[t].last_note = Some((midi, if apart { struck } else { column }));
            }
            self.emit(t, instrument, time, &command, observer);
            if apart && matches!(command, NativeCommand::Retrigger { .. }) {
                // The strike says nothing of the level any more: it goes on where it was.
                let volume = self.tracks[t].fx.current_volume.clamp(0.0, 1.0);
                let end = VolumeEnd::Step;
                self.emit(
                    t,
                    instrument,
                    time,
                    &NativeCommand::Volume { volume, end },
                    observer,
                );
            }
        }
    }

    fn context(&self, t: usize, instrument: u8, time: f64) -> NativeCtx {
        NativeCtx {
            time,
            order: self.position.order,
            pattern: self.position.pattern,
            row: self.row,
            track: t,
            instrument,
            tick_seconds: self.sec_per_tick,
        }
    }

    fn emit(
        &self,
        t: usize,
        instrument: u8,
        time: f64,
        command: &NativeCommand,
        observer: &mut dyn NativeObserver,
    ) {
        observer.command(&self.context(t, instrument, time), command);
    }
}
