use super::*;

#[test]
fn a_set_goes_by_its_name_and_its_number() {
    for (i, set) in MidiSet::ALL.into_iter().enumerate() {
        assert_eq!(set.code() as usize, i);
        assert_eq!(MidiSet::from_code(set.code()), Some(set));
        assert_eq!(MidiSet::from_name(set.name()), Some(set));
    }
    assert_eq!(MidiSet::from_code(8), None);
    assert_eq!(MidiSet::from_name(""), None);
    // (Settings files and pages have these.)
    let names = MidiSet::ALL.map(MidiSet::name);
    let known = [
        "gm", "opl", "sid", "dx7", "tx81z", "cz101", "juno106", "prophet5",
    ];
    assert_eq!(names, known);
}

#[test]
fn every_set_has_all_of_general_midi() {
    let ours = MidiBank::general_midi();
    for set in MidiSet::ALL {
        let bank = set.bank();
        let names = bank.programs().iter().map(|p| p.name.as_str());
        assert!(names.clone().all(|name| !name.is_empty()), "{}", set.name());
        for program in 0..128 {
            let found = bank.program(0, 0, program);
            assert_eq!(found.map(|p| p.program), Some(program), "{}", set.name());
        }
        let kit = bank.kit(0).expect("a kit");
        let missing: Vec<u8> = (35..82).filter(|key| kit.drum(*key).is_none()).collect();
        assert!(missing.is_empty(), "{}: {missing:?}", set.name());
        // One room for all.
        assert_eq!(bank.settings(), ours.settings());
    }
}

/// A list says what is wrong with it.
#[test]
fn a_wrong_list_is_refused() {
    let one = |row: &str| MidiSet::Sid.read(&format!(r#"{{"programs": [{row}]}}"#));
    let bank = one(r#"{"program": 5, "of": "flute", "db": 6, "transpose": 12}"#).unwrap();
    let flute = &bank.programs()[0];
    assert_eq!((flute.program, flute.transpose), (5, 12.0));
    let plain = one(r#"{"program": 5, "of": "flute"}"#).unwrap();
    let louder = flute.playing.gain / plain.programs()[0].playing.gain;
    assert!((20.0 * louder.log10() - 6.0).abs() < 0.05, "{louder}");
    for (row, why) in [
        (r#"{"program": 5, "of": "flutes"}"#, "flutes"),
        (
            r#"{"program": 5, "of": "flute", "voice": {"cut": 3}}"#,
            "cut",
        ),
        (r#"{"program": 5, "of": "flute", "db": "loud"}"#, "'db'"),
        (r#"{"program": 5, "of": "flute", "loud": 3}"#, "loud"),
    ] {
        let said = one(row).unwrap_err();
        assert!(said.contains(why) && said.contains("sid.json"), "{said}");
    }
    assert!(MidiSet::Sid.read("{}").is_err());
    let said = MidiSet::Dx7.read(r#"{"programs": [{"program": 0, "of": "9a/1"}]}"#);
    assert!(said.unwrap_err().contains("9a/1"));
}

/// What a row says of a voice and of a node goes over what the sound has.
#[test]
fn a_row_changes_its_sound() {
    let read = |list: &str| MidiSet::Dx7.read(&format!(r#"{{"programs": [{list}]}}"#));
    let bank = read(r#"{"program": 0, "of": "1a/1", "set": [["DX7", "op1_r4", 7]]}"#).unwrap();
    let patch = bank.patch_json(&bank.programs()[0].sound);
    assert!(patch.contains(r#""op1_r4":7"#), "{patch}");
    let whole = r#"{"program": 0, "of": "harbour-strings", "voice": "3400004c00480008003c292c3c7032005a10"}"#;
    let list = |row: &str| MidiSet::Juno106.read(&format!(r#"{{"programs": [{row}]}}"#));
    assert!(list(whole).is_ok());
    assert!(list(&whole.replace("5a10", "5a")).is_err());
}
