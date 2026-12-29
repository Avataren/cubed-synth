//! An instrument of GoatTracker as a voice.
//!
//! GoatTracker's tables are programs that several instruments share, and a row may do more than
//! the node's: jump anywhere, wait, run a command. So they are not translated row by row. They
//! are played, a frame at a time as the song player does it (`cubed_sid::player`), and what a
//! frame does is written down; frames that change nothing make the row before them longer.
//!
//! What the node has no counterpart for is left out and said (`lost`):
//!
//! | in the instrument | in the voice |
//! |---|---|
//! | a pulse or filter table that drifts for ever, round the end of the register | it stays in one of its first rounds; one pulse sweep that never turns goes on, its round as many whole frames as come nearest |
//! | a filter table that changes the filter's kind or its resonance within a note | its first ones |
//! | more than 8 rows of a pulse or filter table, more than 24 of a wave table | small stairs become slopes; else its beginning, and what goes round if there is room for it |
//! | what the song sets elsewhere: a pulse width, a filter | a square; no filter |
//! | slides and vibratos that are wider for higher keys | as wide as on the middle C |
//! | commands in the wave table for the volume, the envelope, the filter or another pulse table | nothing |

mod moves;
#[cfg(test)]
mod tests;
mod waves;

use cubed_sid::song::{Instrument, TableRow, Tables};
use cubed_sid::SidModel;
use serde_json::{json, Map, Value};

use super::text::{self, Note, Table};
use moves::{filter, pulse};
use waves::{play, rows, vibrato_after, Frame, REST};

/// The most rows of the node's wave table.
const WAVE_ROWS: usize = 24;
/// How long a table is played to find where it goes round: 40 seconds.
const LONGEST: usize = 2_000;
/// The multiples of 50 Hz that the node has, in the order of its setting `frames`.
const SPEEDS: [(u8, usize); 6] = [(1, 0), (2, 2), (3, 3), (4, 4), (6, 5), (8, 6)];

const JUMP: u8 = 0xFF;
/// What stands in where an instrument has no waveform: a pulse with its gate.
const STAND_IN: u8 = 0x41;

/// Where an instrument comes from.
pub(super) struct Origin<'a> {
    pub tables: &'a Tables,
    pub model: SidModel,
    /// Frames of the player in one of the picture.
    pub speed: u8,
}

/// What of an instrument is not in the voice, each thing once.
#[derive(Default)]
struct Lost(Vec<String>);

impl Lost {
    fn say(&mut self, what: impl Into<String>) {
        let what = what.into();
        if !self.0.contains(&what) {
            self.0.push(what);
        }
    }
}

/// The row at a pointer (from 1). Behind the last there is nothing.
fn row(table: &[TableRow], at: usize) -> Option<TableRow> {
    table.get(at.checked_sub(1)?).copied()
}

/// A table that is too long: its beginning, and what goes round if there is room for it.
fn shorten<T>(table: &mut Table<T>, most: usize) -> bool {
    let rows = table.rows.len();
    if rows <= most {
        return false;
    }
    let round = if table.back > 0 {
        rows + 1 - table.back
    } else {
        0
    };
    if round > 0 && round < most {
        table.rows.drain(most - round..table.back - 1);
        table.back = most - round + 1;
    } else {
        table.rows.truncate(most);
        table.back = if table.back > most { 0 } else { table.back };
    }
    true
}

/// The instrument as a voice.
pub(super) fn voice(instrument: &Instrument, origin: &Origin) -> Value {
    let mut lost = Lost::default();
    let mut voice = Map::new();
    let mut put = |key: &str, value: Value| _ = voice.insert(key.to_owned(), value);
    let tables = origin.tables;
    if origin.model == SidModel::Sid8580 {
        put("chip", json!("8580"));
    }
    let near = |(speed, _): &&(u8, usize)| speed.abs_diff(origin.speed);
    let (speed, rate) = *SPEEDS.iter().min_by_key(near).expect("there are some");
    if speed != origin.speed.max(1) {
        lost.say(format!(
            "it was made for {} frames in one of the picture, and has {speed}",
            origin.speed
        ));
    }
    if rate > 0 {
        put("frames", json!(rate));
    }
    put(
        "adsr",
        json!([
            instrument.attack,
            instrument.decay,
            instrument.sustain,
            instrument.release
        ]),
    );
    let first = instrument.first_wave;
    let own_frame = (1..0xFE).contains(&first);
    // ($00 leaves the wave as it is, $FE and $FF move the gate alone.)
    if own_frame {
        put("first", json!(text::wave_text(first)));
    }
    if instrument.no_gate_off {
        // It goes on from the last note.
        put("mono", json!(true));
        put("legato", json!(true));
    }
    // A hard restart is there so that the envelope begins at nothing, and takes two frames before
    // the note for it. The node does that by itself, and at once.
    if !instrument.hard_restart {
        put("restart", json!("As the chip does"));
    }

    let (mut frames, back) = play(&tables.wave, &tables.speed, instrument.wave_ptr, &mut lost);
    if frames.iter().all(|f| f.wave == 0) {
        // Its wave is the one of the first frame, or of the note before.
        let held = if (0x10..0xFE).contains(&first) {
            first
        } else {
            lost.say("it has no waveform of its own: a pulse stands in");
            STAND_IN
        };
        match frames.first_mut() {
            Some(frame) => frame.wave = held,
            None => frames.push(Frame {
                wave: held,
                note: Note::Key(0),
                busy: true,
                ..REST
            }),
        }
    }
    let swing =
        row(&tables.speed, instrument.speed_ptr.into()).filter(|s| *s != TableRow::default());
    let after = match instrument.vibrato_delay {
        0 => None,
        delay => vibrato_after(&frames, back, delay, own_frame),
    };
    let vibrato = swing.zip(after);
    let mut wave = rows(&frames, back, vibrato.is_some());
    if shorten(&mut wave, WAVE_ROWS) {
        lost.say(format!(
            "its wave table is longer than the {WAVE_ROWS} rows there are"
        ));
    }
    put("wave", json!(text::waves_text(&wave)));

    let width = pulse(&tables.pulse, instrument.pulse_ptr, &mut lost);
    if width.is_none() && frames.iter().any(|f| f.wave < 0xE0 && f.wave & 0x40 != 0) {
        lost.say("its pulse width comes from elsewhere in the song: a square stands in");
    }
    if let Some(width) = &width {
        put("pulse", text::sweep_text(width));
    }

    let (filter, cutoff) = filter(&tables.filter, instrument.filter_ptr, &mut lost);
    match filter.set {
        Some((kind, resonance, voices)) if kind > 0 && voices > 0 => {
            put("filter", json!(kind));
            put("resonance", json!(resonance));
            if let Some(cutoff) = cutoff {
                put("cutoff", text::sweep_text(&cutoff));
            }
        }
        None if cutoff.is_some() => {
            lost.say("its filter table moves a filter that is set elsewhere in the song")
        }
        _ => {}
    }

    if let Some((swing, after)) = vibrato {
        // It turns when it has gone further than this, two at a time.
        let frames = u32::from(swing.left & 0x7F) + 2;
        let depth = if swing.left < 0x80 {
            put("vibrato_by", json!(1));
            json!(swing.right)
        } else {
            // A part of the way to the next note in each frame, half the frames to either side.
            let step = 100.0 * 0.5f64.powi(swing.right.into());
            let cents = step * f64::from(frames / 2);
            json!((cents * 100.0).round().min(25_500.0) / 100.0)
        };
        if after > 255 || frames > 127 || swing.left >= 0x80 && depth.as_f64() == Some(255.0) {
            lost.say("its vibrato is slower, later or wider than the node's");
        }
        let all = json!([depth, frames.min(127), after.min(255)]);
        put("vibrato", all);
    }
    if !lost.0.is_empty() {
        put("lost", json!(lost.0));
    }
    Value::Object(voice)
}
