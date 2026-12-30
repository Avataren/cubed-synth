//! The controls of a song's effects.

use super::{Reader, WireError, Writer};
use crate::songs::{LiveControl, Place};

/// The song in the place of a track.
const SONG: u8 = 0xFF;

fn put(w: &mut Writer, place: Place) {
    w.u8(match place {
        Place::Track(track) => track,
        Place::Song => SONG,
    });
}

fn place(r: &mut Reader) -> Result<Place, WireError> {
    Ok(match r.u8()? {
        SONG => Place::Song,
        track => Place::Track(track),
    })
}

/// Writes one of these controls with its kind; nothing for any other.
pub(super) fn encode(w: &mut Writer, control: &LiveControl) {
    match *control {
        LiveControl::Effect {
            place,
            id,
            param,
            value,
        } => {
            w.u8(15);
            put(w, place);
            w.u32(id);
            w.u8(param);
            w.f32(value);
        }
        LiveControl::EffectOff { place, id, off } => {
            w.u8(16);
            put(w, place);
            w.u32(id);
            w.u8(off as u8);
        }
        LiveControl::ChainHead {
            place,
            input_db,
            off,
        } => {
            w.u8(17);
            put(w, place);
            w.f32(input_db);
            w.u8(off as u8);
        }
        _ => {}
    }
}

/// Reads what [`encode`] wrote behind the kind.
pub(super) fn decode(r: &mut Reader, kind: u8) -> Result<LiveControl, WireError> {
    Ok(match kind {
        15 => LiveControl::Effect {
            place: place(r)?,
            id: r.u32()?,
            param: r.u8()?,
            value: r.f32()?,
        },
        16 => LiveControl::EffectOff {
            place: place(r)?,
            id: r.u32()?,
            off: r.bool()?,
        },
        _ => LiveControl::ChainHead {
            place: place(r)?,
            input_db: r.f32()?,
            off: r.bool()?,
        },
    })
}
