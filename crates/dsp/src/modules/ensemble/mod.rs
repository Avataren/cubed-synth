//! A section of bowed strings as the ear has it: not every string, but what a crowd of them
//! does to a note.
//!
//! - Each partial is a crowd of up to 24 lines a few cents apart, so it swells and fades and
//!   strays by itself, by as much as the players are apart in tune and shake their hands
//!   ([`players`], [`wave`]).
//! - The bodies are the average violin, viola, cello and double bass: curves that stay in
//!   place while the pitch moves. On top of them the wood and the near walls make each partial
//!   of each seat stronger or weaker and put it in another place, so that no two neighbouring
//!   notes have quite the same colour, and a vibrato climbs over hills ([`body`]).
//! - The hair of the bows hisses along with their speed, and scrapes as they catch the
//!   strings: for a tenth of a second a section is more noise than note, and that is what its
//!   beginning sounds like ([`hair`]).
//!
//! More force opens the corner of the string's wave, so a loud note is a bright one.
//!
//! One cycle of the sum is drawn every five milliseconds (every three for higher notes) and
//! read in between, so a dozen players cost little more than four.

mod body;
mod hair;
mod players;
#[cfg(test)]
mod tests;
mod wave;

use std::sync::Arc;

use self::hair::{Reader, BANDS};
use self::players::{Manner, Moment, Players, PLAYERS};
use self::wave::{Colour, Desk, Wave};
use super::kit::{self, exp2, Edge, Gate, Lane, Pitch, Shared};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const COUNT: usize = 1;
const KIND: usize = 2;
const SIZE: usize = 3;
const BODY: usize = 4;
const WOOD: usize = 5;
const BRIGHTNESS: usize = 6;
const VEL_BRIGHTNESS: usize = 7;
const HAIR: usize = 8;
const SCRAPE: usize = 9;
const SETTLE: usize = 10;
const BITE: usize = 11;
const SPREAD: usize = 12;
const DRIFT: usize = 13;
const VIBRATO: usize = 14;
const VIBRATO_RATE: usize = 15;
const VIBRATO_DELAY: usize = 16;
const ATTACK: usize = 17;
const VEL_ATTACK: usize = 18;
const RELEASE: usize = 19;
const STAGGER: usize = 20;
const TREMOLO: usize = 21;
const STROKES: usize = 22;
const BOW: usize = 23;
const WIDTH: usize = 24;
const VELOCITY: usize = 25;
const TUNE: usize = 26;
const GAIN: usize = 27;
const HEED: usize = 28;
const BREATH: usize = 29;
const BOW_PRESSURE: usize = 30;

/// Seconds from one look at the players to the next.
const FRAME: f32 = 256.0 / 48_000.0;
/// Above this many Hz it is half of that.
const HIGH: f32 = 200.0;

/// So that a gain of 0.5 is about as loud as the other generators.
const LEVEL: f32 = 0.6;

/// How loud the noise of the hair is at the top of its setting, and that of a scrape.
const HISS: f32 = 0.033;
const SCRAPING: f32 = 0.22;
/// The noise of a bow that runs, by band: low down it is more than the bodies make of it alone.
const RUNS: [f32; BANDS] = [1.6, 1.5, 1.05, 1.1];
/// A scrape is a darker noise than the hiss of a bow that runs, by band: on a thin string and
/// on a thick one.
const DARK: [[f32; 2]; BANDS] = [[1.6, 1.6], [1.3, 1.0], [0.75, 0.45], [0.3, 0.12]];

static DESK: Shared<u32, Desk> = Shared::new();

pub struct Ensemble {
    manner: Manner,
    kind: usize,
    size: f32,
    depth: f32,
    wood: f32,
    width: f32,
    heed: f32,
    vel_brightness: f32,
    vel_attack: f32,
    velocity: f32,
    brightness: Lane,
    hair: Lane,
    vibrato: Lane,
    tremolo: Lane,
    attack: Lane,
    gain: Lane,
    pitch: Pitch,
    gate: Gate,
    sample_rate: f32,
    /// How hard the note is played.
    struck: f32,
    /// How loud that makes it.
    level: f32,
    /// Samples of a frame, and how many of this one are gone.
    frame: usize,
    /// How many there are in a low note's.
    long: usize,
    /// Seconds that go by until the next frame is heard in full: more than one of a new note.
    ahead: f32,
    done: usize,
    /// Nothing sounds, and nothing has to be worked out.
    rests: bool,
    /// The note has begun and nothing of it is drawn yet.
    waits: bool,
    desk: Arc<Desk>,
    players: Players,
    wave: Wave,
    reader: Reader,
    noise: [f32; BANDS],
    /// Where the middle of all players is, times the pitch: at the start of the frame and at
    /// its end.
    middle: [f32; 2],
    sides: [Vec<f32>; 2],
}

impl VoiceModule for Ensemble {
    const SPEC: NodeSpec = NodeSpec::module(
        "ensemble",
        "Bowed ensemble",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            system(PortId::GlobalVelocity, "Velocity"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::GainMod, "Gain"),
            modulated(PortId::AttackMod, "Attack"),
            modulated(PortId::ParamMod1, "Brightness"),
            modulated(PortId::ParamMod2, "Vibrato"),
            modulated(PortId::ParamMod3, "Tremolo"),
            modulated(PortId::ParamMod4, "Bow hair"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::int("players", "Players", 1.0, PLAYERS as f64, 12.0),
            ParamSpec::enumeration(
                "instrument",
                "Instrument",
                &["By pitch", "Violin", "Viola", "Cello", "Double bass"],
                0,
            ),
            ParamSpec::float("size", "Body size", 0.25, 4.0, 1.0)
                .unit("x")
                .log(),
            ParamSpec::float("body", "Body", 0.0, 1.0, 1.0),
            ParamSpec::float("wood", "Wood and walls", 0.0, 1.0, 0.45),
            ParamSpec::float("brightness", "Brightness", 0.0, 1.0, 0.5)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("vel_brightness", "Velocity to brightness", 0.0, 1.0, 0.5),
            ParamSpec::float("hair", "Bow hair", 0.0, 1.0, 0.3).modulated_by(PortId::ParamMod4),
            ParamSpec::float("scrape", "Scrape", 0.0, 1.0, 0.4),
            ParamSpec::float("settle", "Settling time", 0.01, 1.0, 0.06)
                .unit("s")
                .log(),
            ParamSpec::float("bite", "Bite", 0.0, 1.0, 0.2),
            ParamSpec::float("spread", "Spread", 0.0, 50.0, 7.0).unit("cents"),
            ParamSpec::float("drift", "Drift", 0.0, 50.0, 4.0).unit("cents"),
            ParamSpec::float("vibrato", "Vibrato", 0.0, 100.0, 12.0)
                .unit("cents")
                .modulated_by(PortId::ParamMod2),
            ParamSpec::float("vibrato_rate", "Vibrato rate", 1.0, 12.0, 5.6)
                .unit("Hz")
                .log(),
            ParamSpec::float("vibrato_delay", "Vibrato delay", 0.0, 3.0, 0.15).unit("s"),
            ParamSpec::float("attack", "Attack", 0.005, 5.0, 0.07)
                .unit("s")
                .log()
                .modulated_by(PortId::AttackMod),
            ParamSpec::float("vel_attack", "Velocity to attack", 0.0, 1.0, 0.5),
            ParamSpec::float("release", "Release", 0.02, 10.0, 0.5)
                .unit("s")
                .log(),
            ParamSpec::float("stagger", "Stagger", 0.0, 0.3, 0.02).unit("s"),
            ParamSpec::float("tremolo", "Tremolo", 0.0, 1.0, 0.0).modulated_by(PortId::ParamMod3),
            ParamSpec::float("strokes", "Strokes", 1.0, 30.0, 12.0)
                .unit("Hz")
                .log(),
            ParamSpec::float("bow", "Length of a bow", 0.0, 8.0, 0.0).unit("s"),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.7),
            ParamSpec::float("velocity", "Velocity", 0.0, 1.0, 1.0),
            ParamSpec::int("tune", "Semitones", -24.0, 24.0, 0.0).unit("st"),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
            ParamSpec::float("heed", "Heed", 0.0, 1.0, 0.3),
            ParamSpec::float("breath", "Breath", 0.0, 1.0, 0.5),
            ParamSpec::float("bow_pressure", "Bow pressure response", 0.0, 1.0, 0.0),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        let default = |index: usize| Self::SPEC.params[index].default as f32;
        let desk = DESK.get(ctx.sample_rate.to_bits(), || Desk::build(ctx.sample_rate));
        let mut players = Players::new(ctx.seed);
        let frame = ((FRAME * ctx.sample_rate).round() as usize).clamp(16, hair::MORE);
        Ensemble {
            manner: Manner {
                players: default(COUNT) as usize,
                spread: default(SPREAD),
                drift: default(DRIFT),
                vibrato_rate: default(VIBRATO_RATE),
                vibrato_delay: default(VIBRATO_DELAY),
                release: default(RELEASE),
                stagger: default(STAGGER),
                stroke_rate: default(STROKES),
                settle: default(SETTLE),
                bite: default(BITE),
                scrape: SCRAPING * default(SCRAPE),
                bow: default(BOW),
                breath: default(BREATH),
                pressure: default(BOW_PRESSURE),
            },
            heed: default(HEED),
            kind: default(KIND) as usize,
            size: default(SIZE),
            depth: default(BODY),
            wood: default(WOOD),
            width: default(WIDTH),
            vel_brightness: default(VEL_BRIGHTNESS),
            vel_attack: default(VEL_ATTACK),
            velocity: default(VELOCITY),
            brightness: lane(BRIGHTNESS),
            hair: lane(HAIR),
            vibrato: lane(VIBRATO),
            tremolo: lane(TREMOLO),
            attack: lane(ATTACK),
            gain: lane(GAIN),
            pitch: Pitch::new(ctx),
            gate: Gate::default(),
            sample_rate: ctx.sample_rate,
            struck: 1.0,
            level: LEVEL,
            frame,
            long: frame,
            ahead: 0.0,
            done: 0,
            rests: true,
            waits: false,
            wave: Wave::new(ctx.sample_rate, &desk),
            reader: Reader::new(players.rng()),
            desk,
            players,
            noise: [0.0; BANDS],
            middle: [1.0; 2],
            sides: std::array::from_fn(|_| vec![0.0; ctx.block_size]),
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let manner = &mut self.manner;
        match index {
            // (The number of players and their instruments change with the next note.)
            COUNT => manner.players = value as usize,
            KIND => self.kind = value as usize,
            SIZE => self.size = value,
            BODY => self.depth = value,
            WOOD => self.wood = value,
            BRIGHTNESS => self.brightness.set(value),
            VEL_BRIGHTNESS => self.vel_brightness = value,
            HAIR => self.hair.set(value),
            SCRAPE => manner.scrape = SCRAPING * value,
            SETTLE => manner.settle = value,
            BITE => manner.bite = value,
            SPREAD => manner.spread = value,
            DRIFT => manner.drift = value,
            VIBRATO => self.vibrato.set(value),
            VIBRATO_RATE => manner.vibrato_rate = value,
            VIBRATO_DELAY => manner.vibrato_delay = value,
            ATTACK => self.attack.set(value),
            VEL_ATTACK => self.vel_attack = value,
            RELEASE => manner.release = value,
            STAGGER => manner.stagger = value,
            TREMOLO => self.tremolo.set(value),
            STROKES => manner.stroke_rate = value,
            BOW => manner.bow = value,
            WIDTH => self.width = value,
            VELOCITY => self.velocity = value,
            TUNE => self.pitch.tune(value),
            GAIN => self.gain.set(value),
            HEED => self.heed = value,
            BREATH => manner.breath = value,
            BOW_PRESSURE => manner.pressure = value,
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let frames = frames.min(self.sides[0].len());
        for side in &mut self.sides {
            side[..frames].fill(0.0);
        }
        let mut edge = self.edge(inputs, frames);
        if self.rests && edge.is_none() {
            super::silence(outputs, frames);
            return;
        }
        let hz = self.pitch.fill(inputs, frames);
        let brightness = self.brightness.fill(inputs, frames);
        let hair = self.hair.fill(inputs, frames);
        let vibrato = self.vibrato.fill(inputs, frames);
        let tremolo = self.tremolo.fill(inputs, frames);
        let attack = self.attack.fill(inputs, frames);
        let gain = self.gain.fill(inputs, frames);
        let beat = 1.0 / self.sample_rate;
        let mut at = 0;
        while at < frames {
            if let Some((i, what)) = edge.filter(|(i, _)| *i == at) {
                match what {
                    Edge::On => {
                        self.struck = kit::velocity(inputs, i);
                        let soft = 1.0 - self.velocity * (1.0 - self.struck * self.struck);
                        self.level = LEVEL * soft;
                        let fresh = self.rests;
                        if fresh {
                            let kinds = &self.desk.kinds;
                            let bodies = &mut self.wave.bodies;
                            bodies.seat(kinds, hz[i], self.kind, self.size, self.depth);
                            self.middle = [1.0; 2];
                            // Short frames for high notes, whose partials are few and drift fast.
                            self.frame = if hz[i] > HIGH {
                                self.long / 2
                            } else {
                                self.long
                            };
                            // Somewhere in the next five milliseconds: a chord whose notes
                            // were all drawn at once would cost one block what the next
                            // could share, for as long as it is held.
                            let late = self.players.rng().next_u32() as usize % self.frame;
                            self.done = self.frame - late;
                            self.ahead = (late + self.frame) as f32 * beat;
                            self.rests = false;
                            self.waits = true;
                        }
                        self.players.start(&self.manner, fresh, hz[i]);
                    }
                    Edge::Off => self.players.release(&self.manner),
                }
                edge = self.gate.next(inputs, PortId::CombinedGate, i + 1, frames);
            }
            let next = edge.map_or(frames, |(i, _)| i);
            if self.rests {
                at = next;
                continue;
            }
            if self.done >= self.frame {
                self.done = 0;
                let new = std::mem::take(&mut self.waits);
                if self.players.silent() {
                    self.players.stop();
                    self.wave.stop();
                    self.reader.stop();
                    self.rests = true;
                    continue;
                }
                let quick = exp2(self.vel_attack * 1.5 * (0.75 - self.struck));
                let now = Moment {
                    hz: hz[at],
                    vibrato: vibrato[at],
                    attack: attack[at] * quick,
                    tremolo: tremolo[at],
                    hair: HISS * hair[at],
                    level: self.level,
                };
                let beats = std::mem::replace(&mut self.ahead, self.frame as f32 * beat);
                let all = self.players.step(&self.manner, &now, beats);
                self.middle = [self.middle[1], exp2(all.cents * (1.0 / 1200.0))];
                let colour = Colour {
                    open: 3.0 * (brightness[at] - 0.5)
                        + 2.0 * self.vel_brightness * (self.struck - 0.75),
                    wood: self.wood,
                    width: self.width,
                };
                let count = self.players.playing;
                self.wave
                    .aim(&self.desk, count, hz[at] * self.middle[1], colour);
                if new {
                    let wave = &self.wave;
                    self.players
                        .begin(&self.manner, hz[at], |ahead| wave.sum(ahead, count));
                }
                let heed = self.players.heed(self.heed);
                self.wave.draw(&self.desk, &self.players, heed);
                let thick = self.players.deep.min(1.5) * (1.0 / 1.5);
                self.noise = std::array::from_fn(|band| {
                    let dark = DARK[band];
                    let open = 1.0 + self.players.open * self.wave.tilt[band];
                    let scrape = all.scrape * (dark[0] + (dark[1] - dark[0]) * thick);
                    self.wave.hair[band] * (all.hiss * RUNS[band] * open + scrape)
                });
            }
            let n = (self.frame - self.done).min(next - at);
            if self.waits {
                (self.done, at) = (self.done + n, at + n);
                continue;
            }
            let [left, right] = &mut self.sides;
            let (left, right) = (&mut left[at..at + n], &mut right[at..at + n]);
            let [from, to] = self.middle.map(|middle| middle * beat);
            let slope = (to - from) / self.frame as f32;
            let first = from + slope * self.done as f32;
            let sides = [&mut *left, &mut *right];
            self.wave.play(
                &hz[at..at + n],
                [first, slope],
                self.done,
                self.frame,
                sides,
            );
            let rest = self.frame - self.done;
            self.reader
                .play(&self.desk.hair, &self.noise, rest, [left, right]);
            self.done += n;
            at += n;
        }
        for (port, side) in [PortId::AudioOutput0, PortId::AudioOutput1]
            .iter()
            .zip(&self.sides)
        {
            if let Some(target) = outputs.get_mut(port) {
                for ((out, x), gain) in target[..frames].iter_mut().zip(side).zip(gain) {
                    *out = x * gain;
                }
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.players.stop();
        self.wave.stop();
        self.reader.stop();
        self.done = 0;
        self.rests = true;
        self.waits = false;
    }
}

impl Ensemble {
    /// The block's first edge. Most blocks have none, and a gate that stands still is seen at
    /// a glance.
    fn edge(&mut self, inputs: &Inputs<'_>, frames: usize) -> Option<(usize, Edge)> {
        let mut level = 0.0;
        let mut still = true;
        for source in inputs.get(&PortId::CombinedGate).unwrap_or(&[]) {
            let Some(gate) = source.buffer.get(..frames).filter(|gate| !gate.is_empty()) else {
                still = false;
                break;
            };
            let first = gate[0];
            still &= gate.iter().fold(true, |still, x| still & (*x == first));
            level += first * source.amount;
        }
        if still && (level > 0.0) == self.gate.is_on() {
            return None;
        }
        self.gate.next(inputs, PortId::CombinedGate, 0, frames)
    }
}
