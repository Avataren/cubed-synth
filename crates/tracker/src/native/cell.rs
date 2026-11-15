//! The text-cell grammar of a native song: what the DAW's pattern grid holds
//! in a cell (`"C-4"`, `"01"`, `"A0"`, `"M80"`, `"F06"`) and what it means.
//!
//! Ports of `note-utils.ts` (`parseTrackerNoteSymbol`, `parseTrackerVolume`,
//! `parseEffectCommand`, `midiToTrackerNote`) and `instrument-ids.ts`
//! (`normalizeInstrumentId`), quirks included: the DAW's cell parsers are
//! lenient in odd ways (a lowercase note is fine, `B-9` is MIDI 131, a volume
//! of `4.` is 4 and `.8` is none, `M12` is macro 1 at 0x20 while `M42` is macro
//! 0 at 0x42), a song written by hand or by another tool leans on every one of
//! them, and the step builder in [`super::program`] is checked against the
//! DAW's own output for all of them.
//!
//! JavaScript semantics are reproduced where the DAW's behaviour depends on
//! them: `String.trim` (the JS whitespace set, not Rust's), `Number(text)`,
//! `parseInt(text, 16)` and `toUpperCase`, with text indexed by UTF-16 code
//! unit as JavaScript does.

use super::model::NativeEntry;
use crate::profile::{Decoded, Effect, EffectType, Profile, MOD_EXTENDED};
use serde_json::Value;

/// What a cell's note column says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NativeNote {
    /// No note (a blank column, or text that is not a note: flats, `---`).
    #[default]
    None,
    /// `###`: the only release token.
    Off,
    /// A note, as a MIDI number (`C-4` is 60). Not clamped: `B-9` is 131 and
    /// `C--1` is 0; the grid writer clamps to 0..=127.
    On(i32),
}

/// What an effect column says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ParsedEffect {
    /// `M`, `N`, `O`, `P`: an instrument macro (0..=3) set to `value` (0..=1).
    Macro { index: u8, value: f64 },
    /// `F01`-`F1F` (ticks per row), and `F00`, which is `Speed(0)`: a native
    /// song reads it as speed 1, not as a stop.
    Speed(u8),
    /// `F20`-`FFF` (beats per minute).
    Tempo(u8),
    /// Everything else a channel does: slides, vibrato, jumps, `Exy`.
    Effect(Effect),
}

/// One cell of a pattern, parsed: the note, the instrument, the volume and
/// two effect columns.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NativeCell {
    pub note: NativeNote,
    /// `None` for a blank column. `Some(0)` is an id no slot has (`"00"`,
    /// `"0A"`, `"131"`, `"1.5"`, a name): it names no instrument, but a note row
    /// that carries it still counts as stating one.
    pub instrument: Option<u16>,
    /// 0..=255 (`FF` is full); `Some(0)` is the text `00`, not a blank.
    pub volume: Option<u8>,
    /// Effect columns 1 and 2 (JSON keys `macro` and `macro2`).
    pub columns: [Option<ParsedEffect>; 2],
}

impl NativeCell {
    /// A cell from the numbers a live edit carries (a letter and a parameter
    /// byte for each column), exactly as the canonical text of those numbers
    /// would parse: `from_parts(.., Some((b'M', 0x12)), ..)` is `"M12"`, macro 1
    /// at 0x20. No allocation: this is the audio thread's path.
    ///
    /// `instrument` 0 is a blank column; 1..=130 a slot; anything above names
    /// no slot (like the text `"131"`). A letter outside `0-9 A-Z` (lowercase is
    /// folded up) is no effect.
    pub fn from_parts(
        note: NativeNote,
        instrument: u16,
        volume: Option<u8>,
        col1: Option<(u8, u8)>,
        col2: Option<(u8, u8)>,
    ) -> NativeCell {
        NativeCell {
            note,
            instrument: match instrument {
                0 => None,
                1..=130 => Some(instrument),
                _ => Some(0),
            },
            volume,
            columns: [
                col1.and_then(|(letter, param)| effect_from_parts(letter, param)),
                col2.and_then(|(letter, param)| effect_from_parts(letter, param)),
            ],
        }
    }

    /// A cell from its five text columns (`None` or empty: blank).
    pub fn from_text(
        note: Option<&str>,
        instrument: Option<&str>,
        volume: Option<&str>,
        col1: Option<&str>,
        col2: Option<&str>,
    ) -> NativeCell {
        NativeCell {
            note: note.map_or(NativeNote::None, parse_note),
            instrument: instrument.and_then(parse_instrument),
            volume: volume.and_then(parse_volume),
            columns: [col1.and_then(parse_effect), col2.and_then(parse_effect)],
        }
    }

    /// Whether the cell holds nothing.
    pub fn is_empty(&self) -> bool {
        *self == NativeCell::default()
    }
}

impl NativeEntry {
    /// The entry's cell, parsed.
    ///
    /// An entry that carries a numeric `effectCommand` (and optional
    /// `effectParam`) beside its text, as the DAW's module importers write,
    /// has effect column 1 read from those bytes through the native profile
    /// instead of from the text (the DAW's `decodeRawEffect`); a native song
    /// never has them, so this only matters to a file that was imported and
    /// converted by another tool. The bytes are read as integers.
    pub fn cell(&self) -> NativeCell {
        let mut cell = NativeCell::from_text(
            self.note.as_deref(),
            self.instrument.as_deref(),
            self.volume.as_deref(),
            self.macro_.as_deref(),
            self.macro2.as_deref(),
        );
        if let Some(command) = self.extras.get("effectCommand") {
            cell.columns[0] = raw_effect(command, self.extras.get("effectParam"));
        }
        cell
    }
}

// ------------------------------------------------------------------- JS text

/// JavaScript's `WhiteSpace` and `LineTerminator` (what `String.trim` strips,
/// and `Number` and `parseInt` skip): not Rust's `char::is_whitespace` (that
/// has U+0085 and lacks U+FEFF).
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\u{9}'..='\u{D}'
            | ' '
            | '\u{A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

fn is_js_space_unit(u: u16) -> bool {
    char::from_u32(u as u32).is_some_and(is_js_space)
}

/// `text.trim()`.
fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

fn unit(c: char) -> u16 {
    c as u16
}

/// The value of a hex digit code unit (either case), or none.
fn hex_value(u: u16) -> Option<u8> {
    match u {
        0x30..=0x39 => Some((u - 0x30) as u8),
        0x41..=0x46 => Some((u - 0x41 + 10) as u8),
        0x61..=0x66 => Some((u - 0x61 + 10) as u8),
        _ => None,
    }
}

/// `Number.parseInt(text, 16)` over UTF-16 code units: leading white space,
/// a sign, an optional `0x`, then as many hex digits as there are. `None` is
/// NaN (no digits). The value is an `f64` (it can be infinite for hundreds of
/// digits, as in JavaScript).
fn parse_int_hex<I: Iterator<Item = u16> + Clone>(units: I) -> Option<f64> {
    let mut it = units.peekable();
    while it.next_if(|&u| is_js_space_unit(u)).is_some() {}
    let mut sign = 1.0;
    if it.next_if_eq(&unit('-')).is_some() {
        sign = -1.0;
    } else {
        it.next_if_eq(&unit('+'));
    }
    if it.peek() == Some(&unit('0')) {
        let mut ahead = it.clone();
        ahead.next();
        if matches!(ahead.peek(), Some(&u) if u == unit('x') || u == unit('X')) {
            it.next();
            it.next();
        }
    }
    let mut value = 0.0_f64;
    let mut digits = 0;
    while let Some(d) = it.peek().copied().and_then(hex_value) {
        value = value * 16.0 + d as f64;
        digits += 1;
        it.next();
    }
    (digits > 0).then_some(sign * value)
}

/// `Number(text)` as the DAW's instrument parser uses it. `None` is NaN;
/// `Some(±inf)` is `"Infinity"` (or an overflowing literal). An empty or blank
/// string is 0; `0x`, `0o` and `0b` literals (unsigned) are numbers; there
/// are no digit separators.
pub fn js_number(text: &str) -> Option<f64> {
    let t = js_trim(text);
    if t.is_empty() {
        return Some(0.0);
    }
    let b = t.as_bytes();
    if b.len() > 2 && b[0] == b'0' {
        let radix = match b[1] {
            b'x' | b'X' => 16,
            b'o' | b'O' => 8,
            b'b' | b'B' => 2,
            _ => 0,
        };
        if radix != 0 {
            let mut v = 0.0_f64;
            for &c in &b[2..] {
                v = v * radix as f64 + (c as char).to_digit(radix)? as f64;
            }
            return Some(v);
        }
    }
    let (negative, rest) = match b[0] {
        b'+' => (false, &t[1..]),
        b'-' => (true, &t[1..]),
        _ => (false, t),
    };
    if rest == "Infinity" {
        return Some(if negative {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    if !is_decimal_literal(t) {
        return None;
    }
    t.parse::<f64>().ok()
}

/// JavaScript's `StrDecimalLiteral` (with its sign), which is narrower than
/// what Rust's `f64::from_str` takes (no `inf`, `nan`).
fn is_decimal_literal(s: &str) -> bool {
    let b = s.as_bytes();
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut i = 0;
    if matches!(b.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let int = digits(i);
    i += int;
    let mut frac = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        frac = digits(i);
        i += frac;
    }
    if int + frac == 0 {
        return false;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let exp = digits(i);
        if exp == 0 {
            return false;
        }
        i += exp;
    }
    i == b.len()
}

// ---------------------------------------------------------------------- note

/// `parseTrackerNoteSymbol`: trim and fold up, `###` is the release, else
/// `^([A-G])([#-]?)(-?\d)$` with `midi = (octave + 1) * 12 + semitone` (`#`
/// adds one; `-` is the placeholder of a natural). `C-4` and `C4` are 60,
/// `C-1` is octave 1 (the greedy `-` is the accidental), `C--1` is 0.
pub fn parse_note(text: &str) -> NativeNote {
    // Only ASCII can match, and no non-ASCII character folds up to an ASCII
    // one that could, so no case folding of the whole string is needed.
    let t = js_trim(text).as_bytes();
    if t == b"###" {
        return NativeNote::Off;
    }
    let Some((&letter, rest)) = t.split_first() else {
        return NativeNote::None;
    };
    let base = match letter.to_ascii_uppercase() {
        b'C' => 0,
        b'D' => 2,
        b'E' => 4,
        b'F' => 5,
        b'G' => 7,
        b'A' => 9,
        b'B' => 11,
        _ => return NativeNote::None,
    };
    let (sharp, octave) = match rest.len() {
        1 => (false, rest),
        2 | 3 => match rest[0] {
            b'#' => (true, &rest[1..]),
            b'-' => (false, &rest[1..]),
            _ => return NativeNote::None,
        },
        _ => return NativeNote::None,
    };
    let octave = match octave {
        [d] if d.is_ascii_digit() => (d - b'0') as i32,
        [b'-', d] if d.is_ascii_digit() => -((d - b'0') as i32),
        _ => return NativeNote::None,
    };
    NativeNote::On((octave + 1) * 12 + base + sharp as i32)
}

/// `midiToTrackerNote`: the note column's text, `C-4` / `F#3`, the MIDI
/// number held to 0..=127.
pub fn format_note(midi: i32) -> String {
    const NAMES: [&str; 12] = [
        "C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-",
    ];
    let m = midi.clamp(0, 127);
    format!("{}{}", NAMES[(m % 12) as usize], m / 12 - 1)
}

// ---------------------------------------------------------------- instrument

/// `normalizeInstrumentId`, as a slot: `None` for a blank column; else `Some`
/// of the slot number (1..=130) the DAW's id string names, or `Some(0)` when
/// it names none.
///
/// The DAW turns any text that `Number()` reads as a finite number into its
/// decimal string padded to two digits (`1`, `01`, `001`, `1e0`, ` 7 `,
/// `0x10`, `+2` are slots 1, 1, 1, 1, 7, 16, 2) and leaves other text as it
/// is (`0A`, `abc`). Only an integer from 1 to 130 matches a slot; `00`,
/// `131`, `1.5`, `-1` and every name match none, but still latch as the
/// track's instrument, so they are `Some(0)`, not `None`.
pub fn parse_instrument(text: &str) -> Option<u16> {
    if text.is_empty() {
        return None;
    }
    Some(match js_number(text) {
        Some(n) if n.is_finite() && n.fract() == 0.0 && (1.0..=130.0).contains(&n) => n as u16,
        _ => 0,
    })
}

/// A slot's text, zero-padded to at least two digits (`01`, `130`).
pub fn format_instrument(slot: u16) -> String {
    format!("{slot:02}")
}

// -------------------------------------------------------------------- volume

/// `parseTrackerVolume`: `parseInt(text.trim(), 16)` held to 0..=255 (`FF` is
/// full). A hex prefix is read (`4.` is 4, `0x10` is 16, `1FF` is 255, `-5`
/// is 0); text with no leading digit (`.8`, `..`, `zz`) is no volume. `00` is
/// `Some(0)`.
pub fn parse_volume(text: &str) -> Option<u8> {
    let value = parse_int_hex(js_trim(text).encode_utf16())?;
    value.is_finite().then(|| value.clamp(0.0, 255.0) as u8)
}

/// Two uppercase hex digits.
pub fn format_volume(volume: u8) -> String {
    format!("{volume:02X}")
}

// -------------------------------------------------------------------- effect

/// An effect column's canonical text: the letter and two uppercase hex digits
/// (`A40`, `F06`, `M80`).
pub fn format_effect(letter: u8, param: u8) -> String {
    format!("{}{param:02X}", letter as char)
}

fn upper_units(text: &str) -> Vec<u16> {
    text.to_uppercase().encode_utf16().collect()
}

/// `parseEffectCommand`, in the DAW's order.
///
/// 1. Blank: nothing.
/// 2. After trimming and folding up, `M` then a digit 0-3 is a macro with that
///    index whose value is the next two characters padded with `0`: `M12` is
///    macro 1 at `0x20`, `M08` macro 0 at `0x80`, `M3A` macro 3 at `0xA0`.
/// 3. `M`, `N`, `O`, `P` (macro 0-3) followed by two hex digits (a `.` is a `0`,
///    a short text is padded with `0`): `M..` and a bare `M` are macro 0 at 0,
///    `MFF` and `M40` macro 0 at 0xFF and 0x40. `P` is the pan slide letter,
///    shadowed by macro 3.
/// 4. Otherwise the UNTRIMMED, folded-up text is read as a letter `[0-9A-Z]` and two
///    hex digits (`[0-9A-F]`, else `.` = 0): `F`: `01`-`1F` speed, `20`-`FF`
///    tempo, `00` speed 0; `E` picks the `Exy` subcommand; `0` is an arpeggio
///    unless both nibbles are zero; `1-9 A B C D G H K L P R T U X` are the
///    effects; every other letter (`I J Q S V W Y Z`, and `M N O` here) is nothing.
pub fn parse_effect(text: &str) -> Option<ParsedEffect> {
    let trimmed = js_trim(text);
    if trimmed.is_empty() {
        return None;
    }
    parse_units(&upper_units(trimmed), &upper_units(text))
}

/// The effect a letter and a parameter byte name, as the canonical text of
/// them (`A40`) parses. Allocation-free.
fn effect_from_parts(letter: u8, param: u8) -> Option<ParsedEffect> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let letter = letter.to_ascii_uppercase();
    if !(letter.is_ascii_digit() || letter.is_ascii_uppercase()) {
        return None;
    }
    let units = [
        letter as u16,
        HEX[(param >> 4) as usize] as u16,
        HEX[(param & 15) as usize] as u16,
    ];
    parse_units(&units, &units)
}

/// A macro value: `parseInt` of two characters held to 0..=255, over 255.
fn macro_of(index: u8, raw: f64) -> ParsedEffect {
    ParsedEffect::Macro {
        index,
        value: raw.clamp(0.0, 255.0) / 255.0,
    }
}

/// The two characters a macro's value is read from: `rest` padded on the right
/// with `0` and cut to two (`padEnd(2, '0').slice(0, 2)`), a `.` read as `0`
/// when `dots` (the single-letter form).
fn value_pair(rest: &[u16], dots: bool) -> [u16; 2] {
    let mut pair = [unit('0'); 2];
    for (slot, &u) in pair.iter_mut().zip(rest) {
        *slot = if dots && u == unit('.') { unit('0') } else { u };
    }
    pair
}

/// `clean` is the trimmed, folded-up text (not empty); `upper` the same text
/// untrimmed, which the effect-letter branch reads.
fn parse_units(clean: &[u16], upper: &[u16]) -> Option<ParsedEffect> {
    let first = *clean.first()?;

    // M0xx..M3xx: an explicit macro index.
    if first == unit('M') && clean.len() >= 2 {
        if let Some(index) = hex_value(clean[1]).filter(|&i| i <= 3) {
            let pair = value_pair(clean.get(2..).unwrap_or(&[]), false);
            if let Some(raw) = parse_int_hex(pair.iter().copied()) {
                return Some(macro_of(index, raw));
            }
        }
    }

    // M, N, O, P: macro 0-3, two characters of value.
    let letter_index = [unit('M'), unit('N'), unit('O'), unit('P')]
        .iter()
        .position(|&u| u == first);
    if let Some(index) = letter_index {
        let pair = value_pair(&clean[1..], true);
        if let Some(raw) = parse_int_hex(pair.iter().copied()) {
            return Some(macro_of(index as u8, raw));
        }
    }

    // An effect: a letter and two hex digits, read from the untrimmed text.
    let letter = upper
        .first()
        .copied()
        .filter(|&u| (0x30..=0x39).contains(&u) || (0x41..=0x5A).contains(&u))?
        as u8;
    let nibble = |i: usize| {
        upper
            .get(i)
            .copied()
            .filter(|&u| (0x30..=0x39).contains(&u) || (0x41..=0x46).contains(&u))
            .and_then(hex_value)
            .unwrap_or(0)
    };
    let (x, y) = (nibble(1), nibble(2));
    let param = (x << 4) | y;
    let effect = |kind| {
        Some(ParsedEffect::Effect(Effect {
            kind,
            x,
            y,
            sub: None,
        }))
    };
    match letter {
        b'F' => Some(match param {
            0x01..=0x1F => ParsedEffect::Speed(param),
            0x20..=0xFF => ParsedEffect::Tempo(param),
            0 => ParsedEffect::Speed(0),
        }),
        b'E' => {
            let sub = MOD_EXTENDED[x as usize]?;
            Some(ParsedEffect::Effect(Effect {
                kind: sub.effect_type(),
                x,
                y,
                sub: Some(sub),
            }))
        }
        b'0' if param != 0 => effect(EffectType::Arpeggio),
        b'0' => None,
        b'1' => effect(EffectType::PortaUp),
        b'2' => effect(EffectType::PortaDown),
        b'3' => effect(EffectType::TonePorta),
        b'4' => effect(EffectType::Vibrato),
        b'5' => effect(EffectType::TonePortaVol),
        b'6' => effect(EffectType::VibratoVol),
        b'7' => effect(EffectType::Tremolo),
        b'8' => effect(EffectType::SetPan),
        b'9' => effect(EffectType::SampleOffset),
        b'A' => effect(EffectType::VolSlide),
        b'B' => effect(EffectType::PosJump),
        b'C' => effect(EffectType::SetVolume),
        b'D' => effect(EffectType::PatBreak),
        b'G' => effect(EffectType::SetGlobalVol),
        b'H' => effect(EffectType::GlobalVolSlide),
        b'K' => effect(EffectType::KeyOff),
        b'L' => effect(EffectType::SetEnvelopePos),
        b'P' => effect(EffectType::PanSlide),
        b'R' => effect(EffectType::RetrigVol),
        b'T' => effect(EffectType::Tremor),
        b'U' => effect(EffectType::FineVibrato),
        b'X' => effect(EffectType::ExtraFinePorta),
        _ => None,
    }
}

// ----------------------------------------------------------------- raw bytes

/// JavaScript's `Number(value)` of a JSON value, NaN where it has no simple
/// reading (arrays and objects).
fn js_to_number(value: &Value) -> f64 {
    match value {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => js_number(s).unwrap_or(f64::NAN),
        Value::Bool(b) => *b as u8 as f64,
        Value::Null => 0.0,
        Value::Array(_) | Value::Object(_) => f64::NAN,
    }
}

/// `decodeRawEffect(entry.effectCommand, entry.effectParam ?? 0, NATIVE)`:
/// `command & 0xff`, the parameter held to 0..=255 and read as an integer,
/// through the native profile's tables.
fn raw_effect(command: &Value, param: Option<&Value>) -> Option<ParsedEffect> {
    let f = js_to_number(command);
    let command = if f.is_finite() && f.abs() < 9.2e18 {
        (f.trunc() as i64 & 0xFF) as u8
    } else {
        0
    };
    let p = param.map_or(0.0, |v| match v {
        Value::Null => 0.0,
        other => js_to_number(other),
    });
    let param = if p.is_nan() {
        0
    } else {
        p.clamp(0.0, 255.0) as u8
    };
    Some(match Profile::native(false).decode(command, param)? {
        Decoded::Effect(effect) => ParsedEffect::Effect(effect),
        Decoded::Speed(v) => ParsedEffect::Speed(v),
        Decoded::Tempo(v) => ParsedEffect::Tempo(v),
    })
}
