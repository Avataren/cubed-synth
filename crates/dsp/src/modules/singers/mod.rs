//! A choir, a few voices or one: people who sing a vowel on the note.
//!
//! Each of up to twelve singers has cords, breath and a throat of his or her own
//! ([`kernel`], [`throat`]). A crowd is not one voice with a chorus on it: no two are in
//! tune, begin together, shake at one rate or have the same size of throat, and it is the
//! partials of each that climb and fall over *their* formants as the pitch moves that make
//! a listener hear people. Low notes are sung by men, high ones by women, those between by
//! both.
//!
//! Singers hear each other: where the lowest partials of a few voices would meet or cancel,
//! the group evens that out. With `lead` one stands in front, `onset` puts a soft consonant
//! before the vowel, `track` lets the throat go with the note, as in a machine, and `shine`
//! brings out what lies above the lowest two formants.
//!
//! `effort` is the voice's colour, not its level: soft, the cords hardly touch, the wave is
//! round and there is more breath; loud, they snap shut and the upper partials come out.
//! The level is the same for all vowels and notes, near enough.

mod kernel;
mod people;
mod throat;

use cubed_simd::f32x4;

use self::kernel::{total, Course, Memory, LANES};
use self::people::People;
use self::throat::Vowel;
use super::kit::{exp2, Edge, Gate, Lane, Pitch, Rng};
use super::{Context, VoiceModule};
use crate::catalog::{audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::{Inputs, Outputs, PortId};

const SINGERS: usize = 1;
const VOWEL: usize = 2;
const VOICE: usize = 3;
const FOLLOW: usize = 4;
const EFFORT: usize = 5;
const BREATH: usize = 6;
const VIBRATO: usize = 7;
const VIBRATO_RATE: usize = 8;
const VIBRATO_DELAY: usize = 9;
const SCOOP: usize = 10;
const DETUNE: usize = 11;
const HUMAN: usize = 12;
const VARIATION: usize = 13;
const SHIFT: usize = 14;
const RESONANCE: usize = 15;
const ATTACK: usize = 16;
const STAGGER: usize = 17;
const RELEASE: usize = 18;
const WIDTH: usize = 19;
const GAIN: usize = 20;
const TUNE: usize = 21;
const LEAD: usize = 22;
const TRACK: usize = 23;
const ONSET: usize = 24;
const SHINE: usize = 25;

/// The most singers.
const MAX: usize = 12;
/// Frames from one look at the singers to the next, and those in which all but their level
/// stands still.
const TICK: usize = 128;
const STEP: usize = 16;
/// So that a choir is as loud as the other generators at a gain of 1.
const LEVEL: f32 = 0.16;

/// The settings that are read once a tick.
#[derive(Clone, Copy, Default)]
struct Settings {
    singers: usize,
    voice: f32,
    follow: f32,
    vibrato_rate: f32,
    vibrato_delay: f32,
    scoop: f32,
    detune: f32,
    human: f32,
    variation: f32,
    shift: f32,
    resonance: f32,
    attack: f32,
    stagger: f32,
    release: f32,
    width: f32,
    tune: f32,
    lead: f32,
    track: f32,
    onset: f32,
}

/// The controls that move, at a tick.
#[derive(Clone, Copy)]
struct Now {
    hz: f32,
    vowel: f32,
    effort: f32,
    breath: f32,
    vibrato: f32,
    /// What lies above the lowest two formants, times this.
    shine: f32,
}

pub struct Singers {
    seconds: f32,
    settings: Settings,
    pitch: Pitch,
    vowel: Lane,
    effort: Lane,
    breath: Lane,
    vibrato: Lane,
    shine: Lane,
    gain: Lane,
    gate: Gate,
    rng: Rng,

    people: People,
    memory: Memory,
    from: Course,
    to: Course,
    singing: bool,
    /// The next look sets out from where it arrives: nothing to come from.
    jump: bool,
    /// Frames to the next look.
    until: usize,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl VoiceModule for Singers {
    const SPEC: NodeSpec = NodeSpec::module(
        "singers",
        "Singers",
        Category::Generator,
        &[
            system(PortId::GlobalFrequency, "Pitch"),
            system(PortId::CombinedGate, "Gate"),
            modulated(PortId::FrequencyMod, "Frequency"),
            modulated(PortId::DetuneMod, "Detune"),
            modulated(PortId::ParamMod1, "Vowel"),
            modulated(PortId::ParamMod2, "Effort"),
            modulated(PortId::ParamMod3, "Vibrato"),
            modulated(PortId::ParamMod4, "Shine"),
            modulated(PortId::GainMod, "Gain"),
        ],
        &[
            audio_out(PortId::AudioOutput0, "Left"),
            audio_out(PortId::AudioOutput1, "Right"),
        ],
        &[
            ParamSpec::boolean("active", "Active", true),
            ParamSpec::int("singers", "Singers", 1.0, MAX as f64, 8.0),
            ParamSpec::float("vowel", "Vowel (ee eh ah oh oo mm)", 0.0, 5.0, 2.0)
                .modulated_by(PortId::ParamMod1),
            ParamSpec::float("voice", "Voice (bass to soprano)", 0.0, 1.0, 0.5),
            ParamSpec::float("follow", "Men low, women high", 0.0, 1.0, 0.5),
            ParamSpec::float("effort", "Effort", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod2),
            ParamSpec::float("breath", "Breath", 0.0, 1.0, 0.2),
            ParamSpec::float("vibrato", "Vibrato", 0.0, 100.0, 25.0)
                .unit("cents")
                .modulated_by(PortId::ParamMod3),
            ParamSpec::float("vibrato_rate", "Vibrato rate", 3.0, 8.0, 5.5).unit("Hz"),
            ParamSpec::float("vibrato_delay", "Vibrato delay", 0.0, 2.0, 0.3).unit("s"),
            ParamSpec::float("scoop", "Scoop into the note", 0.0, 3.0, 0.4).unit("st"),
            ParamSpec::float("detune", "Out of tune", 0.0, 50.0, 12.0).unit("cents"),
            ParamSpec::float("human", "Unsteady", 0.0, 1.0, 0.5),
            ParamSpec::float("variation", "Singers differ", 0.0, 1.0, 0.5),
            ParamSpec::float("shift", "Shift", -12.0, 12.0, 0.0).unit("st"),
            ParamSpec::float("resonance", "Resonance", 0.25, 4.0, 1.0)
                .unit("x")
                .log(),
            ParamSpec::float("attack", "Attack", 0.005, 2.0, 0.12)
                .unit("s")
                .log(),
            ParamSpec::float("stagger", "Not together", 0.0, 0.3, 0.03).unit("s"),
            ParamSpec::float("release", "Release", 0.02, 5.0, 0.5)
                .unit("s")
                .log(),
            ParamSpec::float("width", "Width", 0.0, 1.0, 0.8),
            ParamSpec::float("gain", "Gain", 0.0, 2.0, 1.0).modulated_by(PortId::GainMod),
            ParamSpec::float("tune", "Tune", -24.0, 24.0, 0.0).unit("st"),
            ParamSpec::float("lead", "One in front", 0.0, 1.0, 0.0),
            ParamSpec::float("track", "Throat follows the note", 0.0, 1.0, 0.0),
            ParamSpec::float("onset", "A soft d before it", 0.0, 1.0, 0.0),
            ParamSpec::float("shine", "Shine", -12.0, 18.0, 0.0)
                .unit("dB")
                .modulated_by(PortId::ParamMod4),
        ],
    );

    fn new(ctx: &Context) -> Self {
        let lane = |index| Lane::of(&Self::SPEC, index, ctx);
        Vowel::prepare();
        let mut rng = Rng::new(ctx.seed);
        let memory = Memory::new(|| rng.next_u32());
        Singers {
            seconds: 1.0 / ctx.sample_rate,
            settings: Settings::default(),
            pitch: Pitch::new(ctx),
            vowel: lane(VOWEL),
            effort: lane(EFFORT),
            breath: lane(BREATH),
            vibrato: lane(VIBRATO),
            shine: lane(SHINE),
            gain: lane(GAIN),
            gate: Gate::default(),
            people: People::new(&mut rng),
            rng,
            memory,
            from: Course::REST,
            to: Course::REST,
            singing: false,
            jump: true,
            until: 0,
            left: vec![0.0; ctx.block_size],
            right: vec![0.0; ctx.block_size],
        }
    }

    fn set_param(&mut self, index: usize, value: f32) {
        let settings = &mut self.settings;
        match index {
            SINGERS => settings.singers = (value as usize).max(1).min(MAX),
            VOWEL => self.vowel.set(value),
            VOICE => settings.voice = value,
            FOLLOW => settings.follow = value,
            EFFORT => self.effort.set(value),
            BREATH => self.breath.set(value),
            VIBRATO => self.vibrato.set(value),
            VIBRATO_RATE => settings.vibrato_rate = value,
            VIBRATO_DELAY => settings.vibrato_delay = value,
            SCOOP => settings.scoop = value,
            DETUNE => settings.detune = value,
            HUMAN => settings.human = value,
            VARIATION => settings.variation = value,
            SHIFT => settings.shift = value,
            RESONANCE => settings.resonance = value,
            ATTACK => settings.attack = value,
            STAGGER => settings.stagger = value,
            RELEASE => settings.release = value,
            WIDTH => settings.width = value,
            GAIN => self.gain.set(value),
            TUNE => settings.tune = value,
            LEAD => settings.lead = value,
            TRACK => settings.track = value,
            ONSET => settings.onset = value,
            SHINE => self.shine.set(value),
            _ => {}
        }
    }

    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        self.left[..frames].fill(0.0);
        self.right[..frames].fill(0.0);
        self.pitch.fill(inputs, frames);
        for lane in [
            &mut self.vowel,
            &mut self.effort,
            &mut self.breath,
            &mut self.vibrato,
            &mut self.shine,
        ] {
            lane.fill(inputs, frames);
        }
        let mut at = 0;
        while at < frames {
            let edge = self.gate.next(inputs, PortId::CombinedGate, at, frames);
            let (to, next) = edge.map_or((frames, frames), |(i, _)| (i, i + 1));
            self.play(at, to);
            match edge {
                Some((_, Edge::On)) => self.begin(),
                Some((_, Edge::Off)) => self.people.stop(),
                None => {}
            }
            // The edge's own frame, so that the search goes on after it.
            self.play(to, next);
            at = next;
        }
        self.memory.flush();
        let gain = self.gain.fill(inputs, frames);
        for (port, side) in [
            (PortId::AudioOutput0, &self.left),
            (PortId::AudioOutput1, &self.right),
        ] {
            if let Some(out) = outputs.get_mut(&port) {
                for ((out, x), gain) in out[..frames].iter_mut().zip(side).zip(gain) {
                    *out = x * gain;
                }
            }
        }
    }

    /// Until the last of them has breathed out: the engine would cut them off before.
    fn keeps_sounding(&self) -> bool {
        self.singing && self.people.are_leaving()
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.singing = false;
        self.memory.silence();
        self.jump = true;
        self.until = 0;
        for lane in [
            &mut self.vowel,
            &mut self.effort,
            &mut self.breath,
            &mut self.vibrato,
            &mut self.shine,
            &mut self.gain,
        ] {
            lane.snap();
        }
    }
}

impl Singers {
    /// The key goes down: they draw breath, or go on to another note in the same one.
    fn begin(&mut self) {
        if !self.singing {
            self.singing = true;
            self.memory.silence();
            self.people.gather(self.settings.singers, &mut self.rng);
            self.memory.phase = self.people.phases(self.settings.singers, &mut self.rng);
            self.jump = true;
            self.until = 0;
        }
        self.people.start(self.settings.singers, &mut self.rng);
    }

    /// Frames `at` to `to` of the block.
    fn play(&mut self, mut at: usize, to: usize) {
        while at < to && self.singing {
            if self.until == 0 {
                self.look(at);
                self.until = TICK;
                if !self.singing {
                    return;
                }
            }
            let done = TICK - self.until;
            // Up to the end of the step, which is where the next one's sound sets out from.
            let n = (STEP - done % STEP).min(to - at);
            let mut sides = [[f32x4::splat(0.0); 2]; STEP];
            for group in 0..self.settings.singers.div_ceil(LANES) {
                let course = [&self.from, &self.to];
                kernel::sing(&mut self.memory, group, course, done, &mut sides[..n]);
            }
            let (left, right) = (&mut self.left[at..at + n], &mut self.right[at..at + n]);
            for ((left, right), sides) in left.iter_mut().zip(right).zip(&sides) {
                *left = total(sides[0]);
                *right = total(sides[1]);
            }
            self.until -= n;
            at += n;
        }
    }

    /// Where they all will be a tick from now.
    fn look(&mut self, at: usize) {
        let now = Now {
            hz: self.pitch.at(at),
            vowel: self.vowel.at(at),
            effort: self.effort.at(at),
            breath: self.breath.at(at),
            vibrato: self.vibrato.at(at),
            shine: exp2(self.shine.at(at) * (std::f32::consts::LOG2_10 / 20.0)),
        };
        self.from = self.to;
        let (settings, rng) = (&self.settings, &mut self.rng);
        self.singing = self.people.look(
            settings,
            &now,
            self.seconds,
            self.jump,
            rng,
            &self.memory.phase,
            &mut self.to,
        );
        if self.jump {
            self.jump = false;
            self.from = self.to;
            self.from.gain = [[0.0; MAX]; 2];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::shaper::probe::{cents, db, level_at, rms};
    use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
    use crate::modules::{ModuleNode, VoiceNode};
    use crate::traits::AudioNode;

    const BLOCK: usize = 128;
    /// One who sings as a machine would.
    const STILL: &[(usize, f32)] = &[
        (SINGERS, 1.0),
        (BREATH, 0.0),
        (VIBRATO, 0.0),
        (SCOOP, 0.0),
        (HUMAN, 0.0),
        (VARIATION, 0.0),
        (ATTACK, 0.02),
    ];

    /// Both sides of a note of `hold` seconds and what comes `after` it.
    fn sing(rate: f32, hz: f32, set: &[(usize, f32)], hold: f32, after: f32) -> [Vec<f32>; 2] {
        let mut node = VoiceNode::<Singers>::new(&Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed: 7,
        });
        for (index, value) in set {
            ModuleNode::set_param(&mut node, *index, *value);
        }
        AudioNode::reset(&mut node);
        let mut out = [Vec::new(), Vec::new()];
        let frames = |seconds: f32| (seconds * rate) as usize;
        while out[0].len() < frames(hold + after) {
            let on = (out[0].len() < frames(hold)) as u8 as f32;
            let (hz, gate) = ([hz; BLOCK], [on; BLOCK]);
            let source = |buffer| {
                [ModulationSource {
                    buffer,
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                }]
            };
            let (hz, gate) = (source(&hz[..]), source(&gate[..]));
            let mut inputs = Inputs::new();
            inputs.insert(PortId::GlobalFrequency, &hz);
            inputs.insert(PortId::CombinedGate, &gate);
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut left);
            outputs.insert(PortId::AudioOutput1, &mut right);
            node.process(&inputs, &mut outputs, BLOCK);
            drop(outputs);
            out[0].extend_from_slice(&left);
            out[1].extend_from_slice(&right);
        }
        out
    }

    /// [`STILL`] with something else, and its left side from 0.2 s on.
    fn still(rate: f32, hz: f32, set: &[(usize, f32)]) -> Vec<f32> {
        let set = [STILL, set].concat();
        let [left, _] = sing(rate, hz, &set, 0.7, 0.0);
        left[(0.2 * rate) as usize..].to_vec()
    }

    /// The power of `x` between two frequencies, as the lines of a note of `hz` have it.
    fn between(x: &[f32], rate: f32, hz: f32, low: f32, high: f32) -> f32 {
        let lines = (1..=64).map(|n| n as f32 * hz);
        let inside = lines.filter(|hz| (low..high).contains(hz));
        let level = |hz: f32| level_at(x, (hz / rate) as f64);
        db(inside.map(|hz| level(hz).powi(2)).sum::<f32>().sqrt())
    }

    #[test]
    fn a_still_voice_is_in_tune_at_any_sample_rate() {
        for rate in [8_000.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0] {
            for hz in [41.2f32, 98.0, 220.0, 523.3, 1_046.5, 2_093.0] {
                let off = cents(&still(rate, hz, &[]), (hz / rate) as f64);
                assert!(off.abs() < 1.0, "{hz} Hz at {rate}: off by {off} cents");
            }
        }
    }

    /// Unsteady as they are, a choir is on the note as a whole.
    #[test]
    fn a_choir_is_in_tune_on_the_whole() {
        let hz = 220.0;
        let [left, right] = sing(48_000.0, hz, &[], 6.0, 0.0);
        let mut mean = 0.0;
        for side in [&left, &right] {
            for part in side[24_000..].chunks_exact(24_000) {
                mean += cents(part, (hz / 48_000.0) as f64) / 22.0;
            }
        }
        assert!(mean.abs() < 5.0, "off by {mean} cents");
    }

    #[test]
    fn the_vowels_are_told_apart_by_their_formants() {
        let hz = 110.0;
        // Around the first formant of an open vowel, and the second of a bright one,
        // against the rest.
        let shape = |vowel: f32, voice: f32| {
            let x = still(
                48_000.0,
                hz,
                &[(VOWEL, vowel), (VOICE, voice), (FOLLOW, 0.0)],
            );
            let all = between(&x, 48_000.0, hz, 0.0, 6_000.0);
            [(560.0, 1_300.0), (1_550.0, 2_500.0)]
                .map(|(low, high)| between(&x, 48_000.0, hz, low, high) - all)
        };
        for voice in [0.0, 0.5, 1.0] {
            let [ee, eh, ah, oh, oo, mm] =
                [0.0, 1.0, 2.0, 3.0, 4.0, 5.0].map(|vowel| shape(vowel, voice));
            let told = format!("{voice}: {ee:.1?} {eh:.1?} {ah:.1?} {oh:.1?} {oo:.1?} {mm:.1?}");
            assert!(
                ah[0] > -6.0 && ah[0] > oh[0] && oh[0] > oo[0] + 1.0,
                "{told}"
            );
            assert!(ah[0] > ee[0] + 12.0 && oo[0] > mm[0], "{told}");
            assert!(ee[1] > ah[1] + 2.0 && eh[1] > ah[1] + 4.0, "{told}");
            assert!(oo[1] < ah[1] - 3.0 && mm[1] < ah[1] - 6.0, "{told}");
        }
    }

    #[test]
    fn effort_makes_a_voice_brighter_and_hardly_louder() {
        for vowel in [2.0, 4.0] {
            let at = |effort: f32| {
                let x = still(48_000.0, 196.0, &[(VOWEL, vowel), (EFFORT, effort)]);
                let low = between(&x, 48_000.0, 196.0, 0.0, 1_500.0);
                (
                    between(&x, 48_000.0, 196.0, 2_000.0, 6_000.0) - low,
                    db(rms(&x)),
                )
            };
            let [soft, middle, hard] = [0.1, 0.4, 0.8].map(at);
            assert!(middle.0 > soft.0 + 4.0, "{vowel}: {soft:?} {middle:?}");
            assert!(hard.0 > middle.0 + 1.0, "{vowel}: {middle:?} {hard:?}");
            assert!((hard.1 - soft.1).abs() < 5.0, "{vowel}: {soft:?} {hard:?}");
        }
    }

    #[test]
    fn a_note_is_as_loud_as_the_next() {
        for vowel in [0.0, 2.0, 3.5, 4.0] {
            let levels: Vec<f32> = (0..16)
                .map(|n| 82.4 * (n as f32 * 0.25).exp2())
                .map(|hz| {
                    let x = still(48_000.0, hz, &[(VOWEL, vowel)]);
                    let ear = |n: usize| {
                        let hz = n as f32 * hz;
                        let low = hz * hz / (hz * hz + 1_600.0);
                        (level_at(&x, (hz / 48_000.0) as f64) * low).powi(2)
                    };
                    db((1..24).map(ear).sum::<f32>().sqrt())
                })
                .collect();
            let mean = levels.iter().sum::<f32>() / levels.len() as f32;
            let worst = levels.iter().map(|x| (x - mean).abs()).fold(0.0, f32::max);
            assert!(worst < 2.5, "vowel {vowel}: {levels:.1?}");
        }
    }

    #[test]
    fn a_throat_that_follows_gives_every_key_the_same_sound() {
        let partials = |hz: f32, track: f32| {
            let set = [(VOWEL, 3.0), (FOLLOW, 0.0), (TRACK, track)];
            let x = still(48_000.0, hz, &set);
            let level = |n: usize| db(level_at(&x, (n as f32 * hz / 48_000.0) as f64));
            std::array::from_fn::<f32, 6, _>(|n| level(n + 1))
        };
        let far = |track: f32| {
            let (low, high) = (partials(130.8, track), partials(523.3, track));
            let off = low.iter().zip(&high).map(|(a, b)| (a - b).abs());
            off.fold(0.0f32, f32::max)
        };
        assert!(far(1.0) < 3.5, "{} dB", far(1.0));
        assert!(far(0.0) > 10.0, "{} dB", far(0.0));
    }

    #[test]
    fn a_high_note_has_no_aliases_to_speak_of() {
        // A whole number of cycles in the stretch, and what is not a partial is alias.
        let (frames, cycles) = (24_000, 523);
        let hz = cycles as f32 * 48_000.0 / frames as f32;
        let mut allowed = [-55.0, -48.0, -42.0].into_iter();
        for effort in [0.2, 0.5, 1.0] {
            let x = still(48_000.0, hz, &[(EFFORT, effort), (VOICE, 1.0)]);
            let x = &x[..frames];
            let partials = (1..)
                .map(|n| (n * cycles) as f64 / frames as f64)
                .take_while(|turn| *turn < 0.5);
            // (The window that finds them would smear them: straight sums, each fits.)
            let mut left: Vec<f64> = x.iter().map(|x| *x as f64).collect();
            for turn in partials {
                let turn = std::f64::consts::TAU * turn;
                let (mut re, mut im) = (0.0, 0.0);
                for (i, x) in x.iter().enumerate() {
                    let (sin, cos) = (turn * i as f64).sin_cos();
                    re += *x as f64 * cos * 2.0 / frames as f64;
                    im += *x as f64 * sin * 2.0 / frames as f64;
                }
                for (i, left) in left.iter_mut().enumerate() {
                    let (sin, cos) = (turn * i as f64).sin_cos();
                    *left -= re * cos + im * sin;
                }
            }
            let left: Vec<f32> = left.iter().map(|x| *x as f32).collect();
            let under = db(rms(&left) / rms(x));
            let most = allowed.next().unwrap();
            assert!(under < most, "effort {effort}: aliases at {under} dB");
        }
    }

    #[test]
    fn one_alone_stands_in_the_middle_and_a_choir_around_you() {
        let alike = |set: &[(usize, f32)]| {
            let [left, right] = sing(48_000.0, 220.0, set, 2.0, 0.0);
            let of = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
            of(&left, &right) / (of(&left, &left) * of(&right, &right)).sqrt()
        };
        assert!(alike(&[(SINGERS, 1.0)]) > 0.999);
        assert!(alike(&[(SINGERS, 8.0), (WIDTH, 0.0)]) > 0.999);
        let choir = alike(&[(SINGERS, 8.0), (WIDTH, 1.0)]);
        assert!((-0.2..0.85).contains(&choir), "{choir}");
        let led = alike(&[(SINGERS, 8.0), (WIDTH, 1.0), (LEAD, 0.8)]);
        assert!(led > choir, "{led} against {choir}");
    }

    /// The fundamental of an "oo" is nearly all of it, and six of them do not cancel.
    #[test]
    fn a_small_group_hears_itself() {
        let set = [(SINGERS, 6.0), (VOWEL, 4.0), (HUMAN, 1.0), (WIDTH, 0.3)];
        let [left, right] = sing(48_000.0, 440.0, &set, 12.0, 0.0);
        let both = left[24_000..]
            .chunks_exact(2_400)
            .zip(right[24_000..].chunks_exact(2_400));
        let levels: Vec<f32> = both.map(|(l, r)| db(rms(l).hypot(rms(r)))).collect();
        let mean = levels.iter().sum::<f32>() / levels.len() as f32;
        let off = levels.iter().map(|x| (x - mean).powi(2)).sum::<f32>();
        let off = (off / levels.len() as f32).sqrt();
        // (3.3 dB if they did not.)
        assert!(off < 1.8, "{off} dB to and fro");
    }

    /// Alone, the one in front does not come and go as a crowd's partials do.
    #[test]
    fn with_one_in_front_the_note_is_steadier() {
        let swing = |lead: f32| {
            let set = [(SINGERS, 5.0), (VOWEL, 4.0), (LEAD, lead), (VIBRATO, 0.0)];
            let [left, _] = sing(48_000.0, 440.0, &set, 8.0, 0.0);
            let parts = left[24_000..].chunks_exact(2_400).map(|x| db(rms(x)));
            let parts: Vec<f32> = parts.collect();
            let mean = parts.iter().sum::<f32>() / parts.len() as f32;
            (parts.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / parts.len() as f32).sqrt()
        };
        let (crowd, led) = (swing(0.0), swing(0.8));
        assert!(led < 0.6 * crowd, "{led} dB against {crowd}");
    }

    #[test]
    fn a_soft_d_is_bright_and_soon_over() {
        let bright = |onset: f32, from: f32| {
            let set = [STILL, &[(VOWEL, 4.0), (ONSET, onset)]].concat();
            let [left, _] = sing(48_000.0, 200.0, &set, 0.6, 0.0);
            let at = (from * 48_000.0) as usize;
            let x = &left[at..at + 1_920];
            between(x, 48_000.0, 200.0, 1_300.0, 4_000.0) - db(rms(x))
        };
        let (with, without) = (bright(1.0, 0.02), bright(0.0, 0.02));
        assert!(with > without + 6.0, "{with} dB against {without}");
        let (with, without) = (bright(1.0, 0.5), bright(0.0, 0.5));
        assert!((with - without).abs() < 1.0, "{with} dB against {without}");
    }

    /// However high the note, its fundamental is there from the beginning.
    #[test]
    fn a_soft_d_does_not_swallow_a_high_note() {
        for hz in [392.0, 659.3, 1_046.5] {
            let early = |onset: f32| {
                let set = [STILL, &[(VOWEL, 4.0), (ONSET, onset), (ATTACK, 0.01)]].concat();
                let [left, _] = sing(48_000.0, hz, &set, 0.6, 0.0);
                db(rms(&left[960..2_400]) / rms(&left[19_200..28_800]))
            };
            let (with, without) = (early(1.0), early(0.0));
            assert!(with > without - 0.5, "{hz} Hz: {with} dB against {without}");
        }
    }

    /// It lifts what is above the vowel, and the note is as loud as it was.
    #[test]
    fn shine_is_heard_above_the_vowel() {
        for vowel in [2.0, 4.0] {
            let at = |shine: f32| {
                let set = [(VOWEL, vowel), (SHINE, shine)];
                let x = still(48_000.0, 220.0, &set);
                let low = between(&x, 48_000.0, 220.0, 0.0, 900.0);
                let high = between(&x, 48_000.0, 220.0, 2_500.0, 6_000.0);
                (high - low, db(rms(&x)))
            };
            let (plain, shining) = (at(0.0), at(9.0));
            let more = shining.0 - plain.0;
            assert!((5.0..10.0).contains(&more), "{vowel}: {more} dB more");
            assert!(
                (shining.1 - plain.1).abs() < 1.5,
                "{vowel}: {plain:?} {shining:?}"
            );
        }
    }

    /// The host asks: it would end a voice at -80 dB, which is heard after a soft note.
    #[test]
    fn they_say_when_they_have_breathed_out() {
        let mut node = VoiceNode::<Singers>::new(&Context {
            sample_rate: 48_000.0,
            block_size: BLOCK,
            seed: 3,
        });
        ModuleNode::set_param(&mut node, RELEASE, 0.5);
        AudioNode::reset(&mut node);
        let mut block = |on: f32| {
            let (hz, gate) = ([220.0; BLOCK], [on; BLOCK]);
            let source = |buffer| {
                [ModulationSource {
                    buffer,
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                }]
            };
            let (hz, gate) = (source(&hz[..]), source(&gate[..]));
            let mut inputs = Inputs::new();
            inputs.insert(PortId::GlobalFrequency, &hz);
            inputs.insert(PortId::CombinedGate, &gate);
            let mut left = [0.0; BLOCK];
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut left);
            node.process(&inputs, &mut outputs, BLOCK);
            drop(outputs);
            (AudioNode::keeps_sounding(&node), rms(&left))
        };
        assert!(!block(0.0).0, "before the first note");
        for _ in 0..200 {
            assert!(!block(1.0).0, "while the key is down the gate says so");
        }
        let (mut blocks, mut last) = (0, 1.0);
        loop {
            let (more, level) = block(0.0);
            if !more {
                break;
            }
            (blocks, last) = (blocks + 1, level);
            assert!(blocks < 1_000, "they never end");
        }
        // 0.5 s to -80 dB are 187 blocks.
        assert!((100..260).contains(&blocks), "{blocks} blocks");
        assert!(last < 1e-5, "cut off at {last}");
        assert_eq!(block(0.0).1, 0.0);
    }

    /// Settings nobody would choose, all of them at once and anew for every note.
    #[test]
    fn any_settings_are_bounded() {
        let mut rng = Rng::new(11);
        for round in 0..400 {
            let rate = [8_000.0, 22_050.0, 48_000.0, 192_000.0][round % 4];
            let set: Vec<(usize, f32)> = (1..<Singers as VoiceModule>::SPEC.params.len())
                .filter(|index| *index != GAIN)
                .map(|index| {
                    let p = &<Singers as VoiceModule>::SPEC.params[index];
                    let part = [0.0, 1.0, rng.unit()][rng.next_u32() as usize % 3];
                    (index, (p.min + (p.max - p.min) * part as f64) as f32)
                })
                .collect();
            let hz = [8.0, 27.5, 440.0, 4_186.0, 12_000.0][rng.next_u32() as usize % 5];
            let out = sing(rate, hz, &set, 0.12, 0.05);
            let most = out.iter().flatten().fold(0.0f32, |most, x| {
                assert!(x.is_finite(), "{rate} {hz} {set:?}");
                most.max(x.abs())
            });
            assert!(most < 64.0, "{most} at {rate}, {hz} Hz: {set:?}");
        }
    }

    #[test]
    fn a_note_begins_and_ends_without_a_click() {
        let [left, _] = sing(
            48_000.0,
            220.0,
            &[(ATTACK, 0.005), (RELEASE, 0.05)],
            0.6,
            0.5,
        );
        // The jolt from frame to frame at the edges beside that of the held note.
        let jolt = |x: &[f32]| {
            let thirds = x.windows(4).map(|x| x[3] - 3.0 * (x[2] - x[1]) - x[0]);
            thirds.fold(0.0f32, |most, x| most.max(x.abs()))
        };
        let held = jolt(&left[14_400..28_000]);
        let (on, off) = (jolt(&left[..4_800]), jolt(&left[28_800 - 256..36_000]));
        assert!(
            on < 1.3 * held && off < 1.3 * held,
            "{on} {off} beside {held}"
        );
        assert!(left[48_000..].iter().all(|x| *x == 0.0), "it never ends");
    }
}
