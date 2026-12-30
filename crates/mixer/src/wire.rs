//! A byte encoding of [`Command`]s and [`Event`]s, for hosts whose game and
//! audio thread only share bytes: the browser's MessagePort between a game
//! and its AudioWorklet.
//!
//! Each message is a tag byte and fixed little-endian fields. Commands that
//! carry objects (clips, inserts, sources, recordings) have no encoding; a
//! host sends their data its own way (the worklet takes clip PCM and song
//! files through its own exports). Decoding allocates nothing, but for the one command that is
//! as long as what it carries: the notes, lanes or recorded clips of a song that is edited
//! (`SONG_DATA`, see `wire/song.rs`; the clips name their sounds, which go their own way). Decode where that is allowed: in a message handler, not in a render callback.

use cubed_dsp::live::ParamEdit;

use crate::command::{
    BusId, BusSettings, ClipId, Command, Duck, Event, Play, PlayEngine, PlaySfx, PlaySource,
    SendSettings, SourceId, Start, VoiceId,
};
use crate::engine::{EngineControls, EngineSound, MAX_CYLINDERS};
use crate::sfx::{Sfx, SfxWave};
use crate::song::{SongCell, SongControl, SongInstrument, SongLoop};
use crate::source::SourceEvent;
use crate::spatial::{Listener, Rolloff, Spatial, SpatialMode};

#[cfg(feature = "songs")]
mod audio;
#[cfg(feature = "songs")]
mod chain;
#[cfg(feature = "songs")]
mod play;
#[cfg(feature = "songs")]
mod song;

mod tag {
    pub const SET_BUS: u8 = 1;
    pub const REMOVE_BUS: u8 = 2;
    pub const BUS_GAIN: u8 = 3;
    pub const BUS_PAN: u8 = 4;
    pub const BUS_MUTE: u8 = 5;
    pub const BUS_SOLO: u8 = 6;
    pub const BUS_OUTPUT: u8 = 7;
    pub const SET_SEND: u8 = 8;
    pub const INSERT_BYPASS: u8 = 9;
    pub const REMOVE_CLIP: u8 = 10;
    pub const PLAY: u8 = 11;
    pub const VOICE_GAIN: u8 = 12;
    pub const VOICE_PITCH: u8 = 13;
    pub const VOICE_PAN: u8 = 14;
    pub const STOP: u8 = 15;
    pub const STOP_BUS: u8 = 16;
    pub const STOP_ALL: u8 = 17;
    pub const SET_LISTENER: u8 = 18;
    pub const VOICE_SPATIAL: u8 = 19;
    pub const VOICE_POSITION: u8 = 20;
    pub const PLAY_SOURCE: u8 = 21;
    pub const FADE_VOICE: u8 = 22;
    pub const INSERT_PARAM: u8 = 23;
    pub const SOURCE_EVENT: u8 = 24;
    pub const PLAY_SFX: u8 = 25;
    pub const VOICE_OCCLUSION: u8 = 26;
    pub const PLAY_ENGINE: u8 = 27;
    pub const SET_ENGINE: u8 = 28;
    pub const SOURCE_PARAM: u8 = 29;
    pub const SONG_CONTROL: u8 = 30;
    pub const SONG_CELL: u8 = 31;
    pub const SONG_INSTRUMENT: u8 = 32;
    pub const SONG_PARAM: u8 = 33;
    pub const SOURCE_MIDI: u8 = 34;
    #[cfg(feature = "songs")]
    pub const SONG_DATA: u8 = 35;
    #[cfg(feature = "songs")]
    pub const SONG_LIVE: u8 = 36;
    pub const SET_TEMPO: u8 = 37;

    pub const ENDED: u8 = 1;
    pub const STOLEN: u8 = 2;
    pub const REJECTED: u8 = 3;
}

/// Bytes per encoded event.
pub const EVENT_SIZE: usize = 9;

/// Appends `command` to `out`. Returns false (and writes nothing) for the
/// commands that carry objects: `SetInsert`, `AddClip`, `PrepareSource`,
/// `Capture`, `SetTap`, and `SongData` with an engine or a program in it.
pub fn encode(command: &Command, out: &mut Vec<u8>) -> bool {
    let mut w = Writer(out);
    match command {
        Command::SetBus(bus, s) => {
            w.u8(tag::SET_BUS);
            w.u16(bus.0);
            w.u16(s.output.0);
            w.f32(s.gain_db);
            w.f32(s.pan);
            w.u8(s.mute as u8 | (s.solo as u8) << 1);
            w.u16(s.voice_limit);
            match &s.duck {
                None => w.u8(0),
                Some(d) => {
                    w.u8(1);
                    w.u16(d.key.0);
                    w.f32(d.depth_db);
                    w.f32(d.threshold_db);
                    w.f32(d.attack_ms);
                    w.f32(d.release_ms);
                }
            }
        }
        Command::RemoveBus(bus) => {
            w.u8(tag::REMOVE_BUS);
            w.u16(bus.0);
        }
        Command::SetBusGain(bus, db) => w.bus_f32(tag::BUS_GAIN, *bus, *db),
        Command::SetBusPan(bus, pan) => w.bus_f32(tag::BUS_PAN, *bus, *pan),
        Command::SetBusMute(bus, on) => w.bus_u8(tag::BUS_MUTE, *bus, *on as u8),
        Command::SetBusSolo(bus, on) => w.bus_u8(tag::BUS_SOLO, *bus, *on as u8),
        Command::SetBusOutput(bus, output) => {
            w.u8(tag::BUS_OUTPUT);
            w.u16(bus.0);
            w.u16(output.0);
        }
        Command::SetSend { bus, slot, send } => {
            w.u8(tag::SET_SEND);
            w.u16(bus.0);
            w.u8(*slot);
            let s = send.unwrap_or(SendSettings {
                to: BusId::MASTER,
                level_db: 0.0,
                pre_fader: false,
            });
            w.u8(send.is_some() as u8);
            w.u16(s.to.0);
            w.f32(s.level_db);
            w.u8(s.pre_fader as u8);
        }
        Command::SetInsertBypass { bus, slot, bypass } => {
            w.u8(tag::INSERT_BYPASS);
            w.u16(bus.0);
            w.u8(*slot);
            w.u8(*bypass as u8);
        }
        Command::SetInsertParam {
            bus,
            slot,
            param,
            value,
        } => {
            w.u8(tag::INSERT_PARAM);
            w.u16(bus.0);
            w.u8(*slot);
            w.u8(*param);
            w.f32(*value);
        }
        Command::RemoveClip(clip) => {
            w.u8(tag::REMOVE_CLIP);
            w.u32(clip.0);
        }
        Command::Play(p) => {
            w.u8(tag::PLAY);
            w.u64(p.voice.0);
            w.u32(p.clip.0);
            w.u16(p.bus.0);
            w.f32(p.gain);
            w.f32(p.pitch);
            w.f32(p.pan);
            w.u8(p.looped as u8);
            w.u8(p.priority);
            w.start(p.start);
            w.spatial(p.spatial.as_ref());
        }
        Command::PlaySource(p) => {
            w.u8(tag::PLAY_SOURCE);
            w.u64(p.voice.0);
            w.u32(p.source.0);
            w.u16(p.bus.0);
            w.f32(p.gain);
            w.f32(p.pan);
            w.u8(p.priority);
            w.start(p.start);
            w.spatial(p.spatial.as_ref());
        }
        Command::PlaySfx(p) => {
            w.u8(tag::PLAY_SFX);
            w.u64(p.voice.0);
            w.u16(p.bus.0);
            w.f32(p.gain);
            w.f32(p.pitch);
            w.f32(p.pan);
            w.u8(p.priority);
            w.start(p.start);
            w.spatial(p.spatial.as_ref());
            let s = &p.sfx;
            for v in [s.duration, s.start_hz, s.end_hz] {
                w.f32(v);
            }
            w.u8(s.wave.index());
            for v in [
                s.noise_mix,
                s.attack,
                s.release,
                s.decay,
                s.vibrato_hz,
                s.vibrato_depth,
                s.lowpass_hz,
                s.duty_cycle,
            ] {
                w.f32(v);
            }
            w.u64(s.seed);
            w.f32(s.level);
        }
        Command::PlayEngine(p) => {
            w.u8(tag::PLAY_ENGINE);
            w.u64(p.voice.0);
            w.u16(p.bus.0);
            w.f32(p.gain);
            w.f32(p.pan);
            w.u8(p.priority);
            w.start(p.start);
            w.spatial(p.spatial.as_ref());
            let e = &p.engine;
            w.u8(e.cylinders);
            for angle in e.firing {
                w.f32(angle);
            }
            w.u8(e.two_stroke as u8);
            for v in [
                e.header_spread,
                e.pipe_length,
                e.resonance,
                e.muffler,
                e.exhaust,
                e.intake,
                e.mechanical,
                e.roughness,
                e.crackle,
                e.tyres,
                e.road,
                e.wind,
                e.level,
            ] {
                w.f32(v);
            }
            w.u64(e.seed);
            w.controls(&p.controls);
        }
        Command::SetEngine { voice, controls } => {
            w.u8(tag::SET_ENGINE);
            w.u64(voice.0);
            w.controls(controls);
        }
        Command::SourceEvent {
            voice,
            event: SourceEvent::Param(edit),
        } => {
            // A tag of its own, so `SOURCE_EVENT` keeps its shape.
            w.u8(tag::SOURCE_PARAM);
            w.u64(voice.0);
            w.u128(edit.node);
            w.u16(edit.param);
            w.f32(edit.value);
        }
        Command::SourceEvent {
            voice,
            event: SourceEvent::Song(SongControl::SetCell(cell)),
        } => {
            // 21 bytes, a layout of its own.
            w.u8(tag::SONG_CELL);
            w.u64(voice.0);
            w.u16(cell.pattern);
            w.u16(cell.row);
            w.u8(cell.channel);
            w.u8(cell.note);
            w.u16(cell.period);
            w.u8(cell.instrument);
            w.u8(cell.volume);
            w.u8(cell.effect);
            w.u8(cell.param);
        }
        Command::SourceEvent {
            voice,
            event: SourceEvent::Song(SongControl::SetInstrument(i)),
        } => {
            // 24 bytes, a layout of its own.
            w.u8(tag::SONG_INSTRUMENT);
            w.u64(voice.0);
            w.u8(i.number);
            for &b in &i.fm {
                w.u8(b);
            }
            w.u8(i.panning);
            w.u8(i.finetune as u8);
            w.u8(i.voice_type);
        }
        Command::SourceEvent {
            voice,
            event: SourceEvent::Song(SongControl::SetPatchParam { instrument, edit }),
        } => {
            // 32 bytes, a layout of its own: tag, voice, instrument, node, param, value.
            w.u8(tag::SONG_PARAM);
            w.u64(voice.0);
            w.u8(*instrument);
            w.u128(edit.node);
            w.u16(edit.param);
            w.f32(edit.value);
        }
        Command::SourceEvent {
            voice,
            event: SourceEvent::Song(control),
        } => {
            // 24 bytes: tag, voice, kind, three u16s, an f32, a u32.
            w.u8(tag::SONG_CONTROL);
            w.u64(voice.0);
            let (kind, a, b, c, value, frames) = song_fields(control);
            w.u8(kind);
            w.u16(a);
            w.u16(b);
            w.u16(c);
            w.f32(value);
            w.u32(frames);
        }
        Command::SourceEvent {
            voice,
            event: SourceEvent::Midi(bytes),
        } => {
            // 12 bytes, a layout of its own: tag, voice, the message.
            w.u8(tag::SOURCE_MIDI);
            w.u64(voice.0);
            for byte in bytes {
                w.u8(*byte);
            }
        }
        Command::SourceEvent { voice, event } => {
            w.u8(tag::SOURCE_EVENT);
            w.u64(voice.0);
            match *event {
                SourceEvent::NoteOn {
                    note,
                    velocity,
                    duration,
                } => {
                    w.u8(0);
                    w.u8(note);
                    w.f32(velocity);
                    w.u32(duration);
                }
                SourceEvent::NoteOff { note } => {
                    w.u8(1);
                    w.u8(note);
                    w.f32(0.0);
                    w.u32(0);
                }
                SourceEvent::AllNotesOff => {
                    w.u8(2);
                    w.u8(0);
                    w.f32(0.0);
                    w.u32(0);
                }
                // (Whether it is on is where a note is.)
                SourceEvent::Monitor(on) => {
                    w.u8(3);
                    w.u8(on as u8);
                    w.f32(0.0);
                    w.u32(0);
                }
                // Encoded above, with a tag of their own.
                SourceEvent::Param(_) | SourceEvent::Song(_) | SourceEvent::Midi(_) => {
                    unreachable!()
                }
            }
        }
        Command::FadeVoice {
            voice,
            gain,
            frames,
        } => {
            w.u8(tag::FADE_VOICE);
            w.u64(voice.0);
            w.f32(*gain);
            w.u32(*frames);
        }
        Command::SetListener(l) => {
            w.u8(tag::SET_LISTENER);
            w.vec3(l.position);
            w.vec3(l.forward);
            w.vec3(l.up);
            w.vec3(l.velocity);
            w.f32(l.pan_width);
            w.f32(l.speed_of_sound);
            w.u8(l.doppler as u8);
            w.f32(l.occlusion_db);
            w.f32(l.occlusion_cutoff_hz);
        }
        Command::SetVoiceOcclusion { voice, amount } => {
            w.voice_f32(tag::VOICE_OCCLUSION, *voice, *amount)
        }
        Command::SetVoiceSpatial(voice, spatial) => {
            w.u8(tag::VOICE_SPATIAL);
            w.u64(voice.0);
            w.spatial(spatial.as_ref());
        }
        Command::SetVoicePosition {
            voice,
            position,
            velocity,
        } => {
            w.u8(tag::VOICE_POSITION);
            w.u64(voice.0);
            w.vec3(*position);
            w.vec3(*velocity);
        }
        Command::SetVoiceGain(v, x) => w.voice_f32(tag::VOICE_GAIN, *v, *x),
        Command::SetVoicePitch(v, x) => w.voice_f32(tag::VOICE_PITCH, *v, *x),
        Command::SetVoicePan(v, x) => w.voice_f32(tag::VOICE_PAN, *v, *x),
        Command::Stop(v, fade) => {
            w.u8(tag::STOP);
            w.u64(v.0);
            w.u32(*fade);
        }
        Command::StopBus(bus, fade) => {
            w.u8(tag::STOP_BUS);
            w.u16(bus.0);
            w.u32(*fade);
        }
        Command::StopAll(fade) => {
            w.u8(tag::STOP_ALL);
            w.u32(*fade);
        }
        #[cfg(feature = "songs")]
        Command::SongData { voice, data } => return song::encode_data(&mut w, *voice, data),
        #[cfg(feature = "songs")]
        Command::SongLive { voice, control } => song::encode_live(&mut w, *voice, control),
        Command::SetTempo(bpm) => {
            w.u8(tag::SET_TEMPO);
            w.f32(*bpm);
        }
        Command::SetInsert { .. }
        | Command::AddClip(..)
        | Command::PrepareSource(..)
        | Command::Capture(_)
        | Command::SetTap(..) => return false,
    }
    true
}

/// A song control as the wire's fixed fields: kind, three `u16`s, a float and
/// a `u32`.
fn song_fields(control: &SongControl) -> (u8, u16, u16, u16, f32, u32) {
    match *control {
        SongControl::Play => (0, 0, 0, 0, 0.0, 0),
        SongControl::Stop => (1, 0, 0, 0, 0.0, 0),
        SongControl::Seek { order, row } => (2, order, row, 0, 0.0, 0),
        SongControl::Loop(SongLoop::None) => (3, 0, 0, 0, 0.0, 0),
        SongControl::Loop(SongLoop::Pattern { order }) => (4, order, 0, 0, 0.0, 0),
        SongControl::Loop(SongLoop::Range { order, row0, row1 }) => (5, order, row0, row1, 0.0, 0),
        SongControl::Mute { channel, on } => (6, channel as u16, on as u16, 0, 0.0, 0),
        SongControl::Solo { channel, on } => (7, channel as u16, on as u16, 0, 0.0, 0),
        SongControl::MuteMask(mask) => (8, 0, 0, 0, 0.0, mask),
        SongControl::SoloMask(mask) => (9, 0, 0, 0, 0.0, mask),
        SongControl::PreviewOn {
            instrument,
            note,
            velocity,
            duration,
        } => (10, instrument as u16, note as u16, 0, velocity, duration),
        SongControl::PreviewOff => (11, 0, 0, 0, 0.0, 0),
        SongControl::Looped(on) => (12, 0, on as u16, 0, 0.0, 0),
        SongControl::Scopes(on) => (13, 0, on as u16, 0, 0.0, 0),
        SongControl::Timing { tempo, speed } => (14, tempo as u16, speed as u16, 0, 0.0, 0),
        SongControl::SetOrder {
            order,
            channel,
            pattern,
            transpose,
        } => (
            15,
            order,
            channel as u16 | (pattern as u16) << 8,
            transpose as u8 as u16,
            0.0,
            0,
        ),
        SongControl::SetRestart(order) => (16, order, 0, 0, 0.0, 0),
        SongControl::SetTableRow {
            table,
            row,
            left,
            right,
        } => (
            17,
            table as u16 | (row as u16) << 8,
            left as u16 | (right as u16) << 8,
            0,
            0.0,
            0,
        ),
        // Encoded with a tag of its own.
        SongControl::SeekVoice { voice, order, row } => (18, order, row, voice as u16, 0.0, 0),
        // `c`: the voice, plus 0x100 when a range is set (`a` first, `b` last).
        SongControl::VoiceLoop { voice, range } => {
            let (first, last) = range.unwrap_or((0, 0));
            let on = if range.is_some() { 0x100 } else { 0 };
            (19, first, last, voice as u16 | on, 0.0, 0)
        }
        SongControl::SidChip { model, revision } => (20, model as u16, revision as u16, 0, 0.0, 0),
        SongControl::SendEffects(on) => (21, 0, on as u16, 0, 0.0, 0),
        SongControl::Meters(on) => (22, 0, on as u16, 0, 0.0, 0),
        // Encoded with tags of their own.
        SongControl::SetCell(_)
        | SongControl::SetInstrument(_)
        | SongControl::SetPatchParam { .. } => unreachable!(),
    }
}

fn song_control(
    kind: u8,
    a: u16,
    b: u16,
    c: u16,
    value: f32,
    frames: u32,
) -> Result<SongControl, WireError> {
    Ok(match kind {
        0 => SongControl::Play,
        1 => SongControl::Stop,
        2 => SongControl::Seek { order: a, row: b },
        3 => SongControl::Loop(SongLoop::None),
        4 => SongControl::Loop(SongLoop::Pattern { order: a }),
        5 => SongControl::Loop(SongLoop::Range {
            order: a,
            row0: b,
            row1: c,
        }),
        6 => SongControl::Mute {
            channel: a.min(255) as u8,
            on: b != 0,
        },
        7 => SongControl::Solo {
            channel: a.min(255) as u8,
            on: b != 0,
        },
        8 => SongControl::MuteMask(frames),
        9 => SongControl::SoloMask(frames),
        10 => SongControl::PreviewOn {
            instrument: a.min(255) as u8,
            note: b.min(255) as u8,
            velocity: value,
            duration: frames,
        },
        11 => SongControl::PreviewOff,
        12 => SongControl::Looped(b != 0),
        13 => SongControl::Scopes(b != 0),
        14 => SongControl::Timing {
            tempo: a.min(255) as u8,
            speed: b.min(255) as u8,
        },
        15 => SongControl::SetOrder {
            order: a,
            channel: b as u8,
            pattern: (b >> 8) as u8,
            transpose: c as u8 as i8,
        },
        16 => SongControl::SetRestart(a),
        17 => SongControl::SetTableRow {
            table: a as u8,
            row: (a >> 8) as u8,
            left: b as u8,
            right: (b >> 8) as u8,
        },
        18 => SongControl::SeekVoice {
            voice: c.min(255) as u8,
            order: a,
            row: b,
        },
        19 => SongControl::VoiceLoop {
            voice: c as u8,
            range: (c & 0x100 != 0).then_some((a, b)),
        },
        20 => SongControl::SidChip {
            model: a.min(255) as u8,
            revision: b.min(255) as u8,
        },
        21 => SongControl::SendEffects(b != 0),
        22 => SongControl::Meters(b != 0),
        // The tag is known; the kind is from a newer sender.
        _ => return Err(WireError::UnknownTag(tag::SONG_CONTROL)),
    })
}

/// Decodes the commands in `bytes`, in order. Stops at the first message it
/// cannot read (an unknown tag or a truncated one) and yields an error then.
pub fn decode(bytes: &[u8]) -> impl Iterator<Item = Result<Command, WireError>> + '_ {
    let mut r = Reader { bytes, at: 0 };
    let mut failed = false;
    std::iter::from_fn(move || {
        if failed || r.at >= r.bytes.len() {
            return None;
        }
        let command = r.command();
        failed = command.is_err();
        Some(command)
    })
}

/// Appends an event to `out`.
pub fn encode_event(event: Event, out: &mut Vec<u8>) {
    let (tag, voice) = match event {
        Event::Ended(v) => (tag::ENDED, v),
        Event::Stolen(v) => (tag::STOLEN, v),
        Event::Rejected(v) => (tag::REJECTED, v),
    };
    out.push(tag);
    out.extend_from_slice(&voice.0.to_le_bytes());
}

/// Decodes events written by [`encode_event`]; unknown or partial ones are skipped.
pub fn decode_events(bytes: &[u8]) -> impl Iterator<Item = Event> + '_ {
    bytes.as_chunks::<EVENT_SIZE>().0.iter().filter_map(|e| {
        let voice = VoiceId(u64::from_le_bytes(e[1..9].try_into().ok()?));
        match e[0] {
            tag::ENDED => Some(Event::Ended(voice)),
            tag::STOLEN => Some(Event::Stolen(voice)),
            tag::REJECTED => Some(Event::Rejected(voice)),
            _ => None,
        }
    })
}

/// Why a command could not be decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    UnknownTag(u8),
    Truncated,
    /// What it says cannot be: a count past the format's limit, notes out of order. (The tag.)
    Malformed(u8),
}

struct Writer<'a>(&'a mut Vec<u8>);

impl Writer<'_> {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u128(&mut self, v: u128) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    #[cfg(feature = "songs")]
    fn f64(&mut self, v: f64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn bus_f32(&mut self, tag: u8, bus: BusId, v: f32) {
        self.u8(tag);
        self.u16(bus.0);
        self.f32(v);
    }
    fn bus_u8(&mut self, tag: u8, bus: BusId, v: u8) {
        self.u8(tag);
        self.u16(bus.0);
        self.u8(v);
    }
    fn voice_f32(&mut self, tag: u8, voice: VoiceId, v: f32) {
        self.u8(tag);
        self.u64(voice.0);
        self.f32(v);
    }
    fn vec3(&mut self, v: [f32; 3]) {
        v.iter().for_each(|&x| self.f32(x));
    }
    fn start(&mut self, start: Start) {
        match start {
            Start::Now => {
                self.u8(0);
                self.u64(0);
            }
            Start::AtFrame(frame) => {
                self.u8(1);
                self.u64(frame);
            }
        }
    }
    fn controls(&mut self, c: &EngineControls) {
        for v in [c.rpm, c.throttle, c.load, c.speed, c.skid] {
            self.f32(v);
        }
    }
    /// A presence byte, then the settings.
    fn spatial(&mut self, spatial: Option<&Spatial>) {
        let Some(s) = spatial else {
            self.u8(0);
            return;
        };
        self.u8(1);
        self.u8(match s.mode {
            SpatialMode::Planar => 0,
            SpatialMode::Full => 1,
        });
        self.vec3(s.position);
        self.vec3(s.velocity);
        self.f32(s.min_distance);
        self.f32(s.max_distance);
        self.u8(match s.rolloff {
            Rolloff::Inverse => 0,
            Rolloff::Linear => 1,
        });
        self.f32(s.doppler);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        let end = self.at + N;
        let bytes = self.bytes.get(self.at..end).ok_or(WireError::Truncated)?;
        self.at = end;
        Ok(bytes.try_into().expect("N bytes"))
    }
    fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.take::<1>()?[0])
    }
    fn bool(&mut self) -> Result<bool, WireError> {
        Ok(self.u8()? != 0)
    }
    fn u16(&mut self) -> Result<u16, WireError> {
        Ok(u16::from_le_bytes(self.take()?))
    }
    fn u32(&mut self) -> Result<u32, WireError> {
        Ok(u32::from_le_bytes(self.take()?))
    }
    fn u64(&mut self) -> Result<u64, WireError> {
        Ok(u64::from_le_bytes(self.take()?))
    }
    fn u128(&mut self) -> Result<u128, WireError> {
        Ok(u128::from_le_bytes(self.take()?))
    }
    fn f32(&mut self) -> Result<f32, WireError> {
        Ok(f32::from_le_bytes(self.take()?))
    }
    #[cfg(feature = "songs")]
    fn f64(&mut self) -> Result<f64, WireError> {
        Ok(f64::from_le_bytes(self.take()?))
    }
    fn bus(&mut self) -> Result<BusId, WireError> {
        Ok(BusId(self.u16()?))
    }
    fn voice(&mut self) -> Result<VoiceId, WireError> {
        Ok(VoiceId(self.u64()?))
    }
    fn vec3(&mut self) -> Result<[f32; 3], WireError> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    fn start(&mut self) -> Result<Start, WireError> {
        let kind = self.u8()?;
        let frame = self.u64()?;
        Ok(if kind == 1 {
            Start::AtFrame(frame)
        } else {
            Start::Now
        })
    }
    fn duck(&mut self) -> Result<Option<Duck>, WireError> {
        if !self.bool()? {
            return Ok(None);
        }
        Ok(Some(Duck {
            key: self.bus()?,
            depth_db: self.f32()?,
            threshold_db: self.f32()?,
            attack_ms: self.f32()?,
            release_ms: self.f32()?,
        }))
    }
    fn controls(&mut self) -> Result<EngineControls, WireError> {
        Ok(EngineControls {
            rpm: self.f32()?,
            throttle: self.f32()?,
            load: self.f32()?,
            speed: self.f32()?,
            skid: self.f32()?,
        })
    }
    fn spatial(&mut self) -> Result<Option<Spatial>, WireError> {
        if !self.bool()? {
            return Ok(None);
        }
        let mode = if self.u8()? == 0 {
            SpatialMode::Planar
        } else {
            SpatialMode::Full
        };
        Ok(Some(Spatial {
            mode,
            position: self.vec3()?,
            velocity: self.vec3()?,
            min_distance: self.f32()?,
            max_distance: self.f32()?,
            rolloff: if self.u8()? == 0 {
                Rolloff::Inverse
            } else {
                Rolloff::Linear
            },
            doppler: self.f32()?,
        }))
    }

    fn command(&mut self) -> Result<Command, WireError> {
        Ok(match self.u8()? {
            tag::SET_BUS => {
                let bus = self.bus()?;
                let output = self.bus()?;
                let gain_db = self.f32()?;
                let pan = self.f32()?;
                let flags = self.u8()?;
                let voice_limit = self.u16()?;
                let duck = self.duck()?;
                Command::SetBus(
                    bus,
                    BusSettings {
                        output,
                        gain_db,
                        pan,
                        mute: flags & 1 != 0,
                        solo: flags & 2 != 0,
                        voice_limit,
                        duck,
                    },
                )
            }
            tag::REMOVE_BUS => Command::RemoveBus(self.bus()?),
            tag::BUS_GAIN => Command::SetBusGain(self.bus()?, self.f32()?),
            tag::BUS_PAN => Command::SetBusPan(self.bus()?, self.f32()?),
            tag::BUS_MUTE => Command::SetBusMute(self.bus()?, self.bool()?),
            tag::BUS_SOLO => Command::SetBusSolo(self.bus()?, self.bool()?),
            tag::BUS_OUTPUT => Command::SetBusOutput(self.bus()?, self.bus()?),
            tag::SET_SEND => {
                let bus = self.bus()?;
                let slot = self.u8()?;
                let present = self.bool()?;
                let to = self.bus()?;
                let level_db = self.f32()?;
                let pre_fader = self.bool()?;
                Command::SetSend {
                    bus,
                    slot,
                    send: present.then_some(SendSettings {
                        to,
                        level_db,
                        pre_fader,
                    }),
                }
            }
            tag::INSERT_BYPASS => Command::SetInsertBypass {
                bus: self.bus()?,
                slot: self.u8()?,
                bypass: self.bool()?,
            },
            tag::INSERT_PARAM => Command::SetInsertParam {
                bus: self.bus()?,
                slot: self.u8()?,
                param: self.u8()?,
                value: self.f32()?,
            },
            tag::REMOVE_CLIP => Command::RemoveClip(ClipId(self.u32()?)),
            tag::PLAY => {
                let voice = self.voice()?;
                let clip = ClipId(self.u32()?);
                let bus = self.bus()?;
                let gain = self.f32()?;
                let pitch = self.f32()?;
                let pan = self.f32()?;
                let looped = self.bool()?;
                let priority = self.u8()?;
                let start = self.start()?;
                let spatial = self.spatial()?;
                Command::Play(Play {
                    voice,
                    clip,
                    bus,
                    gain,
                    pitch,
                    pan,
                    looped,
                    priority,
                    start,
                    spatial,
                })
            }
            tag::PLAY_SOURCE => Command::PlaySource(PlaySource {
                voice: self.voice()?,
                source: SourceId(self.u32()?),
                bus: self.bus()?,
                gain: self.f32()?,
                pan: self.f32()?,
                priority: self.u8()?,
                start: self.start()?,
                spatial: self.spatial()?,
            }),
            tag::PLAY_SFX => {
                let voice = self.voice()?;
                let bus = self.bus()?;
                let gain = self.f32()?;
                let pitch = self.f32()?;
                let pan = self.f32()?;
                let priority = self.u8()?;
                let start = self.start()?;
                let spatial = self.spatial()?;
                let sfx = Sfx {
                    duration: self.f32()?,
                    start_hz: self.f32()?,
                    end_hz: self.f32()?,
                    wave: SfxWave::from_index(self.u8()?),
                    noise_mix: self.f32()?,
                    attack: self.f32()?,
                    release: self.f32()?,
                    decay: self.f32()?,
                    vibrato_hz: self.f32()?,
                    vibrato_depth: self.f32()?,
                    lowpass_hz: self.f32()?,
                    duty_cycle: self.f32()?,
                    seed: self.u64()?,
                    level: self.f32()?,
                };
                Command::PlaySfx(PlaySfx {
                    voice,
                    bus,
                    sfx,
                    gain,
                    pitch,
                    pan,
                    priority,
                    start,
                    spatial,
                })
            }
            tag::PLAY_ENGINE => {
                let voice = self.voice()?;
                let bus = self.bus()?;
                let gain = self.f32()?;
                let pan = self.f32()?;
                let priority = self.u8()?;
                let start = self.start()?;
                let spatial = self.spatial()?;
                let cylinders = self.u8()?;
                let mut firing = [0.0; MAX_CYLINDERS];
                for angle in &mut firing {
                    *angle = self.f32()?;
                }
                let two_stroke = self.u8()? != 0;
                let engine = EngineSound {
                    cylinders,
                    firing,
                    two_stroke,
                    header_spread: self.f32()?,
                    pipe_length: self.f32()?,
                    resonance: self.f32()?,
                    muffler: self.f32()?,
                    exhaust: self.f32()?,
                    intake: self.f32()?,
                    mechanical: self.f32()?,
                    roughness: self.f32()?,
                    crackle: self.f32()?,
                    tyres: self.f32()?,
                    road: self.f32()?,
                    wind: self.f32()?,
                    level: self.f32()?,
                    seed: self.u64()?,
                };
                let controls = self.controls()?;
                Command::PlayEngine(PlayEngine {
                    voice,
                    bus,
                    engine,
                    controls,
                    gain,
                    pan,
                    priority,
                    start,
                    spatial,
                })
            }
            tag::SET_ENGINE => Command::SetEngine {
                voice: self.voice()?,
                controls: self.controls()?,
            },
            tag::SOURCE_EVENT => {
                let voice = self.voice()?;
                let kind = self.u8()?;
                let note = self.u8()?;
                let velocity = self.f32()?;
                let duration = self.u32()?;
                Command::SourceEvent {
                    voice,
                    event: match kind {
                        0 => SourceEvent::NoteOn {
                            note,
                            velocity,
                            duration,
                        },
                        1 => SourceEvent::NoteOff { note },
                        3 => SourceEvent::Monitor(note != 0),
                        _ => SourceEvent::AllNotesOff,
                    },
                }
            }
            tag::SOURCE_PARAM => Command::SourceEvent {
                voice: self.voice()?,
                event: SourceEvent::Param(ParamEdit {
                    node: self.u128()?,
                    param: self.u16()?,
                    value: self.f32()?,
                }),
            },
            tag::SONG_CONTROL => {
                let voice = self.voice()?;
                let kind = self.u8()?;
                let (a, b, c) = (self.u16()?, self.u16()?, self.u16()?);
                let (value, frames) = (self.f32()?, self.u32()?);
                Command::SourceEvent {
                    voice,
                    event: SourceEvent::Song(song_control(kind, a, b, c, value, frames)?),
                }
            }
            tag::SONG_CELL => Command::SourceEvent {
                voice: self.voice()?,
                event: SourceEvent::Song(SongControl::SetCell(SongCell {
                    pattern: self.u16()?,
                    row: self.u16()?,
                    channel: self.u8()?,
                    note: self.u8()?,
                    period: self.u16()?,
                    instrument: self.u8()?,
                    volume: self.u8()?,
                    effect: self.u8()?,
                    param: self.u8()?,
                })),
            },
            tag::SONG_INSTRUMENT => {
                let voice = self.voice()?;
                let number = self.u8()?;
                let mut fm = [0u8; 11];
                for b in fm.iter_mut() {
                    *b = self.u8()?;
                }
                Command::SourceEvent {
                    voice,
                    event: SourceEvent::Song(SongControl::SetInstrument(SongInstrument {
                        number,
                        fm,
                        panning: self.u8()?,
                        finetune: self.u8()? as i8,
                        voice_type: self.u8()?,
                    })),
                }
            }
            tag::SONG_PARAM => Command::SourceEvent {
                voice: self.voice()?,
                event: SourceEvent::Song(SongControl::SetPatchParam {
                    instrument: self.u8()?,
                    edit: ParamEdit {
                        node: self.u128()?,
                        param: self.u16()?,
                        value: self.f32()?,
                    },
                }),
            },
            tag::SOURCE_MIDI => Command::SourceEvent {
                voice: self.voice()?,
                event: SourceEvent::Midi([self.u8()?, self.u8()?, self.u8()?]),
            },
            tag::FADE_VOICE => Command::FadeVoice {
                voice: self.voice()?,
                gain: self.f32()?,
                frames: self.u32()?,
            },
            tag::VOICE_GAIN => Command::SetVoiceGain(self.voice()?, self.f32()?),
            tag::VOICE_PITCH => Command::SetVoicePitch(self.voice()?, self.f32()?),
            tag::VOICE_PAN => Command::SetVoicePan(self.voice()?, self.f32()?),
            tag::STOP => Command::Stop(self.voice()?, self.u32()?),
            tag::STOP_BUS => Command::StopBus(self.bus()?, self.u32()?),
            tag::STOP_ALL => Command::StopAll(self.u32()?),
            tag::SET_LISTENER => Command::SetListener(Listener {
                position: self.vec3()?,
                forward: self.vec3()?,
                up: self.vec3()?,
                velocity: self.vec3()?,
                pan_width: self.f32()?,
                speed_of_sound: self.f32()?,
                doppler: self.bool()?,
                occlusion_db: self.f32()?,
                occlusion_cutoff_hz: self.f32()?,
            }),
            tag::VOICE_OCCLUSION => Command::SetVoiceOcclusion {
                voice: self.voice()?,
                amount: self.f32()?,
            },
            tag::VOICE_SPATIAL => Command::SetVoiceSpatial(self.voice()?, self.spatial()?),
            tag::VOICE_POSITION => Command::SetVoicePosition {
                voice: self.voice()?,
                position: self.vec3()?,
                velocity: self.vec3()?,
            },
            #[cfg(feature = "songs")]
            tag::SONG_DATA => song::decode_data(self)?,
            #[cfg(feature = "songs")]
            tag::SONG_LIVE => song::decode_live(self)?,
            tag::SET_TEMPO => Command::SetTempo(self.f32()?),
            other => return Err(WireError::UnknownTag(other)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(command: Command) {
        let mut bytes = Vec::new();
        assert!(encode(&command, &mut bytes));
        let decoded: Vec<_> = decode(&bytes).collect();
        assert_eq!(decoded.len(), 1);
        let back = decoded.into_iter().next().unwrap().unwrap();
        let mut again = Vec::new();
        encode(&back, &mut again);
        assert_eq!(bytes, again, "{command:?}");
    }

    #[test]
    fn every_byte_command_round_trips() {
        let bus = BusId(3);
        let voice = VoiceId(0x0102_0304_0506_0708);
        for command in [
            Command::SetBus(
                bus,
                BusSettings {
                    output: BusId(1),
                    gain_db: -6.5,
                    pan: 0.25,
                    mute: true,
                    solo: false,
                    voice_limit: 12,
                    duck: None,
                },
            ),
            Command::SetBus(
                bus,
                BusSettings {
                    duck: Some(Duck {
                        threshold_db: -30.0,
                        ..Duck::new(BusId(2), 9.0)
                    }),
                    ..BusSettings::default()
                },
            ),
            Command::PlaySource(PlaySource {
                gain: 0.0,
                pan: 0.5,
                priority: 200,
                start: Start::AtFrame(99),
                spatial: Some(Spatial::new(SpatialMode::Full, [1.0, 2.0, 3.0])),
                ..PlaySource::new(voice, SourceId(3), bus)
            }),
            Command::PlaySource(PlaySource::new(voice, SourceId(0), BusId(1))),
            Command::FadeVoice {
                voice,
                gain: 0.75,
                frames: 96_000,
            },
            Command::SourceEvent {
                voice,
                event: SourceEvent::NoteOn {
                    note: 64,
                    velocity: 0.5,
                    duration: 24_000,
                },
            },
            Command::SourceEvent {
                voice,
                event: SourceEvent::NoteOff { note: 64 },
            },
            Command::SourceEvent {
                voice,
                event: SourceEvent::AllNotesOff,
            },
            Command::SourceEvent {
                voice,
                event: SourceEvent::Monitor(true),
            },
            Command::SourceEvent {
                voice,
                event: SourceEvent::Monitor(false),
            },
            Command::SourceEvent {
                voice,
                event: SourceEvent::Param(ParamEdit::new(
                    0x1234_5678_9abc_def0_0fed_cba9_8765_4321,
                    7,
                    -0.625,
                )),
            },
            Command::SourceEvent {
                voice,
                event: SourceEvent::Param(ParamEdit::gain(1.5)),
            },
            Command::PlaySfx(PlaySfx {
                gain: 0.7,
                pitch: 1.25,
                pan: -0.3,
                priority: 77,
                start: Start::AtFrame(5),
                spatial: Some(Spatial::new(SpatialMode::Planar, [3.0, 0.0, 1.0])),
                ..PlaySfx::new(
                    voice,
                    Sfx {
                        seed: 0xdead_beef_0123,
                        vibrato_hz: 6.0,
                        vibrato_depth: 0.1,
                        lowpass_hz: 2_000.0,
                        ..crate::sfx::SfxPreset::Laser.sfx()
                    },
                    bus,
                )
            }),
            Command::PlayEngine(PlayEngine {
                gain: 0.8,
                pan: 0.1,
                priority: 90,
                start: Start::AtFrame(7),
                spatial: Some(Spatial::new(SpatialMode::Full, [4.0, 1.0, -2.0])),
                controls: EngineControls {
                    rpm: 850.0,
                    throttle: 0.1,
                    load: 0.05,
                    speed: 0.0,
                    skid: 0.0,
                },
                ..PlayEngine::new(
                    voice,
                    EngineSound {
                        cylinders: 8,
                        firing: [
                            0.0, 90.0, 270.0, 180.0, 630.0, 540.0, 450.0, 360.0, 0.0, 0.0, 0.0, 0.0,
                        ],
                        header_spread: 0.7,
                        seed: 0x1234_5678_9abc,
                        ..EngineSound::default()
                    },
                    bus,
                )
            }),
            Command::SetEngine {
                voice,
                controls: EngineControls {
                    rpm: 4321.0,
                    throttle: 0.9,
                    load: -0.2,
                    speed: 33.0,
                    skid: 0.4,
                },
            },
            Command::RemoveBus(bus),
            Command::SetBusGain(bus, -3.0),
            Command::SetBusPan(bus, -1.0),
            Command::SetBusMute(bus, true),
            Command::SetBusSolo(bus, true),
            Command::SetBusOutput(bus, BusId(2)),
            Command::SetSend {
                bus,
                slot: 1,
                send: Some(SendSettings {
                    to: BusId(5),
                    level_db: -12.0,
                    pre_fader: true,
                }),
            },
            Command::SetSend {
                bus,
                slot: 0,
                send: None,
            },
            Command::SetInsertBypass {
                bus,
                slot: 2,
                bypass: true,
            },
            Command::SetInsertParam {
                bus,
                slot: 3,
                param: 1,
                value: 0.4,
            },
            Command::RemoveClip(ClipId(77)),
            Command::Play(Play {
                gain: 0.5,
                pitch: 1.5,
                pan: -0.5,
                looped: true,
                priority: 9,
                start: Start::AtFrame(1 << 40),
                ..Play::new(voice, ClipId(4), bus)
            }),
            Command::Play(Play::new(voice, ClipId(4), bus)),
            Command::SetVoiceGain(voice, 0.25),
            Command::SetVoicePitch(voice, 2.0),
            Command::SetVoicePan(voice, 1.0),
            Command::Stop(voice, 240),
            Command::StopBus(bus, 10),
            Command::StopAll(0),
            Command::Play(Play {
                spatial: Some(Spatial {
                    velocity: [1.0, -2.0, 3.5],
                    min_distance: 2.0,
                    max_distance: 40.0,
                    rolloff: Rolloff::Linear,
                    doppler: 0.5,
                    ..Spatial::new(SpatialMode::Planar, [4.0, 5.0, 6.0])
                }),
                ..Play::new(voice, ClipId(1), bus)
            }),
            Command::SetListener(Listener {
                position: [1.0, 2.0, 3.0],
                velocity: [0.5, 0.0, 0.0],
                pan_width: 12.0,
                doppler: false,
                occlusion_db: -20.0,
                occlusion_cutoff_hz: 600.0,
                ..Listener::default()
            }),
            Command::SetVoiceOcclusion {
                voice,
                amount: 0.75,
            },
            Command::SetVoiceSpatial(
                voice,
                Some(Spatial::new(SpatialMode::Full, [1.0, 0.0, 0.0])),
            ),
            Command::SetVoiceSpatial(voice, None),
            Command::SetVoicePosition {
                voice,
                position: [9.0, 8.0, 7.0],
                velocity: [-1.0, 0.0, 1.0],
            },
        ] {
            round_trip(command);
        }
    }

    #[test]
    fn every_song_control_round_trips_in_24_bytes() {
        let voice = VoiceId(0xfeed_0042);
        let controls = [
            SongControl::Play,
            SongControl::Stop,
            SongControl::Seek {
                order: 255,
                row: 63,
            },
            SongControl::Loop(SongLoop::None),
            SongControl::Loop(SongLoop::Pattern { order: 12 }),
            SongControl::Loop(SongLoop::Range {
                order: 3,
                row0: 8,
                row1: 15,
            }),
            SongControl::Mute {
                channel: 31,
                on: true,
            },
            SongControl::Mute {
                channel: 0,
                on: false,
            },
            SongControl::Solo {
                channel: 5,
                on: true,
            },
            SongControl::MuteMask(0xa5a5_0001),
            SongControl::SoloMask(0x8000_0000),
            SongControl::PreviewOn {
                instrument: 31,
                note: 60,
                velocity: 0.625,
                duration: 24_000,
            },
            SongControl::PreviewOff,
            SongControl::Looped(true),
            SongControl::Scopes(true),
            SongControl::Scopes(false),
            SongControl::Timing {
                tempo: 255,
                speed: 6,
            },
            SongControl::SetOrder {
                order: 999,
                channel: 15,
                pattern: 255,
                transpose: -128,
            },
            SongControl::SetRestart(1000),
            SongControl::SetTableRow {
                table: 3,
                row: 254,
                left: 0xff,
                right: 0x12,
            },
            SongControl::SeekVoice {
                voice: 2,
                order: 255,
                row: 4095,
            },
            SongControl::VoiceLoop {
                voice: 2,
                range: Some((3, 65535)),
            },
            SongControl::VoiceLoop {
                voice: 1,
                range: Some((0, 0)),
            },
            SongControl::VoiceLoop {
                voice: 0,
                range: None,
            },
            SongControl::SidChip {
                model: 2,
                revision: 5,
            },
            SongControl::SidChip {
                model: 0,
                revision: 0,
            },
            SongControl::SendEffects(true),
            SongControl::SendEffects(false),
            SongControl::Meters(true),
            SongControl::Meters(false),
        ];
        let instrument = SongInstrument {
            number: 255,
            fm: [
                0x21, 0x31, 0x4f, 0x0b, 0xf2, 0xf1, 0x72, 0x7a, 0x03, 0x01, 0x0e,
            ],
            panning: 2,
            finetune: -128,
            voice_type: 5,
        };
        let command = Command::SourceEvent {
            voice,
            event: SourceEvent::Song(SongControl::SetInstrument(instrument)),
        };
        let mut bytes = Vec::new();
        assert!(encode(&command, &mut bytes));
        assert_eq!((bytes.len(), bytes[0]), (24, 32));
        round_trip(command);
        // A MIDI message: 12 bytes, a tag of its own. Any bytes cross.
        for message in [[0x90, 60, 100], [0xC0, 5, 0], [0, 0, 0], [255, 255, 255]] {
            let command = Command::SourceEvent {
                voice,
                event: SourceEvent::Midi(message),
            };
            let mut bytes = Vec::new();
            assert!(encode(&command, &mut bytes));
            assert_eq!((bytes.len(), bytes[0]), (12, 34));
            assert_eq!(bytes[9..], message);
            for cut in 1..12 {
                assert!(decode(&bytes[..cut]).next().unwrap().is_err(), "{cut}");
            }
            round_trip(command);
        }
        // A native song's patch parameter: 32 bytes, a tag of its own. The node is a full UUID's 128 bits.
        for edit in [
            ParamEdit::gain(1.5),
            ParamEdit::macro_value(3, 0.25),
            ParamEdit::new(0xfedc_ba98_7654_3210_0123_4567_89ab_cdef, 65_535, -3.5e9),
            ParamEdit::new(10_003, 7, 0.0),
        ] {
            let command = Command::SourceEvent {
                voice,
                event: SourceEvent::Song(SongControl::SetPatchParam {
                    instrument: 130,
                    edit,
                }),
            };
            let mut bytes = Vec::new();
            assert!(encode(&command, &mut bytes));
            assert_eq!((bytes.len(), bytes[0]), (32, 33), "{edit:?}");
            round_trip(command);
            match decode(&bytes).next().unwrap().unwrap() {
                Command::SourceEvent {
                    voice: back_voice,
                    event:
                        SourceEvent::Song(SongControl::SetPatchParam {
                            instrument,
                            edit: back,
                        }),
                } => assert_eq!((back_voice, instrument, back), (voice, 130, edit)),
                other => panic!("{other:?}"),
            }
            // Cut short, it is a truncated message, never a guess.
            for cut in [1, 9, 10, 25, 31] {
                assert_eq!(
                    decode(&bytes[..cut]).next().unwrap().err(),
                    Some(WireError::Truncated),
                    "{cut}"
                );
            }
        }
        let cell = SongCell {
            pattern: 300,
            row: 63,
            channel: 31,
            note: 255,
            period: 428,
            instrument: 31,
            volume: 0x50,
            effect: 0x0c,
            param: 0xfe,
        };
        let mut bytes = Vec::new();
        let command = Command::SourceEvent {
            voice,
            event: SourceEvent::Song(SongControl::SetCell(cell)),
        };
        assert!(encode(&command, &mut bytes));
        assert_eq!((bytes.len(), bytes[0]), (21, 31));
        round_trip(command);
        for control in controls {
            let command = Command::SourceEvent {
                voice,
                event: SourceEvent::Song(control),
            };
            let mut bytes = Vec::new();
            assert!(encode(&command, &mut bytes));
            assert_eq!(bytes.len(), 24, "{control:?}");
            assert_eq!(bytes[0], 30);
            round_trip(command);
        }
        // A kind from a newer sender stops the batch at the unknown message, not
        // before the ones ahead of it.
        let mut bytes = Vec::new();
        encode(
            &Command::SourceEvent {
                voice,
                event: SourceEvent::Song(SongControl::Play),
            },
            &mut bytes,
        );
        let mut future = bytes.clone();
        future[9] = 200;
        bytes.extend_from_slice(&future);
        let decoded: Vec<_> = decode(&bytes).collect();
        assert_eq!(decoded.len(), 2);
        assert!(decoded[0].is_ok());
        assert!(matches!(decoded[1], Err(WireError::UnknownTag(30))));
    }

    #[test]
    fn a_batch_decodes_in_order_and_stops_at_garbage() {
        let mut bytes = Vec::new();
        encode(&Command::StopAll(1), &mut bytes);
        encode(&Command::SetBusGain(BusId(1), -6.0), &mut bytes);
        bytes.push(200);
        let decoded: Vec<_> = decode(&bytes).collect();
        assert!(matches!(decoded[0], Ok(Command::StopAll(1))));
        assert!(matches!(decoded[1], Ok(Command::SetBusGain(BusId(1), _))));
        assert_eq!(decoded[2].as_ref().err(), Some(&WireError::UnknownTag(200)));
        assert_eq!(decoded.len(), 3);
        assert_eq!(
            decode(&bytes[..3]).next().unwrap().err(),
            Some(WireError::Truncated)
        );
    }

    #[test]
    fn events_round_trip() {
        let mut bytes = Vec::new();
        for e in [
            Event::Ended(VoiceId(1)),
            Event::Stolen(VoiceId(u64::MAX)),
            Event::Rejected(VoiceId(7)),
        ] {
            encode_event(e, &mut bytes);
        }
        let back: Vec<_> = decode_events(&bytes).collect();
        assert_eq!(
            back,
            [
                Event::Ended(VoiceId(1)),
                Event::Stolen(VoiceId(u64::MAX)),
                Event::Rejected(VoiceId(7))
            ]
        );
    }
}
