//! How each format represents and slides pitch.
//!
//! The player works in "musical Hz": a format's playback rate divided by a
//! per-format scale, so notes land near their equal-tempered frequencies.
//! Slides move a period (or, for XM's linear table, a linear period) and the
//! frequency follows from it; the sample voices turn a musical frequency
//! back into a playback rate.

/// The PAL Amiga's Paula clock, doubled (Paula plays `clock / period`).
pub const AMIGA_CLOCK: f64 = 3_546_895.0 * 2.0;
/// Paula's rates over musical Hz: period 856 (C-1) is about 4144 Hz, C-1
/// in musical Hz about 32 Hz.
pub const PAULA_TO_SYNTH_SCALE: f64 = 128.0;

/// ProTracker's 36 periods, C-1 to B-3.
pub(crate) const PT_PERIODS: [u16; 36] = [
    856, 808, 762, 720, 678, 640, 604, 570, 538, 508, 480, 453, //
    428, 404, 381, 360, 339, 320, 302, 285, 269, 254, 240, 226, //
    214, 202, 190, 180, 170, 160, 151, 143, 135, 127, 120, 113,
];

/// The seven-octave extension PC trackers use for MODs, C-(-1) to B-5.
pub(crate) const MOD_EXTENDED_PERIODS: [u16; 84] = [
    3424, 3232, 3048, 2880, 2712, 2560, 2416, 2280, 2152, 2032, 1920, 1812, //
    1712, 1616, 1524, 1440, 1356, 1280, 1208, 1140, 1076, 1016, 960, 907, //
    856, 808, 762, 720, 678, 640, 604, 570, 538, 508, 480, 453, //
    428, 404, 381, 360, 339, 320, 302, 285, 269, 254, 240, 226, //
    214, 202, 190, 180, 170, 160, 151, 143, 135, 127, 120, 113, //
    107, 101, 95, 90, 85, 80, 75, 71, 67, 63, 60, 56, //
    53, 50, 47, 45, 42, 40, 37, 35, 33, 31, 30, 28,
];

/// ST3's periods for one octave (`notespd`); each octave down doubles them.
const ST3_NOTESPD: [u16; 12] = [
    27392, 25856, 24384, 23040, 21696, 20480, 19328, 18240, 17216, 16256, 15360, 14512,
];

/// ST3's period for each of its 96 notes (C-0 to B-7).
pub(crate) const S3M_PERIODS: [u16; 96] = {
    let mut table = [0u16; 96];
    let mut i = 0;
    while i < 96 {
        table[i] = ST3_NOTESPD[i % 12] >> (i / 12);
        i += 1;
    }
    table
};

/// ST3's `setspd`: `hz = 14317056 / period`.
const S3M_RATE_NUMERATOR: f64 = 14_317_056.0;
/// ST3's rates over musical Hz.
const S3M_TO_SYNTH_SCALE: f64 = 16.0;

/// One format's pitch domain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PitchModel {
    /// ProTracker periods. `amiga_limits` keeps them inside its three
    /// octaves; `wraps_to_dc` reproduces its arpeggio reading past the end
    /// of the table (period 0, silence).
    Amiga {
        amiga_limits: bool,
        wraps_to_dc: bool,
    },
    /// Scream Tracker 3 periods: 64-32767, or 453-3424 with the file's
    /// Amiga-limits flag. The sample's c2spd tunes its playback rate, not
    /// the period.
    S3m { amiga_limits: bool },
    /// FastTracker 2's linear table: 64 units a semitone, C-4 at 4608.
    Linear,
    /// FastTracker 2's Amiga table: C-4 at period 1712, an octave per
    /// doubling, 113-27392.
    XmAmiga,
    /// The native synth song's pitch: a note is a MIDI number with no period
    /// of its own, so it plays at its equal-tempered frequency
    /// (`440 * 2^((m - 69) / 12)`) and slides, vibrato and arpeggio work in
    /// frequency ratios (a portamento unit is 1/16 semitone, a vibrato peak is
    /// `depth / 16` semitones). It is [`PitchModel::Linear`] in every
    /// formula, told apart only so a profile says what it means: a
    /// channel on this model never holds a period (`is_amiga()` is false, so
    /// a note-on takes the ratio branch of the effect processor), and the
    /// period formulas below are reached only by an E5x excursion, where
    /// they stay finite.
    #[cfg_attr(not(feature = "native"), allow(dead_code))]
    Continuous,
}

const XM_REFERENCE_RATE: f64 = 8363.0;
const XM_REFERENCE_PERIOD: f64 = 4608.0;
const XM_UNITS_PER_SEMITONE: f64 = 64.0;
const XM_UNITS_PER_OCTAVE: f64 = 768.0;
/// FT2's rates over musical Hz.
const LINEAR_TO_SYNTH_SCALE: f64 = 32.0;
const XM_AMIGA_REFERENCE_PERIOD: f64 = 1712.0;
const XM_AMIGA_REFERENCE_NOTE: f64 = 48.0;

impl PitchModel {
    /// Whether periods rise as pitch falls (all but XM's linear table).
    pub(crate) fn is_amiga(&self) -> bool {
        !matches!(self, PitchModel::Linear | PitchModel::Continuous)
    }

    fn table(&self) -> &'static [u16] {
        match *self {
            PitchModel::Amiga {
                amiga_limits: true, ..
            } => &PT_PERIODS,
            PitchModel::Amiga { .. } => &MOD_EXTENDED_PERIODS,
            PitchModel::S3m { .. } => &S3M_PERIODS,
            PitchModel::Linear | PitchModel::Continuous | PitchModel::XmAmiga => &[],
        }
    }

    pub(crate) fn clamp_period(&self, period: f64) -> f64 {
        if !period.is_finite() {
            return period;
        }
        let (min, max) = match *self {
            PitchModel::Amiga {
                amiga_limits: true, ..
            } => (113.0, 856.0),
            PitchModel::Amiga { .. } => (14.0, 3424.0),
            PitchModel::S3m { amiga_limits: true } => (453.0, 3424.0),
            PitchModel::S3m { .. } => (64.0, 32767.0),
            PitchModel::Linear | PitchModel::Continuous => (1.0, 31999.0),
            PitchModel::XmAmiga => (113.0, 27392.0),
        };
        period.clamp(min, max)
    }

    pub(crate) fn frequency_from_period(&self, period: f64) -> f64 {
        match self {
            PitchModel::Amiga { .. } => AMIGA_CLOCK / (2.0 * period * PAULA_TO_SYNTH_SCALE),
            PitchModel::S3m { .. } => S3M_RATE_NUMERATOR / period / S3M_TO_SYNTH_SCALE,
            PitchModel::Linear | PitchModel::Continuous => {
                XM_REFERENCE_RATE * ((XM_REFERENCE_PERIOD - period) / XM_UNITS_PER_OCTAVE).exp2()
                    / LINEAR_TO_SYNTH_SCALE
            }
            PitchModel::XmAmiga => {
                XM_REFERENCE_RATE * XM_AMIGA_REFERENCE_PERIOD / period / LINEAR_TO_SYNTH_SCALE
            }
        }
    }

    pub(crate) fn raw_period_from_frequency(&self, frequency: f64) -> f64 {
        match self {
            PitchModel::Amiga { .. } => AMIGA_CLOCK / (2.0 * frequency * PAULA_TO_SYNTH_SCALE),
            PitchModel::S3m { .. } => S3M_RATE_NUMERATOR / (frequency * S3M_TO_SYNTH_SCALE),
            PitchModel::Linear | PitchModel::Continuous => {
                XM_REFERENCE_PERIOD
                    - XM_UNITS_PER_OCTAVE
                        * (frequency * LINEAR_TO_SYNTH_SCALE / XM_REFERENCE_RATE).log2()
            }
            PitchModel::XmAmiga => {
                XM_REFERENCE_RATE * XM_AMIGA_REFERENCE_PERIOD / (frequency * LINEAR_TO_SYNTH_SCALE)
            }
        }
    }

    pub(crate) fn period_from_frequency(&self, frequency: f64) -> f64 {
        self.clamp_period(self.raw_period_from_frequency(frequency))
    }

    /// The period `semitones` table steps from the one nearest `base`.
    pub(crate) fn arpeggio_period(&self, base: f64, semitones: i32) -> f64 {
        match *self {
            PitchModel::Amiga { wraps_to_dc, .. } => {
                let table = self.table();
                let index = nearest_index(base, table) as i32 + semitones;
                if index < 0 || index >= table.len() as i32 {
                    if wraps_to_dc {
                        return 0.0;
                    }
                    return table[index.clamp(0, table.len() as i32 - 1) as usize] as f64;
                }
                table[index as usize] as f64
            }
            PitchModel::S3m { .. } => {
                let table = self.table();
                let index = nearest_index(base, table) as i32 + semitones;
                table[index.clamp(0, table.len() as i32 - 1) as usize] as f64
            }
            PitchModel::Linear | PitchModel::Continuous => {
                self.clamp_period(base - semitones as f64 * XM_UNITS_PER_SEMITONE)
            }
            PitchModel::XmAmiga => self.clamp_period(base * (-semitones as f64 / 12.0).exp2()),
        }
    }

    /// The table period nearest `period` (glissando).
    pub(crate) fn snap_period(&self, period: f64) -> f64 {
        match self {
            PitchModel::Linear | PitchModel::Continuous => self.clamp_period(
                crate::effects::js_round(period / XM_UNITS_PER_SEMITONE) * XM_UNITS_PER_SEMITONE,
            ),
            PitchModel::XmAmiga => {
                let note =
                    XM_AMIGA_REFERENCE_NOTE - 12.0 * (period / XM_AMIGA_REFERENCE_PERIOD).log2();
                let note = crate::effects::js_round(note);
                self.clamp_period(
                    XM_AMIGA_REFERENCE_PERIOD * ((XM_AMIGA_REFERENCE_NOTE - note) / 12.0).exp2(),
                )
            }
            _ => {
                let table = self.table();
                table[nearest_index(period, table)] as f64
            }
        }
    }

    /// Cents a vibrato of `depth` period units bends `frequency` by.
    pub(crate) fn vibrato_depth_cents(&self, frequency: f64, depth: f64) -> f64 {
        if depth <= 0.0 {
            return 0.0;
        }
        if matches!(self, PitchModel::Linear | PitchModel::Continuous) {
            return depth * (1200.0 / XM_UNITS_PER_OCTAVE);
        }
        let base = self.raw_period_from_frequency(frequency);
        if base <= 0.0 || !base.is_finite() {
            return 0.0;
        }
        1200.0 * ((base + depth) / base).log2()
    }
}

/// The index of the table period nearest `period`, ties to the lower pitch.
fn nearest_index(period: f64, table: &[u16]) -> usize {
    let last = table.len() - 1;
    if !period.is_finite() || period >= table[0] as f64 {
        return 0;
    }
    if period <= table[last] as f64 {
        return last;
    }
    let (mut lo, mut hi) = (0, last);
    while hi - lo > 1 {
        let mid = (lo + hi) >> 1;
        if table[mid] as f64 > period {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    if table[lo] as f64 - period <= period - table[hi] as f64 {
        lo
    } else {
        hi
    }
}

#[cfg(test)]
mod tests {
    //! `PitchModel::Continuous` is `PitchModel::Linear` with a channel that never
    //! holds a period: the same formulas, the same command stream, and the
    //! effect state's `current_period` stays `None` on every path a native
    //! song takes.

    use super::*;
    use crate::effects::{midi_to_frequency, Commands, EffectState};
    use crate::profile::{Effect, EffectType, ExtSub, Profile, MOD_EXTENDED};

    /// One row: what `tick0` is given, and how many ticks the row runs.
    #[derive(Clone, Copy)]
    struct Row {
        effect: Option<Effect>,
        note: Option<f64>,
        velocity: Option<u8>,
        ticks: u32,
    }

    /// Every command a script produces (as text, so a NaN compares), and the
    /// effect state's `current_period` after every call.
    fn run(profile: Profile, script: &[Row]) -> (Vec<String>, Vec<Option<f64>>) {
        let mut state = EffectState::new(profile);
        let mut out = Commands::default();
        let (mut stream, mut periods) = (Vec::new(), Vec::new());
        for row in script {
            state.tick0(
                row.effect.as_ref(),
                row.note,
                row.velocity,
                None,
                Some(row.ticks),
                None,
                false,
                false,
                &mut out,
            );
            stream.push(format!("{:?}", out.as_slice()));
            periods.push(state.current_period);
            for tick in 1..row.ticks {
                state.tick_n(row.effect.as_ref(), tick, row.ticks, &mut out);
                stream.push(format!("{:?}", out.as_slice()));
                periods.push(state.current_period);
            }
        }
        (stream, periods)
    }

    fn linear() -> Profile {
        let mut profile = Profile::native(false);
        profile.pitch = PitchModel::Linear;
        profile
    }

    /// Every effect the processor knows: each kind with no sub-command, and
    /// every `Exy` sub-command.
    fn effects(x: u8, y: u8) -> Vec<Effect> {
        use EffectType::*;
        let mut all: Vec<Effect> = [
            Arpeggio,
            PortaUp,
            PortaDown,
            TonePorta,
            Vibrato,
            TonePortaVol,
            VibratoVol,
            Tremolo,
            SetPan,
            SampleOffset,
            VolSlide,
            SetVolume,
            SetGlobalVol,
            GlobalVolSlide,
            KeyOff,
            PanSlide,
            RetrigVol,
            Tremor,
            FineVibrato,
            SetVibratoWave,
            SetTremoloWave,
            FinePortaUp,
            FinePortaDown,
            ExtraFinePorta,
            SetEnvelopePos,
            NoteCut,
            NoteDelay,
            PatDelay,
        ]
        .into_iter()
        .map(|kind| Effect {
            kind,
            x,
            y,
            sub: None,
        })
        .collect();
        for sub in MOD_EXTENDED.iter().flatten() {
            all.push(Effect {
                kind: sub.effect_type(),
                x,
                y,
                sub: Some(*sub),
            });
        }
        all
    }

    #[test]
    fn continuous_equals_linear_formula_for_formula() {
        let (c, l) = (PitchModel::Continuous, PitchModel::Linear);
        for period in [-5.0, 0.0, 1.0, 100.5, 4608.0, 31999.0, 40000.0, f64::NAN] {
            let same = |a: f64, b: f64| a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan());
            assert!(same(c.clamp_period(period), l.clamp_period(period)));
            assert!(same(
                c.frequency_from_period(period),
                l.frequency_from_period(period)
            ));
            assert!(same(c.snap_period(period), l.snap_period(period)));
            for semitones in [-12, -1, 0, 3, 12] {
                assert!(same(
                    c.arpeggio_period(period, semitones),
                    l.arpeggio_period(period, semitones)
                ));
            }
        }
        for hz in [1.0, 27.5, 440.0, 4186.0, 20000.0] {
            let same = |a: f64, b: f64| a.to_bits() == b.to_bits();
            assert!(same(
                c.raw_period_from_frequency(hz),
                l.raw_period_from_frequency(hz)
            ));
            assert!(same(
                c.period_from_frequency(hz),
                l.period_from_frequency(hz)
            ));
            assert!(same(
                c.vibrato_depth_cents(hz, 7.0),
                l.vibrato_depth_cents(hz, 7.0)
            ));
        }
        assert!(!c.is_amiga() && !l.is_amiga());
        assert!(c.table().is_empty());
    }

    /// The whole effect processor, on both models, over every effect with a
    /// spread of parameters and notes, new notes and notes-less rows: identical
    /// command streams, and the period stays `None` throughout.
    #[test]
    fn continuous_and_linear_give_identical_streams_and_never_hold_a_period() {
        let mut scripts = 0;
        for effect in effects(0x1, 0x2)
            .into_iter()
            .chain(effects(0x4, 0x0))
            .chain(effects(0x0, 0x8))
            .chain(effects(0xF, 0xF))
            .chain(effects(0x0, 0x0))
        {
            for base in [0.0, 24.0, 59.0, 60.0, 84.0, 127.0] {
                for follow in [None, Some(base + 7.0), Some(base)] {
                    let script = [
                        Row {
                            effect: None,
                            note: Some(base),
                            velocity: Some(255),
                            ticks: 6,
                        },
                        Row {
                            effect: Some(effect),
                            note: follow,
                            velocity: None,
                            ticks: 6,
                        },
                        Row {
                            effect: Some(effect),
                            note: None,
                            velocity: None,
                            ticks: 4,
                        },
                        Row {
                            effect: None,
                            note: follow.map(|n| n - 12.0),
                            velocity: Some(64),
                            ticks: 3,
                        },
                    ];
                    let (a, pa) = run(Profile::native(false), &script);
                    let (b, pb) = run(linear(), &script);
                    assert_eq!(a, b, "{:?} on {base} then {follow:?}", effect);
                    assert_eq!(pa, pb);
                    assert!(
                        pa.iter().all(Option::is_none),
                        "{:?} {base} {follow:?}: {pa:?}",
                        effect
                    );
                    scripts += 1;
                }
            }
        }
        assert!(scripts > 1500, "{scripts}");
    }

    /// A tone portamento row after E5x that states its note (as every one of a
    /// native song's does) leaves the channel in the ratio domain. E5x followed
    /// by a tone portamento WITHOUT a note is the one way a non-Amiga channel
    /// takes a period (the processor's own rule); both models do the same there,
    /// and a native song cannot make it happen: its tone portamento rows carry the
    /// target the pass gave them.
    #[test]
    fn a_finetune_then_a_tone_portamento_with_its_note_stays_in_the_ratio_domain() {
        let finetune = Effect {
            kind: EffectType::ExtEffect,
            x: 5,
            y: 3,
            sub: Some(ExtSub::SetFinetune),
        };
        let porta = Effect {
            kind: EffectType::TonePorta,
            x: 1,
            y: 0,
            sub: None,
        };
        let script = [
            Row {
                effect: None,
                note: Some(60.0),
                velocity: Some(255),
                ticks: 6,
            },
            Row {
                effect: Some(finetune),
                note: None,
                velocity: None,
                ticks: 6,
            },
            Row {
                effect: Some(porta),
                note: Some(72.0),
                velocity: None,
                ticks: 6,
            },
            Row {
                effect: Some(porta),
                note: Some(48.0),
                velocity: None,
                ticks: 6,
            },
        ];
        let (stream, periods) = run(Profile::native(false), &script);
        assert!(periods.iter().all(Option::is_none), "{periods:?}");
        assert_eq!((stream, periods), run(linear(), &script));

        let without_note = [
            script[0],
            script[1],
            Row {
                effect: Some(porta),
                note: None,
                velocity: None,
                ticks: 6,
            },
        ];
        let (a, pa) = run(Profile::native(false), &without_note);
        let (b, pb) = run(linear(), &without_note);
        assert!(
            pa.iter().any(Option::is_some),
            "the odd path takes a period"
        );
        assert_eq!(
            (&a, &pa),
            (&b, &pb),
            "the two models agree on the odd path too"
        );
    }

    /// The test above would pass for any model that agreed with itself, so: the
    /// continuous model plays a note at its own pitch, and the DAW's pre-fix
    /// pitch (`Profile::native(true)`) does not.
    #[test]
    fn continuous_plays_each_note_at_its_own_pitch_and_the_daw_pitch_clamps() {
        for midi in 0..=127 {
            let frequency = |profile| {
                let mut state = EffectState::new(profile);
                let mut out = Commands::default();
                state.tick0(
                    None,
                    Some(midi as f64),
                    Some(255),
                    None,
                    Some(1),
                    None,
                    false,
                    false,
                    &mut out,
                );
                state.current_frequency
            };
            let own = frequency(Profile::native(false));
            assert_eq!(
                own.to_bits(),
                midi_to_frequency(midi as f64).to_bits(),
                "{midi}"
            );
            let daw = frequency(Profile::native(true));
            if midi >= 59 {
                // the pre-fix DAW: the Amiga table's shortest period, whatever the note
                assert!((daw - 245.22).abs() < 0.01, "{midi}: {daw}");
            }
        }
        // an arpeggio off the end of the table: the DAW's 0 Hz, never ours
        let arp = Effect {
            kind: EffectType::Arpeggio,
            x: 4,
            y: 7,
            sub: None,
        };
        let script = [
            Row {
                effect: None,
                note: Some(100.0),
                velocity: Some(255),
                ticks: 6,
            },
            Row {
                effect: Some(arp),
                note: None,
                velocity: None,
                ticks: 6,
            },
        ];
        let (own, _) = run(Profile::native(false), &script);
        let (daw, _) = run(Profile::native(true), &script);
        assert!(!own.iter().any(|s| s.contains("frequency: 0.0")));
        assert!(daw.iter().any(|s| s.contains("frequency: 0.0")));
        assert_ne!(own, daw);
    }

    #[test]
    fn the_native_profile_always_follows_the_daws_semantics() {
        for daw_pitch in [false, true] {
            let p = Profile::native(daw_pitch);
            assert!(p.daw_quirks, "daw_quirks is the DAW's semantics, always");
            assert!(p.volume_slide_has_memory);
            assert!(!p.f00_stops_song);
            assert!(!p.fine_slide_has_memory);
            assert!(p.filter_toggle_command);
        }
        assert_eq!(Profile::native(false).pitch, PitchModel::Continuous);
        assert_eq!(
            Profile::native(true).pitch,
            PitchModel::Amiga {
                amiga_limits: true,
                wraps_to_dc: true
            }
        );
    }
}
