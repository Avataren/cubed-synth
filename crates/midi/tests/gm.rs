//! The standard's tables: their shape, and names spot-checked where a table
//! that slipped by one would show.

use cubed_midi::gm::{
    drum_at, family_name, program_name, silenced_by, DRUMS, FAMILIES, FIRST_DRUM, PROGRAMS,
};
use std::collections::BTreeSet;

#[test]
fn the_programs_stand_at_the_standards_numbers() {
    // Numbers as the standard's list has them, from 1: the first and the last
    // of each family.
    for (number, family, name) in [
        (1, "Piano", "Acoustic Grand Piano"),
        (8, "Piano", "Clavi"),
        (9, "Chromatic Percussion", "Celesta"),
        (16, "Chromatic Percussion", "Dulcimer"),
        (17, "Organ", "Drawbar Organ"),
        (24, "Organ", "Tango Accordion"),
        (25, "Guitar", "Acoustic Guitar (nylon)"),
        (32, "Guitar", "Guitar harmonics"),
        (33, "Bass", "Acoustic Bass"),
        (40, "Bass", "Synth Bass 2"),
        (41, "Strings", "Violin"),
        (48, "Strings", "Timpani"),
        (49, "Ensemble", "String Ensemble 1"),
        (56, "Ensemble", "Orchestra Hit"),
        (57, "Brass", "Trumpet"),
        (64, "Brass", "SynthBrass 2"),
        (65, "Reed", "Soprano Sax"),
        (72, "Reed", "Clarinet"),
        (73, "Pipe", "Piccolo"),
        (80, "Pipe", "Ocarina"),
        (81, "Synth Lead", "Lead 1 (square)"),
        (88, "Synth Lead", "Lead 8 (bass + lead)"),
        (89, "Synth Pad", "Pad 1 (new age)"),
        (96, "Synth Pad", "Pad 8 (sweep)"),
        (97, "Synth Effects", "FX 1 (rain)"),
        (104, "Synth Effects", "FX 8 (sci-fi)"),
        (105, "Ethnic", "Sitar"),
        (112, "Ethnic", "Shanai"),
        (113, "Percussive", "Tinkle Bell"),
        (120, "Percussive", "Reverse Cymbal"),
        (121, "Sound Effects", "Guitar Fret Noise"),
        (128, "Sound Effects", "Gunshot"),
    ] {
        assert_eq!(program_name(number - 1), name, "program {number}");
        assert_eq!(family_name(number - 1), family, "program {number}");
    }
    assert_eq!(PROGRAMS.iter().collect::<BTreeSet<_>>().len(), 128);
    assert_eq!(FAMILIES.iter().collect::<BTreeSet<_>>().len(), 16);
}

#[test]
fn the_drums_stand_on_the_standards_keys() {
    for (i, drum) in DRUMS.iter().enumerate() {
        assert_eq!(drum.key, FIRST_DRUM + i as u8, "{}", drum.name);
        assert_eq!(drum_at(drum.key), Some(drum));
    }
    for (key, name) in [
        (27, "High Q"),
        (34, "Metronome Bell"),
        (35, "Acoustic Bass Drum"),
        (38, "Acoustic Snare"),
        (42, "Closed Hi Hat"),
        (49, "Crash Cymbal 1"),
        (56, "Cowbell"),
        (60, "Hi Bongo"),
        (69, "Cabasa"),
        (76, "Hi Wood Block"),
        (81, "Open Triangle"),
        (82, "Shaker"),
        (87, "Open Surdo"),
    ] {
        assert_eq!(drum_at(key).unwrap().name, name);
    }
    assert_eq!(drum_at(26), None);
    assert_eq!(drum_at(88), None);
    assert_eq!(drum_at(0), None);
    assert_eq!(DRUMS.iter().filter(|d| d.is_level_1()).count(), 47);
}

#[test]
fn sounds_of_one_instrument_silence_each_other() {
    for group in [
        &[42, 44, 46][..],
        &[71, 72],
        &[73, 74],
        &[78, 79],
        &[80, 81],
        &[86, 87],
        &[29, 30],
    ] {
        for key in group {
            let others: Vec<u8> = group.iter().copied().filter(|k| k != key).collect();
            assert_eq!(silenced_by(*key).collect::<Vec<_>>(), others, "key {key}");
        }
    }
    let alone = (0..=255).filter(|key| silenced_by(*key).next().is_none());
    assert_eq!(alone.count(), 256 - 15);
}
