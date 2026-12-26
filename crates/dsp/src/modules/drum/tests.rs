use rustfft::{num_complex::Complex32, FftPlanner};

use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::modules::{self, ModuleNode};
use crate::seed::with_deterministic;

const BLOCK: usize = 128;
const RATE: f32 = 48_000.0;
const RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];

/// Two heads and nothing else, as even and as free as they get.
const BARE: &str = "slap=0 click=0 wires=0 drive=0 bend=0 variation=0 uneven=0 punch=0 ";
const SNARE: &str = "pitch=155 other_head=1.6 air=0.4 uneven=0.62 overtones=0.55 position=0.24
    decay=0.95 damping=0.5 punch=0.65 bend=2.4 bend_time=0.017 hardness=0.63 slap=0.4
    slap_color=1650 slap_decay=0.044 click=0.4 click_color=6500 click_decay=0.013 wires=0.2
    wires_color=4000 wires_decay=0.68 loose=0.38 drive=0.15 vel_tone=0.85 ";
const KICK: &str = "pitch=46 other_head=1.35 air=0.1 uneven=0.4 overtones=0.5 position=0.23
    decay=0.53 damping=0.12 punch=0.75 bend=21 bend_time=0.017 hardness=0.24 slap=0.1
    slap_color=1350 slap_decay=0.05 click=0.58 click_color=3100 click_decay=0.022 wires=0
    drive=0.3 ";

/// A drum with `settings` ("key=value ...") at gain 1.
#[derive(Clone)]
struct Take<'a> {
    settings: &'a str,
    seconds: f32,
    rate: f32,
    seed: u64,
    note: f32,
    /// When, how hard, and how long the gate is open, in seconds.
    hits: &'a [(f32, f32, f32)],
}

const TAKE: Take<'static> = Take {
    settings: "",
    seconds: 1.0,
    rate: RATE,
    seed: 1,
    note: 220.0,
    hits: &[(0.0, 1.0, 0.1)],
};

impl Take<'_> {
    /// Left and right, and whether the node had said all it had to.
    fn play(&self) -> (Vec<f32>, Vec<f32>, bool) {
        let mut node = with_deterministic(self.seed, || {
            modules::build("drum", self.rate, BLOCK).unwrap()
        });
        let module = node.as_module().unwrap();
        set(module, "gain", 1.0);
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
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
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
            outputs.insert(PortId::AudioOutput0, &mut left[block.clone()]);
            outputs.insert(PortId::AudioOutput1, &mut right[block]);
            node.process(&inputs, &mut outputs, BLOCK);
        }
        (left, right, !node.keeps_sounding())
    }

    fn left(&self) -> Vec<f32> {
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

/// The power by frequency of a Hann-windowed piece, and a bin's width in Hz.
struct Spectrum(Vec<f32>, f32);

impl Spectrum {
    fn of(x: &[f32], rate: f32) -> Spectrum {
        let n = 4 * x.len().next_power_of_two();
        let turn = std::f32::consts::TAU / x.len() as f32;
        let mut bins = vec![Complex32::default(); n];
        for (i, (bin, x)) in bins.iter_mut().zip(x).enumerate() {
            bin.re = x * (0.5 - 0.5 * (turn * i as f32).cos());
        }
        FftPlanner::new().plan_fft_forward(n).process(&mut bins);
        let power = bins[..n / 2].iter().map(|b| b.norm_sqr()).collect();
        Spectrum(power, rate / n as f32)
    }

    fn bins(&self, low: f32, high: f32) -> std::ops::Range<usize> {
        (low / self.1) as usize..((high / self.1) as usize + 1).min(self.0.len())
    }

    fn band(&self, low: f32, high: f32) -> f32 {
        self.0[self.bins(low, high)].iter().sum()
    }

    /// Where it is loudest.
    fn peak(&self, low: f32, high: f32) -> f32 {
        let bins = self.bins(low, high);
        let best = bins
            .max_by(|a, b| self.0[*a].total_cmp(&self.0[*b]))
            .unwrap();
        let [a, b, c] = [best - 1, best, best + 1].map(|i| self.0[i].max(1e-30).ln());
        (best as f32 + 0.5 * (a - c) / (a - 2.0 * b + c)) * self.1
    }
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-12).log10()
}

fn cents(a: f32, b: f32) -> f32 {
    1200.0 * (a / b).log2()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |most, x| most.max(x.abs()))
}

fn cut(x: &[f32], from: f32, to: f32) -> &[f32] {
    &x[(from * RATE) as usize..(to * RATE) as usize]
}

/// How bright: the part above 2 kHz of what is above 20 Hz, in dB.
fn bright(x: &[f32]) -> f32 {
    let spectrum = Spectrum::of(x, RATE);
    10.0 * (spectrum.band(2_000.0, 20_000.0) / spectrum.band(20.0, 20_000.0)).log10()
}

#[test]
fn the_lowest_mode_has_the_pitch_it_is_set_to() {
    for rate in RATES {
        for (hz, note, track) in [(50.0, 220.0, 0.0), (180.0, 220.0, 0.0), (220.0, 110.0, 1.0)] {
            for body in [0, 1] {
                let settings = format!(
                    "{BARE} body={body} pitch={hz} keytrack={track} decay=4 air=0.5 position=0.6"
                );
                let x = Take {
                    settings: &settings,
                    seconds: 1.5,
                    rate,
                    note,
                    ..TAKE
                }
                .left();
                let want = if track > 0.0 { hz * note / 220.0 } else { hz };
                let spectrum = Spectrum::of(&x[(0.3 * rate) as usize..], rate);
                let off = cents(spectrum.peak(0.9 * want, 1.1 * want), want);
                assert!(
                    off.abs() < 3.0,
                    "{rate} {want} Hz, body {body}: {off} cents"
                );
            }
        }
    }
}

/// Two like heads: the air does nothing where they go the same way, and stiffens where
/// they breathe.
#[test]
fn the_air_makes_two_tones_of_the_lowest() {
    for air in [0.4f32, 0.8] {
        let settings = format!("{BARE} other_head=1 position=0 pitch=100 decay=4 air={air}");
        let x = Take {
            settings: &settings,
            seconds: 1.5,
            ..TAKE
        }
        .left();
        let want = 100.0 * (1.0 + 2.0 * 1.6 * air * air).sqrt();
        let got = Spectrum::of(cut(&x, 0.1, 1.2), RATE).peak(0.93 * want, 1.07 * want);
        assert!(cents(got, want).abs() < 6.0, "{air}: {got} for {want}");
    }
}

#[test]
fn a_kettle_has_a_note() {
    let settings = format!("{BARE} body=1 pitch=110 decay=3 position=0.75");
    let x = Take {
        settings: &settings,
        seconds: 1.5,
        ..TAKE
    }
    .left();
    let spectrum = Spectrum::of(cut(&x, 0.2, 1.2), RATE);
    let mut note = 0.0;
    for ratio in [1.0f32, 1.504, 1.983] {
        let hz = 110.0 * ratio;
        let off = cents(spectrum.peak(0.94 * hz, 1.06 * hz), hz);
        assert!(off.abs() < 10.0, "{ratio}: {off} cents");
        note += spectrum.band(hz - 4.0, hz + 4.0);
    }
    assert!(note > 0.85 * spectrum.band(20.0, 2_000.0));
}

/// The fifth over the note must neither be louder nor outlast it: it would be heard as the
/// melody, and the drum as out of tune.
#[test]
fn a_kettle_keeps_its_note_to_the_end() {
    let settings = format!("{BARE} body=1 pitch=104 decay=1.6 position=0.76 damping=0.3");
    let x = Take {
        settings: &settings,
        seconds: 2.0,
        ..TAKE
    }
    .left();
    for (from, to) in [(0.05, 0.35), (0.6, 0.9), (1.0, 1.3), (1.5, 1.8)] {
        let spectrum = Spectrum::of(cut(&x, from, to), RATE);
        let level = |ratio: f32| {
            let hz = 104.0 * ratio;
            db(spectrum.band(hz - 5.0, hz + 5.0).sqrt())
        };
        let (note, fifth, octave) = (level(1.0), level(1.504), level(1.983));
        assert!(note - fifth > 2.0, "at {from} s: {note}, its fifth {fifth}");
        assert!(
            note - octave > 8.0,
            "at {from} s: {note}, its octave {octave}"
        );
    }
}

#[test]
fn it_rings_as_long_as_it_says() {
    for decay in [0.3f32, 1.0, 3.0] {
        let settings = format!("{BARE} pitch=100 position=0 overtones=0 air=0 decay={decay}");
        let x = Take {
            settings: &settings,
            seconds: decay,
            ..TAKE
        }
        .left();
        let level = |at: f32| db(rms(cut(&x, at * decay, (at + 0.2) * decay)));
        let fell = level(0.2) - level(0.7);
        assert!(
            (fell - 30.0).abs() < 2.0,
            "{decay} s: {fell} dB in half of it"
        );
    }
}

#[test]
fn a_hard_blow_starts_sharp() {
    let settings = format!("{BARE} pitch=60 bend=12 bend_time=0.05 decay=2 overtones=0");
    let x = Take {
        settings: &settings,
        ..TAKE
    }
    .left();
    // The time a swing takes, from where it crosses 0 upwards.
    let crossings: Vec<usize> = (1..x.len())
        .filter(|i| x[i - 1] <= 0.0 && x[*i] > 0.0)
        .collect();
    let swing = |i: usize| RATE / (crossings[i + 1] - crossings[i]) as f32;
    assert!(swing(1) > 80.0, "{}", swing(1));
    let late = swing(crossings.len() - 4);
    assert!((late - 60.0).abs() < 1.0, "{late}");
}

/// Whatever the drum, a blow is about as loud over its first 100 ms, and no peak goes far
/// over 1: where many modes start at once it is the softer for it.
#[test]
fn a_drum_is_as_loud_as_another() {
    for pitch in [45.0, 90.0, 180.0, 400.0] {
        for more in [
            "",
            "body=1 position=0.7",
            "decay=3",
            "hardness=0.1",
            "hardness=1 overtones=1",
            "punch=1",
            "other_head=0.7 air=1",
        ] {
            let settings = format!("{BARE} pitch={pitch} {more}");
            let x = Take {
                settings: &settings,
                seconds: 0.2,
                ..TAKE
            }
            .left();
            let level = db(rms(cut(&x, 0.0, 0.1)) / LOUD);
            let most = peak(&x);
            let fits = most < 1.5 && level < 3.5 && level > -10.0;
            assert!(fits, "{pitch} {more}: {level} dB, {most}");
        }
    }
}

#[test]
fn force_makes_it_louder_and_brighter() {
    for settings in [SNARE, KICK] {
        let hit = |force: f32| {
            let mut x = Vec::new();
            for seed in 1..=8 {
                let hits = [(0.0, force, 0.1)];
                x.extend(
                    Take {
                        settings,
                        seconds: 0.4,
                        seed,
                        hits: &hits,
                        ..TAKE
                    }
                    .left(),
                );
            }
            (db(rms(&x)), bright(&x))
        };
        let takes = [0.15, 0.4, 0.7, 1.0].map(hit);
        for (soft, hard) in takes.iter().zip(&takes[1..]) {
            assert!(hard.0 > soft.0 + 3.0, "{takes:?}");
            assert!(hard.1 > soft.1 + 0.3, "{takes:?}");
        }
    }
}

#[test]
fn no_two_strokes_are_the_same_but_all_are_the_same_drum() {
    for settings in [SNARE, KICK] {
        let hits: Vec<_> = (0..8).map(|i| (i as f32, 0.7, 0.1)).collect();
        let x = Take {
            settings,
            seconds: 8.0,
            hits: &hits,
            ..TAKE
        }
        .left();
        let strokes: Vec<&[f32]> = (0..8).map(|i| cut(&x, i as f32, i as f32 + 0.3)).collect();
        for (i, a) in strokes.iter().enumerate() {
            for b in &strokes[..i] {
                let apart: Vec<f32> = a.iter().zip(*b).map(|(a, b)| a - b).collect();
                assert!(rms(&apart) > 0.1 * rms(a));
                let louder = db(rms(a) / rms(b));
                assert!(louder.abs() < 2.5, "{louder} dB");
                assert!((bright(a) - bright(b)).abs() < 5.0);
            }
        }
    }
}

/// They are thrown off by the head, come back, and go on when its tone is over.
#[test]
fn the_wires_come_after_the_head_and_outlast_it() {
    let high = |settings: &str| {
        let mut power = vec![0.0f32; 20];
        for seed in 1..=8 {
            let x = Take {
                settings,
                seconds: 0.4,
                seed,
                ..TAKE
            }
            .left();
            for (i, power) in power.iter_mut().enumerate() {
                let at = 0.01 * i as f32;
                *power += Spectrum::of(cut(&x, at, at + 0.01), RATE).band(3_000.0, 12_000.0);
            }
        }
        power
    };
    let bare = "slap=0 click=0 drive=0 pitch=180 decay=0.3 loose=0.7 wires_decay=1 ";
    let with = high(&format!("{bare} wires=0.5"));
    let most = (0..20)
        .max_by(|a, b| with[*a].total_cmp(&with[*b]))
        .unwrap();
    assert!((1..6).contains(&most), "loudest at {most}0 ms");
    let without = high(&format!("{bare} wires=0"));
    assert!(with[15] > 100.0 * without[15]);
    assert!(with[15] > 0.01 * with[most]);
}

/// The steps from one sample to the next are no larger than those of a blow at rest.
#[test]
fn a_blow_on_a_ringing_drum_does_not_click() {
    let settings = format!("{BARE} pitch=90 decay=3 hardness=0.1 overtones=0.3");
    let most = |hits: &[(f32, f32, f32)]| {
        let x = Take {
            settings: &settings,
            hits,
            ..TAKE
        }
        .left();
        let second = x.windows(3).map(|x| (x[2] - 2.0 * x[1] + x[0]).abs());
        second.fold(0.0, f32::max)
    };
    let one = most(&[(0.0, 1.0, 0.1)]);
    let hits: Vec<_> = (0..12)
        .map(|i| (0.07 * i as f32 + 0.0013, 1.0, 0.05))
        .collect();
    let roll = most(&hits);
    assert!(roll < 2.2 * one, "{roll} against {one}");
}

#[test]
fn a_hand_on_it_stops_it() {
    let level = |play: usize| {
        let settings = format!("{BARE} body=1 decay=5 damp_time=0.2 play={play}");
        let x = Take {
            settings: &settings,
            hits: &[(0.0, 1.0, 0.3)],
            ..TAKE
        }
        .left();
        db(rms(cut(&x, 0.6, 0.7)))
    };
    assert!(level(0) > -40.0);
    assert!(level(1) < level(0) - 40.0);
}

#[test]
fn it_ends_and_says_so() {
    for settings in [SNARE, KICK] {
        let (left, right, over) = Take {
            settings,
            seconds: 3.0,
            ..TAKE
        }
        .play();
        assert!(over);
        for side in [&left, &right] {
            assert!(peak(side) > 0.2);
            assert!(peak(cut(side, 2.5, 3.0)) == 0.0);
        }
    }
}
