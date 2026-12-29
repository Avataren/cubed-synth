//! All files here are made up: numbers by a small generator, no instrument's sounds.

use cubed_dsp::patch_edit::PatchDoc;
use cubed_midi::Message;

use super::super::super::MidiBank;
use super::super::super::{LiveSounds, MidiSynth, SynthOptions, BLOCK};
use super::*;

struct Dice(u32);

impl Dice {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 >> 16
    }

    fn bytes(&mut self, n: usize, below: u32) -> Vec<u8> {
        (0..n).map(|_| (self.next() % below) as u8).collect()
    }
}

fn juno(place: u8, patch: &[u8]) -> Vec<u8> {
    [&[0xf0, 0x41, 0x30, 0x00, place], patch, &[0xf7]].concat()
}

fn yamaha(kind: u8, data: &[u8]) -> Vec<u8> {
    let (high, low) = ((data.len() >> 7) as u8, (data.len() & 127) as u8);
    [&[0xf0, 0x43, 0x00, kind, high, low], data, &[0x00, 0xf7]].concat()
}

/// A cartridge of 32 voices with the names "MADE UP 1" and on.
fn cartridge(dice: &mut Dice, first: usize) -> Vec<u8> {
    let mut data = Vec::new();
    for i in 0..32 {
        let mut voice = dice.bytes(128, 100);
        let name = format!("MADE UP {}", first + i);
        voice[118..].copy_from_slice(&format!("{name:<10}").as_bytes()[..10]);
        data.extend(voice);
    }
    yamaha(9, &data)
}

/// One file of each format, `below` more than its bytes are.
fn one_of_each(dice: &mut Dice, below: u32) -> [(PresetSource, Vec<u8>); 7] {
    let casio = |halves: &[u8]| [&[0xf0, 0x44, 0, 0, 0x70, 0x20, 0x60], halves, &[0xf7]].concat();
    let prophet = |packed: &[u8]| [&[0xf0, 0x01, 0x32, 0x02, 4, 7], packed, &[0xf7]].concat();
    let td3 = |data: &[u8]| {
        let head = [0xf0, 0x00, 0x20, 0x32, 0x00, 0x01, 0x0a, 0x78, 1, 9];
        [&head, data, &[0xf7]].concat()
    };
    // An instrument of GoatTracker: nine numbers, a name, four tables of twelve rows.
    let goat = |numbers: &[u8], tables: &[u8]| {
        let tables = tables.chunks(24).flat_map(|t| [&[12], t].concat());
        let head = [b"GTI5", numbers, b"MADE UP\0\0\0\0\0\0\0\0\0"].concat();
        head.into_iter().chain(tables).collect::<Vec<u8>>()
    };
    [
        (PresetSource::Juno106, juno(9, &dice.bytes(18, below))),
        (PresetSource::Tb303, td3(&dice.bytes(114, below.min(16)))),
        (PresetSource::Cz101, casio(&dice.bytes(256, below.min(16)))),
        (PresetSource::Prophet5, prophet(&dice.bytes(152, below))),
        (PresetSource::Tx81z, yamaha(4, &dice.bytes(4096, below))),
        (PresetSource::Dx7, yamaha(9, &dice.bytes(4096, below))),
        (
            PresetSource::Sid,
            goat(&dice.bytes(9, below), &dice.bytes(96, 2 * below)),
        ),
    ]
}

fn patch(file: &VoiceFile, sound: FileSound) -> Value {
    serde_json::from_str(&file.patch(&sound).unwrap()).unwrap()
}

#[test]
fn every_sound_of_a_big_file_has_its_patch() {
    let mut dice = Dice(1);
    let many: Vec<u8> = (0..200)
        .flat_map(|i| juno((i % 128) as u8, &[(i % 120) as u8; 18]))
        .collect();
    let file = VoiceFile::read(&many).unwrap();
    assert_eq!((file.source(), file.len()), (PresetSource::Juno106, 200));
    assert_eq!((file.name(0), file.name(127)), (Some("A11"), Some("B88")));
    let at = |index| FileSound {
        index,
        ..FileSound::default()
    };
    let last = patch(&file, at(199));
    assert_eq!(last["metadata"]["id"], "juno106_file_200");
    assert_eq!(last["metadata"]["name"], "B18");
    assert!(last["playing"].get("gm").is_none());
    assert_ne!(last["synthState"], patch(&file, at(198))["synthState"]);
    assert_eq!(file.name(200), None);
    assert!(file.check(200).is_err() && file.patch(&at(200)).is_err());

    let many: Vec<u8> = (0..5)
        .flat_map(|i| cartridge(&mut dice, 32 * i + 1))
        .collect();
    let file = VoiceFile::read(&many).unwrap();
    assert_eq!((file.source(), file.len()), (PresetSource::Dx7, 160));
    assert_eq!(file.name(149), Some("MADE UP 15"));
    let one = patch(&file, at(159));
    assert_eq!(one["metadata"]["id"], "dx7_file_160");
    assert!(one["playing"].get("gm").is_none());
}

#[test]
fn a_sound_gets_what_its_file_cannot_say() {
    let mut dice = Dice(2);
    for (source, bytes) in one_of_each(&mut dice, 4) {
        let file = VoiceFile::read(&bytes).unwrap();
        assert_eq!(file.source(), source);
        let plain = patch(&file, FileSound::default());
        let gain = |patch: &Value| patch["playing"]["gain"].as_f64().unwrap_or(1.0);
        let six = if source == PresetSource::Juno106 {
            0.25
        } else {
            1.0
        };
        let sound = FileSound {
            index: 0,
            name: Some("Tin Moon"),
            db: 6.0,
            unison: true,
        };
        let dressed = patch(&file, sound);
        assert_eq!(dressed["metadata"]["name"], "Tin Moon");
        let louder = 20.0 * (gain(&dressed) / gain(&plain) / six).log10();
        assert!((louder - 6.0).abs() < 0.01, "{}: {louder}", source.name());
        // Only the Juno-106 has a switch that no patch says.
        let same = dressed["synthState"] == plain["synthState"];
        assert_eq!(same, source != PresetSource::Juno106, "{}", source.name());
        assert_eq!(dressed["playing"]["mono"] == true, {
            source == PresetSource::Juno106 || plain["playing"]["mono"] == true
        });
        // A level that is none, or beyond all bounds, does no harm.
        for db in [f32::NAN, f32::INFINITY, 1e30, -1e30] {
            let odd = patch(&file, FileSound { db, ..sound });
            let far = 20.0 * (gain(&odd) / gain(&plain) / six).log10();
            assert!(far.abs() < 24.1, "{db}: {far}");
        }
    }
}

/// All six voices on a key, one key at a time, and about as loud as one.
#[test]
fn a_juno_in_unison_plays_all_its_voices() {
    // A saw, the filter open, the amplifier as the key says.
    let mut sliders = [0u8; 18];
    (sliders[5], sliders[10], sliders[13]) = (127, 100, 127);
    (sliders[16], sliders[17]) = (0b0011_0010, 0b0000_0100);
    let file = VoiceFile::read(&juno(0, &sliders)).unwrap();
    let play = |unison: bool| {
        let sound = FileSound {
            unison,
            ..FileSound::default()
        };
        let text = file.patch(&sound).unwrap();
        (text.matches("\"Juno-106").count(), heard(&text, 0.5).1)
    };
    let ((voices, one), (all, six)) = (play(false), play(true));
    assert_eq!((voices, all), (1, 6));
    let louder = 10.0 * (six / one).log10();
    assert!((-10.0..4.0).contains(&louder), "{louder} dB");
}

/// The peak and the mean power of a patch's middle C.
fn heard(patch: &str, seconds: f32) -> (f32, f32) {
    const RATE: f32 = 48_000.0;
    let mut patch: Value = serde_json::from_str(patch).unwrap();
    let playing = patch.as_object_mut().unwrap().remove("playing");
    let mut program = json!({ "program": 0, "name": "It", "patch": "it" });
    let own = playing.and_then(|p| p.as_object().cloned());
    program
        .as_object_mut()
        .unwrap()
        .extend(own.unwrap_or_default());
    let bank = json!({ "name": "It", "patches": { "it": patch }, "programs": [program] });
    let bank = MidiBank::read(&bank).unwrap();
    let sounds = LiveSounds::new().program(0, (0, 0), 0);
    let mut synth = MidiSynth::new(&bank, sounds.uses(), RATE, &SynthOptions::default()).unwrap();
    let (channel, key, velocity) = (0, 60, 100);
    let on = Message::NoteOn {
        channel,
        key,
        velocity,
    };
    synth.message(0, on);
    let blocks = (seconds * RATE) as usize / BLOCK;
    let (mut peak, mut power) = (0.0f32, 0.0f32);
    for _ in 0..blocks {
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        synth.render(&mut left, &mut right);
        for x in left.iter().chain(&right) {
            assert!(x.is_finite());
            peak = peak.max(x.abs());
            power += x * x;
        }
    }
    (peak, power / (2 * blocks * BLOCK) as f32)
}

#[test]
fn a_pattern_goes_at_the_songs_tempo() {
    let mut dice = Dice(5);
    let [_, (_, bytes), ..] = one_of_each(&mut dice, 16);
    let file = VoiceFile::read(&bytes).unwrap();
    let doc = PatchDoc::from_json(&file.patch(&FileSound::default()).unwrap()).unwrap();
    assert!(doc.notes_follow_tempo());
}

#[test]
fn what_is_no_file_of_sounds_says_so() {
    let why = |file: &[u8]| VoiceFile::read(file).err().unwrap();
    assert_eq!(why(&[]), "the file is empty");
    let none = "there are no sounds in it that this synth reads";
    for foreign in [
        &b"MThd\0\0\0\x06"[..],
        b"{}",
        &[0xf0, 0x7e, 0x7f, 0x06, 0x01, 0xf7],
        // As long as a cartridge, and none.
        &[0xe5; 4096],
        // Another synth's pattern file.
        &[0x23, 0x98, 0x54, 0x76, 0, 0, 0, 2, b'R', b'D', 0, 0],
    ] {
        assert_eq!(why(foreign), none);
    }
    assert!(why(&vec![0; VoiceFile::MOST_BYTES + 1]).contains("larger than 4 MB"));
    let many = juno(0, &[0; 18]).repeat(VoiceFile::MOST_SOUNDS + 1);
    assert!(why(&many).contains("more than 8192 sounds"));
}

/// A file that was cut anywhere, or has other bytes anywhere, is read or refused.
#[test]
fn a_damaged_file_does_no_harm() {
    let mut dice = Dice(3);
    for (source, bytes) in one_of_each(&mut dice, 100) {
        let step = bytes.len() / 60 + 1;
        for end in (0..bytes.len()).step_by(step) {
            if let Ok(file) = VoiceFile::read(&bytes[..end]) {
                (0..file.len()).for_each(|i| _ = file.check(i));
            }
        }
        for _ in 0..60 {
            let mut other = bytes.clone();
            for _ in 0..4 {
                let at = dice.next() as usize % other.len();
                other[at] = dice.next() as u8;
            }
            let Ok(file) = VoiceFile::read(&other) else {
                continue;
            };
            let index = dice.next() as usize % file.len();
            let sound = FileSound {
                index,
                ..FileSound::default()
            };
            let (check, patch) = (file.check(index), file.patch(&sound));
            assert_eq!(check.is_ok(), patch.is_ok(), "{}", source.name());
        }
    }
}

/// Whatever numbers a file has, its sounds are played without anything that is no number.
#[test]
fn any_numbers_at_all_can_be_played() {
    let mut dice = Dice(4);
    let mut played = [0; 7];
    for below in [128, 128, 128, 100, 100, 64, 48, 24, 16, 8] {
        for (n, (source, bytes)) in one_of_each(&mut dice, below).into_iter().enumerate() {
            let file = VoiceFile::read(&bytes).unwrap();
            for index in 0..file.len().min(2) {
                let sound = FileSound {
                    index,
                    ..FileSound::default()
                };
                assert_eq!(file.check(index).is_ok(), file.patch(&sound).is_ok());
                if let Ok(patch) = file.patch(&sound) {
                    let (peak, _) = heard(&patch, 0.1);
                    assert!(peak < 64.0, "{}: {peak}", source.name());
                    played[n] += 1;
                }
            }
        }
    }
    assert!(played.iter().all(|n| *n > 0), "{played:?}");
}

/// What a node cannot do of a tracker's instrument is said, and nothing of the others.
#[test]
fn a_file_says_what_is_not_in_a_sound() {
    let mut dice = Dice(6);
    for (source, bytes) in one_of_each(&mut dice, 4) {
        let file = VoiceFile::read(&bytes).unwrap();
        assert!(file.left_out(file.len()).is_empty());
        assert!(source == PresetSource::Sid || file.left_out(0).is_empty());
    }
    // Its one row of the wave table sets the volume.
    let file = [
        &b"GTI5"[..],
        &[0x09, 0xA0, 1, 0, 0, 0, 0, 2, 0x41],
        b"MADE UP\0\0\0\0\0\0\0\0\0",
        &[1, 0xFD, 0x08, 0, 0, 0],
    ];
    let file = VoiceFile::read(&file.concat()).unwrap();
    assert_eq!(file.name(0), Some("MADE UP"));
    let left_out = file.left_out(0);
    assert!(left_out[0].contains("volume"), "{left_out:?}");
}
