//! The instrument's circuit in numbers: what a knob, a switch and a voltage are worth.
//!
//! The figures are worked out from the schematics and the text of the maker's technical
//! manual for revision 3 (TM1000D, October 1981; drawings SD333, SD334, SD430, SD431), the
//! data sheets of the CEM 3310, 3320 and 3340 and of the CA3280, and the owner's manual
//! (CM1000D, February 1982). Knobs are the panel's, 0 to 10, and a knob at 10 is 10 V.

use super::super::kit;

/// What a transistor of a control current needs before it conducts, in volts.
const DIODE: f32 = 0.6;
/// How sharp its bend is: the thermal voltage.
const BEND: f32 = 0.026;
/// `(V - 0.6)` above the bend, and next to nothing below it.
pub fn conducts(volts: f32) -> f32 {
    let x = (volts - DIODE) * (1.0 / BEND);
    if x > 12.0 {
        return volts - DIODE;
    }
    if x < -20.0 {
        return 0.0;
    }
    BEND * (1.0 + x.exp()).ln()
}

/// How much of its full amount a knob lets through that sets the current of an amplifier:
/// nothing up to 0.6, then a straight line.
pub fn amount(knob: f32) -> f32 {
    conducts(knob) * (1.0 / (10.0 - DIODE))
}

/// What the envelope of the volume (0 to 5 V) makes of the sound: the same transistor, so a
/// release is over when it falls under 0.6 V and not at the foot of its curve.
pub const FULL_SWING: f32 = 1.0 / (PEAK - DIODE);

/// Where an attack turns, in volts.
pub const PEAK: f32 = 5.0;
/// Where it is headed.
pub const ATTACK_TO: f32 = 6.5;

/// The time constant of an envelope's stage, in seconds: 0.2 ms at 0, 67 ms at 5, 0.2 s at 6 and
/// 22 s at 10. An attack lasts 1.47 of them, a fall is all but over after four.
///
/// Times ten for 60 mV at the chip behind the panel's divider, so the slope is the drawing's. The
/// drawing's 24.3 kilohms and 39 nF make 0.45 ms of the start; nine attacks, decays and releases
/// of the volume in recordings of a revision 3 say 0.2 ms, within a third or so. With that an
/// attack at 10 takes the 30 s of the owner's manual.
pub fn envelope_seconds(knob: f32) -> f32 {
    0.000_2 * kit::exp2(knob * (0.5047 * std::f32::consts::LOG2_10))
}

/// The same recordings have the filter's envelope this much slower than the volume's at the same
/// knob, as the best of a fit over eleven notes. By the drawing the two are alike; it may be that
/// one instrument's chips, which may differ by more than that.
pub const FILTER_SLOWER: f32 = 1.4;

/// Hz of a filter with every control at 0.
pub const CUTOFF_AT_0: f32 = 8.175_8;
/// Hz of the lowest key (note 36), from which the filter counts the keyboard.
pub const LOWEST_HZ: f32 = 65.406_39;
/// What the summing amplifier in front of the filter reaches, in octaves above
/// [`CUTOFF_AT_0`]: +-13 V at 1.87 V an octave around 5.75.
pub const CUTOFF_RANGE: (f32, f32) = (-1.2, 12.7);
/// The most a stage of the filter makes, in Hz.
pub const CUTOFF_TOP: f32 = 32_000.0;
/// Octaves the filter's envelope opens the filter at its peak with the amount at 10. Measured in
/// a recording of a revision 3, the maker's program 32, and what the drawing gives: the diodes of
/// the CA3280 are driven by a current here, so the signal passes both of its input resistors.
pub const ENVELOPE_OCTAVES: f32 = 7.5;

/// The gain round the filter's loop; it sings from 4 on. The service test lets the filters of
/// an instrument begin anywhere from 7 to 9.5 on the dial, the owner's manual says 7.
pub fn feedback(knob: f32) -> f32 {
    4.0 * (knob.max(0.0) * (1.0 / 8.25)).powf(1.42)
}

/// What the waves bring to the input of an amplifier without linearising diodes, over the
/// 52 mV that its curve is measured in: a saw of 0 to 10 V, a pulse of 0 to 12 V, a triangle
/// of -5 to 5 V.
pub const SAW: f32 = 10.0 * 330.0 / 150_330.0 / 0.052;
pub const PULSE: f32 = 12.0 * 330.0 / 200_330.0 / 0.052;
pub const TRIANGLE: f32 = 5.0 * 330.0 / 150_330.0 / 0.052;

/// Volts at the filter's output for an oscillator's knob at 10, times the curve of [`bent`].
pub const MIXED: f32 = 6.98;
/// The same for the noise, as its effective value within the hearing range.
pub const NOISE: f32 = 1.0;

/// An amplifier without linearising diodes: `tanh` as far as the waves go.
#[inline(always)]
pub fn bent(x: f32) -> f32 {
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}

/// Volts on the bus of the poly mod: the envelope of the filter at its peak, and oscillator B
/// times [`bent`], each with its knob at 10. A synchronised sweep gives the envelope's, and the
/// drawing the same. For oscillator B the drawing gives 9.3 and the recordings anything from 5.8
/// (a trill) and 7 to 8.3 (a filter that B opens and shuts) to 9.3 (the bells of the maker's
/// program 48, if their pulse is the square of the old sheet; 7.5 if it is as wide as the program
/// is stored with today). This is the middle.
pub const BUS_ENVELOPE: f32 = 8.2;
pub const BUS_B: f32 = 7.5;
/// The way from the bus to the pitch of A is a little slow, in Hz: 470 ohms and 10 nF at the
/// oscillator's input. The value is a guess, and it cannot be far under: at 500 the bells' lift
/// would shrink by a tenth from the low keys to the high ones, and it does not.
pub const BUS_SLOW: f32 = 7000.0;
/// More than this the amplifier behind it does not make.
pub const BUS_MOST: f32 = 13.0;
/// What a volt of the bus does: octaves of oscillator A, cycles of its pulse width (against the
/// knob), octaves of the filter.
pub const BUS_TO_PITCH: f32 = 1.0 / 3.01;
pub const BUS_TO_WIDTH: f32 = -0.3475;
pub const BUS_TO_FILTER: f32 = 1.82;
/// The filter's summing amplifier is slow: 190 kilohms and 1 nF, in Hz.
pub const BUS_LAG: f32 = 838.0;

/// Volts of the wheel's bus with the wheel full up, for the LFO times [`bent`] and for the
/// noise (its effective value).
pub const WHEEL_LFO: f32 = 12.0;
pub const WHEEL_NOISE: f32 = 3.3;
/// The noise of the wheel is brown above this, in Hz.
pub const WHEEL_NOISE_TOP: f32 = 159.0;
/// The LFO's waves at its amplifier, as [`SAW`] and the others.
pub const LFO_SAW: f32 = 10.0 * 330.0 / 160_330.0 / 0.052;
pub const LFO_SQUARE: f32 = PULSE;
pub const LFO_TRIANGLE: f32 = 5.0 * 330.0 / 160_330.0 / 0.052;
/// What a volt of the wheel's bus does: octaves of an oscillator, cycles of a pulse width,
/// octaves of the filter.
pub const WHEEL_TO_PITCH: f32 = 100.0 / 182.0;
pub const WHEEL_TO_WIDTH: f32 = 100.0 / 15.0 * 0.523 / 5.0;
pub const WHEEL_TO_FILTER: f32 = 100.0 / 13.3;

/// Cycles a second of the LFO: 0.04 to 22, 5 at the 7.7 of the maker's vibratos.
pub fn lfo_hz(knob: f32) -> f32 {
    0.04 * kit::exp2(knob * 0.909)
}

/// Octaves a second that a voice glides at: one rate for every interval. More than 5 s from one
/// end to the other at 10, says the service test; the rest is the circuit around U382.
pub fn glide_rate(knob: f32) -> f32 {
    4320.0 / (1.0 + kit::exp2(1.012 * std::f32::consts::LOG2_E * knob))
}

/// Oscillator B at low frequency is 7.5 V lower, in semitones.
pub const LOW: f32 = -90.0;

/// How long a pulse is, in cycles, at a setting of its knob: 1 to 99 %, says the owner's manual.
/// (By the drawing the comparator, which takes 5 V as a whole cycle, gets 0.523 of the knob:
/// within the parts' 5 % the same.)
pub fn width(knob: f32) -> f32 {
    0.01 + 0.098 * knob
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curves_meet_the_figures_of_the_manuals() {
        // Owner's manual: 1 ms to 30 s. Service manual: more than 20 s for a release at 10.
        let attack = |knob| envelope_seconds(knob) * (ATTACK_TO / (ATTACK_TO - PEAK)).ln();
        assert!(attack(0.0) < 0.001);
        assert!((25.0..40.0).contains(&attack(10.0)), "{}", attack(10.0));
        assert!(envelope_seconds(10.0) > 20.0);
        // Owner's manual: 0.04 to 20 Hz. The maker's sheet for a brass: 92 of 120 is "about 5
        // cycles a second".
        assert!((lfo_hz(0.0) - 0.04).abs() < 1e-6);
        assert!((19.0..23.0).contains(&lfo_hz(10.0)));
        assert!((4.7..5.3).contains(&lfo_hz(92.0 / 12.0)));
        // Service manual: oscillation from 7 to 9.5.
        assert!(feedback(7.0) < 4.0 && feedback(9.5) > 4.0 && feedback(0.0) == 0.0);
        // A square is in the middle of the knob.
        assert!((width(5.0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_knob_does_nothing_at_first_and_then_goes_straight() {
        assert!(amount(0.0) < 1e-9 && amount(0.4) < 1e-5);
        assert!((amount(10.0) - 1.0).abs() < 1e-3);
        assert!((amount(5.3) - 0.5).abs() < 1e-3);
        let mut last = 0.0;
        for i in 0..1000 {
            let now = amount(i as f32 * 0.0106);
            assert!(now >= last && now - last < 0.0013, "{i}: {last} {now}");
            last = now;
        }
    }
}
