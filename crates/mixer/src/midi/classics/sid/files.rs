//! The files of GoatTracker (Lasse Öörni), the tracker most music for this chip is written with:
//! an instrument (`.ins`), and a song (`.sng`, and the `.asid` of this engine), of which every
//! instrument is read.
//!
//! The form of an instrument is in GoatTracker 2's manual, 6.2: `GTI5`, nine numbers, a name, and
//! the rows of the four tables that it uses, with the pointers and the jumps of the song it was
//! saved from. The older ones differ in this, by what the manual's list of versions says of
//! songs and by what GoatTracker 2 does with such a file:
//!
//! | | |
//! |---|---|
//! | `GTI4` | an instrument that goes on from the last note has a first wave of 0, one without a hard restart has its upper bit |
//! | `GTI3` | and a pulse moves twice as fast as the table says |
//! | `GTI2` | and there is no speed table: the vibrato is one number, its speed and its depth |
//! | `GTI!` | GoatTracker 1: the wave table within, a pulse between two limits, one step of a filter |

use cubed_sid::goattracker::{self, GtSongHints};
use cubed_sid::song::{Instrument, SidSong, TableKind, TableRow, Tables};
use cubed_sid::SidModel;

use super::super::Voice;
use super::convert::{self, Origin};

const NAME: usize = 16;

/// The bytes of a file, one after the other.
pub(super) struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let (taken, rest) = self
            .0
            .split_at_checked(count)
            .ok_or("the instrument file ends too early")?;
        self.0 = rest;
        Ok(taken)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn table(&mut self) -> Result<Vec<TableRow>, String> {
        let count = self.byte()?.into();
        let (left, right) = (self.take(count)?, self.take(count)?);
        let rows = left.iter().zip(right);
        Ok(rows
            .map(|(&left, &right)| TableRow { left, right })
            .collect())
    }
}

/// An instrument of GoatTracker 2 and its tables. `version` is the last character of `GTI5`.
pub(super) fn instrument(mut file: Bytes, version: u8) -> Result<(Instrument, Tables), String> {
    let with_speeds = version > b'2';
    let mut next = || file.byte();
    let (attack_decay, sustain_release) = (next()?, next()?);
    let mut pointers = [next()?, next()?, next()?, 0];
    if with_speeds {
        pointers[3] = next()?;
    }
    let vibrato_delay = next()?;
    // (Before the speed table the vibrato was here: its speed, and its depth in sixteens.)
    let vibrato = if with_speeds { 0 } else { next()? };
    let (mut gate_timer, mut first_wave) = (next()?, next()?);
    let name = file.take(NAME)?;

    let mut tables = Tables::default();
    for (kind, pointer) in TableKind::ALL.into_iter().zip(&mut pointers) {
        if kind == TableKind::Speed && !with_speeds {
            if vibrato != 0 {
                let (left, right) = (vibrato >> 4, vibrato << 4);
                tables.speed.push(TableRow { left, right });
                *pointer = 1;
            }
            continue;
        }
        let mut rows = file.table()?;
        if kind != TableKind::Speed {
            // The jumps are those of the song's table, where the first of these rows was the one
            // that the pointer names.
            for row in rows.iter_mut().filter(|r| r.left == 0xFF && r.right != 0) {
                row.right = row.right.wrapping_sub(*pointer).wrapping_add(1);
            }
        }
        *pointer = u8::from(!rows.is_empty());
        *tables.get_mut(kind) = rows;
    }
    if version < b'4' {
        for row in tables.pulse.iter_mut().filter(|r| r.left < 0x80) {
            row.right = (row.right as i8).saturating_mul(2) as u8;
        }
    }
    if version < b'5' {
        if first_wave >= 0x80 {
            first_wave &= 0x7F;
            gate_timer |= 0x80;
        }
        if first_wave == 0 {
            gate_timer |= 0x40;
        }
    }
    let [wave_ptr, pulse_ptr, filter_ptr, speed_ptr] = pointers;
    let instrument = Instrument {
        name: name.iter().copied().take_while(|b| *b != 0).collect(),
        attack: attack_decay >> 4,
        decay: attack_decay & 15,
        sustain: sustain_release >> 4,
        release: sustain_release & 15,
        first_wave,
        gate_timer: gate_timer & 0x3F,
        hard_restart: gate_timer & 0x80 == 0,
        no_gate_off: gate_timer & 0x40 != 0,
        vibrato_delay,
        wave_ptr,
        pulse_ptr,
        filter_ptr,
        speed_ptr,
    };
    Ok((instrument, tables))
}

/// An instrument of GoatTracker 1 as a song that has nothing else, which its reader converts.
fn song_of_one(mut file: Bytes) -> Result<SidSong, String> {
    const INSTRUMENTS: usize = 31;
    let head = file.take(8)?;
    let name = file.take(NAME)?;
    let waves = file.take(usize::from(head[7] / 2) * 2)?;
    let filter = match head[6] {
        0 => &[0; 4],
        _ => file.take(4)?,
    };
    let mut song = b"GTS!".to_vec();
    song.resize(100, 0);
    // One tune: on each of the three voices pattern 0, and back to it.
    song.push(1);
    song.extend([2, 0, 0xFF, 0].repeat(3));
    song.extend(&head[..6]);
    song.extend([u8::from(head[6] != 0), waves.len() as u8]);
    song.extend([name, waves].concat());
    song.resize(song.len() + (INSTRUMENTS - 1) * (8 + NAME), 0);
    // One pattern: a note of the instrument, and the end.
    song.extend([1, 6, 0, 1 << 3, 0, 0xFF, 0, 0]);
    // The filter's 64 steps of four bytes, the last of which is the one that comes next: none.
    song.resize(song.len() + 4, 0);
    song.extend([filter[0], filter[1], filter[2], 0]);
    song.resize(song.len() + 62 * 4, 0);
    let read = goattracker::import(&song, GtSongHints::default());
    Ok(read.map_err(|e| e.to_string())?.song)
}

/// The instruments of a song that make a sound.
fn of_song(song: &SidSong) -> Vec<Voice> {
    let origin = Origin {
        tables: &song.tables,
        model: song.model,
        speed: song.speed_multiplier,
    };
    let heard = |i: &&Instrument| i.wave_ptr != 0 || (0x10..0xFE).contains(&i.first_wave);
    let voice = |(at, i): (usize, &Instrument)| Voice {
        name: name(i, at),
        voice: convert::voice(i, &origin),
    };
    let all = song.instruments.iter().enumerate();
    all.filter(|(_, i)| heard(i)).map(voice).collect()
}

/// An instrument's name, or its number in the song.
fn name(instrument: &Instrument, at: usize) -> String {
    let name: String = instrument.name.iter().map(|b| *b as char).collect();
    match name.trim() {
        "" => format!("Instrument {}", at + 1),
        name => name.to_string(),
    }
}

pub(super) fn read(file: &[u8]) -> Result<Vec<Voice>, String> {
    let song = match file {
        [b'G', b'T', b'I', b'!', rest @ ..] => song_of_one(Bytes(rest))?,
        [b'G', b'T', b'I', version @ b'2'..=b'5', rest @ ..] => {
            let (instrument, tables) = instrument(Bytes(rest), *version)?;
            let origin = Origin {
                tables: &tables,
                model: SidModel::Sid6581,
                speed: 1,
            };
            return Ok(vec![Voice {
                name: name(&instrument, 0),
                voice: convert::voice(&instrument, &origin),
            }]);
        }
        [b'A', b'S', b'I', b'D', ..] => SidSong::parse(file).map_err(|e| e.to_string())?,
        _ if goattracker::looks_like_gt_song(file) => {
            let read = goattracker::import(file, GtSongHints::default());
            read.map_err(|e| e.to_string())?.song
        }
        _ => return Ok(Vec::new()),
    };
    let voices = of_song(&song);
    if voices.is_empty() {
        return Err("the song has no instruments".into());
    }
    Ok(voices)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An instrument file by hand: what is before the name, the name, and the rows of its tables.
    fn file(ident: &[u8], head: &[u8], name: &str, tables: &[&[(u8, u8)]]) -> Vec<u8> {
        let mut file = [ident, head].concat();
        file.extend(format!("{name:\0<16}").bytes());
        for rows in tables {
            file.push(rows.len() as u8);
            file.extend(rows.iter().map(|r| r.0));
            file.extend(rows.iter().map(|r| r.1));
        }
        file
    }

    /// The one voice of a file, as text.
    fn voice(file: &[u8]) -> String {
        let voices = read(file).unwrap();
        assert_eq!(voices.len(), 1);
        assert_eq!(voices[0].name, "Mine");
        voices[0].voice.to_string()
    }

    #[test]
    fn an_instrument_comes_with_the_jumps_of_its_song() {
        // Its tables stood in rows 20, 7 and 5 of the song's, and its vibrato in row 3.
        let wave = [(0x81, 0xDF), (0x41, 0), (0, 0x80), (0xFF, 22)];
        let pulse = [(0x88, 0), (32, 0x20), (32, 0xE0), (0xFF, 8)];
        let filter = [(0x90, 0xA1), (0, 0x40), (0xFF, 0)];
        let head = [0x09, 0xA7, 20, 7, 5, 3, 2, 2, 9];
        let five = file(
            b"GTI5",
            &head,
            "Mine",
            &[&wave, &pulse, &filter, &[(2, 0x20)]],
        );
        // (The row that it goes round in changes nothing.)
        let want = concat!(
            r#"{"adsr":[0,9,10,7],"cutoff":512,"filter":1,"first":"test","#,
            r#""pulse":"2048 2048 |: 3072*32 2048*32 :|","resonance":10,"#,
            r#""vibrato":[32,4,3],"vibrato_by":1,"wave":"noise@B7 pulse"}"#
        );
        let have = voice(&five);
        assert_eq!(have, want);

        // The one before said with the first wave whether it has a hard restart, and with none
        // that it goes on from the last note.
        let four = |first| [&head[..8], &[first]].concat();
        let four = |first| {
            file(
                b"GTI4",
                &four(first),
                "Mine",
                &[&wave, &pulse, &filter, &[]],
            )
        };
        assert!(voice(&four(0x89)).contains(r#""first":"test""#));
        assert!(voice(&four(0x89)).contains(r#""restart":"As the chip does""#));
        assert!(voice(&four(0)).contains(r#""legato":true"#));
        // The one before that moved the pulse twice as fast.
        let slow = [(0x88, 0), (32, 0x10), (32, 0xF0), (0xFF, 8)];
        let three = file(
            b"GTI3",
            &head,
            "Mine",
            &[&wave, &slow, &filter, &[(2, 0x20)]],
        );
        assert_eq!(voice(&three), want);
        // And the first had the vibrato as one number.
        let two = [&head[..5], &[2, 0x22, 2, 9]].concat();
        let two = file(b"GTI2", &two, "Mine", &[&wave, &slow, &filter]);
        assert_eq!(voice(&two), want);
    }

    #[test]
    fn an_instrument_of_goattracker_1_is_read_as_its_songs_are() {
        // The width from $800 by $20 a frame between $400 and $C00.
        let head = [0x09, 0xA7, 0x80, 0x10, 0x40, 0xC0, 0, 4];
        let mut one = file(b"GTI!", &head, "Mine", &[]);
        one.extend([0x81, 0xDF, 0x41, 0]);
        let have = voice(&one);
        assert!(have.contains(r#""adsr":[0,9,10,7]"#), "{have}");
        assert!(have.contains(r#""wave":"noise@B7 pulse"#), "{have}");
        assert!(have.contains(r#""pulse":"2048 "#), "{have}");
    }

    #[test]
    fn a_file_that_is_cut_off_or_of_another_kind_is_no_panic() {
        let songs = concat!(env!("CARGO_MANIFEST_DIR"), "/../sid/tests/fixtures/");
        let song = std::fs::read(format!("{songs}goattracker/gts5_basics.sng")).unwrap();
        let names: Vec<_> = read(&song).unwrap().into_iter().map(|v| v.name).collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"sixteen chars!!!".to_string()), "{names:?}");
        let rows: &[&[(u8, u8)]] = &[&[(0x41, 0)], &[], &[], &[]];
        let one = file(b"GTI5", &[0; 9], "Mine", rows);
        for whole in [&song, &one] {
            for end in 4..whole.len() {
                // What it says does not matter, only that it says something.
                _ = read(&whole[..end]);
            }
        }
        assert!(read(&one[..30]).is_err());
        assert!(read(b"RIFF....WAVE").unwrap().is_empty());
        assert!(read(b"").unwrap().is_empty());
        // Whatever its numbers are.
        for seed in 0..2_000u32 {
            let mut x = seed.wrapping_mul(0x9E37_79B9) | 1;
            let mut byte = || {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x >> 24) as u8
            };
            let mut wild = file(b"GTI5", &[0; 9], "Mine", &[]);
            wild[4..13].fill_with(&mut byte);
            for _ in 0..4 {
                wild.push(20);
                wild.extend(std::iter::repeat_with(&mut byte).take(40));
            }
            for read in read(&wild).unwrap() {
                super::super::voice::program(&read.voice)
                    .unwrap_or_else(|e| panic!("{e}: {}", read.voice));
            }
        }
    }
}
