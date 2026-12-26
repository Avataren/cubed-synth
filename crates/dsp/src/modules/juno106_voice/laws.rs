//! What the sliders of a Juno-106 mean, in hertz, seconds and volts.
//!
//! A slider is a byte from 0 to 127. Where a figure is from:
//!
//! - *Notes*: Roland's Service Notes for the JUNO-106 (July 1984): the specification,
//!   the adjustments and the circuit diagrams.
//! - *Loop*: how the voice processor's program goes about it: it renews every control of
//!   all voices once a turn, 4.2 ms, in steps of 14 bits. Its steps are known from an
//!   unofficial commented listing of that program, which is Roland's own
//!   (github.com/ErroneousBosh/j106roms). The curves marked so are fits of our own to
//!   what comes out of them, in as few numbers as keep the error small; how large it is
//!   stands with each. None of the program's tables or code is here.
//! - *KR-106*: what the notes of that software Juno say was measured on one Juno-106
//!   (github.com/kayrockscreenprinting/ultramaster_kr106, GPL-3.0). Figures only, no code
//!   or table of it is here.
//! - *Recordings*: our own measurements on synthmania.com's public recordings of factory
//!   patches, one Juno-106 again. Nothing of them is in this repository.

use super::super::kit::exp2;

/// The top of a slider.
pub const TOP: f32 = 127.0;
/// Seconds from one renewal of the controls to the next (*Loop*).
pub const TURN: f32 = 0.0042;
/// The controls' full scale: 14 bits.
pub const FULL: f32 = 16_383.0;

/// The cutoff's steps to an octave, and the one that is 248 Hz: with the slider at
/// 49 and the keyboard full on, middle C is trimmed to 248 Hz and the C two octaves
/// over it to 992 (*Notes*, adjustments 7 and 8). With 1143 steps the slider's bottom
/// is at the 5.5 Hz of the specification (5).
const STEPS_AN_OCTAVE: f32 = 1143.0;
const AT_248: f32 = 6272.0;
/// Steps for one step of the slider.
pub const PER_STEP: f32 = 128.0;

/// Where the filter's stages run out of current: with this the top of the slider is at the
/// 50 kHz of the specification, and all along it is within 4 % of what was measured on one
/// voice of an instrument (*KR-106*).
const HIGHEST: f32 = 56e3;

/// The filter's frequency at `steps` of the control voltage.
pub fn cutoff(steps: f32) -> f32 {
    let hz = 248.0 * exp2((steps - AT_248) * (1.0 / STEPS_AN_OCTAVE));
    hz / (1.0 + (hz * hz) * (1.0 / (HIGHEST * HIGHEST))).sqrt()
}

/// Steps the envelope opens the filter by at its peak: up to 14.2 octaves
/// (*Notes*: 14).
pub fn envelope_depth(slider: f32) -> f32 {
    FULL * slider * (2.0 / 256.0)
}

/// Steps the LFO moves the filter by to either side: up to 3.5 octaves (*Notes*).
pub fn cutoff_lfo_depth(slider: f32) -> f32 {
    0.25 * envelope_depth(slider)
}

/// Steps the filter follows the keyboard by, for a semitone above middle C: an
/// octave for an octave at the top (*Notes*, adjustment 8).
pub fn key_follow(slider: f32) -> f32 {
    (STEPS_AN_OCTAVE / 12.0) * slider * (1.0 / TOP)
}

/// Cents the LFO bends the pitch by to either side: a dead spot of two steps, then
/// steeper from quarter to quarter, 398 at the top (*Loop*; *Notes*: 400).
pub fn pitch_lfo_depth(slider: f32) -> f32 {
    let past = |step: f32| (slider - step).max(0.0);
    1.5625 * (past(2.0) + past(64.0)) + 3.27 * past(95.0)
}

/// The LFO's rate in Hz: in step with the slider for the lower half, then faster
/// and faster (*Loop*; *Notes*: 0.1 to 30 Hz). Off by at most a tenth.
pub fn lfo_rate(slider: f32) -> f32 {
    let low = 0.036 + 0.0727 * slider.min(64.0) + 0.109 * (0.1 * slider).min(1.0);
    let middle = 0.125 * (slider.min(96.0) - 64.0).max(0.0);
    (low + middle) * exp2((slider - 96.0).max(0.0) * (1.0 / 17.7))
}

/// Turns of the loop from nothing to the top of the attack: two for a step of the
/// slider in the lower half, then twice as many every 24 steps (*Loop*; the longest
/// is 3.3 s, *Notes* say 3). Off by at most a tenth.
pub fn attack_turns(slider: f32) -> f32 {
    (2.0 * slider.min(64.0)).max(1.0) * exp2((slider - 64.0).max(0.0) * (1.0 / 24.2))
}

/// Seconds in which decay and release cover 63 % of their way, at the bends of the
/// curve; between them it is straight on a logarithmic scale. Fitted to the program's
/// steps (*Loop*) within 13 %, 2 % for half of them.
const DECAY: [(f32, f32); 10] = [
    (0.0, 0.0016),
    (4.0, 0.0075),
    (12.0, 0.023),
    (15.0, 0.062),
    (34.0, 0.15),
    (44.0, 0.54),
    (66.0, 1.1),
    (94.0, 2.0),
    (112.0, 4.2),
    (127.0, 25.0),
];

/// What is left of the way after one turn of the loop.
pub fn decay_factor(slider: f32) -> f32 {
    let mut seconds = DECAY[DECAY.len() - 1].1;
    for pair in DECAY.windows(2) {
        let ((from, a), (to, b)) = (pair[0], pair[1]);
        if slider < to {
            let part = ((slider - from) / (to - from)).max(0.0);
            seconds = a * (b / a).powf(part);
            break;
        }
    }
    (-TURN / seconds).exp()
}

/// What rounding down takes off the envelope every turn besides, of a full scale of 1:
/// it is why the longest release ends after 25 seconds and not after minutes.
pub const DECAY_LOSS: f32 = 1.25 / FULL;

/// Seconds the LFO's fade-in takes after its wait, which is as long as an attack at the
/// same slider (*Loop*; *Notes*: 0 to 3 s together).
pub fn fade_in(slider: f32) -> f32 {
    match slider as u32 {
        0..=15 => 0.0,
        16..=31 => 0.26,
        32..=47 => 0.52,
        48..=63 => 0.79,
        _ => 1.07,
    }
}

/// The part of the cycle the pulse is high: 52 to 95 %. (*Notes*, adjustment 10: trimmed for
/// 50 on the first voice, 48 to 52 on the others. A square that is exact has no even
/// harmonics at all; in the *Recordings* they are 19 to 24 dB under the first, which is 52 to
/// 54 %.) The panel's slider ends at 105, which is where the 95 % are; a byte beyond it
/// makes a pulse thinner than the instrument's own.
pub fn pulse_width(slider: f32) -> f32 {
    (0.52 + (0.43 / 105.0) * slider).min(0.99)
}

/// The patch's level: 10 dB down to 10 dB up (*Notes*: the volume control's data
/// sheet and the divider before it).
pub fn patch_level(slider: f32) -> f32 {
    exp2((slider * (20.0 / TOP) - 10.0) * 0.166_096_4)
}

/// A current out of a transistor that wants its base-emitter voltage first: nothing up
/// to `knee` of the control voltage, then in proportion, with a corner as soft as
/// `soft`; 1 at 1. That is how the amplifier, the resonance and the noise are controlled, and
/// the sub's diode does the same (*Notes*, the diagram of the voice board).
#[inline(always)]
pub fn transistor(control: f32, knee: f32, soft: f32) -> f32 {
    let curve = |x: f32| {
        let over = x - knee;
        0.5 * (over + (over * over + soft * soft).sqrt())
    };
    curve(control) / curve(1.0)
}

/// The amplifier's gain for the envelope: the diagram's 0.26 V of bias, 32 kilohms
/// and a transistor make a knee at 0.03 of the way.
#[inline(always)]
pub fn amplifier(envelope: f32) -> f32 {
    // The hyperbola's tail never quite ends: below a thousandth of the envelope the
    // straight line to nothing takes over.
    transistor(envelope, 0.03, 0.012) * (1000.0 * envelope).max(0.0).min(1.0)
}

/// The sub-oscillator's level for its slider: a diode in the way takes 0.6 of 10
/// volts.
pub fn sub_level(slider: f32) -> f32 {
    let x = slider * (1.0 / TOP);
    if x > 0.0 {
        transistor(x, 0.06, 0.015)
    } else {
        0.0
    }
}

/// The noise's level for its slider.
pub fn noise_level(slider: f32) -> f32 {
    sub_level(slider)
}

/// How much of the filter's output is fed back, for its slider: it sings by itself from 4,
/// which is a seventh before the top.
///
/// In proportion with the slider behind a dead spot, up to a ceiling: 1.1, 2.4, 3.6 and 4.17
/// at the quarters. *KR-106* has 1.2, 2.3, 3.6 and 4.19 from the peaks of its instrument, and
/// with this the recorded notes with a resonance of 76 and 97 come out within 1 dB
/// (*Recordings*, A21 and A51).
pub fn feedback(slider: f32) -> f32 {
    let x = slider * (1.0 / TOP);
    if x <= 0.0 {
        return 0.0;
    }
    let line = 4.95 * transistor(x, 0.03, 0.01);
    let over = line - CEILING;
    (0.5 * (line + CEILING - (over * over + 0.25).sqrt())).max(0.0)
}

/// The feedback that a control voltage without end would come to.
const CEILING: f32 = 4.25;

/// What comes into the filter is raised by this much of the feedback, so that the bass
/// does not leave when the resonance comes (*KR-106*).
pub const MAKE_UP: f32 = 0.23;

/// The swing a stage of the filter can follow, in pulses: it moves as
/// `tanh(way / STAGE_SWING)` of the way it has to go. And how hard the fed back wave drives its
/// amplifier: `tanh(DRIVE * x) / DRIVE`.
///
/// Set together: a filter that sings alone swings 7 % over a pulse (*KR-106*), and under the
/// loud sub of the patch A31 it sings by 1.2 to 1.7 semitones lower and far softer
/// (*Recordings*).
pub const STAGE_SWING: f32 = 4.3;
pub const DRIVE: f32 = 0.379;

/// The stages are a little faster than the cutoff says, as a filter that sings is slowed by its
/// own swing: it is trimmed to the right pitch while it sings (*Notes*, adjustment 7).
pub fn trimmed(feedback: f32) -> f32 {
    1.0 + 0.0549 * feedback.min(1.0)
}

/// The swing at which a filter that sings by itself settles, at a feedback of `k`: where the
/// loop passes `4 / k` of the wave. What `STAGE_SWING` and `DRIVE` come to, measured.
pub fn singing_swing(k: f32) -> f32 {
    if k <= 4.0 {
        return 0.0;
    }
    ((1.0 - 4.0 / k) * (1.0 / 0.0354)).sqrt()
}

/// How loud the four sources are against each other, swing to either side, a pulse's being 1: as
/// they were measured beside each other (*KR-106*; *Notes* print 12 volts from top to bottom for
/// saw and pulse alike). In the recordings they fit within 2 dB.
pub const SAW: f32 = 1.2;
pub const PULSE: f32 = 1.0;
pub const SUB: f32 = 1.5;
/// The noise's RMS behind its filters. Instruments differ here: *KR-106*'s figures come to 1.24,
/// the recordings of A48, A56, A65, A66 and A83 to between 0.7 and 2.2, and the trimmer's own
/// adjustment, 4 volts from top to bottom on a screen where the singing filter has 6, to no
/// more than 0.4 (*Notes*, adjustments 6 and 9). The two that were measured are followed.
pub const NOISE: f32 = 1.25;
