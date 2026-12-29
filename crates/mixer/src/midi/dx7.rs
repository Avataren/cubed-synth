//! The sounds of a Yamaha DX7, played by the `fm6` node, which has the instrument's own
//! numbers: a voice is taken over setting by setting, nothing is fitted by ear.
//!
//! What a DX7 sends and takes is a dump: 32 voices of 128 bytes (a cartridge or the memory of
//! an instrument), or one voice of 155. [`Dx7Voice::read`] takes files of either kind, several
//! dumps in one file too, and [`dx7_bank`] makes a [`MidiBank`] of up to 128 voices, whose
//! programs are the voices' numbers.
//!
//! What it does not have of the instrument: the noise of its converter, whose twelve bits
//! are not missed, and the controllers a voice names for the wheel, the pedal, the breath and
//! the aftertouch (the wheel is a vibrato here as with every other sound).

use std::sync::OnceLock;

use serde_json::{json, Map, Value};

use super::{bank_part, MidiBank};

/// How much louder the patch is than its program: a voice ends where it falls below a fixed
/// level, and a DX7's releases are heard for longer than that.
const INSIDE: f32 = 8.0;

/// The patch all voices are played by: an `fm6` node called "DX7". Written by the `gm_bank`
/// example.
const PATCH: &str = include_str!("dx7/patch.json");
/// What a bank calls it.
pub(super) const PATCH_NAME: &str = "dx7";

/// The patch, for a bank that has others too.
pub(super) fn patch_text() -> Result<bank_part::Text, String> {
    serde_json::from_str(PATCH).map_err(|e| e.to_string())
}

/// An operator of a voice, in the DX7's numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Operator {
    rates: [u8; 4],
    levels: [u8; 4],
    /// The key at which its level bends, 0 for A-1.
    break_point: u8,
    left_depth: u8,
    right_depth: u8,
    /// 0 and 1 go down, 2 and 3 up; 1 and 2 are curved.
    left_curve: u8,
    right_curve: u8,
    rate_scaling: u8,
    tremolo: u8,
    velocity: u8,
    level: u8,
    fixed: bool,
    coarse: u8,
    fine: u8,
    /// 0 to 14, 7 is none.
    detune: u8,
}

/// A voice, in the DX7's numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct Dx7Voice {
    /// Operator 1 first.
    operators: [Operator; 6],
    pitch_rates: [u8; 4],
    pitch_levels: [u8; 4],
    /// 0 to 31.
    algorithm: u8,
    feedback: u8,
    in_step: bool,
    lfo_speed: u8,
    lfo_delay: u8,
    lfo_pitch: u8,
    lfo_level: u8,
    lfo_sync: bool,
    lfo_wave: u8,
    pitch_sense: u8,
    /// 0 to 48, 24 is none.
    transpose: u8,
    name: String,
}

const PACKED: usize = 128;
const PLAIN: usize = 155;
const CARTRIDGE: usize = 32 * PACKED;

impl Dx7Voice {
    /// The voices of a file: DX7 dumps (`.syx`) one after another, or 32 packed voices
    /// without what a dump has around them. The error says what is wrong with it.
    pub fn read(file: &[u8]) -> Result<Vec<Dx7Voice>, String> {
        if file.len() == CARTRIDGE && file[0] != 0xf0 {
            if file.iter().any(|b| *b >= 0x80) {
                return Err("there are no DX7 voices in it".into());
            }
            return Ok(file.chunks_exact(PACKED).map(Dx7Voice::packed).collect());
        }
        let mut voices = Vec::new();
        let mut rest = file;
        while let Some(at) = rest.iter().position(|b| *b == 0xf0) {
            rest = &rest[at + 1..];
            // Yamaha, a dump on any channel, its kind, and how long it is.
            let [0x43, channel, kind, high, low, ..] = *rest else {
                continue;
            };
            let long = (high as usize) << 7 | low as usize;
            let bulk = match (channel & 0x70, kind, long) {
                (0, 9, CARTRIDGE) => true,
                (0, 0, PLAIN) => false,
                _ => continue,
            };
            let Some(data) = rest.get(5..5 + long) else {
                return Err("the dump ends before its last voice".into());
            };
            if data.iter().any(|b| *b >= 0x80) {
                return Err("the dump is damaged".into());
            }
            if bulk {
                voices.extend(data.chunks_exact(PACKED).map(Dx7Voice::packed));
            } else {
                voices.push(Dx7Voice::plain(data));
            }
            rest = &rest[5 + long..];
        }
        if voices.is_empty() {
            return Err("there are no DX7 voices in it".into());
        }
        Ok(voices)
    }

    /// From the 128 bytes a cartridge has for it.
    fn packed(b: &[u8]) -> Dx7Voice {
        let four = |at: usize| [b[at], b[at + 1], b[at + 2], b[at + 3]];
        let operators = std::array::from_fn(|i| {
            // Operator 6 comes first.
            let at = 17 * (5 - i);
            Operator {
                rates: four(at),
                levels: four(at + 4),
                break_point: b[at + 8],
                left_depth: b[at + 9],
                right_depth: b[at + 10],
                left_curve: b[at + 11] & 3,
                right_curve: b[at + 11] >> 2 & 3,
                rate_scaling: b[at + 12] & 7,
                detune: b[at + 12] >> 3 & 15,
                tremolo: b[at + 13] & 3,
                velocity: b[at + 13] >> 2 & 7,
                level: b[at + 14],
                fixed: b[at + 15] & 1 == 1,
                coarse: b[at + 15] >> 1 & 31,
                fine: b[at + 16],
            }
        });
        Dx7Voice {
            operators,
            pitch_rates: four(102),
            pitch_levels: four(106),
            algorithm: b[110] & 31,
            feedback: b[111] & 7,
            in_step: b[111] >> 3 & 1 == 1,
            lfo_speed: b[112],
            lfo_delay: b[113],
            lfo_pitch: b[114],
            lfo_level: b[115],
            lfo_sync: b[116] & 1 == 1,
            lfo_wave: b[116] >> 1 & 7,
            pitch_sense: b[116] >> 4 & 7,
            transpose: b[117],
            name: name(&b[118..128]),
        }
    }

    /// From the 155 bytes of a voice alone.
    fn plain(b: &[u8]) -> Dx7Voice {
        let four = |at: usize| [b[at], b[at + 1], b[at + 2], b[at + 3]];
        let operators = std::array::from_fn(|i| {
            let at = 21 * (5 - i);
            Operator {
                rates: four(at),
                levels: four(at + 4),
                break_point: b[at + 8],
                left_depth: b[at + 9],
                right_depth: b[at + 10],
                left_curve: b[at + 11] & 3,
                right_curve: b[at + 12] & 3,
                rate_scaling: b[at + 13] & 7,
                tremolo: b[at + 14] & 3,
                velocity: b[at + 15] & 7,
                level: b[at + 16],
                fixed: b[at + 17] & 1 == 1,
                coarse: b[at + 18] & 31,
                fine: b[at + 19],
                detune: b[at + 20] & 15,
            }
        });
        Dx7Voice {
            operators,
            pitch_rates: four(126),
            pitch_levels: four(130),
            algorithm: b[134] & 31,
            feedback: b[135] & 7,
            in_step: b[136] & 1 == 1,
            lfo_speed: b[137],
            lfo_delay: b[138],
            lfo_pitch: b[139],
            lfo_level: b[140],
            lfo_sync: b[141] & 1 == 1,
            lfo_wave: b[142] & 7,
            pitch_sense: b[143] & 7,
            transpose: b[144],
            name: name(&b[145..155]),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The same under another name.
    pub fn called(mut self, name: &str) -> Dx7Voice {
        self.name = name.to_owned();
        self
    }

    /// The voice as a program of a bank, but for its number. `gain` is over how loud the DX7
    /// has it.
    fn program(&self, gain: f32) -> Map<String, Value> {
        let set = self.settings().into_iter();
        let set: Vec<Value> = set.map(|(key, v)| json!(["DX7", key, v])).collect();
        let mut program = Map::new();
        program.insert("name".into(), json!(self.name));
        program.insert("patch".into(), json!(PATCH_NAME));
        program.insert("gain".into(), json!(gain / INSIDE));
        program.insert("polyphony".into(), json!(16));
        program.insert("dynamics".into(), json!(0));
        program.insert("set".into(), json!(set));
        program
    }

    /// The settings of the patch's `fm6` node: its parameters' names and values.
    fn settings(&self) -> Vec<(String, Value)> {
        let mut set: Vec<(String, Value)> = Vec::new();
        let mut put = |key: &str, value: Value| set.push((key.to_owned(), value));
        let percent = |x: u8| x.min(99);
        put("algorithm", json!(self.algorithm + 1));
        put("feedback", json!(self.feedback));
        let transpose = self.transpose.min(48) as i32 - 24;
        put("transpose", json!(transpose));
        put("in_step", json!(self.in_step));
        // A DX7's keys reach the level an operator is set to at a velocity of 100 and go on
        // from there.
        put("full_touch", json!(FULL_TOUCH));
        put("rings_on", json!(true));
        put("lfo_wave", json!(self.lfo_wave.min(5)));
        put("lfo_speed", json!(percent(self.lfo_speed)));
        put("lfo_delay", json!(percent(self.lfo_delay)));
        put("lfo_sync", json!(self.lfo_sync));
        put("lfo_pitch", json!(percent(self.lfo_pitch)));
        put("lfo_level", json!(percent(self.lfo_level)));
        put("lfo_sense", json!(self.pitch_sense));
        for i in 0..4 {
            put(
                &format!("pitch_r{}", i + 1),
                json!(percent(self.pitch_rates[i])),
            );
            put(
                &format!("pitch_l{}", i + 1),
                json!(percent(self.pitch_levels[i])),
            );
        }
        for (i, op) in self.operators.iter().enumerate() {
            let mut put = |key: &str, value: Value| put(&format!("op{}_{key}", i + 1), value);
            let detune = op.detune.min(14) as f64 - 7.0;
            let fine = percent(op.fine) as f64 / 100.0;
            put("fixed", json!(op.fixed));
            if op.fixed {
                // 1, 10, 100 or 1000 Hz, and up to ten times that.
                put("hz", json!(10f64.powf((op.coarse & 3) as f64 + fine)));
                put("detune", json!(detune.max(0.0) * FIXED_DETUNE));
            } else {
                let coarse = if op.coarse == 0 {
                    0.5
                } else {
                    op.coarse as f64
                };
                put("ratio", json!(coarse * (1.0 + fine)));
                put("detune", json!(detune * DETUNE));
            }
            put("level", json!(percent(op.level)));
            put("vel", json!(op.velocity));
            put("tremolo", json!(op.tremolo));
            put("key_rate", json!(op.rate_scaling));
            put("key_break", json!(percent(op.break_point) + 17));
            let slope =
                |depth: u8, curve: u8| percent(depth) as i32 * if curve < 2 { -1 } else { 1 };
            put("key_below", json!(slope(op.left_depth, op.left_curve)));
            put("key_above", json!(slope(op.right_depth, op.right_curve)));
            let curved = |curve: u8| curve == 1 || curve == 2;
            put(
                "key_curve",
                json!(match (curved(op.left_curve), curved(op.right_curve)) {
                    (false, false) => 0,
                    (true, true) => 1,
                    (false, true) => 2,
                    (true, false) => 3,
                }),
            );
            for i in 0..4 {
                put(&format!("r{}", i + 1), json!(percent(op.rates[i])));
                put(&format!("l{}", i + 1), json!(percent(op.levels[i])));
            }
        }
        set
    }
}

const FULL_TOUCH: f64 = 0.787;
/// Cents a step of the detuning makes at middle C, as measured on the instrument.
const DETUNE: f64 = 1.2;
/// The same for an operator that does not follow the keys.
const FIXED_DETUNE: f64 = 0.96;

/// Ten letters of the DX7's display.
fn name(b: &[u8]) -> String {
    let letter = |b: &u8| match *b {
        b'\\' => '¥',
        0x7e => '→',
        0x7f => '←',
        b @ 0x20..=0x7d => b as char,
        _ => ' ',
    };
    let name: String = b.iter().map(letter).collect();
    let words: Vec<&str> = name.split_whitespace().collect();
    words.join(" ")
}

/// A bank of voices: program 0 is the first. `gains` has how loud each is made; without it all
/// are as loud as the DX7 has them.
pub fn dx7_bank(name: &str, voices: &[Dx7Voice], gains: &[f32]) -> Result<MidiBank, String> {
    let patch: Value = serde_json::from_str(PATCH).map_err(|e| e.to_string())?;
    let program = |(i, voice): (usize, &Dx7Voice)| {
        let mut program = voice.program(gains.get(i).copied().unwrap_or(1.0));
        program.insert("program".into(), json!(i));
        Value::Object(program)
    };
    let programs: Vec<Value> = voices.iter().take(128).enumerate().map(program).collect();
    MidiBank::read(&json!({ "name": name, "patches": { PATCH_NAME: patch }, "programs": programs }))
}

// ----- the factory's cartridges -------------------------------------------------------------

/// Voices of the DX7's eight factory cartridges, one dump after another.
const FACTORY: &[u8] = include_bytes!("dx7/factory.syx");

/// What each cartridge is called in an id, and what is on it.
const CARTRIDGES: [(&str, &str); 8] = [
    ("1a", "1A, master group"),
    ("1b", "1B, keys, plucked"),
    ("2a", "2A, orchestra"),
    ("2b", "2B, synths, effects"),
    ("3a", "3A, master group"),
    ("3b", "3B, keys, plucked"),
    ("4a", "4A, orchestra"),
    ("4b", "4B, mixed, effects"),
];

/// How much louder each voice is made, in dB, so that all are as loud as the General MIDI
/// sounds: measured with three keys at a velocity of 100. What is nearly too deep to hear is
/// left softer.
#[rustfmt::skip]
const LOUDER: [[f32; 32]; 8] = [
    [
        0.0, 3.0, 2.0, 1.0, 7.0, 2.0, 0.0, 1.0, 1.5, 5.5, 1.0, 4.0, 4.5, -2.5, 4.0, 3.5,
        3.5, -3.0, 7.0, 3.5, 7.5, 3.5, 7.0, -1.5, 0.5, 2.5, 1.5, 3.5, 2.0, 4.0, 5.5, 12.0,
    ],
    [
        6.0, 1.0, 7.0, -0.5, 3.5, 2.0, 2.0, 4.0, 12.0, 11.0, 9.5, -0.5, -3.5, -3.0, 0.5, 4.0,
        12.0, 4.5, 3.5, 1.0, 4.0, 2.0, 9.5, 10.5, 11.5, 6.0, 2.0, 5.0, -1.0, 2.0, 1.0, 2.5,
    ],
    [
        3.5, -2.5, -0.5, -4.0, -1.5, 2.5, 6.0, 12.0, 1.0, 1.5, 10.5, -1.0, 3.0, 3.5, -0.5, 4.5,
        -2.0, 6.0, -0.5, -0.5, 12.0, 7.0, 7.5, 6.5, 12.0, -1.0, -1.0, 0.5, 9.0, 8.0, 8.0, 3.5,
    ],
    [
        -5.5, -2.0, -3.5, -0.5, 0.0, -1.5, -0.5, 2.0, 1.0, -1.5, -3.0, 1.0, 3.5, 0.5, -0.5, -3.0,
        4.5, 2.0, 3.0, 2.0, -1.5, 12.0, 0.5, 12.0, 11.0, 9.5, -1.0, -0.5, 1.0, 5.5, 0.0, 12.0,
    ],
    [
        2.5, 7.0, 2.0, 2.0, 3.0, 3.0, 0.0, 1.0, 0.0, -3.0, 3.5, 4.0, 5.0, 6.0, 4.0, -1.5,
        1.5, 5.0, 2.5, 4.5, 4.0, 1.5, 6.0, 4.5, -0.5, -3.0, 0.0, 5.5, 2.0, 8.5, 2.0, 12.0,
    ],
    [
        0.0, 1.0, 1.0, 4.0, 7.0, 1.0, -0.5, 2.0, 5.0, 6.0, 7.5, 6.5, -3.0, -3.5, 4.0, 3.5,
        5.0, 4.5, 7.0, 4.0, 5.5, 7.0, 3.5, 10.0, 10.5, 1.0, 5.0, 0.5, 2.0, 1.0, 3.5, 3.5,
    ],
    [
        3.5, -2.5, -1.0, -4.0, 2.5, -2.0, 3.5, 1.5, 1.0, 2.5, 3.0, 3.0, 2.5, 0.5, 2.5, 7.5,
        7.0, 12.0, 12.0, 0.0, 0.5, 2.5, -2.0, 12.0, 12.0, 6.5, 9.0, 8.0, 2.5, 3.5, 7.0, 5.5,
    ],
    [
        3.5, -2.0, -0.5, 6.5, -1.5, 4.5, 2.0, 5.0, 2.5, -1.5, 0.0, 0.0, 0.5, 1.5, 12.0, 3.0,
        -0.5, -0.5, -2.0, 12.0, 0.0, 5.0, 0.5, 12.0, 11.0, 9.5, -1.5, -0.5, 1.0, 2.5, 0.0, 12.0,
    ],
];

/// A voice of a factory cartridge.
pub(super) struct FactoryVoice {
    /// The cartridge as an id has it, `1a` to `4b`.
    pub cartridge: &'static str,
    pub group: &'static str,
    /// Its place on the cartridge, from 1.
    pub number: u8,
    pub voice: Dx7Voice,
    gain: f32,
}

impl FactoryVoice {
    /// The voice as a program of a bank, as loud as the others here.
    pub fn program(&self) -> Map<String, Value> {
        self.voice.program(self.gain)
    }
}

/// A voice of a cartridge by its number there, from 1.
pub(super) fn factory_voice(cartridge: &str, number: u8) -> Option<&'static FactoryVoice> {
    let mut voices = factory().iter();
    voices.find(|v| v.cartridge == cartridge && v.number == number)
}

/// All 256, in the cartridges' order.
pub(super) fn factory() -> &'static [FactoryVoice] {
    static VOICES: OnceLock<Vec<FactoryVoice>> = OnceLock::new();
    VOICES.get_or_init(|| {
        let voices = Dx7Voice::read(FACTORY).unwrap_or_default();
        let of = |(i, voice): (usize, Dx7Voice)| {
            let (cartridge, group) = CARTRIDGES[i / 32 % 8];
            FactoryVoice {
                cartridge,
                group,
                number: (i % 32 + 1) as u8,
                voice,
                gain: 10f32.powf(LOUDER[i / 32 % 8][i % 32] / 20.0),
            }
        };
        voices.into_iter().enumerate().map(of).collect()
    })
}

/// The patch of a factory voice, for an editor or a slot of a song.
pub(super) fn factory_patch(cartridge: &str, number: u8) -> Option<String> {
    let found = factory_voice(cartridge, number)?;
    let bank = dx7_bank("DX7", std::slice::from_ref(&found.voice), &[found.gain]).ok()?;
    let mut patch: Value = serde_json::from_str(&bank.song_patch(&bank.programs()[0])).ok()?;
    patch["metadata"]["id"] = json!(format!("dx7_{cartridge}_{number}"));
    // It is no program of General MIDI.
    if let Some(playing) = patch["playing"].as_object_mut() {
        playing.remove("gm");
    }
    Some(patch.to_string())
}

#[cfg(test)]
mod tests {
    use cubed_midi::Message;

    use super::super::{LiveSounds, MidiSynth, SynthOptions, BLOCK};
    use super::*;

    fn value(voice: &Dx7Voice, key: &str) -> Value {
        let set = voice.settings();
        set.into_iter().find(|(k, _)| k == key).expect(key).1
    }

    #[test]
    fn the_factory_has_eight_cartridges() {
        let all = factory();
        assert_eq!(all.len(), 256);
        let names: Vec<&str> = all[..4].iter().map(|v| v.voice.name()).collect();
        assert_eq!(names, ["BRASS 1", "BRASS 2", "BRASS 3", "STRINGS 1"]);
        assert_eq!((all[255].cartridge, all[255].number), ("4b", 32));
    }

    /// The electric piano of a decade, by the numbers in its table.
    #[test]
    fn a_voice_is_taken_over_number_by_number() {
        let v = &factory()[10].voice;
        assert_eq!(v.name(), "E.PIANO 1");
        for (key, want) in [
            ("algorithm", json!(5)),
            ("feedback", json!(6)),
            ("op2_ratio", json!(14.0)),
            ("op2_level", json!(58)),
            ("op1_r1", json!(96)),
            ("op1_l2", json!(75)),
            ("op6_vel", json!(6)),
            ("transpose", json!(0)),
        ] {
            assert_eq!(value(v, key), want, "{key}");
        }
    }

    /// Every voice is one the bank takes: no number is outside of what the node has.
    #[test]
    fn every_factory_voice_makes_a_program() {
        for cartridge in factory().chunks(32) {
            let voices: Vec<Dx7Voice> = cartridge.iter().map(|v| v.voice.clone()).collect();
            let bank = dx7_bank("DX7", &voices, &[]).unwrap();
            assert_eq!(bank.programs().len(), 32);
        }
    }

    /// The bells' release is as long as the DX7's: it is not cut off when it is soft.
    #[test]
    fn a_long_release_is_heard_to_its_end() {
        let bells = &factory()[25].voice;
        assert_eq!(bells.name(), "TUB BELLS");
        let bank = dx7_bank("DX7", std::slice::from_ref(bells), &[]).unwrap();
        let sounds = LiveSounds::new().program(0, (0, 0), 0);
        let options = SynthOptions::default();
        let mut synth = MidiSynth::new(&bank, sounds.uses(), 48_000.0, &options).unwrap();
        fn level(synth: &mut MidiSynth, seconds: f32) -> f32 {
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            let blocks = (seconds * 48_000.0) as usize / BLOCK;
            let mut sum = 0.0;
            for _ in 0..blocks {
                synth.render(&mut left, &mut right);
                sum += left.iter().map(|x| x * x).sum::<f32>();
            }
            10.0 * (sum / (blocks * BLOCK) as f32 + 1e-20).log10()
        }
        let (channel, key, velocity) = (0, 60, 95);
        for controller in [91, 93] {
            let value = 0;
            synth.message(
                0,
                Message::ControlChange {
                    channel,
                    controller,
                    value,
                },
            );
        }
        synth.message(
            0,
            Message::NoteOn {
                channel,
                key,
                velocity,
            },
        );
        let struck = level(&mut synth, 1.0);
        synth.message(
            0,
            Message::NoteOff {
                channel,
                key,
                velocity,
            },
        );
        level(&mut synth, 4.0);
        let late = level(&mut synth, 1.0) - struck;
        assert!((-60.0..-40.0).contains(&late), "{late}");
    }

    /// A voice alone as an instrument sends it, on channel 3, with what else was sent around.
    #[test]
    fn a_single_voice_reads_as_the_same_from_a_cartridge() {
        let packed = &FACTORY[6 + 10 * PACKED..6 + 11 * PACKED];
        let mut plain = vec![0; PLAIN];
        for i in 0..6 {
            let (from, to) = (
                &packed[17 * i..17 * i + 17],
                &mut plain[21 * i..21 * i + 21],
            );
            to[..11].copy_from_slice(&from[..11]);
            to[11] = from[11] & 3;
            to[12] = from[11] >> 2;
            to[13] = from[12] & 7;
            to[14] = from[13] & 3;
            to[15] = from[13] >> 2;
            to[16] = from[14];
            to[17] = from[15] & 1;
            to[18] = from[15] >> 1;
            to[19] = from[16];
            to[20] = from[12] >> 3;
        }
        plain[126..135].copy_from_slice(&packed[102..111]);
        plain[135] = packed[111] & 7;
        plain[136] = packed[111] >> 3;
        plain[137..141].copy_from_slice(&packed[112..116]);
        plain[141] = packed[116] & 1;
        plain[142] = packed[116] >> 1 & 7;
        plain[143] = packed[116] >> 4;
        plain[144..155].copy_from_slice(&packed[117..128]);
        let mut file = vec![0xf0, 0x7e, 0x7f, 6, 1, 0xf7, 0xf0, 0x43, 2, 0, 1, 27];
        file.extend(&plain);
        file.extend([0, 0xf7]);
        assert_eq!(
            Dx7Voice::read(&file).unwrap(),
            [factory()[10].voice.clone()]
        );
    }

    #[test]
    fn what_is_no_dump_says_so() {
        assert!(Dx7Voice::read(b"MThd")
            .unwrap_err()
            .contains("no DX7 voices"));
        assert!(Dx7Voice::read(&FACTORY[..3_000])
            .unwrap_err()
            .contains("ends"));
        let mut damaged = FACTORY[..4_104].to_vec();
        damaged[700] = 0xc3;
        assert!(Dx7Voice::read(&damaged).unwrap_err().contains("damaged"));
        // Without what is around them, 32 voices are known by their size.
        assert_eq!(
            Dx7Voice::read(&FACTORY[6..6 + CARTRIDGE]).unwrap().len(),
            32
        );
    }
}
