use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use std::f64::consts::TAU;

const RATE: f32 = 48_000.0;
const C4: f32 = 261.625_55;

/// A node by its settings' names, and the key that is played on it.
struct Player {
    node: DcoVoice,
    rate: f32,
    block: usize,
    hz: f32,
    gate: f32,
}

impl Player {
    fn new(rate: f32, block: usize, settings: &[(&str, f32)]) -> Player {
        Player::seeded(1, rate, block, settings)
    }

    fn seeded(seed: u64, rate: f32, block: usize, settings: &[(&str, f32)]) -> Player {
        let mut node = DcoVoice::new(&Context {
            sample_rate: rate,
            block_size: block,
            seed,
        });
        for (i, p) in DcoVoice::SPEC.params.iter().enumerate().skip(1) {
            node.set_param(i, p.default as f32);
        }
        let mut player = Player {
            node,
            rate,
            block,
            hz: C4,
            gate: 1.0,
        };
        // A pulse of 1 comes out as one, whatever the bank thinks of loudness.
        for (key, value) in [("gain", 1.0), ("filter_key", 0.0), ("cutoff", 127.0)] {
            player.set(key, value);
        }
        for (key, value) in settings {
            player.set(key, *value);
        }
        player
    }

    fn set(&mut self, key: &str, value: f32) {
        let index = DcoVoice::SPEC.param_index(key).expect(key);
        self.node.set_param(index, value);
    }

    fn play(&mut self, seconds: f32) -> Vec<f32> {
        let mut out = Vec::new();
        let all = (seconds * self.rate).round() as usize;
        while out.len() < all {
            let n = self.block.min(all - out.len());
            let buffers = [
                (PortId::GlobalFrequency, vec![self.hz; n]),
                (PortId::CombinedGate, vec![self.gate; n]),
            ];
            let sources = buffers.each_ref().map(|(port, buffer)| {
                let source = ModulationSource {
                    buffer: buffer.as_slice(),
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                };
                (*port, [source])
            });
            let mut inputs = Inputs::new();
            for (port, source) in &sources {
                inputs.insert(*port, source);
            }
            let mut made = vec![0.0; n];
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut made);
            self.node.render(&inputs, &mut outputs, n);
            out.extend(made.iter().map(|x| x / LOUDNESS));
        }
        out
    }
}

fn play(settings: &[(&str, f32)], seconds: f32) -> Vec<f32> {
    Player::new(RATE, 128, settings).play(seconds)
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

fn db(x: f64) -> f64 {
    20.0 * x.abs().max(1e-12).log10()
}

/// The amplitude of the sine at `hz` in `x`.
fn partial(x: &[f32], hz: f64, rate: f32) -> f64 {
    let (mut re, mut im, mut sum) = (0.0, 0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        let t = TAU * i as f64 / x.len() as f64;
        let w = 0.42 - 0.5 * t.cos() + 0.08 * (2.0 * t).cos();
        let at = TAU * hz * i as f64 / rate as f64;
        re += w * *v as f64 * at.cos();
        im += w * *v as f64 * at.sin();
        sum += w;
    }
    2.0 * (re * re + im * im).sqrt() / sum
}

/// The amplitude of what is in each of `x.len()` steps up to the rate.
fn spectrum(x: &[f32]) -> Vec<f64> {
    let mut bins: Vec<_> = (0..x.len())
        .map(|i| {
            let t = TAU * i as f64 / x.len() as f64;
            let w = 0.42 - 0.5 * t.cos() + 0.08 * (2.0 * t).cos();
            rustfft::num_complex::Complex::new(w * x[i] as f64, 0.0)
        })
        .collect();
    rustfft::FftPlanner::new()
        .plan_fft_forward(x.len())
        .process(&mut bins);
    let scale = 2.0 / (0.42 * x.len() as f64);
    bins.iter().map(|c| scale * c.norm()).collect()
}

/// The frequency of a sine, by its crossings of nothing.
fn pitch(x: &[f32], rate: f32) -> f64 {
    let up: Vec<f64> = (1..x.len())
        .filter(|i| x[i - 1] < 0.0 && x[*i] >= 0.0)
        .map(|i| i as f64 - x[i] as f64 / (x[i] - x[i - 1]) as f64)
        .collect();
    (up.len() - 1) as f64 * rate as f64 / (up[up.len() - 1] - up[0])
}

#[test]
fn the_sliders_mean_what_the_service_notes_say() {
    let near = |a: f32, b: f32, part: f32| assert!((a / b - 1.0).abs() < part, "{a} {b}");
    // The specification: 5 Hz to 50 kHz, 14 octaves, 3.5 octaves, 400 cents, 0.1 to 30 Hz.
    near(laws::cutoff(0.0), 5.5, 0.02);
    near(laws::cutoff(laws::FULL), 50e3, 0.03);
    near(laws::cutoff(49.0 * 128.0), 248.0, 0.001);
    near(laws::envelope_depth(127.0) / 1143.0, 14.0, 0.03);
    near(laws::cutoff_lfo_depth(127.0) / 1143.0, 3.5, 0.03);
    near(laws::pitch_lfo_depth(127.0), 400.0, 0.01);
    near(laws::lfo_rate(127.0), 30.0, 0.02);
    // An octave of the keyboard is an octave of the filter.
    near(laws::key_follow(127.0) * 12.0, 1143.0, 1e-4);
    // 1.5 ms to 3 s for the attack, 12 s and more for the release.
    near(laws::attack_turns(127.0) * laws::TURN, 3.2, 0.05);
    near(laws::attack_turns(0.0) * laws::TURN, 0.0042, 1e-4);
    near(laws::pulse_width(105.0), 0.95, 1e-3);
    near(laws::patch_level(127.0), 3.162, 1e-3);
    // Every slider goes one way only.
    let rising: [fn(f32) -> f32; 11] = [
        laws::lfo_rate,
        laws::attack_turns,
        laws::decay_factor,
        laws::pitch_lfo_depth,
        laws::envelope_depth,
        laws::feedback,
        laws::sub_level,
        laws::patch_level,
        laws::pulse_width,
        laws::fade_in,
        |x| laws::amplifier(x / 127.0),
    ];
    for (which, law) in rising.iter().enumerate() {
        for x in 0..127 {
            let (a, b) = (law(x as f32), law(x as f32 + 1.0));
            assert!(a >= 0.0 && b >= a, "{which} at {x}: {a} {b}");
        }
    }
    assert_eq!(laws::amplifier(0.0), 0.0);
}

#[test]
fn the_filter_sings_in_tune_and_as_loud_as_a_pulse() {
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        // The adjustment of the service notes: 248 and 992 Hz on two Cs.
        for (key, hz) in [(C4, 248.0), (4.0 * C4, 992.0)] {
            let settings = [
                ("saw", 0.0),
                ("cutoff", 49.0),
                ("filter_key", 127.0),
                ("resonance", 127.0),
            ];
            let mut player = Player::new(rate, 128, &settings);
            player.hz = key;
            let x = player.play(1.0);
            let x = &x[x.len() / 2..];
            let cents = 1200.0 * (pitch(x, rate) / hz).log2();
            assert!(cents.abs() < 2.0, "{rate}: {cents} cents");
            let swing = rms(x) * 2f64.sqrt();
            assert!((swing - 1.07).abs() < 0.05, "{rate}: {swing}");
        }
    }
    // Not a sound from it well before the top.
    let quiet = play(&[("saw", 0.0), ("resonance", 105.0), ("cutoff", 64.0)], 0.5);
    assert!(quiet.iter().all(|x| x.abs() < 1e-6));
}

#[test]
fn a_filter_that_sings_above_hearing_makes_no_whistle() {
    for rate in [44_100.0, 48_000.0] {
        for cutoff in (106..=127).step_by(3) {
            let settings = [("saw", 0.0), ("cutoff", cutoff as f32)];
            let settings = [&settings[..], &[("resonance", 127.0)]].concat();
            let x = Player::new(rate, 128, &settings).play(0.8);
            let bins = spectrum(&x[x.len() / 2..]);
            let below = (17e3 * bins.len() as f64 / rate as f64) as usize;
            let loudest = bins[..below].iter().copied().fold(0.0, f64::max);
            // Against a pulse, whose swing is 1.
            assert!(db(loudest) < -45.0, "{rate} {cutoff}: {} dB", db(loudest));
        }
    }
}

#[test]
fn the_singing_is_there_at_once_when_it_comes_back_into_hearing() {
    let settings = [("saw", 0.0), ("resonance", 127.0), ("cutoff", 127.0)];
    let mut player = Player::new(RATE, 128, &settings);
    player.play(1.0);
    player.set("cutoff", 80.0);
    // The cutoff takes a few milliseconds.
    let x = player.play(0.02);
    assert!(rms(&x[480..]) > 0.6, "{}", rms(&x[480..]));
}

#[test]
fn a_loud_sub_holds_the_singing_down() {
    // The sub is at 1300 Hz, above the filter as in the recorded patch.
    let singing = |sub: f32| {
        let settings = [
            ("saw", 0.0),
            ("sub", sub),
            ("resonance", 127.0),
            ("cutoff", 64.0),
        ];
        let mut player = Player::new(RATE, 128, &settings);
        player.hz = 2600.0;
        let x = player.play(1.0);
        let x = &x[24_000..];
        let steps = 650..=860;
        let loudest = steps.map(|hz| (partial(x, hz as f64, RATE), hz));
        loudest.fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a })
    };
    let ((alone, free), (under, held)) = (singing(0.0), singing(127.0));
    assert!((free - 794i32).abs() <= 2, "{free} Hz");
    let semitones = 12.0 * (free as f64 / held as f64).log2();
    assert!((0.3..2.0).contains(&semitones), "{semitones}");
    assert!(db(under / alone) < -6.0, "{}", db(under / alone));
}

#[test]
fn the_lfo_goes_on_from_where_it_is_when_its_rate_is_turned() {
    let settings = [("lfo_rate", 60.0), ("saw", 1.0)];
    let mut playing = Player::new(RATE, 100, &settings);
    let mut resting = Player::new(RATE, 100, &settings);
    playing.play(700.0 * 128.0 / RATE);
    resting.node.rest(89_600);
    for slider in [61.0, 90.0, 10.0, 60.0] {
        let before = playing.node.lfo_phase();
        playing.set("lfo_rate", slider);
        resting.set("lfo_rate", slider);
        let step = (playing.node.lfo_phase() - before).abs();
        // No further than it goes in the part of a segment that is made and not yet played.
        let most = laws::lfo_rate(90.0) * FRAMES as f32 / RATE;
        assert!(step.min(1.0 - step) <= most, "{slider}: {step}");
        // A voice that says nothing keeps the same time.
        playing.play(0.1);
        resting.node.rest(4800);
        let apart = {
            let ahead = playing.node.clock - resting.node.clock;
            let hz = playing.node.lfo_hz;
            playing.node.lfo_phase() - resting.node.lfo_phase() - ahead as f32 / RATE * hz
        };
        assert!((apart - apart.round()).abs() < 1e-4, "{slider}: {apart}");
    }
}

#[test]
fn the_filter_has_four_equal_poles() {
    // A low saw, open and through the filter: its partials against each other.
    let hz = 32.703;
    let level = |cutoff: f32, partials: &[u32]| {
        let mut player = Player::new(RATE, 128, &[("cutoff", cutoff)]);
        player.hz = hz;
        let x = player.play(3.0);
        let x = &x[48_000..];
        let of = |n: &u32| partial(x, (*n as f32 * hz) as f64, RATE);
        partials.iter().map(of).collect::<Vec<f64>>()
    };
    let partials = [1, 5, 11, 24, 49, 97];
    let (open, closed) = (level(127.0, &partials), level(64.0, &partials));
    let corner = laws::cutoff(64.0 * 128.0) as f64;
    for (i, n) in partials.iter().enumerate() {
        let r = (*n as f32 * hz) as f64 / corner;
        let wanted = -40.0 * (1.0 + r * r).log10();
        let got = db(closed[i] / open[i]);
        assert!((got - wanted).abs() < 0.4, "{r}: {got} dB, {wanted} wanted");
    }
}

#[test]
fn the_bass_boost_and_the_high_passes_are_those_of_the_diagram() {
    let level = |position: f32, hz: f32| {
        let mut player = Player::new(RATE, 128, &[("high_pass", position)]);
        player.hz = hz;
        partial(&player.play(1.5)[24_000..], hz as f64, RATE)
    };
    // Worked out from the parts: dB at 40, 100 and 1000 Hz.
    let wanted = [
        (0.0, [9.12, 5.98, 1.52]),
        (2.0, [-15.17, -7.85, -0.22]),
        (3.0, [-25.12, -17.24, -1.82]),
    ];
    for (position, levels) in wanted {
        for (hz, wanted) in [40.0, 100.0, 1000.0].into_iter().zip(levels) {
            let got = db(level(position, hz) / level(1.0, hz));
            assert!((got - wanted).abs() < 0.1, "{position} {hz}: {got}");
        }
    }
}

#[test]
fn what_is_not_in_tune_is_not_heard() {
    for (settings, down) in [
        (vec![("saw", 1.0)], 1.0),
        (vec![("saw", 0.0), ("pulse", 1.0), ("width", 60.0)], 1.0),
        (vec![("saw", 0.0), ("sub", 127.0)], 0.5),
    ] {
        let mut player = Player::new(RATE, 128, &settings);
        // Whole cycles in the time that is looked at.
        player.hz = 2093.75;
        let x = player.play(1.5);
        let x = &x[23_040..23_040 + 48_000 / 25 * 16];
        let bins = spectrum(x);
        let bin = RATE as f64 / x.len() as f64;
        let each = (player.hz as f64 * down / bin).round() as usize;
        assert!((each as f64 * bin - player.hz as f64 * down).abs() < 1e-6);
        let (mut off, mut all) = (0.0, 0.0);
        for (i, c) in bins.iter().enumerate().take((18_000.0 / bin) as usize) {
            all += c * c;
            let near = (i % each).min(each - i % each) < 4;
            off += if near { 0.0 } else { c * c };
        }
        let got = 10.0 * (off / all).log10();
        assert!(got < -72.0, "{settings:?}: {got} dB");
    }
}

#[test]
fn the_pulse_is_as_wide_as_its_slider_or_the_lfo_says() {
    let high = |x: &[f32]| x.iter().filter(|x| **x > 0.0).count() as f64 / x.len() as f64;
    // What is up for longer is less high: the average is nothing.
    for (width, wanted) in [(0.0, 0.52), (52.5, 0.735), (105.0, 0.95)] {
        let x = play(&[("saw", 0.0), ("pulse", 1.0), ("width", width)], 1.0);
        let got = high(&x[24_000..]);
        assert!((got - wanted).abs() < 0.01, "{width}: {got}");
    }
    let lfo = [("pwm", 1.0), ("width", 105.0), ("lfo_rate", 32.0)];
    let settings = [&[("saw", 0.0), ("pulse", 1.0)][..], &lfo].concat();
    let x = play(&settings, 2.0);
    // 5.2 cycles of the note at a time.
    let widths: Vec<f64> = x[9600..]
        .as_chunks::<960>()
        .0
        .iter()
        .map(|x| high(x))
        .collect();
    let least = widths.iter().copied().fold(1.0, f64::min);
    let most = widths.iter().copied().fold(0.0, f64::max);
    assert!((0.47..0.58).contains(&least), "{least}");
    assert!((0.9..0.97).contains(&most), "{most}");
}

#[test]
fn the_envelope_takes_its_time_and_the_voice_ends() {
    let settings = [("saw", 0.0), ("pulse", 1.0), ("attack", 64.0)];
    let more = [("decay", 24.0), ("sustain", 64.0), ("release", 40.0)];
    let mut player = Player::new(RATE, 128, &[&settings[..], &more].concat());
    let x = player.play(2.0);
    let level = |x: &[f32], at: f32| rms(&x[(at * RATE) as usize..][..960]);
    // 128 turns of the loop up: half way after a quarter of a second.
    let half = level(&x, 0.259) / laws::amplifier(0.5) as f64;
    assert!((half - 1.0).abs() < 0.1, "{half}");
    let held = level(&x, 1.9) / laws::amplifier(64.0 / 127.0) as f64;
    assert!((held - 1.0).abs() < 0.03, "{held}");
    player.gate = 0.0;
    let tail = player.play(4.0);
    assert!(tail[..480].iter().any(|x| x.abs() > 0.1));
    assert!(tail[tail.len() - 4800..].iter().all(|x| *x == 0.0));
    // By the gate the envelope moves nothing but the filter.
    let mut organ = Player::new(RATE, 128, &settings);
    for (key, value) in [("amplifier", 1.0), ("attack", 0.0), ("sustain", 0.0)] {
        organ.set(key, value);
    }
    organ.set("decay", 0.0);
    let x = organ.play(1.0);
    assert!((level(&x, 0.05) / level(&x, 0.9) - 1.0).abs() < 0.03);
    organ.gate = 0.0;
    assert!(organ.play(0.2)[4800..].iter().all(|x| x.abs() < 1e-3));
}

#[test]
fn all_voices_have_one_lfo_and_one_noise() {
    let settings = [("saw", 0.0), ("noise", 127.0), ("cutoff", 60.0)];
    let mut first = Player::new(RATE, 128, &settings);
    let mut later = Player::new(RATE, 128, &settings);
    first.play(1.0);
    later.node.rest(48_000);
    // The filters have a different past, which they forget.
    let (a, b) = (first.play(0.5), later.play(0.5));
    assert_eq!(first.node.lfo_phase(), later.node.lfo_phase());
    let apart: Vec<f32> = a.iter().zip(&b).map(|(a, b)| a - b).collect();
    assert!(rms(&apart[4800..]) < 1e-3 * rms(&a[4800..]));
    assert!(rms(&a[4800..]) > 0.01);
}

#[test]
fn the_size_of_the_blocks_is_not_heard() {
    let settings = [
        ("pulse", 1.0),
        ("pwm", 1.0),
        ("width", 90.0),
        ("sub", 50.0),
        ("noise", 40.0),
        ("cutoff", 50.0),
        ("resonance", 90.0),
        ("filter_env", 60.0),
        ("sustain", 40.0),
        ("pitch_lfo", 30.0),
    ];
    let made = |block: usize| {
        let mut player = Player::new(RATE, block, &settings);
        let mut x = player.play(0.4);
        player.gate = 0.0;
        x.extend(player.play(0.4));
        x
    };
    let wanted = made(128);
    for block in [1, 37, 512] {
        assert!(made(block) == wanted, "{block}");
    }
}

#[test]
fn a_reset_voice_is_silent_and_plays_again() {
    let mut player = Player::new(RATE, 128, &[("resonance", 127.0), ("release", 127.0)]);
    player.play(0.3);
    player.node.reset();
    player.gate = 0.0;
    assert!(player.play(0.2).iter().all(|x| *x == 0.0));
    player.gate = 1.0;
    assert!(rms(&player.play(0.2)) > 0.1);
}

#[test]
fn voices_differ_only_if_they_are_told_to() {
    let singing = |seed: u64, spread: f32| {
        let settings = [
            ("saw", 0.0),
            ("resonance", 127.0),
            ("cutoff", 64.0),
            ("spread", spread),
        ];
        let x = Player::seeded(seed, RATE, 128, &settings).play(0.5);
        pitch(&x[12_000..], RATE)
    };
    assert!((singing(1, 0.0) / singing(2, 0.0) - 1.0).abs() < 1e-4);
    let octaves = (singing(1, 1.0) / singing(2, 1.0)).log2().abs();
    assert!((0.01..0.8).contains(&octaves), "{octaves}");
}

/// A filter that sings has done so before the key went down: nothing over the partials of the
/// sound begins with the note.
#[test]
fn a_filter_that_sings_begins_a_note_without_a_click() {
    for cutoff in [40.0, 55.0, 70.0] {
        let settings = [("resonance", 127.0), ("cutoff", cutoff), ("saw", 0.0)];
        for seed in 1..5 {
            let x = Player::seeded(seed, RATE, 128, &settings).play(0.2);
            // Third differences, as a high-pass of 18 dB an octave that lets a click through.
            let sharp = |x: &[f32]| {
                let third = x.windows(4).map(|w| w[3] - 3.0 * (w[2] - w[1]) - w[0]);
                third.fold(0.0f32, |most, d| most.max(d.abs()))
            };
            let (first, later) = (sharp(&x[..240]), sharp(&x[2400..]));
            assert!(first < 0.02, "{cutoff}, {seed}: {first} against {later}");
        }
    }
}
