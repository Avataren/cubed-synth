use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::traits::PortMap;
use std::f64::consts::TAU;

const BLOCK: usize = 128;
const RATE: f32 = 48_000.0;

/// A node by its settings' names, and what is played on it.
struct Player {
    node: Polymod,
    rate: f32,
    block: usize,
    hz: f32,
    gate: f32,
    velocity: f32,
}

impl Player {
    /// One plain wave of oscillator A through an open filter, with a volume that is there at
    /// once: no spread, no envelope, no B.
    fn new() -> Player {
        Player::at(RATE, 1)
    }

    fn at(rate: f32, seed: u64) -> Player {
        let ctx = Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed,
        };
        let mut node = Polymod::new(&ctx);
        for (i, p) in Polymod::SPEC.params.iter().enumerate().skip(1) {
            node.set_param(i, p.default as f32);
        }
        let mut player = Player {
            node,
            rate,
            block: BLOCK,
            hz: 220.0,
            gate: 0.0,
            velocity: 1.0,
        };
        for (key, value) in [
            ("level_a", 10.0),
            ("level_b", 0.0),
            ("cutoff", 10.0),
            ("filter_keys", 0.0),
            ("resonance", 0.0),
            ("sweep", 0.0),
            ("v_attack", 0.0),
            ("v_sustain", 10.0),
            ("v_release", 0.0),
            ("spread", 0.0),
            ("b_fine", 0.0),
            ("gain", 1.0),
        ] {
            player.set(key, value);
        }
        player
    }

    fn set(&mut self, key: &str, value: f32) -> &mut Player {
        let index = Polymod::SPEC.param_index(key).expect(key);
        let param = &Polymod::SPEC.params[index];
        assert_eq!(param.sanitize(value), value, "{key}");
        self.node.set_param(index, value);
        self
    }

    fn with(&mut self, settings: &[(&str, f32)]) -> &mut Player {
        for (key, value) in settings {
            self.set(key, *value);
        }
        self
    }

    fn on(&mut self, hz: f32) -> &mut Player {
        (self.gate, self.hz) = (1.0, hz);
        self
    }

    fn off(&mut self) -> &mut Player {
        self.gate = 0.0;
        self
    }

    fn play(&mut self, seconds: f32) -> Vec<f32> {
        let mut out = Vec::new();
        let mut left = (seconds * self.rate).round() as usize;
        while left > 0 {
            let n = left.min(self.block);
            left -= n;
            let (hz, gate) = (vec![self.hz; n], vec![self.gate; n]);
            let velocity = vec![self.velocity; n];
            let mut ports = PortMap::new();
            for (port, buffer) in [
                (PortId::GlobalFrequency, &hz),
                (PortId::CombinedGate, &gate),
                (PortId::GlobalVelocity, &velocity),
            ] {
                let source = ModulationSource {
                    buffer,
                    amount: 1.0,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                };
                ports.insert(port, vec![source]);
            }
            let mut buffer = vec![0.0; n];
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut buffer);
            self.node.render(&ports.as_inputs(), &mut outputs, n);
            out.extend_from_slice(&buffer);
        }
        out
    }
}

/// Amplitude of the part of `x` at `hz`, with a window that keeps the neighbours out.
fn at_hz(x: &[f32], hz: f64, rate: f32) -> f64 {
    let (mut re, mut im, mut norm) = (0.0, 0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        let t = i as f64 / x.len() as f64 * TAU;
        let w =
            0.358_75 - 0.488_29 * t.cos() + 0.141_28 * (2.0 * t).cos() - 0.011_68 * (3.0 * t).cos();
        let p = TAU * hz * i as f64 / rate as f64;
        re += w * *v as f64 * p.cos();
        im += w * *v as f64 * p.sin();
        norm += 0.5 * w;
    }
    re.hypot(im) / norm
}

fn db(x: f64) -> f64 {
    20.0 * x.max(1e-12).log10()
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

/// Renders what a file `job` of `OUT_DIR` asks for, for a measuring script: settings as
/// `key value` pairs, then `@ hz held after file rate` for a note.
#[test]
#[ignore = "a tool: JOB=file cargo test -- --ignored prophet5_job"]
fn prophet5_job() {
    let Ok(job) = std::env::var("JOB") else {
        return;
    };
    for line in std::fs::read_to_string(job).expect("the job").lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(at) = words.iter().position(|w| *w == "@") else {
            continue;
        };
        let rate = words
            .get(at + 5)
            .map_or(RATE, |r| r.parse().expect("a rate"));
        let mut player = Player::at(rate, 1);
        for pair in words[..at].chunks(2) {
            player.set(pair[0], pair[1].parse().expect("a number"));
        }
        let number = |i: usize| words[at + i].parse::<f32>().expect("a number");
        let mut out = player.on(number(1)).play(number(2));
        out.extend(player.off().play(number(3)));
        let bytes: Vec<u8> = out.iter().flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(words[at + 4], bytes).expect("a file");
    }
}

/// The filter as far open as it goes: 32 kHz.
const OPEN: [(&str, f32); 3] = [("sweep", 10.0), ("f_attack", 0.0), ("f_sustain", 10.0)];

/// What the open filter leaves of a tone.
fn open_filter(hz: f64) -> f64 {
    let warped = |hz: f64| (std::f64::consts::PI * hz / 96_000.0).tan();
    (1.0 + (warped(hz) / warped(32_000.0)).powi(2)).powi(-2)
}

/// The strongest tone under 18 kHz that is no overtone of `hz`, against the strongest that is.
fn strangers(x: &[f32], hz: f64) -> f64 {
    // All tones that could fold back at the inner rate are overtones less that rate.
    let own = (1..18).map(|k| at_hz(x, hz * k as f64, RATE));
    let own = own.fold(0.0, f64::max);
    let folded = (18_000.0 / hz) as i32;
    let near = (96_000.0 / hz) as i32;
    let strange = (near - folded..near + folded)
        .map(|k| (hz * k as f64 - 96_000.0).abs())
        .filter(|f| *f < 18_000.0 && *f > 60.0);
    let strange = strange.map(|f| at_hz(x, f, RATE)).fold(0.0, f64::max);
    db(strange) - db(own)
}

#[test]
fn a_saw_is_in_tune_and_nothing_folds_back() {
    let hz = 3_001.0;
    let out = Player::new().with(&OPEN).on(hz).play(1.2);
    let x = &out[9_600..];
    let first = at_hz(x, hz as f64, RATE) / open_filter(hz as f64);
    for k in 2..6 {
        let tone = hz as f64 * k as f64;
        let off = db(at_hz(x, tone, RATE)) - db(first / k as f64 * open_filter(tone));
        // (The mixer bends the ramp a little.)
        assert!(off.abs() < 1.0, "harmonic {k}: {off} dB");
    }
    let level = strangers(x, hz as f64);
    assert!(level < -90.0, "{level} dB");
}

#[test]
fn sync_and_poly_mod_at_the_speed_of_sound_do_not_fold_back() {
    // With the sync everything is periodic with B, however wild; what is not came back from
    // above the rate.
    let hz = 1_001.0;
    let play = |settings: &[(&str, f32)]| {
        let mut player = Player::new();
        player.with(&OPEN).set("sync", 1.0).set("a_semi", 19.0);
        let out = player.with(settings).on(hz).play(1.2);
        assert!(rms(&out[9_600..]) > 0.05, "{settings:?}");
        strangers(&out[9_600..], hz as f64)
    };
    let full = ("pm_osc", 10.0);
    let cases: [(&[(&str, f32)], f64); 5] = [
        (&[], -85.0),
        (&[full, ("pm_pitch", 1.0)], -70.0),
        (
            &[full, ("pm_pitch", 1.0), ("b_saw", 0.0), ("b_pulse", 1.0)],
            -65.0,
        ),
        (
            &[full, ("pm_width", 1.0), ("a_saw", 0.0), ("a_pulse", 1.0)],
            -90.0,
        ),
        (
            &[
                full,
                ("pm_filter", 1.0),
                ("sweep", 0.0),
                ("cutoff", 5.0),
                ("resonance", 6.0),
            ],
            -55.0,
        ),
    ];
    for (settings, most) in cases {
        let level = play(settings);
        assert!(level < most, "{settings:?}: {level} dB");
    }
}

/// The strongest tone of `x` between two frequencies, by a search that ends within a cent.
fn loudest(x: &[f32], from: f64, to: f64) -> (f64, f64) {
    let (mut from, mut to) = (from, to);
    let mut best = (0.0, 0.0);
    while to - from > from * 0.0003 {
        let step = (to - from) / 24.0;
        for i in 0..=24 {
            let hz = from + step * i as f64;
            let level = at_hz(x, hz, RATE);
            if level > best.1 {
                best = (hz, level);
            }
        }
        (from, to) = ((best.0 - step).max(1.0), best.0 + step);
    }
    best
}

fn cents(hz: f64, want: f64) -> f64 {
    1200.0 * (hz / want).log2()
}

#[test]
fn both_oscillators_play_what_their_knobs_say() {
    let only_b = [("level_a", 0.0), ("level_b", 10.0)];
    let cases: [(&[(&str, f32)], f64); 6] = [
        (&[("a_semi", 7.0)], 440.0 * 2f64.powf(7.0 / 12.0)),
        (&[only_b[0], only_b[1]], 440.0),
        (
            &[only_b[0], only_b[1], ("b_fine", 50.0)],
            440.0 * 2f64.powf(0.5 / 12.0),
        ),
        (
            &[only_b[0], only_b[1], ("b_low", 1.0), ("b_semi", 78.0)],
            220.0,
        ),
        (&[only_b[0], only_b[1], ("b_keyed", 0.0)], 261.625_58),
        // A key moves neither the low one nor the one that stands alone.
        (
            &[
                only_b[0],
                only_b[1],
                ("b_keyed", 0.0),
                ("b_low", 1.0),
                ("b_semi", 84.0),
            ],
            184.997,
        ),
    ];
    for (settings, want) in cases {
        let out = Player::new().with(&OPEN).with(settings).on(440.0).play(0.5);
        let (hz, _) = loudest(&out[4_800..], want * 0.9, want * 1.1);
        assert!(
            cents(hz, want).abs() < 1.0,
            "{settings:?}: {hz} Hz, not {want}"
        );
    }
}

#[test]
fn the_filter_sings_in_tune_from_eight_on() {
    // Service manual: with the filter's tuning at 2.000 V and the key A3 it gives 440 Hz.
    let alone = [("level_a", 0.0), ("cutoff", 3.0), ("filter_keys", 1.0)];
    let play = |resonance: f32, hz: f32| {
        let mut player = Player::new();
        player.with(&alone).set("resonance", resonance);
        player.on(hz).play(1.5)[24_000..].to_vec()
    };
    assert!(rms(&play(8.0, 440.0)) < 1e-3, "silent under the threshold");
    for (key, want) in [(65.406_39, 65.406_39), (440.0, 440.0), (1_760.0, 1_760.0)] {
        let x = play(10.0, key);
        assert!(rms(&x) > 0.1, "it sings at {key}");
        let (hz, _) = loudest(&x, want * 0.8, want * 1.25);
        assert!(cents(hz, want).abs() < 12.0, "{hz} Hz for {want}");
    }
}

#[test]
fn both_filters_sing_about_as_loud() {
    let song = |kind: f32| {
        let mut player = Player::new();
        player.with(&[("level_a", 0.0), ("cutoff", 5.75), ("resonance", 10.0)]);
        rms(&player.set("filter_kind", kind).on(440.0).play(1.0)[9_600..])
    };
    let more = db(song(1.0)) - db(song(0.0));
    assert!((0.0..3.0).contains(&more), "{more} dB");
}

#[test]
fn the_filter_falls_by_24_db_an_octave() {
    // Oscillator A's overtones against those of the same wave through an open filter.
    let play = |settings: &[(&str, f32)]| {
        Player::new().with(settings).on(110.0).play(1.0)[9_600..].to_vec()
    };
    let (open, closed) = (play(&OPEN), play(&[("cutoff", 5.0)]));
    let gain = |hz: f64| db(at_hz(&closed, hz, RATE) / at_hz(&open, hz, RATE));
    let corner = CUTOFF_AT_0 as f64 * 32.0;
    for k in [1.0, 2.0, 3.0, 5.0, 10.0, 20.0] {
        let hz = 110.0 * k;
        let want = -40.0 * (1.0 + (hz / corner).powi(2)).log10();
        assert!(
            (gain(hz) - want).abs() < 0.6,
            "{hz} Hz: {} dB, not {want}",
            gain(hz)
        );
    }
}

#[test]
fn a_note_does_not_depend_on_the_blocks() {
    let settings = [
        ("level_b", 8.0),
        ("sync", 1.0),
        ("pm_env", 5.0),
        ("pm_osc", 4.0),
        ("pm_pitch", 1.0),
        ("noise", 3.0),
        ("wheel", 6.0),
        ("hand", 0.3),
        ("bright", 0.6),
        ("spread", 1.0),
        ("resonance", 7.0),
        ("sweep", 5.0),
        ("unison", 3.0),
        ("detune", 12.0),
    ];
    let play = |block: usize| {
        let mut player = Player::new();
        player.block = block;
        let mut out = player.with(&settings).on(330.0).play(0.2);
        out.extend(player.off().play(0.2));
        out
    };
    let whole = play(128);
    for block in [1, 7, 16, 48, 100] {
        let other = play(block);
        let off = whole.iter().zip(&other).map(|(a, b)| (a - b).abs());
        let off = off.fold(0.0, f32::max);
        assert!(off < 1e-4, "blocks of {block}: {off}");
    }
}

#[test]
fn the_wheel_bends_as_far_as_its_reach() {
    // A square of the LFO's: the note is at the top of its vibrato for the first half second.
    let bent = |reach: f32| {
        let mut player = Player::new();
        player.with(&OPEN).with(&[
            ("lfo_rate", 5.0),
            ("lfo_square", 1.0),
            ("lfo_triangle", 0.0),
            ("wheel_a", 1.0),
            ("hand", 1.0),
            ("reach", reach),
        ]);
        let heard = player.on(440.0).play(0.4);
        cents(loudest(&heard[2_400..], 430.0, 640.0).0, 440.0)
    };
    let (none, some, twice) = (bent(0.0), bent(0.05), bent(0.1));
    assert!(none.abs() < 1.0, "{none} cents");
    assert!((50.0..200.0).contains(&some), "{some} cents");
    assert!(
        (twice / some - 2.0).abs() < 0.05,
        "{some} and {twice} cents"
    );
}

#[test]
fn a_short_wheel_is_a_vibrato_over_all_of_its_way() {
    // How far the hand moves the pitch, in volts of the wheel's bus, halfway and at the end.
    let volts = |hand: f32, reach: f32| {
        let mut player = Player::new();
        player.with(&[("lfo_square", 1.0), ("lfo_triangle", 0.0), ("reach", reach)]);
        player.with(&[("hand", hand), ("wheel_a", 1.0)]).play(0.003);
        player.node.controls(0, 440.0).moving.pitch_a
    };
    let half = |reach: f32| volts(0.5, reach) / volts(1.0, reach);
    assert!((half(1.0) - 0.125).abs() < 1e-3, "{}", half(1.0));
    assert!((half(0.06) - 0.5).abs() < 0.03, "{}", half(0.06));
}

#[test]
fn the_noise_of_the_wheel_is_the_same_at_every_rate() {
    for rate in [22_050.0, 48_000.0, 96_000.0, 192_000.0] {
        let mut player = Player::at(rate, 5);
        let mut noise = Vec::new();
        for _ in 0..200_000 {
            player.node.controls(0, 440.0);
            noise.push(player.node.rumble);
        }
        let level = rms(&noise);
        assert!((level - 1.0).abs() < 0.07, "{rate}: {level}");
        // How much of it is left after a millisecond.
        let later = (rate * 1e-3 / SEGMENT as f32).round() as usize;
        let seconds = (later * SEGMENT) as f64 / rate as f64;
        let same = noise.iter().zip(&noise[later..]);
        let left = same.map(|(a, b)| (a * b) as f64).sum::<f64>() / noise.len() as f64;
        let want = (-TAU * WHEEL_NOISE_TOP as f64 * seconds).exp();
        assert!((left / level.powi(2) - want).abs() < 0.05, "{rate}: {left}");
    }
}

#[test]
fn a_voice_glides_from_its_last_note_at_one_rate() {
    // Seconds until the pitch has arrived, from what is heard in steps of 10 ms.
    let arrives = |knob: f32, from: f32, to: f32| {
        let mut player = Player::new();
        player.with(&OPEN).set("glide", knob).set("v_release", 5.0);
        player.on(from).play(0.3);
        player.off().play(0.1);
        let heard = player.on(to).play(3.0);
        let step = RATE as usize / 100;
        let there = |x: &[f32]| cents(loudest(x, 100.0, 1_000.0).0, to as f64).abs() < 60.0;
        let first = heard.chunks(step).position(there);
        first.expect("it arrives") as f32 * 0.01
    };
    assert!(arrives(0.0, 220.0, 440.0) < 0.02);
    let octave = 1.0 / glide_rate(8.0);
    for (from, to, octaves) in [
        (220.0, 440.0, 1.0),
        (220.0, 880.0, 2.0),
        (880.0, 440.0, 1.0),
    ] {
        let took = arrives(8.0, from, to);
        let want = octaves * octave;
        assert!(
            (took - want).abs() < 0.08 * want + 0.03,
            "{to}: {took} s, not {want}"
        );
    }
}

#[test]
fn voices_differ_as_much_as_they_are_told() {
    // Two voices of an instrument: how far apart they are in pitch.
    let pitch = |seed: u64, spread: f32| {
        let mut player = Player::at(RATE, seed);
        player.with(&OPEN).set("spread", spread);
        loudest(&player.on(440.0).play(0.6)[4_800..], 420.0, 460.0).0
    };
    let mut widest: f64 = 0.0;
    for seed in 1..12 {
        assert!(cents(pitch(seed, 0.0), 440.0).abs() < 0.5);
        let off = cents(pitch(seed, 1.0), 440.0).abs();
        assert!(off < 12.0, "voice {seed} is {off} cents off");
        widest = widest.max(off);
    }
    assert!(widest > 2.0, "{widest} cents");
}

#[test]
fn a_stack_is_as_loud_as_its_voices_together() {
    let level = |voices: f32| {
        let mut player = Player::new();
        player.set("unison", voices).set("detune", 12.0);
        rms(&player.on(220.0).play(4.0)[4_800..])
    };
    let (one, five) = (level(1.0), level(5.0));
    let more = db(five) - db(one);
    assert!((more - 7.0).abs() < 2.0, "{more} dB");
}

#[test]
fn a_note_ends_in_silence_and_the_node_rests() {
    let mut player = Player::new();
    player.set("v_release", 4.0).set("resonance", 10.0);
    assert!(rms(&player.on(220.0).play(0.5)) > 0.05);
    player.off().play(1.0);
    let after = player.play(0.5);
    assert!(
        after.iter().all(|x| *x == 0.0),
        "{:?}",
        after.iter().fold(0.0f32, |m, x| m.max(x.abs()))
    );
    // And it comes back.
    assert!(rms(&player.on(220.0).play(0.5)) > 0.05);
}

#[test]
fn nothing_makes_it_run_away() {
    let mut rng = Rng::new(7);
    for rate in [22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        for _ in 0..40 {
            let mut player = Player::at(rate, 3);
            for (i, param) in Polymod::SPEC.params.iter().enumerate().skip(1) {
                let (low, high) = (param.min as f32, param.max as f32);
                let value = match rng.next_u32() % 4 {
                    0 => low,
                    1 => high,
                    _ => low + (high - low) * rng.unit(),
                };
                player.node.set_param(i, param.sanitize(value));
            }
            player.hz = 20.0 * kit::exp2(rng.unit() * 9.5);
            player.gate = 1.0;
            let mut out = player.play(0.1);
            out.extend(player.off().play(0.1));
            let most = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(out.iter().all(|x| x.is_finite()) && most < 6.0, "{most}");
        }
    }
}

#[test]
fn the_poly_mod_reaches_as_far_as_the_circuit_lets_it() {
    // The envelope alone, full, on the pitch of A: 2.7 octaves.
    let mut player = Player::new();
    player
        .with(&OPEN)
        .with(&[("pm_env", 10.0), ("pm_pitch", 1.0)]);
    let out = player.on(55.0).play(0.5);
    let want = 55.0 * 2f64.powf(BUS_ENVELOPE as f64 / 3.01);
    let (hz, _) = loudest(&out[4_800..], want * 0.95, want * 1.05);
    assert!(cents(hz, want).abs() < 3.0, "{hz} Hz, not {want}");
}

/// The bells of the recordings: a pulse and a triangle of B on the pitch of A. A's own line is
/// above its key, the same way on every key.
#[test]
fn a_bell_is_as_far_above_its_key_on_every_key() {
    let mut lifts = Vec::new();
    for key in [220.0, 440.0, 880.0] {
        let mut player = Player::new();
        player.with(&OPEN).with(&[
            ("b_saw", 0.0),
            ("b_triangle", 1.0),
            ("b_pulse", 1.0),
            ("b_width", 6.5),
            ("pm_osc", 10.0),
            ("pm_pitch", 1.0),
            ("a_semi", 7.0),
        ]);
        let heard = player.on(key).play(0.6);
        // Its lines are as far apart as B's cycles; where they are says where the middle is.
        let lines = |middle: f64| {
            let line = |k: i32| at_hz(&heard[4_800..], (middle - k as f64) * key as f64, RATE);
            (0..=3)
                .map(|k| if k == 2 { 0.0 } else { line(k) })
                .sum::<f64>()
        };
        let middles = (0..40).map(|i| 2.2 + 0.01 * i as f64);
        let middle = middles.max_by(|a, b| lines(*a).total_cmp(&lines(*b)));
        lifts.push((middle.expect("one") / 2f64.powf(7.0 / 12.0)).log2());
    }
    // In the recordings from 0.60 to 0.74 octaves, by the voice.
    for lift in &lifts {
        assert!((0.62..0.76).contains(lift), "{lifts:?}");
        assert!((lift - lifts[0]).abs() < 0.02, "{lifts:?}");
    }
}

#[test]
fn a_setting_is_where_it_is_looked_for() {
    for (index, key) in [
        (NOISE_LEVEL, "noise"),
        (BRIGHT, "bright"),
        (FILTER_ENV, "f_attack"),
        (VOLUME_ENV + 3, "v_release"),
        (BUS_FILTER, "pm_filter"),
        (HAND, "hand"),
        (WHEEL_FILTER, "wheel_filter"),
        (UNISON, "unison"),
        (INTERVALS + STACK - 2, "interval_5"),
        (GAIN, "gain"),
        (GLIDE, "glide"),
    ] {
        assert_eq!(Polymod::SPEC.param_index(key), Some(index), "{key}");
    }
    assert_eq!(Polymod::SPEC.params.len(), PARAMS);
}

#[test]
fn a_voice_that_a_slow_oscillator_shuts_is_not_over() {
    // B at its lowest takes the pulse of A away for seconds. Who plays the node asks whether
    // it is over.
    let mut player = Player::new();
    player.with(&OPEN).with(&[
        ("a_saw", 0.0),
        ("a_pulse", 1.0),
        ("b_low", 1.0),
        ("b_keyed", 0.0),
        ("b_semi", -48.0),
        ("pm_osc", 10.0),
        ("pm_width", 1.0),
        ("v_release", 5.0),
    ]);
    player.on(220.0);
    let mut pauses = 0;
    let mut was = true;
    for _ in 0..200 {
        let heard = rms(&player.play(0.1)) > 1e-3;
        assert!(player.node.keeps_sounding());
        pauses += (was && !heard) as usize;
        was = heard;
    }
    assert!((1..=2).contains(&pauses), "{pauses} pauses in 20 s");
    // With the key up it is over when its volume is.
    player.off().play(3.0);
    assert!(!player.node.keeps_sounding());
}

#[test]
fn the_width_of_a_pulse_that_is_off_changes_nothing() {
    let play = |width: f32| {
        let mut player = Player::new();
        player.with(&[("pm_osc", 5.0), ("pm_pitch", 1.0), ("level_b", 8.0)]);
        player.set("b_width", width).on(220.0).play(0.2)
    };
    assert_eq!(play(1.0), play(9.0));
}

#[test]
fn a_stack_plays_a_chord() {
    let mut player = Player::new();
    player
        .set("unison", 3.0)
        .set("interval_2", 4.0)
        .set("interval_3", 7.0);
    let out = player.on(440.0).play(0.6);
    for semitones in [0.0, 4.0, 7.0] {
        let hz = 440.0 * 2f64.powf(semitones / 12.0);
        assert!(at_hz(&out[4_800..], hz, RATE) > 0.05, "{semitones}");
    }
}

/// The capacitor has got used to the wave as it is, synchronised and bent by B.
#[test]
fn a_note_begins_without_a_thump() {
    let bent = [("sync", 1.0), ("pm_osc", 10.0), ("pm_pitch", 1.0)];
    // (A tritone: in a plain ratio the two waves would stand still against each other, and the
    // mean would hang on where.)
    let wide = [("pm_osc", 6.0), ("pm_width", 1.0), ("a_semi", 6.0)];
    let synced = [("sync", 1.0), ("a_semi", 7.0)];
    let slow = [("b_low", 1.0), ("b_keyed", 0.0), ("b_semi", 45.5)];
    for (what, set) in [
        ("sync", &synced[..]),
        ("sync and pitch", &bent[..]),
        ("width", &wide[..]),
        (
            "width, B at 20 Hz",
            &[wide.as_slice(), slow.as_slice()].concat(),
        ),
    ] {
        let waves = [("a_saw", 0.0), ("a_pulse", 1.0), ("b_triangle", 1.0)];
        for seed in 1..6 {
            let mut p = Player::at(RATE, seed);
            let x = p.with(&waves).with(set).on(220.0).play(1.0);
            // A tenth of a second: whole cycles of 220 Hz, and of 20 Hz within a hundredth.
            let mean = |x: &[f32]| x.iter().sum::<f32>() as f64 / x.len() as f64;
            let still = db(mean(&x[..4800]).abs() / rms(&x));
            assert!(still < -30.0, "{what}, {seed}: {still:.1} dB");
        }
    }
}
