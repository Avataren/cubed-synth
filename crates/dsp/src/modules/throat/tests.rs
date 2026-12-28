use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

fn hz(key: f32) -> f32 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

struct Rig {
    node: Throat,
    rate: f32,
    /// Ports that something moves, in part of their way.
    moved: Vec<(PortId, f32)>,
}

impl Rig {
    fn new(rate: f32, seed: u64, set: &[(usize, f32)]) -> Rig {
        let mut node = Throat::new(&Context {
            sample_rate: rate,
            block_size: BLOCK,
            seed,
        });
        for (index, value) in set {
            node.set_param(*index, *value);
        }
        Rig {
            node,
            rate,
            moved: Vec::new(),
        }
    }

    /// `on` seconds of a note and `off` seconds after it.
    fn note(&mut self, key: f32, velocity: f32, on: f32, off: f32) -> Vec<f32> {
        let mut sound = Vec::new();
        let last = (on * self.rate) as usize;
        for start in (0..((on + off) * self.rate) as usize).step_by(BLOCK) {
            let gate: [f32; BLOCK] = std::array::from_fn(|i| (start + i < last) as u32 as f32);
            let mut lanes = vec![
                (PortId::GlobalFrequency, [hz(key); BLOCK]),
                (PortId::CombinedGate, gate),
                (PortId::GlobalVelocity, [velocity; BLOCK]),
            ];
            for (port, depth) in &self.moved {
                let swing = |i| depth * (0.013 * (start + i) as f32).sin();
                lanes.push((*port, std::array::from_fn(swing)));
            }
            let sources: Vec<_> = lanes
                .iter()
                .map(|(_, lane)| {
                    [ModulationSource {
                        buffer: lane,
                        amount: 1.0,
                        mod_type: ModulationType::Additive,
                        transformation: ModulationTransformation::None,
                    }]
                })
                .collect();
            let mut inputs = Inputs::new();
            for ((port, _), source) in lanes.iter().zip(&sources) {
                inputs.insert(*port, source);
            }
            let mut out = [0.0; BLOCK];
            let mut outputs = Outputs::new();
            outputs.insert(PortId::AudioOutput0, &mut out);
            self.node.render(&inputs, &mut outputs, BLOCK);
            sound.extend(out);
        }
        sound
    }
}

fn level(x: &[f32]) -> f32 {
    10.0 * (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32 + 1e-20).log10()
}

/// How much of a sound is high: the change of its change against itself, where a partial
/// counts by the square of its number.
fn bright(x: &[f32]) -> f32 {
    let bend = |w: &[f32]| (w[2] - 2.0 * w[1] + w[0]).powi(2);
    let bends: f32 = x.windows(3).map(bend).sum();
    10.0 * (bends / x.iter().map(|x| x * x).sum::<f32>()).log10()
}

/// The power of one line of a second of sound.
fn line(x: &[f32], hz: f32, rate: f32) -> f32 {
    let step = std::f64::consts::TAU * hz as f64 / rate as f64;
    let (mut a, mut b) = (0.0f64, 0.0f64);
    for (i, s) in x.iter().enumerate() {
        let window = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
        (a, b) = (*s as f64 * window + 2.0 * step.cos() * a - b, a);
    }
    (a * a + b * b - 2.0 * step.cos() * a * b) as f32
}

/// Middle of the first partial, in cents from where it should be.
fn off(x: &[f32], hz: f32, rate: f32) -> f32 {
    let lines = (-60..=60).map(|k| hz * (k as f32 / 1200.0).exp2());
    let (mut middle, mut all) = (0.0, 0.0);
    for f in lines {
        let power = line(x, f, rate);
        middle += power * f;
        all += power;
    }
    1200.0 * (middle / all / hz).log2()
}

#[test]
fn a_held_note_is_in_tune_at_every_rate_and_for_every_size() {
    for (rate, size) in [
        (RATE, 17.0),
        (44_100.0, 4.0),
        (96_000.0, 60.0),
        (8_000.0, 17.0),
    ] {
        for kind in [0.0, 1.0] {
            let mut all = 0.0;
            for (seed, key) in [48.0, 60.0, 67.0, 79.0].into_iter().enumerate() {
                let set = [(SIZE, size), (KIND, kind)];
                let sound = Rig::new(rate, seed as u64, &set).note(key, 0.8, 1.3, 0.0);
                let from = (0.3 * rate) as usize;
                let cents = off(&sound[from..from + rate as usize], hz(key), rate);
                assert!(
                    cents.abs() < 12.0,
                    "key {key}, {size} cm, {rate}: {cents} cents"
                );
                all += 0.25 * cents;
            }
            assert!(all.abs() < 5.0, "{size} cm, {rate}: {all} cents");
        }
    }
}

#[test]
fn every_key_is_about_as_loud() {
    let all: Vec<f32> = (24..=96)
        .step_by(4)
        .map(|key| level(&Rig::new(RATE, 3, &[]).note(key as f32, 0.8, 0.6, 0.0)))
        .collect();
    for (i, x) in all.iter().enumerate() {
        let near = &all[i.saturating_sub(2)..(i + 3).min(all.len())];
        let mean = near.iter().sum::<f32>() / near.len() as f32;
        assert!((x - mean).abs() < 4.0, "key {}: {all:?}", 24 + 4 * i);
    }
}

#[test]
fn harder_is_louder_and_brighter() {
    for call in 0..NAMES.len() {
        let play = |velocity: f32| {
            let set = [(CALL, call as f32), (CHANCE, 0.0), (BREATH, 0.1)];
            Rig::new(RATE, 5, &set).note(60.0, velocity, 0.8, 0.5)
        };
        let (soft, hard) = (play(0.3), play(1.0));
        let (more, name) = (level(&hard) - level(&soft), NAMES[call]);
        assert!(more > 5.0, "{name}: {more} dB louder");
        // Loud speech has louder vowels, and its hisses hardly follow: a vowel is what counts.
        let (from, to) = match call {
            TALK => loudest(&hard, 2_048),
            _ => (0, hard.len()),
        };
        let more = bright(&hard[from..to]) - bright(&soft[from..to]);
        assert!(more > 0.3, "{name}: {more} dB brighter");
    }
}

/// Where the loudest `n` frames are.
fn loudest(x: &[f32], n: usize) -> (usize, usize) {
    let parts = (0..x.len() / n).map(|i| (i * n, (i + 1) * n));
    let power = |(from, to): (usize, usize)| x[from..to].iter().map(|x| x * x).sum::<f32>();
    parts
        .max_by(|a, b| power(*a).total_cmp(&power(*b)))
        .expect("a sound")
}

/// The engine takes a voice by a reset in the middle of its note: nothing is left of that.
#[test]
fn a_reset_leaves_nothing_behind() {
    for kind in [0.0, 1.0] {
        let set = [(KIND, kind), (SIZE, 4.5), (CHANCE, 0.0)];
        let start = |rig: &mut Rig| level(&rig.note(60.0, 0.8, 0.003, 0.0));
        let fresh = start(&mut Rig::new(RATE, 3, &set));
        let mut rig = Rig::new(RATE, 3, &set);
        rig.note(60.0, 1.0, 0.3, 0.0);
        rig.node.reset();
        let again = start(&mut rig);
        assert!(
            (again - fresh).abs() < 3.0,
            "{kind}: {again} dB, {fresh} dB"
        );
    }
}

/// A voice that another note takes jumps in pitch and, where the throat follows the key, in
/// length, by which the tube takes more steps or fewer.
#[test]
fn a_note_that_takes_the_voice_does_not_click() {
    let rough = |x: &[f32]| {
        let third = |w: &[f32]| (w[3] - 3.0 * w[2] + 3.0 * w[1] - w[0]).abs();
        x.windows(4).map(third).fold(0.0, f32::max)
    };
    for kind in [0.0, 1.0] {
        for (key, next) in [(72.0, 48.0), (84.0, 60.0), (48.0, 72.0), (60.0, 60.0)] {
            let set = [(KIND, kind), (SIZE, 4.5), (TRACK, 0.7), (CHANCE, 0.0)];
            let set = [&set[..], &[(BREATH, 0.0), (REGISTER, 0.4)]].concat();
            let mut rig = Rig::new(RATE, 2, &set);
            let one = rig.note(key, 0.8, 0.2, 0.005);
            let two = rig.note(next, 0.8, 0.3, 0.0);
            let still = rough(&one[4_000..9_000]).max(rough(&two[6_000..]));
            let join = rough(&two[..1_500]);
            assert!(
                join < 6.0 * still,
                "{kind}, {key} to {next}: {join}, {still}"
            );
        }
    }
}

#[test]
fn it_is_silent_when_it_should_be() {
    let mut rig = Rig::new(RATE, 1, &[]);
    let nothing = rig.note(60.0, 0.0, 0.0, 0.2);
    assert!(nothing.iter().all(|x| *x == 0.0));
    // Every call comes to an end, long after its key too.
    for call in 0..NAMES.len() {
        for whole in [0.0, 1.0] {
            let set = [(CALL, call as f32), (WHOLE, whole), (REPEATS, 2.0)];
            let mut rig = Rig::new(RATE, 1, &set);
            let sound = rig.note(60.0, 1.0, 0.3, if whole > 0.0 { 14.0 } else { 3.5 });
            let end = &sound[sound.len() - 4_000..];
            assert!(
                end.iter().all(|x| *x == 0.0),
                "{}, whole {whole}",
                NAMES[call]
            );
            assert!(!rig.node.keeps_sounding());
        }
    }
}

#[test]
fn a_whole_call_does_not_need_its_key() {
    let mut rig = Rig::new(RATE, 1, &[(CALL, 1.0), (WHOLE, 1.0)]);
    let sound = rig.note(69.0, 1.0, 0.05, 1.5);
    assert!(rig.node.keeps_sounding());
    assert!(level(&sound[60_000..]) > level(&sound) - 6.0);
    let mut rig = Rig::new(RATE, 1, &[(CALL, 1.0)]);
    let short = rig.note(69.0, 1.0, 0.05, 1.5);
    assert!(level(&short[60_000..]) < level(&sound[60_000..]) - 20.0);
}

/// Whatever is asked of it, it stays within what a voice may be.
#[test]
fn nothing_makes_it_run_away() {
    let mut dice = Rng::new(99);
    for round in 0..60 {
        let mut set = Vec::new();
        for (index, spec) in Throat::SPEC.params.iter().enumerate().skip(1) {
            let part = match dice.next_u32() % 3 {
                0 => 0.0,
                1 => 1.0,
                _ => dice.unit(),
            };
            let value = spec.min as f32 + part * (spec.max - spec.min) as f32;
            if index != GAIN {
                set.push((index, value));
            }
        }
        let rate = [8_000.0, 44_100.0, 48_000.0, 192_000.0][round % 4];
        let mut rig = Rig::new(rate, round as u64, &set);
        for (port, much) in [
            (PortId::ParamMod1, 1.0),
            (PortId::ParamMod2, 1.0),
            (PortId::ParamMod3, 0.5),
            (PortId::ParamMod4, 1.0),
            (PortId::CutoffMod, 1.0),
            (PortId::FrequencyMod, 2.0),
        ] {
            if dice.unit() < 0.4 {
                rig.moved.push((port, much));
            }
        }
        for key in [0.0, 24.0, 60.0, 96.0, 127.0] {
            let sound = rig.note(key, 1.0, 0.12, 0.05);
            let peak = sound.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(
                peak.is_finite() && peak < 12.0,
                "round {round}, key {key}: {peak} {set:?}"
            );
        }
    }
}

/// Folds that stand open swallow what comes back to them: no throat goes on by itself.
#[test]
fn it_does_not_whistle_after_the_note() {
    for size in [9.0, 17.0, 40.0, 90.0] {
        for walls in [0.8, 1.0] {
            for close in [0.0, 0.5, 1.0] {
                for kind in [0.0, 1.0] {
                    let set = [(KIND, kind), (SIZE, size), (WALLS, walls), (CLOSE, close)];
                    let sound = Rig::new(RATE, 1, &set).note(60.0, 0.9, 0.3, 1.0);
                    let (note, after) = (&sound[4_800..14_400], &sound[57_600..]);
                    let falls = level(note) - level(after);
                    assert!(
                        falls > 50.0,
                        "{size} cm, {walls}, {close}, {kind}: {falls:.0}"
                    );
                }
            }
        }
    }
}

/// The tube by itself, with everything moving: what is in it only gets less.
#[test]
fn a_tube_that_moves_gives_back_no_more_than_it_got() {
    let mut tube = Tube::new();
    let mut dice = Rng::new(3);
    let shape = |dice: &mut Rng| {
        let mut any = || dice.unit();
        Mouth {
            jaw: any(),
            tongue: any(),
            arch: any(),
            lips: any(),
            nose: any(),
            ring: any(),
            walls: 1.0,
            shut: any(),
            place: any(),
        }
        .shape(PIECES, PIECES, 0.0)
    };
    let mut now = shape(&mut dice);
    tube.step::<4>(&now, true, false, 1.0, 0.0);
    let mut peak = 0.0f32;
    for i in 0..4_000 {
        if i % 8 == 0 {
            now = shape(&mut dice);
        }
        // Shut at the folds.
        let back = tube.back;
        tube.step::<4>(&now, true, false, back, 0.0);
        peak = peak.max(tube.loudest());
    }
    assert!(peak < 1.01, "{peak}");
    assert!(tube.loudest() < 0.5);
}

/// The mouth makes the vowels: the first two tones of the tube.
#[test]
fn the_mouth_makes_vowels() {
    for (name, mouth, first, second) in [
        ("ee", [0.85, 0.92, 0.9, 0.95], 280.0, 2_230.0),
        ("ah", [1.0, 0.0, 0.55, 0.9], 710.0, 1_110.0),
        ("oo", [0.46, 0.0, 0.65, 0.16], 310.0, 860.0),
    ] {
        let [jaw, tongue, arch, lips] = mouth;
        let mouth = Mouth {
            jaw,
            tongue,
            arch,
            lips,
            nose: 0.0,
            ring: 0.3,
            walls: 0.8,
            shut: 0.0,
            place: 0.0,
        };
        let shape = mouth.shape(PIECES, PIECES, 0.0);
        let mut tube = Tube::new();
        let mut sent = 1.0;
        let sound: Vec<f32> = (0..8_192)
            .map(|_| {
                let out = tube.step::<4>(&shape, false, false, sent, 0.0);
                sent = 0.97 * tube.back;
                out
            })
            .collect();
        let clock = SOUND * PIECES as f32 / 17.0;
        let power: Vec<f32> = (1..140)
            .map(|k| line(&sound, 20.0 * k as f32, clock))
            .collect();
        let tops: Vec<f32> = (1..power.len() - 1)
            .filter(|i| power[*i] > power[i - 1] && power[*i] >= power[i + 1])
            .map(|i| 20.0 * (i + 1) as f32)
            .collect();
        for (is, should) in tops.iter().zip([first, second]) {
            assert!((is / should - 1.0).abs() < 0.12, "{name}: {tops:?}");
        }
    }
}

#[test]
fn no_two_calls_are_alike() {
    for call in [2.0, SONG as f32, TALK as f32] {
        let mut rig = Rig::new(RATE, 1, &[(CALL, call)]);
        let one = rig.note(60.0, 1.0, 0.5, 0.5);
        let two = rig.note(60.0, 1.0, 0.5, 0.5);
        let both: f32 = one.iter().zip(&two).map(|(a, b)| a * b).sum();
        let each = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((both / each(&one) / each(&two)).abs() < 0.9);
    }
}

/// How much of a held sound is there again within 60 ms: 1 what only repeats itself, near 0
/// noise.
fn repeats(x: &[f32]) -> f32 {
    const N: usize = 3_600;
    let one = &x[..N];
    let own: f32 = one.iter().map(|x| x * x).sum();
    let like = |lag: usize| {
        let other = &x[lag..lag + N];
        let both: f32 = one.iter().zip(other).map(|(a, b)| a * b).sum();
        both / (own * other.iter().map(|x| x * x).sum::<f32>()).sqrt()
    };
    (300..2_900).map(like).fold(0.0, f32::max)
}

/// Rough by chance is noise; rough in step is a voice that has grown.
#[test]
fn a_rasp_in_step_still_sings() {
    let play = |order: f32, seed: u64| {
        let set = [(RASP_, 0.6), (ORDER, order), (CHANCE, 0.0), (BREATH, 0.05)];
        let sound = Rig::new(RATE, seed, &set).note(43.0, 0.9, 1.5, 0.0);
        let cents = off(&sound[14_400..62_400], hz(43.0), RATE);
        assert!(cents.abs() < 25.0, "in step by {order}: {cents} cents");
        (0..8)
            .map(|i| repeats(&sound[12_000 + 6_000 * i..]))
            .sum::<f32>()
            / 8.0
    };
    let mean = |order| (1..5).map(|seed| play(order, seed)).sum::<f32>() / 4.0;
    // What does not come again is the noise in it.
    let (chance, step) = (1.0 - mean(0.0), 1.0 - mean(1.0));
    assert!(step < 0.4 * chance, "{chance} by chance, {step} in step");
}

#[test]
fn a_chest_is_under_the_voice_and_not_over_it() {
    let play = |chest: f32| {
        let set = [(SIZE, 30.0), (CHEST_, chest), (CHANCE, 0.0)];
        Rig::new(RATE, 1, &set).note(33.0, 0.8, 1.4, 0.0)[14_400..62_400].to_vec()
    };
    let (none, whole) = (play(0.0), play(1.0));
    let more = |partial: f32| {
        let at = |x: &[f32]| line(x, partial * hz(33.0), RATE);
        10.0 * (at(&whole) / at(&none)).log10()
    };
    assert!(more(1.0) > 6.0, "{} dB at the note", more(1.0));
    assert!(more(12.0).abs() < 1.5, "{} dB at 660 Hz", more(12.0));
}

/// A large throat is dull by its size alone; folds with an edge give it highs that are still
/// its voice.
#[test]
fn folds_with_an_edge_brighten_a_large_throat() {
    let play = |edge: f32| {
        let set = [(SIZE, 30.0), (EDGE, edge), (CHANCE, 0.0), (BREATH, 0.05)];
        Rig::new(RATE, 1, &set).note(45.0, 0.8, 1.4, 0.0)[14_400..62_400].to_vec()
    };
    let (soft, hard) = (play(0.0), play(1.0));
    let more = |partial: f32| {
        let at = |x: &[f32]| line(x, partial * hz(45.0), RATE);
        10.0 * (at(&hard) / at(&soft)).log10()
    };
    assert!(more(1.0).abs() < 3.0, "{} dB at the note", more(1.0));
    let highs = (40..60).map(|k| more(k as f32)).sum::<f32>() / 20.0;
    assert!(highs > 10.0, "{highs} dB from 4.4 to 6.6 kHz");
    assert!(off(&hard, hz(45.0), RATE).abs() < 25.0);
}

/// How far the peaks are over the loudest 50 ms, in dB.
fn crest(x: &[f32]) -> f32 {
    let power = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32;
    let loudest = x.chunks_exact(2_400).map(power).fold(1e-12, f32::max);
    let peak = x.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    20.0 * (peak / loudest.sqrt()).log10()
}

/// To cut off every stroke of a loud voice is a crackle that never stops. It is turned down as
/// a whole instead, and is no louder for it; and a soft note is a soft one.
#[test]
fn a_loud_voice_is_turned_down_and_not_squeezed() {
    let play = |squeeze: f32, push: f32, velocity: f32| {
        let mut set = vec![
            (PUSH_, push),
            (SQUEEZE, squeeze),
            (CHANCE, 0.0),
            (CLOSE, 0.7),
        ];
        set.extend([
            (SIZE, 20.0),
            (MOUTH_, 1.0),
            (LIPS_, 1.0),
            (WALLS, 0.6),
            (EDGE, 0.6),
        ]);
        Rig::new(RATE, 1, &set).note(40.0, velocity, 1.4, 0.0)[14_400..62_400].to_vec()
    };
    let (cut, whole) = (play(1.0, 1.0, 1.0), play(0.0, 1.0, 1.0));
    let peak = whole.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(peak < LOUD, "{peak}");
    let (before, after) = (crest(&cut), crest(&whole));
    assert!(after > before + 0.5, "{before} dB, {after} dB");
    let power = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>();
    let softer = 10.0 * (power(&whole) / power(&play(0.0, 1.0, 0.3))).log10();
    assert!(softer > 5.0, "{softer} dB");
}

/// What is over 1.4 kHz.
fn highs(x: &[f32]) -> Vec<f32> {
    let fall = (-(std::f32::consts::TAU) * 1_400.0 / RATE).exp();
    let mut low = [0.0f32; 3];
    let over = |x: &f32| {
        let mut x = *x;
        for low in &mut low {
            *low += (1.0 - fall) * (x - *low);
            x -= *low;
        }
        x
    };
    x.iter().map(over).collect()
}

/// A stroke that comes a little early or late is on its note still, but its highs are anywhere:
/// a voice that is rough in step is so in how hard it strikes alone, and does not hiss.
#[test]
fn a_rasp_in_step_is_no_noise() {
    let own = |order: f32, rasp: f32| {
        let mut set = vec![(SIZE, 21.0), (RASP_, rasp), (ORDER, order), (CHANCE, 0.0)];
        set.extend([(BREATH, 0.0), (EDGE, 0.4), (SQUEEZE, 0.0)]);
        let mut all = vec![];
        for seed in 1..4 {
            let x = highs(&Rig::new(RATE, seed, &set).note(52.0, 0.9, 2.0, 0.0));
            all.extend((0..10).map(|i| repeats(&x[12_000 + 7_000 * i..])));
        }
        all.sort_by(f32::total_cmp);
        all[15]
    };
    let (clean, step, chance) = (own(1.0, 0.0), own(1.0, 0.6), own(0.0, 0.6));
    assert!(clean > 0.9 && step > 0.8, "{clean}, {step}");
    assert!(chance < 0.5, "{chance}: by chance it is noise");
}
