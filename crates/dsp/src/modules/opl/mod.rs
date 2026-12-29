//! A voice of the FM chip on an AdLib or a Sound Blaster, Yamaha's OPL2 and OPL3: two or four
//! operators, two voices side by side, or one of its drums.
//!
//! The chip is [`cubed_opl::voice::Voice`], which is the emulated chip of the songs to the bit: its
//! envelopes, LFOs, noise, steps and rounding, at its own rate of 49 716 Hz. Every note has one of
//! its own. This is what is around it: [`player`] turns settings, key and modulation into the
//! chip's registers, [`table`] steps through notes as the players of the time did, and [`rate`]
//! brings it to the host's rate.
//!
//! **What a note begins with.** On a real chip only the envelopes and the phases begin with a note.
//! The LFOs run on, one for all voices, and so does the clock that the steps of the envelopes are
//! taken by. Here both are where they would be in a chip that was switched on with the synth, so
//! that the tremolo and the vibrato of a chord are in step though each note has a chip, and a slow
//! envelope takes its first step now a little sooner, now a little later (up to 20 ms for the
//! slowest). The noise goes on from where the voice last played it, and so does the phase of the
//! second operator of a drum: no stroke is quite the one before.
//!
//! **When it ends.** When the operators that are heard have fallen under the chip's last step,
//! whatever the others do; also under a key that is still down, if they do not hold. An operator
//! without a release would sound for ever once its key is up. The chip's players took the channel
//! away from it with the next note; here it fades.

mod panel;
mod player;
mod rate;
mod table;
#[cfg(test)]
mod tests;

use cubed_opl::voice::Voice;
use cubed_simd::fast;

use self::panel::*;
use self::player::{Heard, Player};
use self::rate::{Line, Place, Rates, MOST};
use super::kit::{self, DcBlocker, Edge, Gate, Lane, Pitch};
use super::{Context, VoiceModule};
use crate::beat::Beat;
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec};
use crate::traits::{Inputs, Note, Outputs, PortId};

/// The settings with a control input that reach the chip, in the order of `OplVoice::lanes`.
const LANES: [usize; 4] = [FEEDBACK, MODULATION, SECOND_CENTS, VIBRATO_DEPTH];
/// One operator at its loudest swings by half of what is full scale, before the gain.
const LEVEL: f32 = 2.0;
/// What a card has between the chip and its plug lets no standing voltage through, and four of the
/// waveforms have one. (The corner is a guess.)
const COUPLING: f32 = 5.0;
/// What is left of that is nothing.
const NOTHING: f32 = 3e-5;

pub struct OplVoice {
    sample_rate: f32,
    player: Player,
    voice: Voice,
    lanes: [Lane; LANES.len()],
    gain: Lane,
    pitch: Pitch,
    gate: Gate,
    beat: Beat,
    rates: Rates,
    place: Place,
    /// The chip's output, and the second voice's if it goes to another side: what it just made, and
    /// the way from there.
    made: [Vec<i16>; 2],
    lines: [Line; 2],
    couplings: [DcBlocker; 2],
    last: [f32; 2],
    wide: bool,
    /// Something is still heard.
    sounding: bool,
    /// The chip's operators have fallen silent, and for so many of its samples.
    over: bool,
    quiet: usize,
    /// Every so many frames, counted from the note's start and not from where a block begins, it is
    /// looked at what is over and what is to be written; this many are left.
    tick: usize,
    left: usize,
    /// Frames since the synth was built.
    clock: u64,
}

impl OplVoice {
    fn heard(&self, key: &[f32], at: usize) -> Heard {
        let lane = |k: usize| self.lanes[k].at(at);
        Heard {
            hz: self.pitch.at(at),
            key: fast::max(key[at.min(key.len() - 1)], 1.0),
            feedback: lane(0),
            modulation: lane(1),
            second_cents: lane(2),
            vibrato: lane(3),
        }
    }

    /// What there is to write to the chip at a frame.
    fn write(&mut self, key: &[f32], at: usize) {
        let heard = self.heard(key, at);
        let Some(registers) = self.player.registers(&heard) else {
            return;
        };
        self.voice.set(registers);
        let wide = self.player.is_wide();
        if wide && !self.wide {
            self.lines[1].clear();
            self.couplings[1].reset();
        }
        if !wide {
            self.last[1] = 0.0;
        }
        self.wide = wide;
    }

    fn key(&mut self, key: &[f32], at: usize, edge: Edge, inputs: &Inputs<'_>) {
        if edge == Edge::Off {
            self.voice.key_off();
            self.player.note_off();
            self.write(key, at);
            return;
        }
        if !self.sounding {
            self.silence();
            self.sounding = true;
        }
        if self.voice.is_silent() {
            let clock = self.rates.chips(self.clock + at as u64);
            self.voice.set_clock(clock);
        }
        self.player.note_on(kit::velocity(inputs, at));
        self.write(key, at);
        self.voice.key_on();
        self.left = self.tick;
        self.over = false;
    }

    /// Steps of the table a frame.
    fn pace(&self, at: usize) -> f64 {
        let set = &self.player.set;
        if set[TEMPO_SYNC] != 0.0 {
            self.beat.pace(at) * set[BEAT_STEPS] as f64
        } else {
            (set[STEP_RATE] / self.sample_rate) as f64
        }
    }

    /// The next frames of one of the chip's outputs, of which it made `count` samples.
    fn hear(&mut self, which: usize, count: usize, out: &mut [f32]) {
        let made = &self.made[which][..count];
        self.lines[which].hear(&self.rates, self.place, made, out);
        let mut coupling = self.couplings[which];
        for x in out.iter_mut() {
            *x = coupling.next(*x * LEVEL);
        }
        self.couplings[which] = coupling;
        self.last[which] = out.last().copied().unwrap_or(0.0);
    }

    /// The next frames, no more than [`MOST`], in which the registers stay as they are.
    fn play(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len();
        let count = self.place.needs(&self.rates, frames);
        let [one, two] = &mut self.made;
        let (one, two) = (&mut one[..count], &mut two[..count]);
        if self.over {
            one.fill(0);
            two.fill(0);
            self.quiet += count;
        } else {
            self.voice.render(one, self.wide.then_some(two));
            self.quiet = 0;
        }
        self.hear(0, count, left);
        let [first, second] = self.player.sides();
        right.copy_from_slice(left);
        for (heard, out) in first.into_iter().zip([&mut *left, &mut *right]) {
            if !heard {
                out.fill(0.0);
            }
        }
        if self.wide {
            let mut beside = [0.0; MOST];
            let beside = &mut beside[..frames];
            self.hear(1, count, beside);
            for (heard, out) in second.into_iter().zip([left, right]) {
                if heard {
                    out.iter_mut().zip(&*beside).for_each(|(out, x)| *out += x);
                }
            }
        }
        self.place.pass(&self.rates, frames);
    }

    /// Whether this is the end: the chip is silent, and so is what comes after it.
    fn has_ended(&self) -> bool {
        self.over && self.quiet > self.rates.memory() && self.last.iter().all(|x| x.abs() < NOTHING)
    }

    fn snap(&mut self) {
        self.lanes.iter_mut().for_each(Lane::snap);
        self.gain.snap();
    }

    /// Nothing is left of what sounded.
    fn silence(&mut self) {
        self.voice.silence();
        self.lines.iter_mut().for_each(Line::clear);
        self.couplings.iter_mut().for_each(DcBlocker::reset);
        self.last = [0.0; 2];
        self.place = Place::default();
        (self.sounding, self.wide) = (false, false);
        (self.over, self.quiet) = (true, 0);
    }
}

impl VoiceModule for OplVoice {
    const SPEC: NodeSpec = NodeSpec::module(
        "opl",
        "AdLib FM chip",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::FeedbackMod, "Feedback"),
            modulated(PortId::ParamMod1, "Modulation"),
            modulated(PortId::ParamMod2, "Second voice cents"),
            modulated(PortId::ParamMod3, "Vibrato depth"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &PARAMS,
    );

    fn new(ctx: &Context) -> Self {
        let rates = Rates::new(ctx.sample_rate);
        let mut voice = Voice::new();
        voice.set_noise(kit::Rng::new(ctx.seed).next_u32());
        OplVoice {
            sample_rate: ctx.sample_rate,
            player: Player::new(rates.native),
            voice,
            lanes: LANES.map(|index| Lane::of(&Self::SPEC, index, ctx)),
            gain: Lane::of(&Self::SPEC, GAIN, ctx),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            beat: Beat::untold(ctx.sample_rate),
            place: Place::default(),
            made: [vec![0; rates.most()], vec![0; rates.most()]],
            lines: [Line::new(&rates), Line::new(&rates)],
            couplings: [DcBlocker::new(COUPLING, ctx.sample_rate); 2],
            last: [0.0; 2],
            wide: false,
            sounding: false,
            over: true,
            quiet: 0,
            tick: if ctx.sample_rate > 64_000.0 { 64 } else { 32 },
            left: 0,
            clock: 0,
            rates,
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        self.player.set[index] = value;
        self.player.changed = true;
        if let Some(lane) = LANES.iter().position(|l| *l == index) {
            self.lanes[lane].set(value);
        }
        if index == GAIN {
            self.gain.set(value);
        }
        if let OCT | SEMI | CENTS = index {
            let set = &self.player.set;
            self.pitch
                .tune(12.0 * set[OCT] + set[SEMI] + 0.01 * set[CENTS]);
        }
    }

    fn note(&mut self, note: &Note<'_>) {
        self.beat = note.beat;
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let [Some(left), Some(right)] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1])
        else {
            return;
        };
        let port = PortId::CombinedGate;
        let mut edge = self.gate.next(inputs, port, 0, frames);
        if !self.sounding {
            // Nobody hears a key come up, but it may go down again in this block.
            while let Some((i, Edge::Off)) = edge {
                edge = self.gate.next(inputs, port, i + 1, frames);
            }
            if edge.is_none() {
                left[..frames].fill(0.0);
                right[..frames].fill(0.0);
                self.clock += frames as u64;
                return;
            }
            // What was set while it was silent is there at once.
            self.snap();
        }
        let frames = self.pitch.fill(inputs, frames).len();
        for lane in &mut self.lanes {
            lane.fill(inputs, frames);
        }
        let key = match inputs.get(&PortId::GlobalFrequency) {
            Some([source, ..]) if !source.buffer.is_empty() => source.buffer,
            _ => &[440.0],
        };
        let mut at = 0;
        while at < frames {
            if let Some((_, turns)) = edge.filter(|(i, _)| *i == at) {
                self.key(key, at, turns, inputs);
                edge = self.gate.next(inputs, port, at + 1, frames);
            }
            let end = edge.map_or(frames, |(i, _)| i);
            if !self.sounding {
                left[at..end].fill(0.0);
                right[at..end].fill(0.0);
                at = end;
                continue;
            }
            let turned = self.player.table.turn(&self.player.set);
            if self.left == 0 {
                self.left = self.tick;
                self.over = self.voice.is_silent();
            }
            if turned || self.left == self.tick {
                self.player.changed |= turned;
                self.write(key, at);
            }
            let pace = self.pace(at);
            let mut to = end
                .min(at + self.left)
                .min(at + self.player.table.wait(pace).max(1));
            if let Some(turn) = self.beat.next_turn(at) {
                to = to.min(turn);
            }
            self.play(&mut left[at..to], &mut right[at..to]);
            self.player.pass((to - at) as f32 / self.sample_rate);
            self.player.table.pass(to - at, pace);
            self.left -= to - at;
            self.sounding = self.left > 0 || !self.has_ended();
            at = to;
        }
        self.clock += frames as u64;
        let gain = self.gain.fill(inputs, frames);
        for ((l, r), gain) in left.iter_mut().zip(right.iter_mut()).zip(gain) {
            *l *= gain;
            *r *= gain;
        }
    }

    fn runs_on(&self) -> bool {
        true
    }

    fn rest(&mut self, samples: usize) {
        self.clock += samples as u64;
    }

    fn keeps_sounding(&self) -> bool {
        self.sounding
    }

    fn reset(&mut self) {
        self.silence();
        self.gate.reset();
        self.snap();
    }
}
