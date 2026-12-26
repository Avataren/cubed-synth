//! An LFO in time with the song: a cycle lasts a note value, in the place of its frequency.
//!
//! Each start mode means what it always does. One that keeps going has its place from the song's
//! beat, so that a cycle begins where the song does and all voices are at the same point of it; the
//! others begin with the key. Where it is is counted in cycles, from which the phase, the loop and
//! the random values all follow: nothing adds up over a long song.

use super::*;
use crate::beat::{beats_of, Beat};

/// How long it takes to go over to where the song has jumped to (my own choice: a jump of a filter
/// or a level in this time makes no click).
const MEND_SECONDS: f32 = 0.003;
/// The longest that a saw takes to fall and a square to change, before the beat it is due on. They
/// take the last of the table's 1024 steps, which of eight bars is 16 ms.
const EDGE_SECONDS: f32 = 0.001;
/// Cycles that do not count: a place is on a cycle's beginning from this much before it.
const NEAR: f64 = 1e-7;
/// The song moved, and did not only go on, from this many cycles on.
const MOVED: f64 = 1e-5;

pub(super) struct InTime {
    /// How many beats a cycle lasts, if the LFO is in time at all.
    pub cycle: Option<f64>,
    beat: Beat,
    /// Cycles since the start of the song or since the key, and the random value of the first.
    turns: f64,
    first: u32,
    /// How far it still is from where the song jumped to.
    mend: f32,
    /// Nobody hears where it was: there is nothing to go over from.
    fresh: bool,
}

impl InTime {
    pub fn new(rate: f32) -> InTime {
        InTime {
            cycle: None,
            beat: Beat::untold(rate),
            turns: 0.0,
            first: 0,
            mend: 0.0,
            fresh: true,
        }
    }

    /// The key started it over.
    pub fn start(&mut self, value: u32) {
        (self.turns, self.first, self.mend) = (0.0, value, 0.0);
    }

    /// Whether a cycle takes longer than a host waits for a silent voice to sound again (the MIDI
    /// synth three seconds).
    pub fn is_slow(&self) -> bool {
        self.cycle
            .is_some_and(|beats| beats * 60.0 > 3.0 * self.beat.bpm(0))
    }

    pub fn hear(&mut self, beat: Beat) {
        self.beat = beat;
    }
}

/// The whole cycles, and where it is in the one that is on.
fn split(turns: f64) -> (i64, f32) {
    let whole = (turns + NEAR).floor();
    (whole as i64, (turns - whole).max(0.0) as f32)
}

impl Lfo {
    /// A cycle lasts a note value ([`NOTE_VALUES`](crate::beat::NOTE_VALUES)), or, with `None`, as
    /// long as the frequency says.
    pub fn set_division(&mut self, division: Option<usize>) {
        let cycle = division.map(beats_of);
        match (self.time.cycle, cycle) {
            (None, Some(_)) => {
                self.time.turns = self.turns_so_far();
                self.time.first = self.cycle;
                // (Has it been heard since it was last at rest?)
                self.time.fresh = self.last_gain.is_none();
            }
            (Some(_), None) => self.leave_time(),
            _ => {}
        }
        self.time.cycle = cycle;
    }

    /// The cycles that led to the phase it is at.
    fn turns_so_far(&self) -> f64 {
        let (phase, start, end) = (self.phase, self.loop_start, self.loop_end);
        let turns = match self.loop_mode {
            _ if !self.has_reached_loop_end_once => phase,
            LfoLoopMode::Off => phase,
            LfoLoopMode::Loop => end + phase - start,
            LfoLoopMode::PingPong if self.direction < 0.0 => end + end - phase,
            LfoLoopMode::PingPong => end + end - start + phase - start,
        };
        f64::from(turns)
    }

    /// Its frequency counts again, from the phase it is at.
    fn leave_time(&mut self) {
        let turns = self.time.turns;
        self.phase = self.phase_at(turns);
        self.lost = 0.0;
        let looped = self.loops() && turns >= f64::from(self.loop_end);
        self.has_reached_loop_end_once = looped;
        let back = looped && self.loop_mode == LfoLoopMode::PingPong && {
            let over = turns - f64::from(self.loop_end);
            over.rem_euclid(2.0 * self.loop_width()) < self.loop_width()
        };
        self.direction = if back { -1.0 } else { 1.0 };
    }

    /// Whether a part of the waveform is repeated.
    fn loops(&self) -> bool {
        self.loop_mode != LfoLoopMode::Off && !self.waveform.is_random()
    }

    fn loop_width(&self) -> f64 {
        f64::from((self.loop_end - self.loop_start).max(f32::EPSILON))
    }

    /// The phase after so many cycles: up to the loop's end, and then round it.
    fn phase_at(&self, turns: f64) -> f32 {
        if !self.loops() {
            return split(turns).1;
        }
        let (start, end) = (f64::from(self.loop_start), f64::from(self.loop_end));
        let (over, width) = (turns - end + NEAR, self.loop_width());
        if over < 0.0 {
            return turns as f32;
        }
        let phase = match self.loop_mode {
            LfoLoopMode::PingPong => {
                let way = over.rem_euclid(2.0 * width);
                if way < width {
                    end - way
                } else {
                    start + way - width
                }
            }
            _ => start + over.rem_euclid(width),
        };
        phase as f32
    }

    /// The waveform after so many cycles of which a second has `hz`.
    fn wave_at(&mut self, turns: f64, hz: f32) -> f32 {
        if self.waveform.is_random() {
            let (whole, phase) = split(turns);
            let cycle = self.time.first.wrapping_add(whole as u32);
            if cycle != self.cycle {
                self.cycle = cycle;
                self.pick_values();
            }
            return self.random_at(phase, hz);
        }
        self.lookup_sample_at_phase(self.crisp(self.phase_at(turns), hz))
    }

    /// The phase, but in a step of the table that is an edge no sooner than the edge is due.
    fn crisp(&self, phase: f32, hz: f32) -> f32 {
        // How many times too long the step is.
        let longer = 1.0 / (TABLE_SIZE_F32 * hz * EDGE_SECONDS);
        let edges: &[usize] = match self.waveform {
            LfoWaveform::Square => &[TABLE_SIZE / 2 - 1, TABLE_SIZE - 1],
            LfoWaveform::Saw | LfoWaveform::InverseSaw => &[TABLE_SIZE - 1],
            _ => return phase,
        };
        let at = wrap01(phase + self.offset) * TABLE_SIZE_F32;
        if longer <= 1.0 || !edges.contains(&(at as usize)) {
            return phase;
        }
        let left = 1.0 - at.fract();
        phase + (left - (left * longer).min(1.0)) / TABLE_SIZE_F32
    }

    /// The song says where it is: there it goes, and if that is not where it would have been
    /// anyway, in a short while.
    fn stand_at(&mut self, turns: f64, hz: f32) {
        self.time.first = 0;
        if !self.time.fresh && (turns - self.time.turns).abs() > MOVED {
            let from = self.wave_at(self.time.turns, hz);
            self.time.mend += from - self.wave_at(turns, hz);
        }
        self.time.turns = turns;
    }

    /// Time that nobody heard.
    pub(super) fn rest_in_time(&mut self) {
        (self.time.fresh, self.time.mend) = (true, 0.0);
    }

    /// A block, as [`process`](AudioNode::process) has it otherwise.
    pub(super) fn run_in_time(
        &mut self,
        cycle: f64,
        out: &mut [f32],
        gain_modulated: bool,
        gain_before: f32,
    ) {
        let beat = self.time.beat;
        let frames = out.len();
        let mut set_gain = glide(gain_before, self.base_gain, frames);
        let less = (-1.0 / (MEND_SECONDS * self.sample_rate)).exp();
        let mut at = 0;
        while at < frames {
            let to = beat.next_turn(at).map_or(frames, |turn| turn.min(frames));
            let pace = beat.pace(at) / cycle;
            let hz = pace as f32 * self.sample_rate;
            if self.retrigger_mode == LfoRetriggerMode::FreeRunning {
                self.stand_at(beat.place(at) / cycle, hz);
            }
            self.time.fresh = false;
            for i in at..to {
                let gate = self.gate_buffer[i];
                if gate > 0.0 && self.last_gate <= 0.0 {
                    self.strike();
                }
                self.last_gate = gate;
                let goes_on = self.goes_on(gate > 0.0);
                if self.retrigger_mode == LfoRetriggerMode::Retrigger && gate <= 0.0 {
                    self.is_running = false;
                }
                let one_shot = self.retrigger_mode == LfoRetriggerMode::OneShot;
                let mut wave = if one_shot && !goes_on {
                    self.oneshot_held_value
                } else if one_shot && !self.loops() {
                    let phase = (self.time.turns as f32).min(1.0);
                    self.one_shot_at(self.crisp(phase, hz))
                } else {
                    self.wave_at(self.time.turns, hz)
                };
                if goes_on {
                    self.time.turns += pace;
                    if one_shot && !self.loops() && self.time.turns >= 1.0 - NEAR {
                        self.is_running = false;
                        self.oneshot_held_value = self.one_shot_at(1.0);
                    }
                }
                wave += self.time.mend;
                self.time.mend *= less;
                let (add, mult) = if gain_modulated {
                    (self.scratch_gain_add[i], self.scratch_gain_mult[i])
                } else {
                    (0.0, 1.0)
                };
                let set = set_gain.next().unwrap_or(self.base_gain);
                out[i] = wave * Self::gain(set, (set + add) * mult);
            }
            at = to;
        }
        if self.time.mend.abs() < 1e-6 {
            self.time.mend = 0.0;
        }
    }
}
