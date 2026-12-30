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
        LiveControl::MeterReset => w.u8(18),
        LiveControl::Watch(what) => {
            w.u8(19);
            w.u8(what.is_some() as u8);
            let (place, id) = what.unwrap_or((Place::Song, 0));
            put(w, place);
            w.u32(id);
        }
        LiveControl::Compare(to) => {
            w.u8(20);
            let (bare, db) = to.unwrap_or((false, 0.0));
            w.u8(to.is_some() as u8 | (bare as u8) << 1);
            w.f32(db);
        }
        LiveControl::Listen(id) => {
            w.u8(21);
            w.u8(id.is_some() as u8);
            w.u32(id.unwrap_or(0));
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
        17 => LiveControl::ChainHead {
            place: place(r)?,
            input_db: r.f32()?,
            off: r.bool()?,
        },
        18 => LiveControl::MeterReset,
        19 => {
            let on = r.bool()?;
            let what = (place(r)?, r.u32()?);
            LiveControl::Watch(on.then_some(what))
        }
        20 => {
            let bits = r.u8()?;
            let to = (bits & 2 != 0, r.f32()?);
            LiveControl::Compare((bits & 1 != 0).then_some(to))
        }
        _ => {
            let (on, id) = (r.bool()?, r.u32()?);
            LiveControl::Listen(on.then_some(id))
        }
    })
}
