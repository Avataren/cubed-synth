//! A voice made of an instrument, next to the song player playing that instrument: the registers
//! of every frame. The voice is played by what the node plays with (`cubed_sid::instrument`), whose
//! own tests compare the samples of the two.

use std::collections::HashMap;

use cubed_sid::goattracker::{self, GtSongHints};
use cubed_sid::instrument::{Hands, Meant, Player, Program, Start, Vibrato, WaveRow};
use cubed_sid::song::SidSong;
use cubed_sid::{Chip, SidSongPlayer, GT_TABLE_CLOCK_HZ};

use super::super::{files, voice as program};
use super::*;

/// What one frame has in the registers: frequency, pulse width, control, cutoff.
type Registers = [u16; 4];

/// The settings of a voice as the node hands them to the instrument.
fn instrument_of(voice: &Value) -> (Program, Hands) {
    let entry = program::program(voice).unwrap();
    let set = entry["set"].as_array().unwrap().iter();
    let number = |s: &Value| Some((s[1].as_str()?.to_string(), s[2].as_f64()?));
    let set: HashMap<String, f64> = set.filter_map(number).collect();
    let get = |key: &str, rest: f64| set.get(key).copied().unwrap_or(rest);
    let mut program = Program {
        first: get("first", 0.0) as u8,
        filter: get("filter", 0.0) as u8,
        vibrato: Vibrato {
            in_steps: get("vibrato_by", 0.0) > 0.0,
            frames: get("vibrato_frames", 4.0) as u8,
            delay: get("vibrato_delay", 16.0) as u8,
        },
        // (The numbers of GoatTracker's table of notes.)
        clock_hz: GT_TABLE_CLOCK_HZ,
        ..Program::default()
    };
    program.wave.count = get("wave_rows", 1.0) as usize;
    program.wave.back = get("wave_loop", 0.0) as usize;
    for (i, row) in program.wave.rows.iter_mut().enumerate() {
        let get = |what: &str, rest| get(&format!("w{}_{what}", i + 1), rest);
        *row = WaveRow {
            wave: get("wave", if i == 0 { 65.0 } else { 0.0 }) as u8,
            note: get("note", 0.0) as i16,
            meant: [Meant::Key, Meant::Fixed, Meant::Before][get("as", 0.0) as usize],
            frames: get("frames", 1.0) as u8,
            slide: get("slide", 0.0) as i32,
        };
    }
    for (name, table) in [
        ("pulse", &mut program.pulse),
        ("filter", &mut program.cutoff),
    ] {
        table.count = get(&format!("{name}_rows"), 0.0) as usize;
        table.back = get(&format!("{name}_loop"), 0.0) as usize;
        for (i, row) in table.rows.iter_mut().enumerate() {
            let get = |what: &str| get(&format!("{}{}_{what}", &name[..1], i + 1), 0.0);
            (row.to, row.frames) = (get("to") as i16, get("frames") as u8);
        }
    }
    let hands = Hands {
        pulse: get("pulse", 2048.0),
        cutoff: get("cutoff", 1024.0),
        vibrato: get("vibrato", 0.0),
        ..Hands::default()
    };
    (program, hands)
}

fn registers(chip: &Chip) -> Registers {
    let r = |at: u8| u16::from(chip.written(at));
    let cutoff = r(0x15) & 7 | r(0x16) << 3;
    [r(0) | r(1) << 8, r(2) | r(3) << 8, r(4), cutoff]
}

/// What the node writes for a key: 0 is C-0.
fn ours(voice: &Value, key: i32, frames: usize) -> Vec<Registers> {
    let (program, mut hands) = instrument_of(voice);
    hands.hz = 440.0 * (f64::from(key - 57) / 12.0).exp2();
    let mut chip = Chip::new(SidModel::Sid8580).unwrap();
    let mut player = Player::new();
    player.start(Start::Clean, &mut chip);
    let frame = |_| {
        player.frame(&program, &hands, &mut chip);
        chip.flush_writes();
        registers(&chip)
    };
    (0..frames).map(frame).collect()
}

/// What the song player writes for the same note.
fn played(song: &SidSong, instrument: usize, key: i32, frames: usize) -> Vec<Registers> {
    let mut player = SidSongPlayer::new(song.clone(), 48_000.0).unwrap();
    player.set_preview(true);
    assert!(player.preview_note_on(instrument, key as u8));
    let mut cutoff = 0;
    let frame = |_| {
        player.frame();
        let mut now = registers(player.chip());
        // (A note of the preview is struck before the frame and one of a song within it, behind
        // the filter's turn: there the filter's table is a frame later, with the others.)
        std::mem::swap(&mut cutoff, &mut now[3]);
        now
    };
    (0..frames).map(frame).collect()
}

/// Where the two part, and how: the register and the frame. A register that nobody hears is not
/// looked at: the width without a pulse, the frequency under the test bit, a cutoff without a
/// filter.
fn apart(song: &SidSong, instrument: usize, voice: &Value, key: i32) -> Option<String> {
    let frames = 1_200;
    let have = ours(voice, key, frames);
    let filtered = voice.get("filter").is_some();
    let wants = played(song, instrument, key, frames);
    // Without a wave for the first frame the voice has no such frame, and is one ahead.
    let skip = usize::from(voice.get("first").is_none());
    let wants = wants.into_iter().enumerate().skip(skip);
    for (have, (frame, want)) in have.into_iter().zip(wants) {
        // (In its first frame a note still has the pitch and the width of the one before it.)
        // An oscillator that stands still is silent too, whatever its waveform.
        let still = want[0] == 0;
        let sounds = frame > 0 && want[2] & 8 == 0 && want[2] >= 0x10 && !still;
        for (i, name) in ["frequency", "width", "control", "cutoff"]
            .iter()
            .enumerate()
        {
            let heard = match i {
                0 => sounds,
                1 => sounds && want[2] & 0x40 != 0 && voice.get("pulse").is_some(),
                2 => true,
                _ => sounds && filtered,
            };
            // (GoatTracker writes the width with its lowest bit clear. Where an instrument has
            // no wave for its first frame it leaves the gate alone: open, in a song.)
            let same = match i {
                1 => have[i] & 0xFFE == want[i] & 0xFFE,
                2 if still => have[i] & 15 == want[i] & 15,
                2 if skip == 1 => have[i] & 0xFE == want[i] & 0xFE,
                _ => have[i] == want[i],
            };
            if heard && !same {
                return Some(format!(
                    "{name} of frame {frame} at {key}: {:#x}, not {:#x}",
                    have[i], want[i]
                ));
            }
        }
    }
    None
}

/// Every instrument of a song: how many are the same to the last register, and what is lost of
/// the others.
fn check(name: &str, song: &SidSong) -> (usize, usize) {
    let origin = Origin {
        tables: &song.tables,
        model: song.model,
        speed: song.speed_multiplier,
    };
    let (mut exact, mut all) = (0, 0);
    for (i, instrument) in song.instruments.iter().enumerate() {
        if instrument.wave_ptr == 0 {
            continue;
        }
        let voice = voice(instrument, &origin);
        let what = String::from_utf8_lossy(&instrument.name).to_string();
        // (Above the chip's highest note the node plays an octave lower and a song nothing.)
        let table = text::waves(voice["wave"].as_str().unwrap()).unwrap();
        let up = table.rows.iter().map(|row| match row.note {
            Note::Key(up) => up,
            _ => 0,
        });
        let high = 67.min(94 - i32::from(up.max().unwrap_or(0)));
        let differs = [24, 48, high]
            .iter()
            .find_map(|key| apart(song, i + 1, &voice, *key));
        all += 1;
        exact += usize::from(differs.is_none());
        let lost = voice.get("lost");
        if let Some(differs) = &differs {
            println!("{name} {} {what}: {differs}\n   {voice}", i + 1);
        }
        assert!(differs.is_none() || lost.is_some(), "{name} {what}");
    }
    (exact, all)
}

fn fixture(name: &str) -> SidSong {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../sid/tests/fixtures/");
    let file = std::fs::read(format!("{folder}{name}")).unwrap();
    read(&file).unwrap()
}

fn read(file: &[u8]) -> Result<SidSong, String> {
    if file.starts_with(b"ASID") {
        return SidSong::parse(file).map_err(|e| e.to_string());
    }
    if let [b'G', b'T', b'I', version @ b'2'..=b'5', rest @ ..] = file {
        // An instrument alone, in the place of the first of a song.
        let (instrument, tables) = files::instrument(files::Bytes(rest), *version)?;
        let mut song = fixture("sid/s3-chain.asid");
        song.instruments = vec![instrument; song.instruments.len()];
        song.tables = tables;
        return Ok(song);
    }
    let read = goattracker::import(file, GtSongHints::default());
    read.map(|i| i.song).map_err(|e| e.to_string())
}

#[test]
fn the_instruments_of_songs_write_the_same_registers() {
    // (Of the others a pulse table is longer than the node's, or never comes back.)
    for (name, whole) in [
        ("sid/s3-chain.asid", (2, 2)),
        ("sid/s59-drum-example.asid", (3, 3)),
        ("goattracker/gts5_basics.sng", (2, 2)),
        ("goattracker/gt1_commands.sng", (3, 3)),
        ("goattracker/gt1_pulse.sng", (6, 8)),
        ("goattracker/gt1_filter.sng", (3, 3)),
        ("goattracker/gt1_arpeggio.sng", (5, 5)),
    ] {
        assert_eq!(check(name, &fixture(name)), whole, "{name}");
    }
}

/// `SID_FILES=folder`: the same for whatever songs and instruments are in it, to see how many come
/// over whole. `SID_VOICES=file` writes the voices there.
#[test]
fn files_of_ones_own() {
    let Some(folder) = std::env::var_os("SID_FILES") else {
        return;
    };
    let mut files: Vec<_> = std::fs::read_dir(folder).unwrap().flatten().collect();
    files.sort_by_key(|f| f.path());
    let (mut exact, mut all) = (0, 0);
    let mut lost: HashMap<String, usize> = HashMap::new();
    let mut written = String::new();
    for file in files {
        let bytes = std::fs::read(file.path()).unwrap();
        let name = file.file_name().to_string_lossy().to_string();
        let voices = files::read(&bytes);
        for voice in voices.iter().flatten() {
            written += &format!("{name}\t{}\t{}\n", voice.name, voice.voice);
            for what in voice.voice["lost"].as_array().into_iter().flatten() {
                *lost.entry(what.as_str().unwrap().into()).or_default() += 1;
            }
        }
        println!("{name}: {:?}", voices.as_ref().map(Vec::len));
        if let Ok(song) = read(&bytes) {
            let (e, a) = check(&name, &song);
            println!("{name}: {e} of {a}");
            (exact, all) = (exact + e, all + a);
        }
    }
    if let Some(file) = std::env::var_os("SID_VOICES") {
        std::fs::write(file, written).unwrap();
    }
    println!("{exact} of {all}; lost: {lost:#?}");
}
