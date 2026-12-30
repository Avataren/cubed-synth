//! The commands of a native song that is edited while it plays: the notes of a clip, the lanes
//! of a track and the song's recorded sound as whole blocks ([`SongData`]), and [`LiveControl`].
//!
//! `SONG_DATA`: the voice (`u64`), a kind (0 a clip, 1 lanes, 2 nothing, 3 recorded sound), the
//! pattern (`u16`), the track (`u8`), a byte (a clip's instrument; for the others 1; 0: there is
//! none any more) and a count (`u32`), then as many notes of 12 bytes or lanes, or what
//! `wire/audio.rs` says. Before a clip's notes comes how much of
//! their velocities its patch is told (`f32`, 0-1).
//!
//! * a note: tick, length (`u16`), pitch, velocity, mute, a 1 if it says how it is played (`u8`), id
//!   (`u32`), by their ticks; behind the last one how each of those is played that say so
//!   (`wire/play.rs`);
//! * a lane: its target (`u8`: 0 volume, 1 pan, 2 pitch, 3-6 the macros, 7 reverb, 8 chorus, 9 a
//!   parameter, which is followed by its slot (`u8`), node (`u128`), type and number (`u16`)), how
//!   many points it has (`u16`), and points of 12 bytes: tick (`u16`), hold, 0 (`u8`), curve and
//!   place (`f32`), by their ticks.
//!
//! What a count says is held against the format's limits and the bytes that are there before
//! anything is allocated for it.

use std::sync::Arc;

use cubed_tracker::native::clip::{MAX_CLIP_NOTES, MAX_LANES, MAX_LANE_POINTS};
use cubed_tracker::native::{Meter, Note, Output, Returns, Strip};

use super::{audio, chain, play, tag, Reader, WireError, Writer};
use crate::command::{Command, VoiceId};
use crate::songs::{
    ClipPlay, LanePlay, LaneTarget, LanesPlay, LiveControl, MonitorMode, ParamLane, SongData, Spot,
};

/// Bytes of a note, and of a lane's point.
const ITEM: usize = 12;
const PARAM: u8 = 9;
/// "The song's own" where a control names a pattern, "none" where it names an output.
const NO_PATTERN: u16 = u16::MAX;

/// Writes the block; false (and nothing) for one that holds an engine or a program.
pub(super) fn encode_data(w: &mut Writer, voice: VoiceId, data: &SongData) -> bool {
    let (kind, pattern, track) = match data {
        SongData::Clip { pattern, track, .. } => (0, *pattern, *track),
        SongData::Lanes { pattern, track, .. } => (1, *pattern, *track),
        SongData::Nothing => (2, 0, 0),
        SongData::Audio(_) => (3, 0, 0),
        _ => return false,
    };
    w.u8(tag::SONG_DATA);
    w.u64(voice.0);
    w.u8(kind);
    w.u16(pattern);
    w.u8(track);
    match data {
        SongData::Clip {
            clip: Some(clip), ..
        } => {
            w.u8(clip.slot());
            w.u32(clip.notes().len() as u32);
            w.f32(clip.touch());
            for note in clip.notes() {
                w.u16(note.tick);
                w.u16(note.len);
                w.u8(note.pitch);
                w.u8(note.vel);
                w.u8(note.mute as u8);
                w.u8(!note.play.is_plain() as u8);
                w.u32(note.id);
            }
            for note in clip.notes().iter().filter(|n| !n.play.is_plain()) {
                play::encode(w, &note.play);
            }
        }
        SongData::Lanes {
            lanes: Some(lanes), ..
        } => {
            w.u8(1);
            w.u32(lanes.list().len() as u32);
            for lane in lanes.list() {
                encode_target(w, lane.target());
                w.u16(lane.spots().len() as u16);
                for spot in lane.spots() {
                    w.u16(spot.tick);
                    w.u8(spot.hold as u8);
                    w.u8(0);
                    w.f32(spot.curve);
                    w.f32(spot.at);
                }
            }
        }
        SongData::Audio(Some(play)) => {
            w.u8(1);
            w.u32(play.tracks().count() as u32);
            audio::encode(w, play);
        }
        _ => {
            w.u8(0);
            w.u32(0);
        }
    }
    true
}

fn encode_target(w: &mut Writer, target: &LaneTarget) {
    match target {
        LaneTarget::Volume => w.u8(0),
        LaneTarget::Pan => w.u8(1),
        LaneTarget::Pitch => w.u8(2),
        LaneTarget::Macro(n) => w.u8(3 + n),
        LaneTarget::Reverb => w.u8(7),
        LaneTarget::Chorus => w.u8(8),
        LaneTarget::Param(param) => {
            w.u8(PARAM);
            w.u8(param.slot);
            w.u128(param.node);
            w.u16(param.type_number());
            w.u16(param.param);
        }
    }
}

pub(super) const MALFORMED: WireError = WireError::Malformed(tag::SONG_DATA);

/// Reads what [`encode_data`] wrote, behind its tag.
pub(super) fn decode_data(r: &mut Reader) -> Result<Command, WireError> {
    let voice = r.voice()?;
    let kind = r.u8()?;
    let pattern = r.u16()?;
    let track = r.u8()?;
    let what = r.u8()?;
    let count = r.u32()? as usize;
    let data = match kind {
        0 => SongData::Clip {
            pattern,
            track,
            clip: match what {
                0 => None,
                slot => Some(Arc::new(decode_clip(r, slot, count)?)),
            },
        },
        1 => SongData::Lanes {
            pattern,
            track,
            lanes: match what {
                0 => None,
                _ => Some(Arc::new(decode_lanes(r, count)?)),
            },
        },
        2 => SongData::Nothing,
        3 if what == 0 => SongData::Audio(None),
        3 => audio::decode(r, count)?,
        _ => return Err(MALFORMED),
    };
    Ok(Command::SongData {
        voice,
        data: Box::new(data),
    })
}

/// Whether `count` items are within the limit, and all there.
pub(super) fn check(r: &Reader, count: usize, most: usize, size: usize) -> Result<(), WireError> {
    if count > most {
        return Err(MALFORMED);
    }
    if r.bytes.len() - r.at < count * size {
        return Err(WireError::Truncated);
    }
    Ok(())
}

fn decode_clip(r: &mut Reader, slot: u8, count: usize) -> Result<ClipPlay, WireError> {
    let touch = r.f32()?;
    check(r, count, MAX_CLIP_NOTES, ITEM)?;
    let mut notes: Vec<Note> = Vec::with_capacity(count);
    let mut say = Vec::new();
    for _ in 0..count {
        let (tick, len) = (r.u16()?, r.u16()?);
        let (pitch, vel, mute, says) = (r.u8()?, r.u8()?, r.bool()?, r.bool()?);
        let id = r.u32()?;
        let ordered = notes.last().is_none_or(|last| last.tick <= tick);
        if !ordered || pitch > 127 {
            return Err(MALFORMED);
        }
        if says {
            say.push(notes.len());
        }
        notes.push(Note {
            tick,
            len,
            pitch,
            vel,
            mute,
            id,
            play: Default::default(),
        });
    }
    for n in say {
        notes[n].play = play::decode(r)?;
    }
    Ok(ClipPlay::of_notes(slot, notes).with_touch(touch))
}

fn decode_lanes(r: &mut Reader, count: usize) -> Result<LanesPlay, WireError> {
    // (A lane is three bytes at least.)
    check(r, count, MAX_LANES, 3)?;
    let mut list = Vec::with_capacity(count);
    for _ in 0..count {
        let target = decode_target(r)?;
        let points = r.u16()? as usize;
        check(r, points, MAX_LANE_POINTS, ITEM)?;
        let mut spots: Vec<Spot> = Vec::with_capacity(points);
        for _ in 0..points {
            let (tick, hold, _) = (r.u16()?, r.bool()?, r.u8()?);
            let (curve, at) = (r.f32()?, r.f32()?);
            if spots.last().is_some_and(|last| last.tick > tick) {
                return Err(MALFORMED);
            }
            spots.push(Spot {
                tick,
                hold,
                curve,
                at,
            });
        }
        // A parameter this build does not have is left out; the rest of the block is good.
        if let Some(target) = target {
            list.extend(LanePlay::of_spots(target, spots));
        }
    }
    Ok(LanesPlay::of(list))
}

fn decode_target(r: &mut Reader) -> Result<Option<LaneTarget>, WireError> {
    Ok(Some(match r.u8()? {
        0 => LaneTarget::Volume,
        1 => LaneTarget::Pan,
        2 => LaneTarget::Pitch,
        n @ 3..=6 => LaneTarget::Macro(n - 3),
        7 => LaneTarget::Reverb,
        8 => LaneTarget::Chorus,
        PARAM => {
            let (slot, node) = (r.u8()?, r.u128()?);
            let (kind, param) = (r.u16()?, r.u16()?);
            return Ok(ParamLane::from_number(slot, node, kind, param).map(LaneTarget::Param));
        }
        _ => return Err(MALFORMED),
    }))
}

/// Writes the control: the voice (`u64`), its kind (`u8`) and its own fields.
pub(super) fn encode_live(w: &mut Writer, voice: VoiceId, control: &LiveControl) {
    w.u8(tag::SONG_LIVE);
    w.u64(voice.0);
    match *control {
        LiveControl::Strip { track, strip } => {
            w.u8(0);
            w.u8(track);
            for value in [strip.volume, strip.pan, strip.reverb, strip.chorus] {
                w.f32(value);
            }
        }
        LiveControl::Output(output) => {
            w.u8(1);
            w.u8(output.is_some() as u8);
            w.f32(output.map_or(1.0, |o| o.level));
            w.u8(output.is_some_and(|o| o.limiter) as u8);
        }
        LiveControl::Meter { pattern, meter } => {
            w.u8(2);
            w.u16(pattern.unwrap_or(NO_PATTERN));
            w.u8(meter.rows_per_beat);
            w.u16(meter.rows_per_bar);
        }
        LiveControl::KeyOn {
            track,
            slot,
            pitch,
            velocity,
            touch,
        } => {
            w.u8(3);
            for byte in [track, slot, pitch, velocity] {
                w.u8(byte);
            }
            w.f32(touch);
        }
        LiveControl::Pluck {
            track,
            slot,
            pitch,
            velocity,
            touch,
            len,
            play,
        } => {
            w.u8(14);
            for byte in [track, slot, pitch, velocity] {
                w.u8(byte);
            }
            w.f32(touch);
            w.u16(len);
            play::encode(w, &play);
        }
        LiveControl::KeyOff { track, pitch } => {
            w.u8(4);
            w.u8(track);
            w.u8(pitch);
        }
        LiveControl::Bend { track, semitones } => {
            w.u8(5);
            w.u8(track);
            w.f32(semitones);
        }
        LiveControl::Macro {
            track,
            index,
            value,
        } => {
            w.u8(6);
            w.u8(track);
            w.u8(index);
            w.f32(value);
        }
        LiveControl::Pedal { track, down } => {
            w.u8(7);
            w.u8(track);
            w.u8(down as u8);
        }
        LiveControl::Metronome { level } => {
            w.u8(8);
            w.f32(level);
        }
        LiveControl::CountIn { beats } => {
            w.u8(9);
            w.u8(beats);
        }
        LiveControl::NoteLimit(limit) => {
            w.u8(10);
            w.u16(limit);
        }
        LiveControl::Hush { tracks } => {
            w.u8(11);
            w.u32(tracks);
        }
        LiveControl::Returns(returns) => {
            w.u8(12);
            w.u8(returns.style);
            for value in returns.numbers() {
                w.f32(value);
            }
        }
        LiveControl::Monitor { track, mode } => {
            w.u8(13);
            w.u8(track);
            w.u8(mode as u8);
        }
        LiveControl::Effect { .. }
        | LiveControl::EffectOff { .. }
        | LiveControl::ChainHead { .. }
        | LiveControl::MeterReset
        | LiveControl::Watch(_)
        | LiveControl::Compare(_)
        | LiveControl::Listen(_) => chain::encode(w, control),
    }
}

/// Reads what [`encode_live`] wrote, behind its tag.
pub(super) fn decode_live(r: &mut Reader) -> Result<Command, WireError> {
    let voice = r.voice()?;
    let control = match r.u8()? {
        0 => LiveControl::Strip {
            track: r.u8()?,
            strip: Strip {
                volume: r.f32()?,
                pan: r.f32()?,
                reverb: r.f32()?,
                chorus: r.f32()?,
            },
        },
        1 => {
            let given = r.bool()?;
            let output = Output {
                level: r.f32()?,
                limiter: r.bool()?,
            };
            LiveControl::Output(given.then_some(output))
        }
        2 => LiveControl::Meter {
            pattern: Some(r.u16()?).filter(|p| *p != NO_PATTERN),
            meter: Meter {
                rows_per_beat: r.u8()?,
                rows_per_bar: r.u16()?,
            },
        },
        3 => LiveControl::KeyOn {
            track: r.u8()?,
            slot: r.u8()?,
            pitch: r.u8()?,
            velocity: r.u8()?,
            touch: r.f32()?,
        },
        4 => LiveControl::KeyOff {
            track: r.u8()?,
            pitch: r.u8()?,
        },
        5 => LiveControl::Bend {
            track: r.u8()?,
            semitones: r.f32()?,
        },
        6 => LiveControl::Macro {
            track: r.u8()?,
            index: r.u8()?,
            value: r.f32()?,
        },
        7 => LiveControl::Pedal {
            track: r.u8()?,
            down: r.bool()?,
        },
        8 => LiveControl::Metronome { level: r.f32()? },
        9 => LiveControl::CountIn { beats: r.u8()? },
        10 => LiveControl::NoteLimit(r.u16()?),
        11 => LiveControl::Hush { tracks: r.u32()? },
        12 => LiveControl::Returns(Returns {
            style: r.u8()?,
            reverb: r.f32()?,
            chorus: r.f32()?,
            decay: r.f32()?,
            predelay: r.f32()?,
            tone: r.f32()?,
        }),
        13 => LiveControl::Monitor {
            track: r.u8()?,
            mode: match r.u8()? {
                0 => MonitorMode::Off,
                1 => MonitorMode::With,
                2 => MonitorMode::Only,
                _ => return Err(WireError::Malformed(tag::SONG_LIVE)),
            },
        },
        14 => LiveControl::Pluck {
            track: r.u8()?,
            slot: r.u8()?,
            pitch: r.u8()?,
            velocity: r.u8()?,
            touch: r.f32()?,
            len: r.u16()?,
            play: play::decode(r)?,
        },
        kind @ 15..=21 => chain::decode(r, kind)?,
        // The tag is known; the kind is from a newer sender.
        _ => return Err(WireError::UnknownTag(tag::SONG_LIVE)),
    };
    Ok(Command::SongLive { voice, control })
}

#[cfg(test)]
mod tests {
    use cubed_tracker::native::tab::Play;
    use serde_json::json;

    use super::super::{decode, encode};
    use super::*;
    use crate::songs::Place;

    const VOICE: VoiceId = VoiceId(0x0102_0304_0506_0708);

    fn bytes_of(command: &Command) -> Vec<u8> {
        let mut bytes = Vec::new();
        assert!(encode(command, &mut bytes));
        bytes
    }

    fn one(bytes: &[u8]) -> Result<Command, WireError> {
        let mut all: Vec<_> = decode(bytes).collect();
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    fn data(data: SongData) -> Command {
        Command::SongData {
            voice: VOICE,
            data: Box::new(data),
        }
    }

    fn note(tick: u16, pitch: u8, id: u32) -> Note {
        Note {
            tick,
            len: 239,
            pitch,
            vel: 100,
            mute: id % 2 == 1,
            id,
            play: cubed_tracker::native::tab::Play::default(),
        }
    }

    fn a_clip(notes: usize) -> SongData {
        let notes = (0..notes).map(|i| note(i as u16 * 3, (i % 128) as u8, i as u32 + 1));
        SongData::Clip {
            pattern: 513,
            track: 31,
            clip: Some(Arc::new(
                ClipPlay::of_notes(9, notes.collect()).with_touch(0.5),
            )),
        }
    }

    /// Notes that are played in every way there is, by turns with some that say nothing.
    fn a_tab() -> SongData {
        let ways = [
            json!({"string": 1, "reach": "hammer", "vibrato": "slight", "mark": "ghost"}),
            json!({"string": 12, "reach": "slide", "slideOut": "up", "stroke": "up"}),
            json!({"reach": "shift", "slideIn": "above", "ring": true, "grace": true}),
            json!({"string": 3, "bend": [[0, -12], [0.2, 12], [1, 0.5]], "staccato": true}),
            json!({"harmonic": "tapped", "partial": 16, "strike": "pop", "mark": "heavy"}),
            json!({"harmonic": "natural", "damp": "dead", "strike": "tap", "late": 240}),
            json!({"damp": "palm", "tremolo": 960, "vibrato": "wide", "stroke": "down"}),
            json!({"trill": [-12, 20], "bend": [[0, 1], [0, 2], [0.1, 1], [0.2, 2], [0.3, 1], [0.4, 2], [0.5, 1], [1, 2]]}),
            json!({"trill": [12, 960], "strike": "slap"}),
            json!({}),
        ];
        let notes = (0..40).map(|i| Note {
            play: Play::from_json(&ways[i % ways.len()]).unwrap(),
            ..note(i as u16 * 7, 40 + i as u8, i as u32 + 1)
        });
        SongData::Clip {
            pattern: 3,
            track: 4,
            clip: Some(Arc::new(ClipPlay::of_notes(9, notes.collect()))),
        }
    }

    fn some_lanes() -> SongData {
        let spots = |tick: u16| {
            vec![
                Spot {
                    tick,
                    hold: false,
                    curve: -0.5,
                    at: 0.25,
                },
                Spot {
                    tick: tick + 90,
                    hold: true,
                    curve: 0.0,
                    at: 1.0,
                },
            ]
        };
        let mut params = cubed_dsp::catalog::all_specs().flat_map(|spec| {
            let of = |param| ParamLane::new(3, 1 << 100 | 7, spec.type_name, param as u16);
            (0..spec.params.len()).filter_map(of)
        });
        let param = params.find(|p| !p.steps()).expect("one that glides");
        let targets = [
            LaneTarget::Volume,
            LaneTarget::Pan,
            LaneTarget::Pitch,
            LaneTarget::Macro(0),
            LaneTarget::Macro(3),
            LaneTarget::Reverb,
            LaneTarget::Chorus,
            LaneTarget::Param(param),
        ];
        let list = targets
            .into_iter()
            .enumerate()
            .filter_map(|(i, target)| LanePlay::of_spots(target, spots(i as u16)));
        SongData::Lanes {
            pattern: 2,
            track: 0,
            lanes: Some(Arc::new(LanesPlay::of(list.collect()))),
        }
    }

    #[test]
    fn clips_and_lanes_come_out_as_they_went_in() {
        let sent = a_clip(500);
        let bytes = bytes_of(&data(a_clip(500)));
        assert_eq!(bytes.len(), 22 + 500 * ITEM);
        let Ok(Command::SongData { voice, data: got }) = one(&bytes) else {
            panic!("no data");
        };
        assert_eq!(voice, VOICE);
        let (
            SongData::Clip {
                clip: Some(clip),
                pattern,
                track,
            },
            SongData::Clip {
                clip: Some(was), ..
            },
        ) = (*got, sent)
        else {
            panic!("no clip");
        };
        assert_eq!((clip, pattern, track), (was, 513, 31));

        let bytes = bytes_of(&data(some_lanes()));
        let Ok(Command::SongData { data: got, .. }) = one(&bytes) else {
            panic!("no data");
        };
        let (
            SongData::Lanes {
                lanes: Some(lanes), ..
            },
            SongData::Lanes {
                lanes: Some(was), ..
            },
        ) = (*got, some_lanes())
        else {
            panic!("no lanes");
        };
        assert_eq!(lanes, was);
        assert_eq!(lanes.list().len(), 8);

        for empty in [
            SongData::Nothing,
            SongData::Clip {
                pattern: 1,
                track: 2,
                clip: None,
            },
            SongData::Lanes {
                pattern: 1,
                track: 2,
                lanes: None,
            },
        ] {
            let bytes = bytes_of(&data(empty));
            let back = one(&bytes).unwrap();
            assert_eq!(bytes, bytes_of(&back));
        }
    }

    #[test]
    fn a_tab_comes_out_as_it_went_in() {
        let bytes = bytes_of(&data(a_tab()));
        let points = 4 * (3 + 8);
        assert_eq!(bytes.len(), 22 + 40 * ITEM + 36 * 16 + 4 * points);
        let Ok(Command::SongData { data: got, .. }) = one(&bytes) else {
            panic!("no data");
        };
        let (SongData::Clip { clip: got, .. }, SongData::Clip { clip: was, .. }) = (*got, a_tab())
        else {
            panic!("no clip");
        };
        assert_eq!(got, was);
        // Whatever a byte of it says, it is read as something that is played, or refused.
        for at in 22 + 40 * ITEM..bytes.len() {
            for value in [0, 1, 7, 13, 31, 32, 128, 255] {
                let mut lying = bytes.clone();
                lying[at] = value;
                let Some(Ok(Command::SongData { data: got, .. })) = decode(&lying).next() else {
                    continue;
                };
                let SongData::Clip {
                    clip: Some(got), ..
                } = *got
                else {
                    panic!("no clip");
                };
                for note in got.notes() {
                    let said = note.play.to_json();
                    assert_eq!(Play::from_json(&said), Ok(note.play), "{at}: {value}");
                }
            }
        }
    }

    #[test]
    fn what_holds_an_engine_has_no_bytes() {
        let mut bytes = Vec::new();
        let song = SongData::Program(Box::new(crate::songs::SongProgram {
            program: cubed_tracker::native::NativeProgram::build(
                &cubed_tracker::native::NativeSong::empty(),
            )
            .unwrap(),
            play: Default::default(),
            keep: false,
            moves: None,
        }));
        assert!(!encode(&data(song), &mut bytes));
        assert!(bytes.is_empty());
    }

    #[test]
    fn cut_short_or_lying_blocks_are_errors_and_ask_for_no_memory() {
        for block in [a_clip(20), a_tab(), some_lanes()] {
            let bytes = bytes_of(&data(block));
            for end in 1..bytes.len() {
                assert!(
                    one(&bytes[..end]).is_err(),
                    "{end} bytes of {}",
                    bytes.len()
                );
            }
        }
        let clip = bytes_of(&data(a_clip(4)));
        let with = |at: usize, bytes: &[u8]| {
            let mut changed = clip.clone();
            changed[at..at + bytes.len()].copy_from_slice(bytes);
            one(&changed)
        };
        // Four thousand million notes; as many as a clip may have, which are not there; a kind
        // from the future; notes out of order; a pitch that is none.
        assert!(matches!(with(14, &[255; 4]), Err(MALFORMED)));
        let most = (MAX_CLIP_NOTES as u32).to_le_bytes();
        assert!(matches!(with(14, &most), Err(WireError::Truncated)));
        assert!(matches!(with(9, &[7]), Err(MALFORMED)));
        assert!(matches!(with(22, &[200, 0]), Err(MALFORMED)));
        assert!(matches!(with(26, &[128]), Err(MALFORMED)));
        // A lane with more points than there are bytes, and with a place that is no number.
        let lanes = bytes_of(&data(some_lanes()));
        let mut lying = lanes.clone();
        lying[19..21].copy_from_slice(&2000u16.to_le_bytes());
        assert!(matches!(one(&lying), Err(WireError::Truncated)));
        lying[19..21].copy_from_slice(&u16::MAX.to_le_bytes());
        assert!(matches!(one(&lying), Err(MALFORMED)));
        let mut wild = lanes;
        wild[25..29].copy_from_slice(&f32::NAN.to_le_bytes());
        wild[29..33].copy_from_slice(&f32::INFINITY.to_le_bytes());
        let Ok(Command::SongData { data, .. }) = one(&wild) else {
            panic!("it is read");
        };
        let SongData::Lanes {
            lanes: Some(lanes), ..
        } = *data
        else {
            panic!("no lanes");
        };
        let spot = lanes.list()[0].spots()[0];
        assert_eq!(
            (spot.curve, spot.at),
            (0.0, 1.0),
            "held to the volume's range"
        );
    }

    #[test]
    fn every_live_control_round_trips() {
        let track = 5;
        let controls = [
            LiveControl::Strip {
                track,
                strip: Strip {
                    volume: 0.5,
                    pan: -0.25,
                    reverb: 0.125,
                    chorus: 1.0,
                },
            },
            LiveControl::Returns(Returns {
                reverb: 0.5,
                chorus: 1.5,
                style: 1,
                decay: 3.0,
                predelay: 40.0,
                tone: 5000.0,
            }),
            LiveControl::Output(None),
            LiveControl::Output(Some(Output {
                level: 0.7,
                limiter: true,
            })),
            LiveControl::Meter {
                pattern: None,
                meter: Meter {
                    rows_per_beat: 3,
                    rows_per_bar: 256,
                },
            },
            LiveControl::Meter {
                pattern: Some(700),
                meter: Meter::default(),
            },
            LiveControl::KeyOn {
                track,
                slot: 130,
                pitch: 127,
                velocity: 1,
                touch: 0.25,
            },
            LiveControl::Pluck {
                track,
                slot: 7,
                pitch: 64,
                velocity: 90,
                touch: 1.0,
                len: 960,
                play: Play::from_json(&json!({"string": 2, "bend": [[0, 0], [1, 2]]})).unwrap(),
            },
            LiveControl::KeyOff { track, pitch: 255 },
            LiveControl::Bend {
                track,
                semitones: -1.5,
            },
            LiveControl::Macro {
                track,
                index: 3,
                value: 0.9,
            },
            LiveControl::Pedal { track, down: true },
            LiveControl::Metronome { level: 0.4 },
            LiveControl::CountIn { beats: 4 },
            LiveControl::NoteLimit(48),
            LiveControl::Hush {
                tracks: 0x8000_0001,
            },
            LiveControl::Monitor {
                track,
                mode: MonitorMode::Only,
            },
            LiveControl::Effect {
                place: Place::Track(track),
                id: 0x0102_0304,
                param: 51,
                value: -0.75,
            },
            LiveControl::EffectOff {
                place: Place::Song,
                id: 7,
                off: true,
            },
            LiveControl::ChainHead {
                place: Place::Song,
                input_db: -6.5,
                off: false,
            },
            LiveControl::MeterReset,
            LiveControl::Watch(Some((Place::Track(4), 70_000))),
            LiveControl::Watch(None),
            LiveControl::Compare(Some((true, -3.5))),
            LiveControl::Compare(Some((false, 0.0))),
            LiveControl::Compare(None),
            LiveControl::Listen(Some(9)),
            LiveControl::Listen(None),
        ];
        let mut all = Vec::new();
        for control in controls {
            let command = Command::SongLive {
                voice: VOICE,
                control,
            };
            let bytes = bytes_of(&command);
            match one(&bytes) {
                Ok(Command::SongLive {
                    voice,
                    control: back,
                }) => assert_eq!((voice, back), (VOICE, control)),
                other => panic!("{other:?}"),
            }
            for end in 1..bytes.len() {
                assert!(matches!(one(&bytes[..end]), Err(WireError::Truncated)));
            }
            all.extend(bytes);
        }
        assert_eq!(decode(&all).count(), controls.len(), "in one batch");
        // "Not a number" gives a wheel back, so it has to arrive.
        let back = one(&bytes_of(&Command::SongLive {
            voice: VOICE,
            control: LiveControl::Bend {
                track,
                semitones: f32::NAN,
            },
        }));
        assert!(matches!(
            back,
            Ok(Command::SongLive { control: LiveControl::Bend { semitones, .. }, .. }) if semitones.is_nan()
        ));
        let mut newer = vec![tag::SONG_LIVE];
        newer.extend([0; 8]);
        newer.extend([200, 0, 0]);
        assert_eq!(
            one(&newer).unwrap_err(),
            WireError::UnknownTag(tag::SONG_LIVE)
        );
    }
}
