//! The files that instruments of this chip come in, each known by what is in it:
//!
//! | file | from | what is not taken over |
//! |---|---|---|
//! | `.sbi`, `.ibk` (`SBI`, `2OP`, `4OP`, `IBK`), many in one file too | Creative's Sound Blaster and the drivers for Unix | the echo and chorus some of them name |
//! | `.op2` (`#OPL_II#`), Doom's `GENMIDI` | DMX | notes that its driver folds back into its eight octaves |
//! | `.wopl`, `.opli` (`WOPL3-`) | the OPL3 bank editor | the velocity offset, the volume model, the times of its driver |
//! | `.a2i`, `.a2b`, `.a2w`, `.a2f`, `.a2m` (`_A2`) | Adlib Tracker II | what `a2.rs` says of its tables |
//! | `.bnk` (`ADLIB-`), `.ins` (no mark: 54 or 80 bytes within the bounds of a voice) | AdLib's own programs | |
//! | `.s3m` | Scream Tracker 3 | the drum kinds, which it does not play itself: they are plain voices here |
//!
//! The eleven registers of a voice are taken as they are. Beside them a player had one for the whole
//! chip that says which half of an octave has the faster envelopes, where they are faster up the
//! keys at all: Adlib Tracker II's instruments have it as that player did, and those of Doom's bank
//! where it makes them exact (`split_as_the_tracker`).
//!
//! The formats are known from their descriptions: the specification of WOPL and that of OP2 beside
//! the OPL3 bank editor, the modding wiki (SBI, BNK, INS) and `techinfo.htm` of Adlib Tracker II.

mod a2;
mod a2_table;
mod adlib;
mod bank;
#[cfg(test)]
mod tests;

use serde_json::{json, Value};

use super::super::{hexadecimal, Voice};
use super::voice::Settings;

/// `None`: the file is of another kind.
type Read = Option<Result<Vec<Voice>, String>>;

pub(super) fn read(file: &[u8]) -> Result<Vec<Voice>, String> {
    let readers: [fn(&[u8]) -> Read; 8] = [
        bank::sbi,
        bank::ibk,
        bank::op2,
        bank::wopl,
        a2::read,
        adlib::bnk,
        adlib::ins,
        adlib::s3m,
    ];
    let read = readers.iter().find_map(|reader| reader(file));
    read.unwrap_or_else(|| Ok(Vec::new()))
}

/// A voice of one or two times eleven registers.
fn voice(registers: &[u8]) -> Settings {
    let mut voice = Settings::new();
    voice.insert("registers".into(), hexadecimal(registers));
    voice
}

/// The player of this voice had its chip count the speed of envelopes up the keys by the other
/// half of the octave (`note_select`), which only operators that have such a speed (`ksr`) tell.
fn split_as_the_tracker(voice: &mut Settings, registers: &[u8]) {
    let mut flags = registers.chunks(11).flat_map(|r| &r[..2]);
    if flags.any(|flags| flags & 0x10 != 0) {
        voice.insert("note_select".into(), json!(true));
    }
}

fn named(name: String, voice: Settings) -> Voice {
    let voice = Value::Object(voice);
    Voice { name, voice }
}

/// The registers of a pair make a sound: an operator without an attack never leaves silence.
fn sounds(registers: &[u8]) -> bool {
    registers.len() > 5 && (registers[4] | registers[5]) >> 4 != 0
}

/// A name as those files have it: it ends at a zero, and blanks fill it up.
fn text(bytes: &[u8]) -> String {
    let own = bytes.split(|b| *b == 0).next().unwrap_or(&[]);
    clean(&String::from_utf8_lossy(own))
}

fn clean(name: &str) -> String {
    let seen: String = name.chars().filter(|c| !c.is_control()).collect();
    seen.trim().to_owned()
}

/// A second voice beside the first, this far from it.
fn second(voice: &mut Settings, semitones: i32, cents: f64) {
    let whole = (cents / 100.0).trunc();
    let semitones = (semitones + whole as i32).clamp(-48, 48);
    voice.insert("mode".into(), json!(2));
    voice.insert("second_semi".into(), json!(semitones));
    voice.insert("second_cents".into(), json!(cents - 100.0 * whole));
}

/// Where a bank of General MIDI has a sound: a program, or the key that strikes a drum.
fn place(voice: &mut Settings, at: Value) {
    voice.insert("place".into(), at);
}

/// `N` bytes from here on, if the file has them.
fn at<const N: usize>(file: &[u8], from: usize) -> Option<[u8; N]> {
    let end = from.checked_add(N)?;
    file.get(from..end)?.try_into().ok()
}
