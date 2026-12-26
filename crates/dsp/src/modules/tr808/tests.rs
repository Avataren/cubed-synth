use super::net::{step_at, uf, Net, Part};
use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::modules::{self, ModuleNode};
use crate::seed::with_deterministic;

const BLOCK: usize = 128;
const RATE: f32 = 48_000.0;

/// One of the sixteen with `settings` ("key=value ...") at gain 1.
#[derive(Clone)]
struct Take<'a> {
    instrument: usize,
    settings: &'a str,
    seconds: f32,
    rate: f32,
    note: f32,
    /// When, how hard, and how long the gate is open, in seconds.
    hits: &'a [(f32, f32, f32)],
}

const TAKE: Take<'static> = Take {
    instrument: 0,
    settings: "",
    seconds: 1.0,
    rate: RATE,
    note: 220.0,
    hits: &[(0.0, 0.5, 0.1)],
};

impl Take<'_> {
    /// The sound, and whether the node rests at the end of it.
    fn play(&self) -> (Vec<f32>, bool) {
        let mut node = with_deterministic(1, || modules::build("tr808", self.rate, BLOCK).unwrap());
        let module = node.as_module().unwrap();
        set(module, "gain", 1.0);
        set(module, "instrument", self.instrument as f32);
        for word in self.settings.split_whitespace() {
            let (key, value) = word.split_once('=').unwrap();
            set(module, key, value.parse().unwrap());
        }
        let frame = |seconds: f32| (seconds * self.rate) as usize;
        let frames = frame(self.seconds).next_multiple_of(BLOCK);
        let (mut gate, mut velocity) = (vec![0.0f32; frames], vec![1.0f32; frames]);
        for (at, force, length) in self.hits {
            let (on, off) = (frame(*at), frame(at + length).min(frames));
            velocity[on..].fill(*force);
            gate[on.saturating_sub(1)] = 0.0;
            gate[on..off].fill(1.0);
        }
        let note = vec![self.note; BLOCK];
        let mut out = vec![0.0; frames];
        for at in (0..frames).step_by(BLOCK) {
            let block = at..at + BLOCK;
            let gate = [source(&gate[block.clone()])];
            let velocity = [source(&velocity[block.clone()])];
            let note = [source(&note)];
            let mut inputs = Inputs::new();
            inputs.insert(PortId::CombinedGate, &gate);
            inputs.insert(PortId::GlobalVelocity, &velocity);
            inputs.insert(PortId::GlobalFrequency, &note);
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut out[block]);
            node.process(&inputs, &mut outputs, BLOCK);
        }
        // (A node that rests writes zeros, and nothing that rings is one for a whole block.)
        let over = out[frames - BLOCK..].iter().all(|x| *x == 0.0);
        (out, over)
    }

    fn sound(&self) -> Vec<f32> {
        self.play().0
    }
}

fn source(buffer: &[f32]) -> ModulationSource<'_> {
    ModulationSource {
        buffer,
        amount: 1.0,
        mod_type: ModulationType::Additive,
        transformation: ModulationTransformation::None,
    }
}

fn set(module: &mut dyn ModuleNode, key: &str, value: f32) {
    let index = module.spec().param_index(key);
    module.set_param(index.unwrap_or_else(|| panic!("no {key}")), value);
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|x| x * x).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |most, x| most.max(x.abs()))
}

/// The seconds between `from` and `to` of it.
fn cut(x: &[f32], from: f32, to: f32) -> &[f32] {
    &x[(from * RATE) as usize..((to * RATE) as usize).min(x.len())]
}

/// Its pitch over that time, by where it crosses zero upwards.
fn hz(x: &[f32], from: f32, to: f32) -> f32 {
    let x = cut(x, from, to);
    let up: Vec<f32> = (1..x.len())
        .filter(|i| x[i - 1] < 0.0 && x[*i] >= 0.0)
        .map(|i| i as f32 - x[i] / (x[i] - x[i - 1]))
        .collect();
    (up.len() - 1) as f32 * RATE / (up[up.len() - 1] - up[0])
}

/// The time until it stays 20 dB under its loudest 5 ms.
fn t20(x: &[f32]) -> f32 {
    let step = (0.005 * RATE) as usize;
    let levels: Vec<f32> = x.chunks(step).map(rms).collect();
    let most = levels.iter().copied().fold(0.0, f32::max);
    let last = levels.iter().rposition(|l| *l > 0.1 * most).unwrap();
    (last + 1) as f32 * 0.005
}

/// How much of it changes fast: the level of its differences over its own.
fn bright(x: &[f32]) -> f32 {
    let steps: Vec<f32> = x.windows(2).map(|w| w[1] - w[0]).collect();
    rms(&steps) / rms(x)
}

/// The times and pitches of the service notes' table (page 14), each voice with its knobs in the
/// middle: hertz (0 for a noise), and seconds to a tenth. Two are not the table's: the bass drum's
/// 56 Hz are no machine's, its parts say 49.4 and so do the recordings of one; and the cowbell
/// of the recordings takes 84 ms, not 50.
const TABLE: [(f32, f32); 16] = [
    (49.5, 0.3),
    (0.0, 0.06),
    (90.0, 0.2),
    (135.0, 0.13),
    (185.0, 0.1),
    (185.0, 0.18),
    (280.0, 0.1),
    (400.0, 0.08),
    (0.0, 0.01),
    (2_500.0, 0.025),
    (0.0, 0.1),
    (0.0, 0.03),
    (0.0, 0.084),
    (0.0, 0.8),
    (0.0, 0.45),
    (0.0, 0.05),
];

#[test]
fn each_is_as_long_and_as_high_as_rolands_table_says() {
    for (instrument, (pitch, seconds)) in TABLE.into_iter().enumerate() {
        let name = INSTRUMENTS[instrument];
        let x = Take {
            instrument,
            seconds: 2.0,
            ..TAKE
        }
        .sound();
        let long = t20(&x);
        assert!(
            (0.6 * seconds - 0.005..1.75 * seconds + 0.005).contains(&long),
            "{name}: {long} s to a tenth, not {seconds}"
        );
        if pitch > 0.0 {
            let end = (1.5 * seconds).max(0.02);
            let heard = hz(&x, 0.5 * seconds, end);
            assert!(
                (heard / pitch).log2().abs() < 0.09,
                "{name}: {heard} Hz, not {pitch}"
            );
        }
    }
}

#[test]
fn each_is_heard_ends_and_is_the_same_at_every_rate() {
    for (instrument, name) in INSTRUMENTS.into_iter().enumerate() {
        let mut first = 0.0;
        for rate in [48_000.0, 44_100.0, 96_000.0] {
            let take = Take {
                instrument,
                rate,
                seconds: 6.0,
                hits: &[(0.0, 1.0, 0.1), (0.11, 0.1, 0.1), (1.0, 0.8, 0.1)],
                ..TAKE
            };
            let (x, over) = take.play();
            assert!(over, "{name} does not end at {rate}");
            assert!(x.iter().all(|x| x.is_finite()));
            let top = peak(&x);
            assert!((0.1..3.5).contains(&top), "{name}: {top} at {rate}");
            let level = rms(&x[..(0.1 * rate) as usize]);
            if first == 0.0 {
                first = level;
            }
            let off = 20.0 * (level / first).log10();
            assert!(off.abs() < 1.5, "{name}: {off} dB off at {rate}");
        }
    }
}

#[test]
fn an_accent_is_louder_and_a_tom_starts_higher_with_it() {
    for instrument in 0..INSTRUMENTS.len() {
        let at = |force: f32| {
            let hits = [(0.0, force, 0.1)];
            Take {
                instrument,
                settings: "snappy=0.3",
                hits: &hits,
                ..TAKE
            }
            .sound()
        };
        let [soft, middle, hard] = [0.1, 0.4, 1.0].map(|force| rms(&at(force)[..4_800]));
        assert!(soft < 0.6 * middle, "{instrument}: {soft} {middle}");
        assert!(middle < 0.95 * hard, "{instrument}: {middle} {hard}");
        // Measured on a machine's three toms: 6 % without an accent, 24 % with the most.
        if (2..=4).contains(&instrument) {
            let fall = |x: &[f32]| hz(x, 0.0, 0.025) / hz(x, 0.04, 0.09);
            let (little, much) = (fall(&at(0.3)), fall(&at(1.0)));
            assert!((1.0..1.08).contains(&little), "{instrument}: {little}");
            assert!((1.1..1.3).contains(&much), "{instrument}: {much}");
        }
    }
}

#[test]
fn the_machines_knobs_turn() {
    let with = |instrument: usize, settings: &str| {
        Take {
            instrument,
            settings,
            seconds: 3.0,
            ..TAKE
        }
        .sound()
    };
    for (instrument, name) in INSTRUMENTS.into_iter().enumerate() {
        let (dark, light) = (with(instrument, "tone=0"), with(instrument, "tone=1"));
        // (A sine has no colour.)
        if instrument != 9 {
            assert!(bright(&light) > 1.02 * bright(&dark), "{name}: tone");
        }
        let (short, long) = (with(instrument, "decay=0.1"), with(instrument, "decay=0.9"));
        assert!(t20(&long) > 1.3 * t20(&short), "{name}: decay");
    }
    let (clean, rattling) = (with(1, "snappy=0"), with(1, "snappy=1"));
    assert!(bright(&rattling) > 3.0 * bright(&clean));
    // Half an octave up is half an octave up: the drums' feet, the metal's oscillators.
    for instrument in [0, 2, 5, 9] {
        let [at, up] = ["", "tune=6"].map(|set| {
            let x = with(instrument, &format!("bend=0 {set}"));
            hz(&x, 0.01, 0.06)
        });
        let octaves = (up / at).log2();
        assert!((octaves - 0.5).abs() < 0.01, "{instrument}: {octaves}");
    }
}

/// What an editor hides for an instrument does nothing there, and what it shows does something.
#[test]
fn a_knob_turns_what_it_is_said_to_turn() {
    let toms = 2..=7;
    for (instrument, name) in INSTRUMENTS.into_iter().enumerate() {
        let tom = toms.contains(&instrument);
        let works = [
            ("tune", "-3", "3", true),
            ("tone", "0", "1", true),
            ("decay", "0.2", "0.8", true),
            (
                "snappy",
                "0.2",
                "0.9",
                instrument == 1 || instrument == 10 || (2..=4).contains(&instrument),
            ),
            ("bend", "0", "2", instrument == 0 || instrument == 10 || tom),
            ("values", "0", "1", instrument == 1 || instrument == 10),
            ("machine", "0", "3", true),
            ("drive", "0", "0.5", true),
        ];
        for (key, low, high, does) in works {
            let [a, b] = [low, high].map(|value| {
                let settings = format!("{key}={value}");
                Take {
                    instrument,
                    settings: &settings,
                    seconds: 0.2,
                    ..TAKE
                }
                .sound()
            });
            assert_eq!(a != b, does, "{name}: {key}");
        }
    }
}

/// On every key from the C an octave below a bass guitar's E it is in tune, as loud as on the
/// next one, and its pitch falls alike, from the first tenth of a second on.
#[test]
fn it_plays_a_bass_line() {
    let of = |key: i32, settings: &str| {
        let note = 440.0 * ((key - 69) as f32 / 12.0).exp2();
        let settings = format!("keytrack=1 detune_oct=2 detune_semi=2 detune_cents=-20 {settings}");
        let x = Take {
            settings: &settings,
            note,
            seconds: 1.5,
            hits: &[(0.0, 0.8, 0.1)],
            ..TAKE
        }
        .sound();
        let cents = |from, to| 1_200.0 * (hz(&x, from, to) / note).log2();
        let level = 20.0 * rms(cut(&x, 0.05, 0.5)).log10();
        (cents(0.1, 0.35), cents(0.6, 1.4), level)
    };
    for settings in ["decay=1", "decay=0.8 bend=0.5", "decay=1 bend=0 tone=0.8"] {
        let first = of(24, settings);
        let mut last = first;
        for key in 25..=72 {
            let now = of(key, settings);
            assert!(now.1.abs() < 12.0, "{key} is {} cents off", now.1);
            let apart = (now.0 - first.0).abs();
            assert!(apart < 25.0, "{key}, {settings}: starts {apart} cents off");
            let step = (now.2 - last.2).abs();
            assert!(step < 0.6, "{key}, {settings}: {step} dB from the last");
            last = now;
        }
        let far = (last.2 - first.2).abs();
        assert!(far < 3.5, "{settings}: {far} dB from end to end");
    }
}

/// What the machine has no knob for changes the colour or the length, and not how loud a
/// stroke is.
#[test]
fn a_knob_that_was_added_is_no_volume_knob() {
    for (instrument, name) in INSTRUMENTS.into_iter().enumerate() {
        let of = |settings: &str| {
            let x = Take {
                instrument,
                settings,
                hits: &[(0.0, 0.8, 0.1)],
                ..TAKE
            }
            .sound();
            // (The power of the first 30 ms, the peak of a noise being a matter of chance.)
            20.0 * rms(cut(&x, 0.0, 0.03)).log10()
        };
        let middle = of("");
        for (settings, added) in [
            ("tone=0", !Circuit::has_tone(instrument)),
            ("tone=1", !Circuit::has_tone(instrument)),
            ("decay=0.1", !Circuit::has_decay(instrument)),
            ("decay=0.9", !Circuit::has_decay(instrument)),
        ] {
            let off = of(settings) - middle;
            assert!(!added || off.abs() < 6.0, "{name}, {settings}: {off} dB");
        }
    }
}

/// An envelope that is filled again has what it had left, and a softer stroke does not take that
/// away.
#[test]
fn a_soft_stroke_does_not_silence_a_loud_one() {
    for (instrument, name) in INSTRUMENTS.into_iter().enumerate() {
        let of = |hits: &[(f32, f32, f32)]| {
            let x = Take {
                instrument,
                hits,
                settings: "decay=0.8",
                ..TAKE
            }
            .sound();
            20.0 * rms(cut(&x, 0.05, 0.12)).log10()
        };
        let alone = of(&[(0.0, 1.0, 0.03)]);
        let after = of(&[(0.0, 1.0, 0.03), (0.04, 0.2, 0.1)]);
        assert!(after - alone > -3.0, "{name}: {alone} dB and then {after}");
    }
}

/// The circuit's own answer to an unchanged pulse is 12 dB an octave.
#[test]
fn a_tuned_drum_is_as_loud_and_its_pitch_falls_as_far() {
    for instrument in [0, 1, 2, 4, 6, 9] {
        let of = |tune: f32| {
            let settings = format!("tune={tune} decay=0.6");
            let x = Take {
                instrument,
                settings: &settings,
                ..TAKE
            }
            .sound();
            // The second cycle beside the ninth.
            let up: Vec<f32> = (1..x.len())
                .filter(|i| x[i - 1] < 0.0 && x[*i] >= 0.0)
                .map(|i| i as f32 - x[i] / (x[i] - x[i - 1]))
                .collect();
            (peak(&x), (up[9] - up[8]) / (up[2] - up[1]))
        };
        let (loud, fall) = of(0.0);
        for tune in [-9.0, 7.0, 12.0] {
            let (at, falls) = of(tune);
            let db = 20.0 * (at / loud).log10();
            let name = INSTRUMENTS[instrument];
            assert!(db.abs() < 3.5, "{name} at {tune}: {db} dB");
            if (2..8).contains(&instrument) {
                assert!(
                    (falls / fall - 1.0).abs() < 0.05,
                    "{name} at {tune}: {falls}, {fall}"
                );
            }
        }
    }
}

#[test]
fn a_hand_on_it_stops_it_if_it_is_told_to() {
    let open = |settings: &str| {
        let x = Take {
            instrument: 14,
            settings,
            hits: &[(0.0, 0.8, 0.05)],
            ..TAKE
        }
        .sound();
        rms(cut(&x, 0.12, 0.2))
    };
    assert!(open("play=1 damp_time=0.03") < 1e-4);
    assert!(open("") > 0.01);
}

/// A voice that has died away costs nothing: it says so soon after the last that is heard of it.
#[test]
fn each_is_over_when_nothing_is_left_of_it() {
    // Seconds; at the machine's middle settings and the hardest stroke.
    let over = [
        (0, 1.6),
        (1, 0.8),
        (2, 0.9),
        (5, 0.6),
        (8, 0.1),
        (9, 0.2),
        (11, 0.1),
        (12, 0.7),
        (13, 4.6),
        (14, 0.7),
        (15, 0.3),
    ];
    for (instrument, seconds) in over {
        let take = Take {
            instrument,
            seconds,
            hits: &[(0.0, 1.0, 0.05)],
            ..TAKE
        };
        let name = INSTRUMENTS[instrument];
        assert!(take.play().1, "{name} is not over after {seconds} s");
    }
}

/// What the transistors and the diodes are solved by, from no current to a hundred volts.
#[test]
fn a_junction_and_a_resistor_are_solved() {
    for i in 0..4_000 {
        let x = i as f32 * 0.25 - 20.0;
        let [y] = parts::omega([x]);
        let off = y / (f64::from(x) - f64::from(y).ln()) as f32;
        // (Far below, y is only the difference of two numbers near x.)
        let off = if x < 1.0 { y / (x - y).exp() } else { off };
        assert!((off - 1.0).abs() < 1e-4, "{x}: {y}");
    }
}

#[test]
fn two_machines_differ_and_one_is_itself() {
    let pitch = |machine: u32| {
        let settings = format!("machine={machine}");
        let x = Take {
            instrument: 5,
            settings: &settings,
            ..TAKE
        }
        .sound();
        hz(&x, 0.05, 0.2)
    };
    let of: Vec<f32> = (1..12).map(pitch).collect();
    assert!(of.iter().all(|hz| (170.0..225.0).contains(hz)), "{of:?}");
    let spread = of
        .iter()
        .fold(0.0f32, |most, hz| most.max((hz / of[0] - 1.0).abs()));
    assert!(spread > 0.02, "{of:?}");
    assert_eq!(pitch(3), pitch(3));
}

#[test]
fn a_net_is_the_circuit_it_was_wired_as() {
    use Part::{Amp, C, R};
    // A kilohm and a microfarad: a millisecond.
    let mut rc: Net<1, 1, 1, 1> = Net::default();
    let parts = [R(1, 2, 1e3), C(2, 0, uf(1.0))];
    assert!(rc.wire(&parts, 1e-5, [(2, 0)], [(2, 0)]));
    let mut volts = 0.0;
    for _ in 0..100 {
        volts = rc.step(&[1.0], &[0.0])[0];
    }
    assert!((volts - 0.632).abs() < 0.004, "{volts}");
    // A milliampere taken out of it is a volt less in the end.
    for _ in 0..2_000 {
        volts = rc.step(&[1.0], &[1e-3])[0];
    }
    assert!(volts.abs() < 1e-3, "{volts}");
    // A bridged T rings at the frequency that is written beside it, also near the top.
    let mut tee: Net<2, 1, 1, 1> = Net::default();
    let (foot, bridge, c) = (1_000.0f64, 820e3, uf(0.0022));
    let f = 1.0 / (std::f64::consts::TAU * c * (foot * bridge).sqrt());
    let parts = [
        C(2, 3, c),
        C(3, 4, c),
        R(2, 4, bridge),
        R(3, 0, foot),
        Amp(4, 1, 2),
    ];
    assert!(tee.wire(&parts, step_at(f, 48e3), [(3, 0)], [(4, 0)]));
    let mut x = vec![0.0; 2_000];
    for (i, x) in x.iter_mut().enumerate() {
        *x = tee.step(&[if i == 0 { 1.0 } else { 0.0 }], &[0.0])[0];
    }
    let heard = f64::from(hz(&x, 0.001, 0.01));
    assert!((heard / f - 1.0).abs() < 2e-3, "{heard} {f}");
    // Parts that are no circuit are refused.
    assert!(!rc.wire(&[R(1, 2, 1e3)], 1e-5, [(2, 0)], [(2, 0)]));
}
