//! The fretboards of the song's tracks: which guitar a tab shows a track on. (How a note is
//! played, its string too, is the note's: `edit_notes` changes it.)
//!
//! Tabs are for who asks for them: no other operation gives a track a fretboard, and opening a
//! song does not.

use std::sync::Arc;

use serde_json::{json, Value};

use super::doc::parted;
use super::fields::{self, whole_of};
use super::fingering::refit;
use super::history::Change;
use super::{Changes, NativeDoc};
use crate::edit::json::{opt_str, Res};
use crate::native::clip::{brief, note_order, Note};
use crate::native::tab::MAX_FRET;
use crate::native::{Fretboard, NoteClip, SongTab, TabTrack};

/// What stays of the notes that have strings when these are tuned to something else.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeepNotes {
    #[default]
    Pitches,
    Frets,
}

/// `{tuning, capo, frets, strings}` as a script gets a fretboard.
pub(super) fn fretboard_json(board: &Fretboard) -> Value {
    json!({
        "tuning": board.tuning,
        "capo": board.capo,
        "frets": board.frets,
        "strings": board.strings(),
    })
}

impl NativeDoc {
    /// The fretboard of a track, if it has one.
    pub fn fretboard(&self, channel: usize) -> Option<&Fretboard> {
        self.song.fretboard(channel)
    }

    /// For each track the `rev` of its fretboard, 0 where there is none: as
    /// [`revs`](Self::revs), but for the whole song.
    pub fn tab_revs(&self) -> Vec<u64> {
        let tab = self.song.tab.as_deref();
        let rev = |t| tab.and_then(|tab| tab.track(t)).map_or(0, |t| t.rev);
        (0..self.tracks()).map(rev).collect()
    }

    /// Edits the fretboards. What the file had that could not be read goes when there is
    /// something else to keep.
    pub(super) fn change_tab(&mut self, f: impl FnOnce(&mut SongTab)) {
        let now = self.song.tab.as_deref().cloned().unwrap_or_default();
        let mut next = now.clone();
        f(&mut next);
        next.tracks.sort_by_key(|t| t.track);
        // (A track that moved has another place in the list and the same fretboard.)
        if next == now {
            return;
        }
        for t in &mut next.tracks {
            if t.rev == 0 {
                t.rev = self.counters.rev();
            }
        }
        self.change(Change::Tab {
            tab: (!next.is_empty()).then(|| Arc::new(next)),
            kept: None,
        });
    }

    /// Gives a track a fretboard, another one, or none. By `keep` its notes that have strings
    /// keep their pitches, and one whose string does not have it any more gets another or none;
    /// or they keep their frets, and sound what those are now. Returns how many notes changed.
    pub fn set_fretboard(
        &mut self,
        channel: usize,
        board: Option<Fretboard>,
        keep: KeepNotes,
    ) -> Res<(usize, Changes)> {
        self.check_track(0, channel)?;
        // (Its fields are free: it may not have been made by `Fretboard::new`.)
        let board = board.map(|b| Fretboard::new(b.tuning, b.capo, b.frets));
        let board = board.transpose()?;
        self.edit(|d| {
            let was = d.fretboard(channel).cloned();
            let mut moved = 0;
            if let Some(board) = board.as_ref().filter(|b| was.as_ref() != Some(*b)) {
                let was = was.as_ref().filter(|_| keep == KeepNotes::Frets);
                for pattern in 0..d.pattern_count() {
                    moved += d.notes_follow_board(pattern, channel, was, board);
                }
            }
            d.change_tab(|tab| {
                let place = tab.tracks.iter().position(|t| t.track as usize == channel);
                match (place, board) {
                    (Some(i), None) => drop(tab.tracks.remove(i)),
                    (Some(i), Some(board)) if tab.tracks[i].board != board => {
                        tab.tracks[i].board = board;
                        tab.tracks[i].rev = 0;
                    }
                    (Some(_), Some(_)) | (None, None) => {}
                    (None, Some(board)) => tab.tracks.push(TabTrack {
                        track: channel as u8,
                        board,
                        rev: 0,
                    }),
                }
            });
            Ok(moved)
        })
    }

    /// Fits the notes of a clip to a new fretboard; with the old one they keep their frets.
    fn notes_follow_board(
        &mut self,
        pattern: usize,
        channel: usize,
        was: Option<&Fretboard>,
        board: &Fretboard,
    ) -> usize {
        let Some(clip) = self.clip_ref(pattern, channel).cloned() else {
            return 0;
        };
        let mut notes = clip.notes.clone();
        for n in &mut notes {
            let (Some(was), Some(open)) = (was, board.open(n.play.string)) else {
                continue;
            };
            let Some(fret) = was.stopped(n.pitch, &n.play) else {
                continue;
            };
            let by = open as i32 - (was.open(n.play.string).unwrap_or(open)) as i32;
            let pitch = n.pitch as i32 + by;
            if board.pitch(n.play.string, fret).is_some() && (0..128).contains(&pitch) {
                n.pitch = pitch as u8;
            }
        }
        refit(board, &mut notes, |_| true);
        let changed = |(a, b): &(&Note, &Note)| a != b;
        let moved = notes.iter().zip(&clip.notes).filter(changed).count();
        if moved > 0 {
            // (Two that come to one pitch on one string: the later one wins.)
            notes.sort_by(note_order);
            let clip = NoteClip {
                notes: parted(notes),
                ..(*clip).clone()
            };
            self.put_clip(pattern, channel, Some(clip));
        }
        moved
    }

    /// `set_fretboard`: what is left out stays, or is an ordinary guitar's on a track that had
    /// none; `tuning: null` takes the fretboard away; `keep` is `pitches` or `frets`.
    pub(super) fn op_set_fretboard(&mut self, op: &Value) -> Res<Value> {
        fields::only(op, &["channel", "tuning", "capo", "frets", "keep"])?;
        let keep = match opt_str(op, "keep")? {
            None | Some("pitches") => KeepNotes::Pitches,
            Some("frets") => KeepNotes::Frets,
            Some(other) => return Err(format!("'keep' is pitches or frets, not '{other}'")),
        };
        let channel = fields::index(op, "channel")?;
        let tuning = match op.get("tuning") {
            Some(Value::Null | Value::Bool(false)) => {
                if op.get("capo").is_some() || op.get("frets").is_some() {
                    return Err("a fretboard that is taken away has no capo and frets".to_owned());
                }
                let (_, changes) = self.set_fretboard(channel, None, keep)?;
                return Ok(json!({"fretboard": null, "notes": 0, "changed": changes.to_json()}));
            }
            None => None,
            Some(Value::Array(keys)) => Some(
                keys.iter()
                    .map(|k| Ok(whole_of("a string's key in 'tuning'", k, 0, 127)? as u8))
                    .collect::<Res<Vec<u8>>>()?,
            ),
            Some(v) => {
                return Err(format!(
                    "'tuning' is the MIDI keys of the open strings, the thinnest first, not {}",
                    brief(v)
                ))
            }
        };
        let now = self.fretboard(channel).cloned().unwrap_or_default();
        let capo = fields::opt_whole(op, "capo", 0, MAX_FRET as i64)?;
        let frets = fields::opt_whole(op, "frets", 1, MAX_FRET as i64)?;
        let board = Fretboard::new(
            tuning.unwrap_or(now.tuning),
            capo.map_or(now.capo, |v| v as u8),
            frets.map_or(now.frets, |v| v as u8),
        )?;
        let (notes, changes) = self.set_fretboard(channel, Some(board.clone()), keep)?;
        Ok(json!({
            "fretboard": fretboard_json(&board),
            "notes": notes,
            "changed": changes.to_json(),
        }))
    }

    /// The read `fretboard` as a script gets it: null where the track has none.
    pub(super) fn fretboard_view(&self, channel: usize) -> Res<Value> {
        self.check_track(0, channel)?;
        Ok(self.fretboard(channel).map_or(Value::Null, fretboard_json))
    }

    // ----- going with the tracks ----------------------------------------------------------------

    /// The tracks go elsewhere, or away: their fretboards with them.
    pub(super) fn move_fretboards(&mut self, goes: impl Fn(usize) -> Option<usize>) {
        self.change_tab(|tab| {
            tab.tracks.retain_mut(|t| {
                let to = goes(t.track as usize).and_then(|to| u8::try_from(to).ok());
                t.track = to.unwrap_or(0);
                to.is_some()
            });
        });
    }

    /// The copy of a track, behind it, has the same fretboard. (The tracks behind have moved.)
    pub(super) fn duplicate_fretboard(&mut self, channel: usize) {
        self.change_tab(|tab| {
            for t in &mut tab.tracks {
                t.track += u8::from(t.track as usize > channel);
            }
            let copy = tab.track(channel).map(|t| TabTrack {
                track: t.track + 1,
                rev: 0,
                ..t.clone()
            });
            tab.tracks.extend(copy);
        });
    }
}
