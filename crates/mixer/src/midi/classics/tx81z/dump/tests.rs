use cubed_midi::Message;
use serde_json::{json, Value};

use super::super::super::super::{LiveSounds, MidiSynth, SynthOptions, BLOCK};
use super::super::voice::{NUMBERS, OPERATOR};
use super::*;

/// A voice whose every number is another.
fn odd() -> Tx81zVoice {
    let mut voice = Tx81zVoice::default();
    let mut x = 11u32;
    let mut next = |most: u8| {
        x = x * 75 % 65_537;
        (x % (most as u32 + 1)) as u8
    };
    for (_, most, _, set) in NUMBERS {
        set(&mut voice, next(most));
    }
    for op in &mut voice.operators {
        for (_, most, _, set) in OPERATOR {
            set(op, next(most));
        }
        for (x, most) in op.envelope.iter_mut().zip([31, 31, 15, 31, 15]) {
            *x = next(most);
        }
    }
    voice.name = "Odd one".into();
    voice
}

/// What the instrument would send for a voice, packed.
fn pack(v: &Tx81zVoice) -> Vec<u8> {
    let mut b = vec![0u8; PACKED];
    for (nth, op) in ORDER.into_iter().enumerate() {
        let (op, at, more) = (&v.operators[op], 10 * nth, 73 + 2 * nth);
        let [attack, decay, decay_level, sustain, release] = op.envelope;
        b[at..at + 10].copy_from_slice(&[
            attack,
            decay,
            sustain,
            release,
            decay_level,
            op.level_scaling,
            (op.tremolo as u8) << 6 | op.velocity,
            op.level,
            op.coarse,
            op.rate_scaling << 3 | op.detune,
        ]);
        b[more] = op.shift << 4 | (op.fixed as u8) << 3 | op.range;
        b[more + 1] = op.wave << 4 | op.fine;
    }
    b[40] = (v.lfo_sync as u8) << 6 | v.feedback << 3 | v.algorithm;
    b[41..45].copy_from_slice(&[v.lfo_speed, v.lfo_delay, v.lfo_pitch, v.lfo_level]);
    b[45] = v.pitch_sense << 4 | v.level_sense << 2 | v.lfo_wave;
    b[46] = v.transpose;
    b[47] = v.bend;
    b[48] = (v.mono as u8) << 3 | v.fingered as u8;
    b[49] = v.portamento;
    (b[51], b[52]) = (v.wheel_pitch, v.wheel_level);
    b[57..67].copy_from_slice(format!("{:10}", v.name).as_bytes());
    b[81] = v.reverb;
    b
}

fn message(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut m = vec![
        0xf0,
        0x43,
        0,
        kind,
        (data.len() >> 7) as u8,
        data.len() as u8 & 127,
    ];
    m.extend(data);
    m.extend([data.iter().fold(0u8, |s, b| s.wrapping_sub(*b)) & 127, 0xf7]);
    m
}

#[test]
fn a_dump_is_read_as_it_was_written() {
    let mut voices = vec![Tx81zVoice::default(); VOICES];
    voices[5] = odd();
    let packed: Vec<u8> = voices.iter().flat_map(pack).collect();
    let mut file = message(4, &packed);
    // One voice alone, in its two messages.
    let v = odd();
    let mut vced = vec![0u8; VCED];
    let mut aced = [ACED_IS, &[0; ACED]].concat();
    for (nth, op) in ORDER.into_iter().enumerate() {
        let op = &v.operators[op];
        let [attack, decay, decay_level, sustain, release] = op.envelope;
        vced[13 * nth..13 * nth + 13].copy_from_slice(&[
            attack,
            decay,
            sustain,
            release,
            decay_level,
            op.level_scaling,
            op.rate_scaling,
            0,
            op.tremolo as u8,
            op.velocity,
            op.level,
            op.coarse,
            op.detune,
        ]);
        aced[10 + 5 * nth..15 + 5 * nth].copy_from_slice(&[
            op.fixed as u8,
            op.range,
            op.fine,
            op.wave,
            op.shift,
        ]);
    }
    vced[52..66].copy_from_slice(&[
        v.algorithm,
        v.feedback,
        v.lfo_speed,
        v.lfo_delay,
        v.lfo_pitch,
        v.lfo_level,
        v.lfo_sync as u8,
        v.lfo_wave,
        v.pitch_sense,
        v.level_sense,
        v.transpose,
        v.mono as u8,
        v.bend,
        v.fingered as u8,
    ]);
    (vced[66], vced[71], vced[72]) = (v.portamento, v.wheel_pitch, v.wheel_level);
    vced[77..87].copy_from_slice(b"Odd one   ");
    aced[30] = v.reverb;
    file.extend(message(0x7e, &aced));
    file.extend(message(3, &vced));
    let read = read(&file).unwrap();
    assert_eq!(read.len(), VOICES + 1);
    for i in [5, VOICES] {
        assert_eq!(read[i].name, "Odd one");
        let mut back = Tx81zVoice::from_json(&read[i].voice).unwrap();
        back.name = "Odd one".into();
        assert_eq!(back, v, "voice {i}");
    }
    assert_eq!(
        Tx81zVoice::from_json(&read[0].voice).unwrap(),
        Tx81zVoice::default()
    );
}

#[test]
fn what_is_no_voice_is_refused() {
    // Another maker's, another instrument's, nothing.
    for file in [&b"MThd"[..], &[0xf0, 0x43, 0, 9, 32, 0, 1, 2, 0xf7], &[]] {
        assert_eq!(read(file), Ok(Vec::new()));
    }
    let file = message(4, &pack(&odd()).repeat(VOICES));
    for cut in (6..4_100).step_by(37) {
        assert!(read(&file[..cut]).is_err(), "cut at {cut}");
    }
    for cut in 0..6 {
        assert_eq!(read(&file[..cut]), Ok(Vec::new()), "cut at {cut}");
    }
    // Whatever the bytes are, it ends with an answer, and a voice that comes of it is one.
    let mut x = 7u32;
    for _ in 0..200 {
        let mut file = file.clone();
        for _ in 0..40 {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let at = (x >> 8) as usize % file.len();
            file[at] = (x >> 24) as u8;
        }
        for voice in read(&file).unwrap_or_default() {
            super::super::program(&voice.voice).unwrap();
        }
    }
    for (voice, fault) in [
        (json!({"algorithm": 9}), "goes from 1 to 8"),
        (json!({"algorithms": 1}), "no 'algorithms'"),
        (json!({"operators": [{}, {}]}), "a list of four"),
        (
            json!({"operators": [{}, {}, {"level": 100}, {}]}),
            "operator 3: 'level'",
        ),
    ] {
        let e = Tx81zVoice::from_json(&voice).unwrap_err();
        assert!(e.contains(fault), "{e}");
    }
}

/// A performance of these instruments, `[outputs, voice, lowest, highest, detune, shift, volume]`.
fn a_performance(name: &str, instruments: &[[u8; 7]], alternate: bool) -> Vec<u8> {
    let mut b = vec![0u8; PERFORMANCE];
    for (b, [side, voice, low, high, detune, shift, volume]) in b.chunks_mut(8).zip(instruments) {
        let first = side << 5 | (voice >> 7) << 4 | 4;
        b.copy_from_slice(&[
            first,
            voice & 127,
            1 << 5,
            *low,
            *high,
            *detune,
            *shift,
            *volume,
        ]);
    }
    b[65] = alternate as u8;
    b[66..].copy_from_slice(format!("{name:10}").as_bytes());
    b
}

#[test]
fn a_performance_is_the_voices_it_names() {
    let mut voices = vec![Tx81zVoice::default(); 2 * VOICES];
    for (i, voice) in voices.iter_mut().enumerate() {
        voice.operators[0].level = i as u8;
    }
    let bank =
        |voices: &[Tx81zVoice]| message(4, &voices.iter().flat_map(pack).collect::<Vec<_>>());
    let mut list = vec![a_performance("INIT PERF", &[[3, 0, 0, 127, 7, 24, 99]], false); 32];
    let split = [[1, 3, 0, 59, 9, 12, 99], [2, 40, 60, 127, 7, 24, 50]];
    list[1] = a_performance("Split", &split, true);
    // Voice 129 is in the instrument's fifth bank, and this file has two.
    list[2] = a_performance("Elsewhere", &[[3, 128, 0, 127, 7, 24, 99]], false);
    let performances = message(0x7e, &[PMEM_IS, &list.concat()].concat());
    let file = [
        &performances[..],
        &bank(&voices[..VOICES]),
        &bank(&voices[VOICES..]),
    ]
    .concat();
    let read_back = read(&file).unwrap();
    assert_eq!(read_back.len(), 2 * VOICES + 1);
    let last = read_back.last().unwrap();
    assert_eq!(last.name, "Split");
    assert_eq!(
        last.voice,
        json!({
            "alternate": 1,
            "play": [
                {"voice": voices[3].json(), "high": 59, "detune": 2, "shift": -12, "side": 1},
                {"voice": voices[40].json(), "low": 60, "volume": 50, "side": 2},
            ],
        })
    );
    let back = Performance::from_json(&last.voice).unwrap();
    assert_eq!(back.json(), last.voice);
    assert!(read(&performances).unwrap_err().contains("not in the file"));
}

#[test]
fn a_performance_is_a_program_of_eight_nodes() {
    let voice = json!({"operators": [{"level": 99}, {}, {}, {}], "bend": 7, "transpose": -20});
    let program = |value: Value| super::super::program(&value);
    let two = json!({"play": [{"voice": voice, "volume": 70, "side": 1, "shift": -12}, {"voice": voice}], "alternate": 1});
    let two = program(two).unwrap();
    assert_eq!(
        (&two["patch"], &two["bend"]),
        (&json!("tx81z-eight"), &json!(7))
    );
    let of = |node: &str, key: &str| {
        let set = two["set"].as_array().unwrap().iter();
        let is: Vec<&Value> = set.filter(|s| s[0] == node && s[1] == key).collect();
        assert!(is.len() < 2, "{node} {key} twice");
        is.first().map(|s| s[2].clone())
    };
    for (node, key, value) in [
        ("TX81Z 1", "gain", json!(0.5)),
        ("TX81Z 1", "pan", json!(-1)),
        ("TX81Z 1", "transpose", json!(-20)),
        ("TX81Z 1", "detune_oct", json!(-1)),
        ("TX81Z 2", "turn", json!(2)),
        ("TX81Z 2", "turns", json!(2)),
        ("TX81Z 2", "gain", json!(1.0)),
        ("TX81Z 3", "active", json!(false)),
    ] {
        let is = of(node, key).unwrap();
        match (is.as_f64(), value.as_f64()) {
            (Some(a), Some(b)) => assert!((a - b).abs() < 0.01, "{node} {key}: {a}"),
            _ => assert_eq!(is, value, "{node} {key}"),
        }
    }
    assert_eq!(of("TX81Z 1", "active"), None);
    for (value, fault) in [
        (json!({"play": []}), "one to eight"),
        (json!({"play": [{}]}), "instrument 1: it has no 'voice'"),
        (
            json!({"play": [{"voice": voice, "volume": 100}]}),
            "'volume' goes from 0 to 99",
        ),
        (
            json!({"play": [{"voice": voice}], "alternates": 1}),
            "no 'alternates'",
        ),
    ] {
        let e = program(value).unwrap_err();
        assert!(e.contains(fault), "{e}");
    }
}

/// The level of each side while a key is held, the keys one after another.
fn sides(performance: &Performance, keys: &[u8]) -> Vec<[f32; 2]> {
    let voice = Voice {
        name: "Some".into(),
        voice: performance.json(),
    };
    let bank = super::super::TX81Z.bank_of_voices("", &[voice]).unwrap();
    let sounds = LiveSounds::new().program(0, (0, 0), 0);
    let mut synth =
        MidiSynth::new(&bank, sounds.uses(), 48_000.0, &SynthOptions::default()).unwrap();
    let mut all = Vec::new();
    for &key in keys {
        let (channel, velocity) = (0, 100);
        synth.message(
            0,
            Message::NoteOn {
                channel,
                key,
                velocity,
            },
        );
        let mut sum = [0.0; 2];
        for _ in 0..12_000 / BLOCK {
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            synth.render(&mut left, &mut right);
            for (sum, side) in sum.iter_mut().zip([left, right]) {
                *sum += side.iter().map(|x| x * x).sum::<f32>();
            }
        }
        all.push(sum.map(f32::sqrt));
        synth.message(
            0,
            Message::NoteOff {
                channel,
                key,
                velocity,
            },
        );
        for _ in 0..48_000 / BLOCK {
            synth.render(&mut [0.0; BLOCK], &mut [0.0; BLOCK]);
        }
    }
    all
}

#[test]
fn a_performance_shares_the_keys_and_takes_turns() {
    let mut voice = Tx81zVoice::default();
    voice.operators[0].level = 99;
    voice.operators[0].envelope[4] = 15;
    let on = |side: Side| {
        let mut one = Instrument::of(voice.clone());
        one.side = side;
        one
    };
    let [mut left, mut right] = [on(Side::Left), on(Side::Right)];
    (left.high, right.low) = (59, 60);
    let split = Performance {
        play: vec![left, right],
        alternate: false,
    };
    let heard = |of: [f32; 2]| of.map(|x| x > 0.5);
    // The effects of the bank are a little of both sides.
    let only = |sides: Vec<[f32; 2]>| -> Vec<bool> {
        for [l, r] in &sides {
            assert!(l.max(*r) > 10.0 * l.min(*r), "{l} {r}");
        }
        sides.into_iter().map(|[l, r]| l > r).collect()
    };
    assert_eq!(only(sides(&split, &[59, 60, 48])), [true, false, true]);
    let turns = Performance {
        play: vec![on(Side::Left), on(Side::Right)],
        alternate: true,
    };
    assert_eq!(
        only(sides(&turns, &[60, 60, 72, 60])),
        [true, false, true, false]
    );
    let both = Performance {
        play: vec![on(Side::Left), on(Side::Right)],
        alternate: false,
    };
    assert_eq!(heard(sides(&both, &[60])[0]), [true, true]);
}
