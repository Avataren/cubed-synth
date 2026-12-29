//! The node as a synth plays it.

use std::f64::consts::TAU;

use cubed_opl::Chip;

use super::*;
use crate::graph::{ModulationSource, ModulationTransformation, ModulationType};
use crate::modules::steps::song::Song;

const RATE: f32 = 48_000.0;

/// What is played: at each frame it is told of, a key (Hz and velocity) or none.
struct Rig {
    node: OplVoice,
    song: Song,
    block: usize,
    at: usize,
    hz: f32,
    velocity: f32,
    down: bool,
}

/// Two operators of which only the second is heard: a sine that stands.
const SINE: &str = "op1_level=0 op2_sustain=15 op2_release=15 velocity=0";

impl Rig {
    fn at_rate(rate: f32, settings: &str) -> Rig {
        let mut rig = Rig {
            node: OplVoice::new(&Context {
                sample_rate: rate,
                block_size: 128,
                seed: 3,
            }),
            song: Song::new(rate, 120.0),
            block: 128,
            at: 0,
            hz: 220.0,
            velocity: 1.0,
            down: false,
        };
        rig.set(settings);
        rig
    }

    fn new(settings: &str) -> Rig {
        Rig::at_rate(RATE, &format!("gain=1 {settings}"))
    }

    fn set(&mut self, settings: &str) {
        for word in settings.split_whitespace() {
            let (key, value) = word.split_once('=').unwrap();
            let index = OplVoice::SPEC.param_index(key).expect(key);
            let value: f32 = value.parse().unwrap();
            assert_eq!(PARAMS[index].sanitize(value), value, "{key}");
            self.node.set_param(index, value);
        }
    }

    fn on(&mut self, note: f32) -> &mut Rig {
        self.hz = hz(note);
        self.down = true;
        self
    }

    fn off(&mut self) -> &mut Rig {
        self.down = false;
        self
    }

    fn frames(&mut self, frames: usize) -> [Vec<f32>; 2] {
        let mut out = [Vec::new(), Vec::new()];
        while out[0].len() < frames {
            let n = self.block.min(frames - out[0].len());
            self.node.note(&Note {
                frequency: &[],
                key: None,
                count: 0,
                beat: self.song.beat(self.at, n),
                touch: Default::default(),
                phrase: Default::default(),
            });
            let ports = [
                (PortId::GlobalFrequency, self.hz),
                (PortId::CombinedGate, self.down as u8 as f32),
                (PortId::GlobalVelocity, self.velocity),
            ];
            let buffers = ports.map(|(port, value)| (port, vec![value; n]));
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
            let mut sides = [vec![0.0; n], vec![0.0; n]];
            let mut outputs = Outputs::new();
            let [l, r] = &mut sides;
            outputs.insert(PortId::AudioOutput0, l);
            outputs.insert(PortId::AudioOutput1, r);
            self.node.render(&inputs, &mut outputs, n);
            self.at += n;
            for (all, side) in out.iter_mut().zip(sides) {
                all.extend(side);
            }
        }
        out
    }

    /// The left side for so many seconds.
    fn play(&mut self, seconds: f64) -> Vec<f32> {
        let [left, _] = self.frames((seconds * self.song.rate as f64).round() as usize);
        left
    }
}

fn hz(note: f32) -> f32 {
    440.0 * ((note - 69.0) / 12.0).exp2()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, s| m.max(s.abs()))
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

/// How far the tone in `x` is from `hz`, in cents: by how its phase moves from the first half to the
/// second.
fn cents(x: &[f32], hz: f64, rate: f64) -> f64 {
    let half = x.len() / 2;
    let turn = |x: &[f32], from: usize| {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in x.iter().enumerate() {
            let w = 0.5 - 0.5 * (TAU * i as f64 / x.len() as f64).cos();
            let at = TAU * hz * (from + i) as f64 / rate;
            re += w * *v as f64 * at.cos();
            im -= w * *v as f64 * at.sin();
        }
        im.atan2(re) / TAU
    };
    let mut moved = turn(&x[half..2 * half], half) - turn(&x[..half], 0);
    moved -= moved.round();
    1200.0 * (1.0 + moved * rate / half as f64 / hz).log2()
}

/// Every key the chip reaches, its first periods and held, at the rates there are.
#[test]
fn it_is_in_tune_from_the_first_period_on() {
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        let mut worst = (0.0f64, 0.0f64);
        for note in 12..=114 {
            let mut rig = Rig::at_rate(rate, SINE);
            let x = rig.on(note as f32).play(0.7);
            let hz = hz(note as f32) as f64;
            // Eight periods from the start (after the filter's delay), and a third of a second later.
            let first = ((8.0 / hz * rate as f64) as usize).max(400);
            let start = cents(&x[16..16 + first], hz, rate as f64);
            let held = cents(&x[x.len() - x.len() / 2..], hz, rate as f64);
            println!("{rate} {note}: {start:.2} {held:.2}");
            worst = (worst.0.max(start.abs()), worst.1.max(held.abs()));
        }
        println!("{rate}: {worst:?} cents at the most");
        assert!(worst.0 < 4.0 && worst.1 < 2.7, "{rate}: {worst:?} cents");
    }
}

#[test]
fn a_note_ends_and_costs_nothing_then() {
    for settings in [
        SINE,
        "",
        "mode=1 connection=1 connection2=1",
        "mode=2 second_semi=7 pan=1 pan2=2",
        "drum=1",
        "drum=2",
        "drum=3",
        "drum=4",
        "drum=5",
        "chip=1",
        // No release at all.
        "op2_release=0",
        "op2_attack=0 op2_release=0",
        "op2_level=0 op2_release=0",
    ] {
        let mut rig = Rig::new(settings);
        rig.on(60.0).play(0.3);
        assert!(rig.node.keeps_sounding() || settings.contains("attack=0"));
        let x = rig.off().play(4.0);
        assert!(!rig.node.keeps_sounding(), "{settings} hangs");
        let end = x.iter().rposition(|x| *x != 0.0).unwrap_or(0);
        println!("{settings}: {} ms", end * 1000 / RATE as usize);
        // It is not cut off.
        assert!(x[end].abs() < 1e-4, "{settings}: {}", x[end]);
    }
    // One that does not hold is over under the key.
    let mut rig = Rig::new("op2_hold=0 op2_decay=8 op2_sustain=8 op2_release=8");
    let x = rig.on(60.0).play(2.0);
    assert!(peak(&x) > 0.3 && !rig.node.keeps_sounding());
    assert_eq!(peak(&rig.off().play(0.1)), 0.0);
    assert!(peak(&rig.on(60.0).play(0.1)) > 0.3, "and struck again");
}

/// So many tones, each in its own stretch of the same length: how far each is from its note.
fn off_by(x: &[f32], stretch: usize, notes: &[f32]) -> f64 {
    let each = x.chunks(stretch).zip(notes);
    let off = each.map(|(x, note)| {
        // (Without the edges, where the one before still runs through the filter.)
        let x = &x[stretch / 8..stretch - stretch / 8];
        cents(x, hz(*note) as f64, RATE as f64).abs()
    });
    off.fold(0.0, f64::max)
}

#[test]
fn a_table_steps_in_its_own_time_or_the_songs() {
    let table = "rows=3 loop=1 a2_note=4 a3_note=7 a1_steps=5 a2_steps=5 a3_steps=5";
    let notes = [57.0, 61.0, 64.0, 57.0, 61.0, 64.0];
    // 50 steps a second: 4800 frames a row.
    let x = Rig::new(&format!("{SINE} {table}")).on(57.0).play(0.6);
    let off = off_by(&x, 4800, &notes);
    assert!(off < 3.0, "{off} cents");
    // 120 beats a minute of 10 steps, struck wherever it is; then twice as fast from frame 24 000 on.
    let synced = format!("{SINE} {table} tempo_sync=1 beat_steps=10");
    let mut rig = Rig::new(&synced);
    rig.song = Song::new(RATE, 120.0).then(24_000, 240.0, None);
    rig.play(0.2);
    let x = rig.on(57.0).play(0.7);
    // 2400 frames a step until the tempo turns, 6 steps in, and 1200 after that.
    assert!(off_by(&x[..12_000], 12_000, &notes[..1]) < 3.0);
    let off = off_by(&x[14_400 + 4 * 1200..], 6000, &[64.0, 57.0]);
    assert!(off < 3.0, "{off} cents");
}

#[test]
fn rows_and_fixed_notes_are_the_notes_they_say() {
    // The second row is C-4 whatever key it is, the third leaves the note as it is.
    let table = "rows=3 a1_note=12 a2_note=48 a2_as=1 a3_as=2 a3_note=30 a1_steps=5 a2_steps=5";
    let x = Rig::new(&format!("{SINE} {table}")).on(50.0).play(0.4);
    assert!(off_by(&x, 4800, &[62.0, 60.0, 60.0, 60.0]) < 3.0);
    // A drum has one note, which the node's own tuning still moves.
    let x = Rig::new(&format!("{SINE} fixed_note=69 detune_semi=2"))
        .on(37.0)
        .play(0.2);
    assert!(off_by(&x, 4800, &[71.0; 2]) < 3.0);
    // What a row does to the modulation is heard while it stands.
    let bent = "op1_level=30 op2_sustain=15 rows=2 a1_mod=33 a1_steps=5";
    let x = Rig::new(bent).on(45.0).play(0.2);
    let highs = |x: &[f32]| rms(&x.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>());
    assert!(highs(&x[..4800]) > 2.0 * highs(&x[4800..]));
}

#[test]
fn two_voices_go_to_their_sides_and_an_opl2_has_one() {
    let two = format!("{SINE} mode=2 op3_level=0 op4_sustain=15 second_semi=7 pan=1 pan2=2");
    let sides = Rig::new(&two).on(57.0).frames(24_000);
    for (side, note) in sides.iter().zip([57.0, 64.0]) {
        assert!(off_by(side, 24_000, &[note]) < 3.0);
        assert!((0.3..0.36).contains(&rms(&side[1000..])), "{}", rms(side));
    }
    let [left, right] = Rig::new(&format!("{two} chip=1")).on(57.0).frames(24_000);
    assert_eq!(left, right);
    assert!((0.45..0.52).contains(&rms(&left[1000..])), "both in one");
}

/// The LFOs of one chip are the same for all its voices, whenever each was struck.
#[test]
fn the_tremolo_of_a_chord_is_in_step() {
    let trembles = format!("{SINE} op2_tremolo=1 deep_tremolo=1");
    let loudness = |wait: f64, note: f32| {
        let mut rig = Rig::new(&trembles);
        rig.play(wait);
        let x = rig.on(note).play(1.5 - wait);
        let x = &x[x.len() - 48_000..];
        x.chunks(1200).map(rms).collect::<Vec<_>>()
    };
    let (one, other) = (loudness(0.0, 60.0), loudness(0.27, 67.0));
    let ends = |x: &[f64]| {
        x.iter()
            .fold((9.0f64, 0.0f64), |e, x| (e.0.min(*x), e.1.max(*x)))
    };
    let (low, high) = ends(&one);
    assert!(
        (1.55..1.75).contains(&(high / low)),
        "{low} to {high}: 4.8 dB"
    );
    for (a, b) in one.iter().zip(&other) {
        assert!((a / b - 1.0).abs() < 0.04, "{one:?} {other:?}");
    }
}

#[test]
fn the_velocity_moves_levels_in_the_steps_of_the_register() {
    let loud = |settings: &str, velocity: f32| {
        let mut rig = Rig::new(settings);
        rig.velocity = velocity;
        rms(&rig.on(57.0).play(0.3)[4800..])
    };
    let db = |settings: &str| 20.0 * (loud(settings, 0.5) / loud(settings, 1.0)).log10();
    // Half of 63 steps of 0.75 dB, rounded, as the drivers did; and half of that.
    let sine = "op1_level=0 op2_sustain=15";
    assert!((db(&format!("{sine} velocity=1")) + 24.0).abs() < 0.8);
    assert!((db(&format!("{sine} velocity=0.5")) + 12.0).abs() < 0.8);
    assert_eq!(db(&format!("{sine} velocity=0")), 0.0);
}

#[test]
fn the_players_vibrato_sets_in_when_it_is_told_to() {
    let swings = format!("{SINE} vibrato=50 vibrato_rate=5 vibrato_delay=0.5");
    let x = Rig::new(&swings).on(81.0).play(1.0);
    // Its pitch in stretches of 20 ms, ten in a round.
    let off = |x: &[f32]| cents(x, hz(81.0) as f64, RATE as f64);
    let pitch: Vec<f64> = x.chunks(960).map(off).collect();
    assert!(pitch[1..25].iter().all(|c| c.abs() < 3.0), "{pitch:?}");
    let most = pitch[25..].iter().fold(0.0f64, |m, c| m.max(*c));
    let least = pitch[25..].iter().fold(0.0f64, |m, c| m.min(*c));
    assert!((43.0..53.0).contains(&most) && (-53.0..-43.0).contains(&least));
    assert!(pitch[26] > 20.0, "up first: {pitch:?}");
}

/// However the time is cut into blocks, and wherever in one a key moves.
#[test]
fn the_blocks_are_not_heard() {
    for settings in [
        "vibrato=30 vibrato_delay=0.01 rows=3 loop=1 a2_note=4 a3_note=7 op2_tremolo=1",
        "mode=2 second_semi=7 pan=1 pan2=2 tempo_sync=1 rows=2 loop=1 a2_mod=20",
        "mode=1 feedback=5 op1_vibrato=1 deep_vibrato=1 op4_release=9",
        "drum=2 op1_release=6",
        "drum=5 op1_release=6 chip=1",
    ] {
        let play = |block: usize| {
            let mut rig = Rig::new(settings);
            rig.block = block;
            let mut all = [Vec::new(), Vec::new()];
            for (note, on, off) in [(57.0, 5000, 77), (60.0, 3333, 5000), (64.0, 1, 1)] {
                for part in [rig.on(note).frames(on), rig.off().frames(off)] {
                    all.iter_mut().zip(part).for_each(|(all, x)| all.extend(x));
                }
            }
            all
        };
        let whole = play(128);
        for block in [1, 37, 100] {
            assert!(play(block) == whole, "{settings} in blocks of {block}");
        }
    }
}

/// A key on a voice that still sounds: the wave begins anew and the envelope goes up from where it
/// is, as on the chip, whatever the host's rate and however short the key was up.
#[test]
fn a_repeated_note_begins_where_the_last_one_is() {
    for rate in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        let slow = format!("gain=1 {SINE} op2_attack=5 op2_decay=0");
        let mut rig = Rig::at_rate(rate, &slow);
        let first = rig.on(69.0).play(0.8);
        rig.off().frames(1);
        let again = rig.on(69.0).play(0.8);
        let start = |x: &[f32]| peak(&x[..(0.01 * rate) as usize]);
        assert!(start(&first) < 0.02, "{rate}: {}", start(&first));
        assert!(start(&again) > 0.35, "{rate}: {}", start(&again));
    }
}

/// The registers the node writes for a key, on the whole chip and on a voice of their own: so many
/// samples until the key comes up and after it.
fn on_the_chip(rig: &Rig, down: usize, up: usize) -> Vec<i16> {
    let registers = rig.node.voice.registers();
    let (mut chip, mut voice) = (Chip::new(), Voice::new());
    chip.write(0x105, 1);
    chip.write(0x08, (registers.note_select as u8) << 6);
    chip.write(0xbd, registers.depth);
    for (op, offset) in registers.ops.iter().zip([0, 3]) {
        for (byte, register) in op.iter().zip([0x20, 0x40, 0x60, 0x80, 0xe0]) {
            chip.write(register + offset, *byte);
        }
    }
    let [low, high] = registers.pitch[0].to_le_bytes();
    chip.write(0xc0, registers.channels[0] | 0x30);
    chip.write(0xa0, low);
    chip.write(0xb0, high | 0x20);
    voice.set(registers);
    voice.key_on();
    let mut played = vec![0; down + up];
    let (held, let_go) = played.split_at_mut(down);
    voice.render(held, None);
    voice.key_off();
    voice.render(let_go, None);
    for (i, x) in played.iter().enumerate() {
        if i == down {
            chip.write(0xb0, high);
        }
        assert_eq!(chip.clock_sample().0, *x, "sample {i}");
    }
    played
}

/// Register 0x08: on every key, with envelopes that get faster up the keys.
#[test]
fn the_keyboard_split_is_the_chips_on_every_key() {
    let ends = |note: i32, split: u8| {
        let mut rig = Rig::new(&format!(
            "note_select={split} op1_ksr=1 op2_ksr=1 op1_decay=6 op1_sustain=0 op2_hold=0 \
             op2_decay=7 op2_sustain=8 op2_release=5 velocity=0"
        ));
        rig.on(note as f32).frames(64);
        assert_eq!(rig.node.voice.registers().note_select, split == 1);
        let x = on_the_chip(&rig, 30_000, 20_000);
        // How long it takes to fall under a 64th of its loudest.
        x.iter().rposition(|x| x.abs() > 128).unwrap() as f64
    };
    for note in 12..=114 {
        // With it C to F sharp are a step ahead, and G to B a step behind: a step is 14 to 25 % of the
        // time.
        let ratio = ends(note, 1) / ends(note, 0);
        let ahead = note % 12 < 7;
        // (At the top the envelopes are as fast as they get.)
        if note < 96 {
            assert!(
                if ahead { ratio < 0.95 } else { ratio > 1.05 },
                "{note}: {ratio}"
            );
        }
    }
    // Envelopes that are alike on all keys do not know of it.
    let same = |split: u8| {
        let mut rig = Rig::new(&format!("note_select={split}"));
        rig.on(43.0).play(0.5)
    };
    assert!(same(0) == same(1));
}
