//! Plays a patch as a game does: notes struck and let go, macros that step sixty
//! times a second. A note takes a free voice, else the oldest, which fades out in
//! 2 ms first: what the mixer's synth voice does.

use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::catalog::MACRO_COUNT;
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::AutomationFrame;

pub const RATE: f32 = 48_000.0;
pub const BLOCK: usize = 128;
const STEAL_FADE: usize = 96;

/// When a note starts, how long it is held (both in seconds), its velocity.
#[derive(Clone, Copy)]
pub struct Hit {
    pub at: f32,
    pub held: f32,
    pub velocity: f32,
    pub note: u8,
}

/// A macro's course, as points of (seconds, value) with straight lines between
/// them. An empty one leaves the macro where the patch has it.
pub type Course = Vec<(f32, f32)>;

pub fn along(course: &[(f32, f32)], t: f32) -> Option<f32> {
    let mut last = *course.first()?;
    for point in course {
        if point.0 > t {
            let x = ((t - last.0) / (point.0 - last.0).max(1e-6)).clamp(0.0, 1.0);
            return Some(last.1 + (point.1 - last.1) * x);
        }
        last = *point;
    }
    Some(last.1)
}

#[derive(Clone, Copy, Default)]
struct Voice {
    gate: bool,
    until: f32,
    velocity: f32,
    frequency: f32,
    started: usize,
    sounded: bool,
}

pub struct Player {
    engine: AudioEngine,
    frame: AutomationFrame,
    voices: Vec<Voice>,
    started: usize,
    block: usize,
}

#[allow(dead_code)]
impl Player {
    /// The same seed is the same sound, to the bit.
    pub fn new(patch: &str, seed: u64) -> Result<Player, String> {
        with_deterministic(seed, || {
            let mut engine = AudioEngine::new_empty(RATE, 1, BLOCK);
            let voices = engine.init_with_patch(patch)?;
            let mut frame = AutomationFrame::with_dimensions(voices, MACRO_COUNT, BLOCK);
            frame.enable_gain_lanes();
            Ok(Player {
                engine,
                frame,
                voices: vec![Voice::default(); voices],
                started: 0,
                block: 0,
            })
        })
    }

    pub fn set_macro(&mut self, index: usize, value: f32) {
        self.engine.set_macro_value(index, value);
    }

    pub fn voices(&self) -> usize {
        self.voices.len()
    }

    /// Whether a voice still has something to say.
    pub fn is_sounding(&self) -> bool {
        self.engine.is_sounding()
    }

    /// How long it has played, in seconds.
    pub fn now(&self) -> f32 {
        (self.block * BLOCK) as f32 / RATE
    }

    /// The next block, with the notes that begin in it.
    pub fn block(&mut self, hits: &[Hit], out: &mut Vec<[f32; 2]>) {
        let t = self.now();
        let mut stolen = vec![None; self.voices.len()];
        // By number: two blocks' times are rounded apart, and a hit falls in between.
        let here = |hit: &&Hit| (hit.at * RATE) as usize / BLOCK == self.block;
        for hit in hits.iter().filter(here) {
            self.started += 1;
            let free = |i: &usize| (self.voices[*i].gate, self.voices[*i].started);
            let slot = (0..self.voices.len()).min_by_key(free).unwrap_or(0);
            let old = self.voices[slot];
            if old.sounded && old.gate {
                stolen[slot] = Some((old.frequency, old.velocity));
            }
            self.voices[slot] = Voice {
                gate: true,
                until: hit.at + hit.held,
                velocity: hit.velocity,
                frequency: 440.0 * 2f32.powf((hit.note as f32 - 69.0) / 12.0),
                started: self.started,
                sounded: true,
            };
        }
        for (i, voice) in self.voices.iter_mut().enumerate() {
            if voice.gate && voice.until <= t {
                voice.gate = false;
            }
            let (mut gate, mut now) = (voice.gate, (voice.frequency.max(1.0), voice.velocity));
            let lane = self.frame.gain_lane_mut(i);
            lane.fill(1.0);
            if let Some(old) = stolen[i] {
                (gate, now) = (false, old);
                for (k, gain) in lane.iter_mut().enumerate() {
                    *gain = (1.0 - (k + 1) as f32 / STEAL_FADE as f32).max(0.0);
                }
            }
            let gate = gate as u8 as f32;
            self.frame.set_voice_values(i, gate, now.0, now.1, 1.0);
        }
        self.engine.fill_macro_values(&mut self.frame);
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        self.engine
            .process_with_frame_instrument(&self.frame, &mut l, &mut r);
        for (i, _) in stolen.iter().enumerate().filter(|(_, s)| s.is_some()) {
            self.engine.reset_voice(i);
        }
        out.extend(l.into_iter().zip(r).map(|(l, r)| [l, r]));
        self.block += 1;
    }

    /// `seconds` of it, the macros on their courses.
    pub fn play(&mut self, seconds: f32, hits: &[Hit], courses: &[Course]) -> Vec<[f32; 2]> {
        let mut out = Vec::with_capacity((seconds * RATE) as usize + BLOCK);
        while self.now() < seconds {
            let frame = (self.now() * 60.0).floor() / 60.0;
            for (i, course) in courses.iter().enumerate() {
                if let Some(value) = along(course, frame) {
                    self.set_macro(i, value);
                }
            }
            self.block(hits, &mut out);
        }
        out
    }
}
