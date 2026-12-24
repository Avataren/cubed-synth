//! What the analog and the wavetable oscillator share in their clean quality: how
//! unison voices start, spread and pan, how a voice's phase runs, and which of a
//! waveform's tables it is read from.
//!
//! The clean quality differs from the classic one in what it does not do:
//!
//! - a wave is read from a table chosen by how fast its phase really moves, phase
//!   modulation included, so bending a bright wave hard does not fold;
//! - unison voices start apart instead of together (no burst at the start of a
//!   note), sum to the level of one voice whatever their count, and pan so that
//!   neither side is the flat or the sharp one;
//! - feedback is the average of a voice's last two samples, as in the DX7: one
//!   sample alone turns to noise at half the feedback.

use super::analog_oscillator::MAX_UNISON_VOICES;
use super::bandlimited::cycle_fraction;
use crate::modules::kit;
use serde::{Deserialize, Serialize};
use std::f32::consts::{FRAC_PI_4, PI, SQRT_2};

/// How an oscillator reads its wave and places its unison voices: the part of its
/// state that patches from before it do not have. It is apart from the
/// parameters a host's `update_*` call sets, so that a host that knows only
/// those never takes a patch's quality away.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OscillatorTone {
    /// 0 the classic sound, 1 the clean one (see [`unison`](self)).
    #[serde(default)]
    pub quality: u8,
    /// How far apart the unison voices pan, 0 (all in the centre) to 1.
    #[serde(default = "full_width")]
    pub unison_width: f32,
}

fn full_width() -> f32 {
    1.0
}

impl Default for OscillatorTone {
    fn default() -> Self {
        OscillatorTone {
            quality: 0,
            unison_width: full_width(),
        }
    }
}

impl OscillatorTone {
    /// The width, within its range; full for what is no number.
    pub(crate) fn width(&self) -> f32 {
        self.unison_width.min(1.0).max(0.0)
    }
}

/// An oscillator's state in a patch: its parameters and its [`OscillatorTone`], side
/// by side in one object.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OscillatorState<P> {
    #[serde(flatten)]
    pub params: P,
    #[serde(flatten)]
    pub tone: OscillatorTone,
}

/// The feedback of 1 in cycles of phase per unit of output.
const FEEDBACK_CYCLES: f32 = 1.0 / (1.5 * PI);
/// Samples over which a voice changes from one table to the next.
const TABLE_FADE: usize = 32;
/// Modulated samples of a block that may move faster than the table allows: the
/// jump of a saw or a square that modulates the phase is not a pitch.
const JUMPS: usize = 4;

/// A wave that unison voices read, `N` lanes at a time.
pub(crate) trait Waves {
    /// One band-limited version of the wave.
    type Level: Copy;
    /// The version for a phase that moves `speed` cycles per second.
    fn level(&self, speed: f32) -> Self::Level;
    fn same(&self, a: Self::Level, b: Self::Level) -> bool;
    /// The wave at `x` cycles; `at` is each lane's sample in the block.
    fn read<const N: usize>(
        &self,
        level: &[Self::Level; N],
        at: [usize; N],
        x: [f32; N],
    ) -> [f32; N];
}

/// One block's controls, the same for every unison voice.
pub(crate) struct Controls<'a> {
    /// Hz, before the voices' detune, and what it is multiplied by.
    pub(crate) freq: &'a [f32],
    pub(crate) tuning: f32,
    /// Semitones on top of a voice's own; `None` if nothing modulates it.
    pub(crate) detune: Option<&'a [f32]>,
    /// Phase modulation, in cycles; `None` if nothing modulates it.
    pub(crate) phase: Option<&'a [f32]>,
    pub(crate) feedback: &'a [f32],
    /// The gate, whose opening restarts the phases when hard sync is on.
    pub(crate) sync: Option<&'a [f32]>,
    pub(crate) gain: &'a [f32],
}

/// Where a voice of a unison is, relative to its neighbours.
#[derive(Clone, Copy, Default)]
struct Place {
    semitones: f32,
    left: f32,
    right: f32,
}

/// The unison voices of an oscillator in its clean quality.
pub(crate) struct CleanVoices {
    sample_rate: f32,
    /// The gain of one voice on each side.
    centre: f32,
    phase: [f32; MAX_UNISON_VOICES],
    /// Each voice's last two samples, the later first.
    last: [[f32; 2]; MAX_UNISON_VOICES],
    /// Where the voices are now, and the settings that put them there.
    place: [Place; MAX_UNISON_VOICES],
    placed: (usize, f32, f32),
    /// Each voice's gains at the end of the last block.
    gains: [(f32, f32); MAX_UNISON_VOICES],
    /// The speed each voice asked its table for in the last block, and the one it
    /// was read at.
    asked: [f32; MAX_UNISON_VOICES],
    read_at: [f32; MAX_UNISON_VOICES],
    /// The phase modulation and the gate of the last sample.
    last_offset: f32,
    last_gate: f32,
    /// Nothing has been rendered since the last reset.
    new: bool,
    /// The block's phase step of a voice without detune, in cycles, and the phase
    /// modulation.
    step: Vec<f32>,
    offset: Vec<f32>,
    /// One voice's block: where it reads, and what it read.
    look: Vec<f32>,
    wave: Vec<f32>,
}

/// Where voice `v` starts its cycle: scattered so that neither the start of a note
/// nor any later moment has the voices line up (measured over 2 to 16 voices;
/// the first 50 ms are within 2 dB of the mean where starting together is 5 to
/// 10 dB over it). Voice 0, the only one of a single voice, starts at 0.
fn start_phase(v: usize) -> f32 {
    ((v * v) as f32 * 0.309_017).fract()
}

/// Which side the pairs of a unison go to, the outermost first. Both voices of a
/// pair (as sharp as flat) go to the same one, so each side is in tune.
const PAIR_SIDES: [f32; MAX_UNISON_VOICES / 2] = [-1.0, 1.0, 1.0, -1.0, 1.0, -1.0, -1.0, 1.0];

/// The places of `voices` voices `spread` cents apart in all.
fn places(voices: usize, spread: f32, width: f32, centre: f32) -> [Place; MAX_UNISON_VOICES] {
    let mut places = [Place::default(); MAX_UNISON_VOICES];
    if voices <= 1 || spread <= 0.0 {
        // Voices with nothing between them are one voice.
        places[0].left = centre;
        places[0].right = centre;
        return places;
    }
    let gain = centre * SQRT_2 / (voices as f32).sqrt();
    let pairs = voices / 2;
    for (v, place) in places.iter_mut().enumerate().take(voices) {
        let at = 2.0 * v as f32 / (voices - 1) as f32 - 1.0;
        let pair = v.min(voices - 1 - v);
        let side = if pair == pairs {
            // The middle one of an odd count.
            0.0
        } else if pairs % 2 == 1 && pair == pairs - 1 {
            // The pair left over is one to each side.
            at.signum()
        } else {
            PAIR_SIDES[pair]
        };
        let angle = FRAC_PI_4 * (1.0 + side * width);
        place.semitones = at * spread / 200.0;
        place.left = gain * angle.cos();
        place.right = gain * angle.sin();
    }
    places
}

/// Adds `wave` to `sum` at a gain that goes from `from` to `to` over the block.
#[inline]
fn add(sum: &mut [f32], wave: &[f32], from: f32, to: f32) {
    if from == to {
        for (s, w) in sum.iter_mut().zip(wave) {
            *s += w * to;
        }
    } else {
        let step = (to - from) / wave.len() as f32;
        for (i, (s, w)) in sum.iter_mut().zip(wave).enumerate() {
            *s += w * (from + step * (i + 1) as f32);
        }
    }
}

impl CleanVoices {
    /// `centre` is a single voice's gain on each side.
    pub(crate) fn new(sample_rate: f32, centre: f32) -> CleanVoices {
        let mut voices = CleanVoices {
            sample_rate,
            centre,
            phase: [0.0; MAX_UNISON_VOICES],
            last: [[0.0; 2]; MAX_UNISON_VOICES],
            place: places(1, 0.0, 1.0, centre),
            placed: (1, 0.0, 1.0),
            gains: [(0.0, 0.0); MAX_UNISON_VOICES],
            asked: [0.0; MAX_UNISON_VOICES],
            read_at: [0.0; MAX_UNISON_VOICES],
            last_offset: 0.0,
            last_gate: 0.0,
            new: true,
            step: vec![0.0; 128],
            offset: vec![0.0; 128],
            look: vec![0.0; 128],
            wave: vec![0.0; 128 * 4],
        };
        voices.reset();
        voices
    }

    /// Back to the start of a note.
    pub(crate) fn reset(&mut self) {
        for (v, phase) in self.phase.iter_mut().enumerate() {
            *phase = start_phase(v);
        }
        self.last = [[0.0; 2]; MAX_UNISON_VOICES];
        self.asked = [0.0; MAX_UNISON_VOICES];
        self.last_offset = 0.0;
        self.last_gate = 0.0;
        self.new = true;
    }

    /// Sets how many voices there are, how far they are detuned from the lowest to
    /// the highest (cents), and how far apart they pan. A change is heard over the
    /// next block.
    pub(crate) fn place(&mut self, voices: usize, spread: f32, width: f32) {
        let wanted = (voices, spread, width);
        if self.placed != wanted {
            self.placed = wanted;
            self.place = places(voices, spread, width, self.centre);
        }
    }

    /// Fills `step` and `offset`, and returns the fastest a voice without detune
    /// moves, in cycles per second.
    fn prepare(&mut self, controls: &Controls<'_>) -> f32 {
        let n = controls.freq.len();
        for (buffer, size) in [
            (&mut self.step, n),
            (&mut self.offset, n),
            (&mut self.look, n),
            (&mut self.wave, 4 * n),
        ] {
            if buffer.len() < size {
                buffer.resize(size, 0.0);
            }
        }
        let per_hz = controls.tuning / self.sample_rate;
        let step = &mut self.step[..n];
        match controls.detune {
            Some(detune) => {
                for ((s, f), d) in step.iter_mut().zip(controls.freq).zip(detune) {
                    *s = f * per_hz * kit::semitones(*d);
                }
            }
            None => {
                for (s, f) in step.iter_mut().zip(controls.freq) {
                    *s = f * per_hz;
                }
            }
        }
        // No step is over a cycle a sample, and none is no number.
        let mut fastest = 0.0f32;
        for s in step.iter_mut() {
            *s = s.max(-1.0).min(1.0);
            fastest = fastest.max(s.abs());
        }

        let mut modulation = 0.0;
        if let Some(phase) = controls.phase {
            let mut before = if self.new { phase[0] } else { self.last_offset };
            // The fastest it moves but for `JUMPS` samples: the largest, kept in
            // order, the smallest of them first.
            let mut top = [0.0f32; JUMPS + 1];
            for (o, &p) in self.offset[..n].iter_mut().zip(phase) {
                let p = p.max(-1.0e6).min(1.0e6);
                *o = p;
                let speed = (p - before).abs();
                before = p;
                if speed > top[0] {
                    top[0] = speed;
                    let mut k = 0;
                    while k < JUMPS && top[k] > top[k + 1] {
                        top.swap(k, k + 1);
                        k += 1;
                    }
                }
            }
            self.last_offset = before;
            modulation = top[0];
        } else {
            self.offset[..n].fill(0.0);
            self.last_offset = 0.0;
        }

        // Feedback bends the phase by the wave's own slope, which its highest
        // harmonics have at the jumps only: half again is what it does between.
        let fed = most(controls.feedback).min(2.0);
        // A half cycle a sample is Nyquist: there is no faster.
        (fastest * (1.0 + 0.5 * fed) + modulation).min(0.5) * self.sample_rate
    }

    /// Renders every voice into `left` and `right`.
    pub(crate) fn render<W: Waves>(
        &mut self,
        waves: &W,
        controls: &Controls<'_>,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        left.fill(0.0);
        right.fill(0.0);
        if left.is_empty() {
            return;
        }
        let speed = self.prepare(controls);
        let feedback = controls.feedback.iter().any(|f| *f != 0.0);
        let start = controls.sync.filter(|gate| self.opens(gate));

        let mut voice = 0;
        while voice < MAX_UNISON_VOICES {
            if !self.sounds(voice) {
                // It neither sounds nor did in the last block, and starts anew.
                voice += 1;
                continue;
            }
            // Four at once where each sample has to wait for the last.
            let lanes = if feedback && (voice..voice + 4).all(|v| self.sounds(v)) {
                4
            } else {
                1
            };
            if lanes == 4 {
                self.run_fed::<4, W>(waves, controls, start, speed, voice);
            } else if feedback {
                self.run_fed::<1, W>(waves, controls, start, speed, voice);
            } else {
                self.run(waves, start, speed, voice, left.len());
            }
            for (k, wave) in self.wave.chunks(left.len()).take(lanes).enumerate() {
                let place = self.place[voice + k];
                let to = (place.left, place.right);
                let from = if self.new { to } else { self.gains[voice + k] };
                add(left, wave, from.0, to.0);
                add(right, wave, from.1, to.1);
                self.gains[voice + k] = to;
            }
            voice += lanes;
        }
        if let Some(gate) = controls.sync {
            self.last_gate = gate[gate.len() - 1];
        }
        self.new = false;
        for ((l, r), gain) in left.iter_mut().zip(right).zip(controls.gain) {
            *l *= gain;
            *r *= gain;
        }
    }

    /// Whether `gate` opens in this block.
    fn opens(&self, gate: &[f32]) -> bool {
        let mut before = self.last_gate;
        gate.iter().any(|&g| {
            let opens = g > 0.0 && before <= 0.0;
            before = g;
            opens
        })
    }

    /// Whether a voice is heard in this block, be it only on its way out.
    #[inline]
    fn sounds(&self, voice: usize) -> bool {
        voice < MAX_UNISON_VOICES && {
            let (place, gains) = (&self.place[voice], self.gains[voice]);
            let was = !self.new && (gains.0 != 0.0 || gains.1 != 0.0);
            was || place.left != 0.0 || place.right != 0.0
        }
    }

    /// The tables voice `v` leaves and takes up in this block, for a phase that
    /// moves at `speed`. It goes to a duller one at once, and to a brighter one when
    /// two blocks in a row allow it.
    fn levels<W: Waves>(&mut self, waves: &W, v: usize, speed: f32) -> (W::Level, W::Level) {
        let speed = speed * kit::semitones(self.place[v].semitones);
        let to = speed.max(self.asked[v]);
        self.asked[v] = speed;
        let from = if self.new { to } else { self.read_at[v] };
        self.read_at[v] = to;
        (waves.level(from), waves.level(to))
    }

    /// Renders voice `v` into `wave`. Without feedback only the phase waits for the
    /// sample before, so the wave is read four samples at a time.
    #[inline(never)]
    fn run<W: Waves>(&mut self, waves: &W, start: Option<&[f32]>, speed: f32, v: usize, n: usize) {
        let (from, to) = self.levels(waves, v, speed);
        let fade = !waves.same(from, to);
        let tune = kit::semitones(self.place[v].semitones);
        let (step, offset) = (&self.step[..n], &self.offset[..n]);
        let (look, wave) = (&mut self.look[..n], &mut self.wave[..n]);
        let mut phase = self.phase[v];
        if start.is_none() && step.iter().all(|s| *s == step[0]) {
            let step = step[0] * tune;
            for (i, (l, o)) in look.iter_mut().zip(offset).enumerate() {
                *l = phase + step * (i + 1) as f32 + o;
            }
            phase = cycle_fraction([phase + step * n as f32])[0];
        } else {
            let mut gate_before = self.last_gate;
            for (i, ((l, o), s)) in look.iter_mut().zip(offset).zip(step).enumerate() {
                if let Some(gate) = start {
                    if gate[i] > 0.0 && gate_before <= 0.0 {
                        phase = start_phase(v);
                    }
                    gate_before = gate[i];
                }
                phase = cycle_fraction([phase + s * tune])[0];
                *l = phase + o;
            }
        }
        self.phase[v] = phase;

        let whole = n - n % 4;
        for (i, (w, l)) in wave
            .chunks_exact_mut(4)
            .zip(look.chunks_exact(4))
            .enumerate()
        {
            let i = i * 4;
            let at = [i, i + 1, i + 2, i + 3];
            let x = [l[0], l[1], l[2], l[3]];
            let mut y = waves.read(&[to; 4], at, x);
            if fade && i < TABLE_FADE {
                let old = waves.read(&[from; 4], at, x);
                for k in 0..4 {
                    y[k] = old[k] + (y[k] - old[k]) * faded(i + k);
                }
            }
            w.copy_from_slice(&y);
        }
        for i in whole..n {
            wave[i] = waves.read(&[to], [i], [look[i]])[0];
        }
        self.last[v] = [
            wave[n - 1],
            if n > 1 { wave[n - 2] } else { self.last[v][0] },
        ];
    }

    /// Renders `N` voices from `v` on into `wave`, a block each, with feedback.
    #[inline(never)]
    fn run_fed<const N: usize, W: Waves>(
        &mut self,
        waves: &W,
        controls: &Controls<'_>,
        start: Option<&[f32]>,
        speed: f32,
        v: usize,
    ) {
        let levels: [(W::Level, W::Level); N] =
            std::array::from_fn(|k| self.levels(waves, v + k, speed));
        let (from, to) = (levels.map(|l| l.0), levels.map(|l| l.1));
        let fade = levels.iter().any(|&(from, to)| !waves.same(from, to));
        let tune: [f32; N] = std::array::from_fn(|k| kit::semitones(self.place[v + k].semitones));
        let mut phase: [f32; N] = std::array::from_fn(|k| self.phase[v + k]);
        let mut last: [f32; N] = std::array::from_fn(|k| self.last[v + k][0]);
        let mut before: [f32; N] = std::array::from_fn(|k| self.last[v + k][1]);
        let n = controls.feedback.len();
        let (step, offset) = (&self.step[..n], &self.offset[..n]);
        let wave = &mut self.wave[..N * n];
        let mut gate_before = self.last_gate;
        for i in 0..n {
            if let Some(gate) = start {
                if gate[i] > 0.0 && gate_before <= 0.0 {
                    phase = std::array::from_fn(|k| start_phase(v + k));
                }
                gate_before = gate[i];
            }
            let bend = controls.feedback[i] * (0.5 * FEEDBACK_CYCLES);
            let mut x = [0.0; N];
            for k in 0..N {
                phase[k] += step[i] * tune[k];
            }
            phase = cycle_fraction(phase);
            for k in 0..N {
                x[k] = phase[k] + offset[i] + (last[k] + before[k]) * bend;
            }
            let mut y = waves.read(&to, [i; N], x);
            if fade && i < TABLE_FADE {
                let old = waves.read(&from, [i; N], x);
                for k in 0..N {
                    y[k] = old[k] + (y[k] - old[k]) * faded(i);
                }
            }
            before = last;
            last = y;
            for k in 0..N {
                wave[k * n + i] = y[k];
            }
        }
        for k in 0..N {
            self.phase[v + k] = phase[k];
            self.last[v + k] = [last[k], before[k]];
        }
    }
}

/// How far a voice is into its new table at sample `i` of a change.
#[inline(always)]
fn faded(i: usize) -> f32 {
    (i + 1) as f32 * (1.0 / TABLE_FADE as f32)
}

/// The largest magnitude; a NaN counts as nothing.
fn most(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |most, x| most.max(x.abs()))
}
