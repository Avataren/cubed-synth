//! How notes begin, follow each other and end, and what is around them.

use super::tests::{cents, db, hz, peak, rms, Rig, TRIANGLE};
use super::*;
use crate::modules::steps::song::Song;

const RATE: f32 = 48_000.0;

/// The largest step between two samples.
fn jump(x: &[f32]) -> f32 {
    (x.windows(2)).fold(0.0, |most, x| most.max((x[1] - x[0]).abs()))
}

/// A note of any envelope ends (what is left in the output's coupling is under -114 dB some 150 ms
/// later) after its key, or before it does if its table closes the gate for good,
/// and then there is nothing at all.
#[test]
fn a_note_ends() {
    for chip in 0..6 {
        for (settings, at_least, at_most) in [
            ("release=0", 0.5, 0.7),
            ("release=5", 0.6, 0.9),
            ("release=9", 1.0, 1.6),
            ("attack=9 release=3 first=9", 0.5, 0.8),
            ("sustain=0 decay=3 release=3 w1_wave=33", 0.05, 0.5),
            (
                "filter=1 cutoff=300 resonance=15 release=2 w1_wave=129",
                0.5,
                0.8,
            ),
            // Struck, and let go of by the table after five frames.
            ("wave_rows=2 w1_frames=5 w2_wave=16 release=3", 0.1, 0.4),
            // Again and again: until the key comes up.
            (
                "wave_rows=2 w1_frames=2 w2_wave=16 w2_frames=2 wave_loop=1 release=3",
                0.5,
                0.8,
            ),
            // Never struck.
            ("w1_wave=16", 0.0, 0.05),
        ] {
            let mut rig = Rig::new(RATE, &format!("{TRIANGLE} chip={chip} {settings}"));
            let keys = [(0.0, 0.5, 220.0, 1.0)];
            let mut ended = None;
            while rig.clock < 3 * RATE as usize {
                let x = rig.play(0.001, &keys);
                let sounds = rig.node.keeps_sounding();
                match ended {
                    None if !sounds => ended = Some(rig.clock as f32 / RATE),
                    Some(at) => {
                        assert_eq!(peak(&x), 0.0, "{chip} {settings}: heard after {at} s");
                        assert!(!sounds);
                    }
                    _ => {}
                }
            }
            let at = ended.unwrap_or(9.0);
            assert!(
                (at_least..at_most).contains(&at),
                "{chip} {settings}: {at} s"
            );
        }
    }
}

/// Nothing is heard of a note's beginning and end but the note: neither the volume nor the filter that
/// is switched, nor a level that stands. A held note has no level of its own.
#[test]
fn it_does_not_click() {
    for chip in 0..6 {
        for filter in 0..8 {
            let set = format!("chip={chip} filter={filter} resonance=15 cutoff=700 first=9");
            let mut rig = Rig::new(RATE, &format!("{set} osc1=0 sustain=15"));
            let x = rig.play(1.0, &[(0.01, 0.5, 220.0, 1.0), (0.6, 0.8, 440.0, 1.0)]);
            assert_eq!(peak(&x), 0.0, "{set}: a note that is not heard");

            // A note that comes slowly and goes slowly: no step in it is larger than those in its
            // middle.
            let mut rig = Rig::new(RATE, &format!("{TRIANGLE} {set} attack=8 release=8"));
            let x = rig.play(1.4, &[(0.01, 0.5, 220.0, 1.0)]);
            let at = |seconds: f32| (seconds * RATE) as usize;
            let middle = jump(&x[at(0.3)..at(0.45)]);
            let (begins, ends) = (jump(&x[..at(0.06)]), jump(&x[at(0.9)..]));
            assert!(begins < 0.7 * middle, "{set}: {begins} beside {middle}");
            assert!(ends < 0.7 * middle, "{set}: {ends} beside {middle}");
            let level = rms(&x[at(0.3)..at(0.45)]);
            let stands = x[at(0.3)..at(0.45)].iter().sum::<f32>() / at(0.15) as f32;
            assert!(stands.abs() < 0.02 * level, "{set}: {stands} of {level}");
        }
    }
}

/// A note on a voice that still sounds begins from nothing without a click; as the chip does it, its
/// envelope goes on from where it is; after the hard restart it comes two frames late, and its key
/// comes up as much later.
#[test]
fn a_voice_that_sounds_begins_again() {
    let keys = [(0.0, 0.5, 220.0, 1.0), (0.3, 0.5, 330.0, 1.0)];
    let at = |seconds: f32| (seconds * RATE) as usize;
    let play = |restart: u8, more: &str| {
        let mut rig = Rig::new(RATE, &format!("{TRIANGLE} restart={restart} {more}"));
        rig.play(1.0, &keys)
    };
    // With an attack of 38 ms and more: silence, then up.
    let x = play(0, "attack=5");
    let plain = jump(&x[at(0.1)..at(0.29)]);
    assert!(jump(&x[at(0.295)..at(0.31)]) < 1.05 * plain, "it clicks");
    let (before, after) = (rms(&x[at(0.2)..at(0.29)]), rms(&x[at(0.303)..at(0.306)]));
    assert!(after < 0.2 * before, "{after} beside {before}");
    assert!(rms(&x[at(0.4)..at(0.5)]) > 0.9 * before);
    // Struck three times within that time it does not click either.
    let mut rig = Rig::new(RATE, &format!("{TRIANGLE} attack=5"));
    let fast = [keys[0], (0.3, 0.9, 330.0, 1.0), (0.3008, 0.9, 247.0, 1.0)];
    let x = rig.play(0.5, &fast);
    assert!(jump(&x[at(0.295)..at(0.31)]) < 1.05 * plain, "it clicks");

    let x = play(1, "attack=5");
    let after = rms(&x[at(0.303)..at(0.336)]);
    assert!(after > 0.9 * before, "{after} beside {before}");

    let x = play(2, "attack=0");
    let late = 2.0 / 50.1245;
    for (from, to, sounds) in [
        (0.2, 0.3, true),
        // (The envelope's counter may have to go round first, which takes 33 ms: why there are two.)
        (0.3 + late - 0.0005, 0.3 + late, false),
        (0.3 + late + 0.006, 0.36, true),
        (0.5, 0.5 + late - 0.001, true),
        (0.5 + late + 0.045, 0.7, false),
    ] {
        // (A level that sinks makes small steps, whatever it is.)
        let is = jump(&x[at(from)..at(to)]) / plain;
        assert!((is > 0.8) == sounds, "{from} to {to}: {is}");
        assert!(sounds || is < 0.2, "{from} to {to}: {is}");
    }
}

/// Another chip under a note that sounds is no click.
#[test]
fn the_chip_changes_under_a_note() {
    let keys = [(0.0, 9.0, 110.0, 1.0)];
    for (from, to) in [(0, 1), (1, 0), (1, 5), (2, 0)] {
        for more in ["", "filter=1 cutoff=900"] {
            let mut rig = Rig::new(RATE, &format!("{TRIANGLE} chip={from} {more}"));
            let mut x = rig.play(0.3, &keys);
            let plain = jump(&x[9_600..]);
            let at = x.len();
            rig.set(&format!("chip={to}"));
            x.extend(rig.play(0.3, &keys));
            let is = jump(&x[at - 10..at + 1_000]) / plain;
            assert!(
                is < 4.0,
                "{from} to {to} {more}: {is} times the wave's own step"
            );
            assert!(peak(&x[at + 9_600..]) > 0.5, "{from} to {to}: it goes on");
        }
    }
}

/// A key that comes up in the silence of a hard restart leaves a note as long as it was down, and one
/// that ends, also where the song's tempo changes meanwhile and with it the length of that silence.
#[test]
fn a_key_let_go_before_its_note_begins_ends_it_all_the_same() {
    // (On the chip whose waves are centred, and without a slow decay that would hold up the release.)
    let set = format!("{TRIANGLE} chip=1 decay=0 restart=2 tempo_sync=1 beat_frames=24");
    // (Frames of 960 samples, and from 15 000 on, with 360 to go in the first silent one, longer
    // ones. The second key is down from 14 400 on for 480.)
    let keys = [(0.0, 0.5, 220.0, 1.0), (0.3, 0.31, 330.0, 1.0)];
    for (bpm, frame) in [(125.0, 960), (100.0, 1_200), (30.0, 3_840)] {
        let from = 15_000 + 360 * frame / 960 + frame;
        let mut rig = Rig::new(RATE, &set);
        rig.song = Some(Song::new(RATE, 125.0).then(15_000, bpm, None));
        let x = rig.play(1.0, &keys);
        assert!(!rig.node.keeps_sounding(), "at {bpm} it hangs");
        let loud = |x: &f32| x.abs() > 0.05;
        assert!(
            !x[from - 100..from].iter().any(loud),
            "at {bpm}: before {from}"
        );
        let ends = x.iter().rposition(loud).unwrap();
        // (And the 6 ms of its release.)
        assert!(
            (400..900).contains(&(ends - from)),
            "at {bpm}: {from} to {ends}"
        );
    }
}

/// After a silence a voice sleeps and its oscillators stand still: from the same sample on, in
/// whatever pieces the sound is asked for, or the next note would not be the same.
#[test]
fn any_block_is_the_same_after_a_silence() {
    // (One that fades, and one that ends without a waveform while its envelope is still open.)
    let sets = [
        "w1_wave=33 release=2",
        "w1_wave=33 w1_frames=2 w2_wave=17 w2_frames=2 w3_wave=1 wave_rows=3 decay=3 release=4",
    ];
    for set in sets {
        let keys = [
            (0.01, 0.1, 220.0, 1.0),
            (0.4, 0.5, 331.0, 0.8),
            (0.8, 0.9, 147.0, 1.0),
        ];
        let play = |block: usize| Rig::with(RATE, block, 1, set).play(1.0, &keys);
        let whole = play(128);
        assert!(
            whole[36_000..38_000].iter().all(|x| *x == 0.0),
            "{set}: it slept"
        );
        for block in [1, 7, 64, 1_000] {
            let same = play(block).iter().zip(&whole).position(|(a, b)| a != b);
            assert_eq!(same, None, "{set}, blocks of {block}");
        }
    }
}

/// It does not matter in what pieces the sound is asked for.
#[test]
fn any_block_is_the_same() {
    let set = "w1_wave=33 w1_frames=3 w2_wave=65 w2_note=12 w2_slide=-40 wave_rows=2 wave_loop=1 \
               pulse_rows=2 pulse_loop=1 p1_to=900 p1_frames=9 p2_frames=9 filter=1 vibrato=30 \
               vibrato_delay=2 osc2=1 osc2_steps=20 pitch_steps=0 restart=2 release=8 first=9";
    let keys = [
        (0.0, 0.2, 220.0, 0.5),
        (0.15, 0.31, 330.0, 1.0),
        (0.4, 0.45, 98.0, 0.7),
    ];
    let play = |block: usize| {
        let mut rig = Rig::with(RATE, block, 5, set);
        rig.wires = vec![(PortId::DetuneMod, |at| (at * 40.0).sin())];
        rig.play(0.8, &keys)
    };
    let whole = play(128);
    for block in [1, 7, 64, 1000] {
        let x = play(block);
        let n = x.len().min(whole.len());
        let apart =
            (x[..n].iter().zip(&whole)).fold(0.0f32, |most, (a, b)| most.max((a - b).abs()));
        assert!(apart < 1e-5, "{block}: {apart}");
    }
}

/// At every rate the same level and the same pitch.
#[test]
fn any_rate_is_the_same_note() {
    let play = |rate: f32| {
        let mut rig = Rig::new(rate, &format!("{TRIANGLE} filter=1 cutoff=600"));
        let x = rig.play(0.4, &[(0.0, 9.0, 220.0, 1.0)]);
        let x = &x[(0.1 * rate) as usize..];
        (db(rms(x)), hz(x, rate))
    };
    let meant = play(48_000.0);
    for rate in [22_050.0, 44_100.0, 96_000.0, 192_000.0, 384_000.0] {
        let is = play(rate);
        assert!(
            (is.0 - meant.0).abs() < 0.3,
            "{rate}: {is:?}, not {meant:?}"
        );
        assert!(
            cents(is.1, meant.1).abs() < 0.5,
            "{rate}: {is:?}, not {meant:?}"
        );
    }
}

/// A softer key is softer and, as set, darker; the cutoff goes with the key.
#[test]
fn velocity_and_the_key_reach_the_sound() {
    let play = |set: &str, hz: f32, velocity: f32| {
        let set = format!("w1_wave=33 sustain=15 attack=0 chip=1 filter=1 cutoff=900 {set}");
        let mut rig = Rig::new(RATE, &set);
        let x = rig.play(0.5, &[(0.0, 9.0, hz, velocity)]);
        let cutoff = rig.node.core.cutoff_hz();
        (db(rms(&x[9_600..])), cutoff)
    };
    let hard = play("velocity=0.5", 220.0, 1.0);
    let soft = play("velocity=0.5", 220.0, 0.5);
    assert!((hard.0 - soft.0 - 6.02).abs() < 0.05, "{hard:?} {soft:?}");
    assert_eq!(hard.1, soft.1);
    let soft = play("velocity=0 vel_cutoff=0.5", 220.0, 0.6);
    assert!((hard.1 / soft.1).log2() - 1.0 < 0.02, "{hard:?} {soft:?}");
    let high = play("tracking=1", 440.0, 1.0);
    assert!((high.1 / hard.1).log2() - 1.0 < 0.02, "{hard:?} {high:?}");
}

/// A frame is a part of the song's beat, and its length changes with the tempo where the song's does.
#[test]
fn it_keeps_time_with_the_song() {
    // Six frames a beat, at 120 and then 60 beats a minute: rows of 1/12 and 1/6 of a second.
    let set = format!("{TRIANGLE} tempo_sync=1 beat_frames=6 wave_rows=2 w2_note=12 wave_loop=1");
    let mut rig = Rig::new(RATE, &set);
    rig.song = Some(Song::new(RATE, 120.0).then(28_000, 60.0, None));
    let x = rig.play(2.0, &[(0.0, 9.0, 440.0, 1.0)]);
    // The seventh row, from 24 000 on, is half through in time and has 4 000 frames to go: twice.
    let mut turns: Vec<usize> = (0..7).map(|row| 4_000 * row).collect();
    turns.extend((0..7).map(|row| 28_000 + 8_000 * row));
    for (row, turn) in turns.windows(2).enumerate() {
        let is = hz(&x[turn[0] + 200..turn[1] - 40], RATE);
        let meant = [440.0, 880.0][row % 2];
        assert!(cents(is, meant).abs() < 8.0, "row {row}: {is} Hz");
    }
}

/// What comes in is heard, through the filter, and is over when it is; nothing hangs on it.
#[test]
fn it_is_a_filter_for_anything() {
    let play = |set: &str| {
        let mut rig = Rig::new(RATE, &format!("osc1=0 cutoff=400 chip=1 {set}"));
        let tone = |at: f32| {
            if at < 0.5 {
                (at * 440.0 * std::f32::consts::TAU).sin()
            } else {
                0.0
            }
        };
        rig.wires = vec![(PortId::AudioInput0, tone)];
        let x = rig.play(1.0, &[(0.1, 0.3, 220.0, 1.0)]);
        assert!(!rig.node.keeps_sounding());
        assert_eq!(peak(&x[40_000..]), 0.0, "{set}");
        db(rms(&x[4_800..24_000]))
    };
    // As loud as it came where nothing is in its way.
    let plain = play("filter=0");
    assert!((plain + 3.0).abs() < 0.3, "{plain} dB");
    let (low, high) = (play("filter=1 resonance=0"), play("filter=4 resonance=0"));
    assert!((low + 3.0).abs() < 1.5, "{low} dB");
    assert!(high < low - 20.0, "{high} beside {low} dB");
    assert!(play("filter=0 input=0.5") < plain - 5.5);
}

/// A bend goes with the frames, or as smoothly as it comes.
#[test]
fn the_pitch_steps_or_flows() {
    let steps = |set: &str| {
        let mut rig = Rig::with(RATE, 16, 3, &format!("{TRIANGLE} {set}"));
        rig.wires = vec![(PortId::DetuneMod, |at| 4.0 * at)];
        let mut registers = Vec::new();
        for _ in 0..1_500 {
            rig.play(1e-6, &[(0.0, 9.0, 1_000.0, 1.0)]);
            registers.push(rig.node.core.written(0).0);
        }
        registers.dedup();
        registers.len()
    };
    let (frames, flows) = (steps(""), steps("pitch_steps=0"));
    assert!((25..=27).contains(&frames), "{frames}");
    assert!(flows > 300, "{flows}");
}

/// A key above the chip's highest note sounds an octave lower, and when the pitch comes down from there
/// it is right again; a bend across that note does not leap.
#[test]
fn it_comes_down_from_above_the_chips_highest_note() {
    let play = |wire: fn(f32) -> f32| {
        let mut rig = Rig::new(RATE, TRIANGLE);
        rig.wires = vec![(PortId::DetuneMod, wire)];
        let mut out = Vec::new();
        for _ in 0..80 {
            rig.play(0.01, &[(0.0, 9.0, 4_186.0, 1.0)]);
            out.push(f64::from(rig.node.core.written(0).0) * 985_248.0 / 16_777_216.0);
        }
        out
    };
    let far = play(|at| if at < 0.4 { 0.0 } else { -36.0 });
    assert!(cents(far[20], 2_093.0).abs() < 1.0, "{} Hz", far[20]);
    assert!(cents(far[70], 523.25).abs() < 1.0, "{} Hz", far[70]);
    let bent = play(|at| -4.0 * at);
    assert!(cents(bent[79], 2_093.0) < -250.0, "{} Hz", bent[79]);
    let most = (bent.windows(2)).fold(0.0f64, |most, x| most.max(cents(x[1], x[0]).abs()));
    assert!(most < 20.0, "a leap of {most} cents");
}

/// The registers of a note, as they are told to somebody who compares.
#[test]
fn the_registers_are_told() {
    let set = [
        ("w1_slide", 10.0),
        ("release", 3.0),
        ("first", 9.0),
        ("pulse", 2048.0),
    ];
    let frames = registers(&set, 440.0, 4, 6);
    let of = |frame: &[u8; 25]| (u16::from_le_bytes([frame[0], frame[1]]), frame[4]);
    let a4 = (440.0 * 16_777_216.0 / 985_248.0f64).round() as u16;
    let meant = [(0, 9), (0, 65), (0, 65), (0, 65), (0, 64), (0, 64)];
    assert_eq!(meant.map(|(slid, control)| (a4 + slid, control)), {
        let mut all = [(0, 0); 6];
        all.iter_mut().zip(&frames).for_each(|(to, x)| *to = of(x));
        all
    });
    assert_eq!((frames[1][3], frames[1][6], frames[1][24]), (8, 0xA3, 15));
}

/// Every setting is heard, those of the last rows of the tables too: another value of it makes another
/// sound of a voice in which all of them have something to do.
#[test]
fn every_setting_is_heard() {
    let mut all = String::from(
        "first=9 decay=3 sustain=9 filter=1 cutoff=500 resonance=9 filtered=2 tracking=0.5 \
         vel_cutoff=0.5 velocity=0.5 vibrato=20 vibrato_frames=3 vibrato_delay=1 \
         osc2=1 osc2_semi=7 osc2_steps=9 osc2_pulse=100 osc3=2 osc3_semi=-12 osc3_wave=65 \
         wave_rows=24 wave_loop=1 pulse_rows=8 pulse_loop=1 filter_rows=8 filter_loop=1 chip=1",
    );
    for row in 1..=24 {
        let note = [0, 4, 7][row % 3];
        all += &format!(" w{row}_wave=65 w{row}_note={note} w{row}_frames=2 w{row}_slide=5");
    }
    for row in 1..=8 {
        let to = [300, -300][row % 2];
        all += &format!(" p{row}_to={to} p{row}_frames=4 f{row}_to={to} f{row}_frames=4");
    }
    let keys = [(0.0, 1.05, 220.0, 0.6), (1.0, 1.1, 330.0, 1.0)];
    let play = |more: &str| {
        let mut rig = Rig::new(RATE, &format!("{all} {more}"));
        rig.wires = vec![(PortId::AudioInput0, |at| (at * 3_000.0).sin())];
        rig.play(1.2, &keys)
    };
    let plain = play("");
    let mut unheard = Vec::new();
    for param in SidVoice::SPEC.params {
        // What a setting only matters with.
        let with = match param.key {
            // (The host's, before the node.)
            "active" => continue,
            "beat_frames" => "tempo_sync=1",
            "osc2_wave" => "osc2=2",
            "osc3_steps" | "osc3_pulse" => "osc3=1",
            _ => "",
        };
        let before = if with.is_empty() { &plain } else { &play(with) };
        let differs = [param.min, param.max, param.min + 1.0].iter().any(|value| {
            let x = play(&format!("{with} {}={value}", param.key));
            let apart = (x.iter().zip(before)).map(|(a, b)| (a - b).abs());
            apart.fold(0.0, f32::max) > 0.01
        });
        if !differs {
            unheard.push(param.key);
        }
    }
    assert!(unheard.is_empty(), "{unheard:?}");
}
