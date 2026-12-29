//! Adlib Tracker II: instruments (`.a2i`, `.a2f`), banks of them (`.a2b`, `.a2w`) and those of a
//! song (`.a2m`).
//!
//! An instrument there may have three tables that change it while it sounds: of all its registers,
//! of its note, and of its pitch. `a2_table.rs` says what of them the node's table has.
//!
//! Of two instruments that are one of four operators the first has operators 1 and 2.

use cubed_opl::a2::model::{cp437, ArpeggioMacro, FmMacro, FmMacroStep, VibratoMacro};
use cubed_opl::a2::{self, aplib, lzh, sixpack, DepackError};
use serde_json::json;

use super::super::super::Voice;
use super::super::voice::Registers;
use super::a2_table::Tables;
use super::{at, clean, named, sounds, split_as_the_tracker, voice, Read};

/// An instrument as its record of 13 or 14 bytes has it.
struct Instrument {
    name: String,
    registers: Registers,
    /// 0 both sides, 1 left, 2 right.
    side: u8,
    /// Added to the F-number.
    tune: i8,
    /// 0, or which of the chip's drums it is: 1 to 5.
    drum: u8,
}

impl Instrument {
    fn read(name: String, r: &[u8], version_9: bool) -> Option<Instrument> {
        let [side, tune] = at::<2>(r, 11)?;
        let drum = if version_9 { *r.get(13)? } else { 0 };
        Some(Instrument {
            name,
            registers: at(r, 0)?,
            side,
            tune: tune as i8,
            drum,
        })
    }

    /// It as a voice, with a second one that has operators 3 and 4.
    fn voice(self, other: Option<&Instrument>, tables: &Tables) -> Option<Voice> {
        let (registers, moved) = tables.applied(&self.registers);
        let other = other.filter(|o| sounds(&o.registers));
        if !sounds(&registers) && other.is_none() {
            return None;
        }
        let mut all = registers.to_vec();
        all.extend(other.iter().flat_map(|o| o.registers));
        let mut own = voice(&all);
        split_as_the_tracker(&mut own, &all);
        own.extend(moved);
        if self.tune != 0 {
            own.insert(
                "detune_cents".into(),
                json!(cents(self.tune as f64).round()),
            );
        }
        let sides = [Some(self.side), other.map(|o| o.side)];
        for (key, side) in ["pan", "pan2"].into_iter().zip(sides) {
            if let Some(side @ 1..=2) = side {
                own.insert(key.into(), json!(side));
            }
        }
        if let 1..=5 = self.drum {
            own.insert("drum".into(), json!(self.drum));
        }
        Some(named(self.name, own))
    }
}

/// So many steps of the F-number in cents, where it is in the middle of its octave (342 to 684).
pub(super) fn cents(steps: f64) -> f64 {
    const MIDDLE: f64 = 484.0;
    1200.0 * (1.0 + steps / MIDDLE).log2()
}

pub(super) fn read(file: &[u8]) -> Read {
    if !file.get(..3)?.eq_ignore_ascii_case(b"_a2") {
        return None;
    }
    if file.starts_with(a2::model::ID) {
        return Some(song(file));
    }
    let kinds: [(&[u8], fn(&[u8]) -> Result<Vec<Voice>, String>); 4] = [
        (b"_a2insbank_w/macros_", bank_with_tables),
        (b"_a2insbank_", bank),
        (b"_a2ins_w/fm-macro_", one_with_table),
        (b"_a2ins_", one),
    ];
    let is = |mark: &[u8]| {
        let begins = file.get(..mark.len());
        begins.is_some_and(|b| b.eq_ignore_ascii_case(mark))
    };
    let (mark, reader) = kinds.iter().find(|(mark, _)| is(mark))?;
    Some(reader(&file[mark.len()..]))
}

const EARLY: &str = "the Adlib Tracker II file ends early";

/// How the data of a version is packed.
#[derive(Clone, Copy)]
enum Packer {
    Six,
    Stored,
    Ap,
    Lzh,
}

/// The packer of versions 1 to 10 of an instrument and of a bank without tables.
fn packer(version: u8) -> Result<Packer, String> {
    match version {
        1 | 5 => Ok(Packer::Six),
        4 | 8 => Ok(Packer::Stored),
        9 => Ok(Packer::Ap),
        10 => Ok(Packer::Lzh),
        2 | 3 | 6 | 7 => Err(format!(
            "it is of version {version} of Adlib Tracker II's files, whose packer is not read"
        )),
        _ => Err(format!(
            "version {version} of Adlib Tracker II's files is not known"
        )),
    }
}

/// A block of `len` bytes from `from` on, unpacked, and at most `most` bytes long.
fn unpacked(
    file: &[u8],
    from: usize,
    len: usize,
    by: Packer,
    most: usize,
) -> Result<Vec<u8>, String> {
    let end = from.checked_add(len);
    let packed = end.and_then(|end| file.get(from..end)).ok_or(EARLY)?;
    let depack: fn(&[u8], usize) -> Result<(Vec<u8>, usize), DepackError> = match by {
        Packer::Stored => return Ok(packed.to_vec()),
        Packer::Six => sixpack::depack,
        Packer::Ap => aplib::depack,
        Packer::Lzh => lzh::depack,
    };
    let data = depack(packed, most);
    data.map(|d| d.0)
        .map_err(|e| format!("the Adlib Tracker II file is damaged: {e}"))
}

/// A name with its length before it.
fn string(room: &[u8]) -> String {
    let Some((len, text)) = room.split_first() else {
        return String::new();
    };
    clean(&cp437(&text[..text.len().min(*len as usize)]))
}

/// An instrument alone, from version 9 on with the second one of a pair behind it.
fn one(file: &[u8]) -> Result<Vec<Voice>, String> {
    let [_, _, version] = at::<3>(file, 0).ok_or(EARLY)?;
    let by = packer(version)?;
    let new = version >= 9;
    let (len, from) = match at::<2>(file, 3) {
        Some(len) if new => (u16::from_le_bytes(len) as usize, 5),
        _ => (*file.get(3).ok_or(EARLY)? as usize, 4),
    };
    let data = unpacked(file, from, len, by, 0x100)?;
    let (names, size) = if new { (14, 47) } else { (13, 36) };
    let read = |from: usize| {
        let r = data.get(from..from + size)?;
        Instrument::read(string(&r[names..]), r, new)
    };
    let first = read(0).ok_or(EARLY)?;
    let second = read(size).filter(|_| new);
    let voice = first.voice(second.as_ref(), &Tables::default());
    Ok(voice.into_iter().collect())
}

/// The bytes of a table of registers, and of the columns of it that do nothing.
const TABLE: usize = 6 + 255 * 15;
const COLUMNS: usize = 28;

/// An instrument with its table of registers, and the second one of a pair with its own.
fn one_with_table(file: &[u8]) -> Result<Vec<Voice>, String> {
    const SIZE: usize = 47 + TABLE + COLUMNS;
    let head = at::<7>(file, 0).ok_or(EARLY)?;
    let by = match head[4] {
        1 => Packer::Ap,
        2 => Packer::Lzh,
        version => return packer(version.max(11)).map(|_| Vec::new()),
    };
    let len = u16::from_le_bytes([head[5], head[6]]) as usize;
    let data = unpacked(file, 7, len, by, 2 * SIZE + 16)?;
    let read = |from: usize| {
        let r = data.get(from..from + SIZE)?;
        Instrument::read(string(&r[14..47]), r, true)
    };
    let first = read(0).ok_or(EARLY)?;
    let registers = registers_table(&data[47..47 + TABLE]);
    let tables = Tables {
        registers: Some(&registers),
        off: at(&data, 47 + TABLE).unwrap_or([0; COLUMNS]),
        ..Tables::default()
    };
    let voice = first.voice(read(SIZE).as_ref(), &tables);
    Ok(voice.into_iter().collect())
}

/// The instruments of a bank: how many, the room of a name and of a record.
struct Layout {
    count: usize,
    name: usize,
    record: usize,
}

const OLD: Layout = Layout {
    count: 250,
    name: 33,
    record: 13,
};
const NEW: Layout = Layout {
    count: 255,
    name: 33,
    record: 14,
};

impl Layout {
    fn size(&self) -> usize {
        self.count * (self.name + self.record)
    }

    fn read(&self, data: &[u8], i: usize) -> Option<Instrument> {
        let from = self.count * self.name + i * self.record;
        let record = data.get(from..from + self.record)?;
        let name = data.get(i * self.name..(i + 1) * self.name)?;
        Instrument::read(string(name), record, self.record == 14)
    }
}

fn bank(file: &[u8]) -> Result<Vec<Voice>, String> {
    let version = *file.get(4).ok_or(EARLY)?;
    let by = packer(version)?;
    let (layout, len, from) = if version >= 9 {
        let len = at::<4>(file, 5).ok_or(EARLY)?;
        (NEW, u32::from_le_bytes(len) as usize, 9)
    } else {
        let len = at::<2>(file, 5).ok_or(EARLY)?;
        (OLD, u16::from_le_bytes(len) as usize, 7)
    };
    let data = unpacked(file, from, len, by, layout.size() + 129)?;
    if data.len() < layout.size() {
        return Err(EARLY.into());
    }
    let instruments = (0..layout.count).map(|i| layout.read(&data, i)).collect();
    let pairs = data.get(layout.size()..).unwrap_or(&[]);
    Ok(voices(instruments, pairs, |_| Tables::default()))
}

fn bank_with_tables(file: &[u8]) -> Result<Vec<Voice>, String> {
    const NOTES: usize = 5 + 255;
    const PITCH: usize = 6 + 255;
    let version = *file.get(4).ok_or(EARLY)?;
    let (by, blocks) = match version {
        1 => (Packer::Ap, 2),
        2 => (Packer::Ap, 3),
        3 => (Packer::Lzh, 3),
        _ => return packer(version.max(11)).map(|_| Vec::new()),
    };
    let sizes = [
        NEW.size() + 255 * TABLE + 129,
        255 * (NOTES + PITCH),
        255 * COLUMNS,
    ];
    let mut data = Vec::new();
    let mut from = 5 + 4 * blocks;
    for (i, most) in sizes[..blocks].iter().enumerate() {
        let len = at::<4>(file, 5 + 4 * i).ok_or(EARLY)?;
        let len = u32::from_le_bytes(len) as usize;
        data.push(unpacked(file, from, len, by, *most)?);
        from += len;
    }
    let (first, moves) = (&data[0], &data[1]);
    if first.len() < NEW.size() + 255 * TABLE || moves.len() < sizes[1] {
        return Err(EARLY.into());
    }
    let nth = |size: usize, i: usize| i * size..(i + 1) * size;
    let registers: Vec<FmMacro> = (0..255)
        .map(|i| registers_table(&first[NEW.size()..][nth(TABLE, i)]))
        .collect();
    let (mut notes, mut pitch) = (Vec::new(), Vec::new());
    for i in 0..255 {
        let (n, p) = moves[nth(NOTES + PITCH, i)].split_at(NOTES);
        notes.push(ArpeggioMacro {
            length: n[0],
            speed: n[1],
            loop_begin: n[2],
            loop_length: n[3],
            keyoff_pos: n[4],
            data: n[5..].to_vec(),
        });
        pitch.push(VibratoMacro {
            length: p[0],
            speed: p[1],
            delay: p[2],
            loop_begin: p[3],
            loop_length: p[4],
            keyoff_pos: p[5],
            data: p[6..].iter().map(|b| *b as i8).collect(),
        });
    }
    let instruments = (0..NEW.count).map(|i| NEW.read(first, i)).collect();
    let pairs = first.get(NEW.size() + 255 * TABLE..).unwrap_or(&[]);
    let off = |i: usize| data.get(2).and_then(|d| at(d, i * COLUMNS));
    let tables = |i: usize| {
        let off = off(i).unwrap_or([0; COLUMNS]);
        Tables::of(&registers[i], off, &notes, &pitch)
    };
    Ok(voices(instruments, pairs, tables))
}

fn registers_table(r: &[u8]) -> FmMacro {
    let step = |s: &[u8; 15]| FmMacroStep {
        fm: at(s, 0).unwrap_or_default(),
        freq_slide: i16::from_le_bytes([s[11], s[12]]),
        panning: s[13],
        duration: s[14],
    };
    FmMacro {
        length: r[0],
        loop_begin: r[1],
        loop_length: r[2],
        keyoff_pos: r[3],
        arpeggio_table: r[4],
        vibrato_table: r[5],
        steps: r[6..].as_chunks::<15>().0.iter().map(step).collect(),
    }
}

/// The instruments of a song.
fn song(file: &[u8]) -> Result<Vec<Voice>, String> {
    let song = a2::parse(file).map_err(|e| format!("the Adlib Tracker II song in it: {e}"))?;
    let read = |i: &a2::model::Instrument| Instrument {
        name: clean(&cp437(&i.name)),
        registers: i.fm,
        side: i.panning,
        tune: i.finetune,
        drum: i.voice_type,
    };
    let instruments = song.instruments.iter().map(|i| Some(read(i))).collect();
    // The tables go on so many times a second, a song's rows at the same or slower.
    let rate = (song.tempo.max(18) as f64 * song.macro_speedup.max(1) as f64).clamp(1.0, 400.0);
    let tables = |i: usize| {
        let off = song.disabled_fm_columns.get(i).copied();
        let off = off.unwrap_or([0; COLUMNS]);
        let own = song.fm_macros.get(i);
        let tables = own.map(|t| Tables::of(t, off, &song.arpeggio_macros, &song.vibrato_macros));
        Tables {
            rate,
            ..tables.unwrap_or_default()
        }
    };
    let mut found = voices(instruments, &song.four_op_instruments, tables);
    for (key, bit) in [("deep_tremolo", 8), ("deep_vibrato", 16)] {
        for voice in found.iter_mut().filter(|_| song.flags & bit != 0) {
            voice.voice[key] = json!(true);
        }
    }
    Ok(found)
}

/// The voices of a list of instruments. `pairs` has how many pairs of four operators there are,
/// then the number of the first instrument of each.
fn voices<'a>(
    instruments: Vec<Option<Instrument>>,
    pairs: &[u8],
    tables: impl Fn(usize) -> Tables<'a>,
) -> Vec<Voice> {
    let count = pairs.first().map_or(0, |n| *n as usize);
    let pairs: Vec<usize> = (pairs.iter().skip(1).take(count))
        .filter_map(|n| (*n as usize).checked_sub(1))
        .collect();
    let mut instruments = instruments.into_iter().enumerate().peekable();
    let mut found = Vec::new();
    while let Some((i, own)) = instruments.next() {
        let other = if pairs.contains(&i) {
            instruments.next().and_then(|(_, other)| other)
        } else {
            None
        };
        found.extend(own.and_then(|own| own.voice(other.as_ref(), &tables(i))));
    }
    found
}
