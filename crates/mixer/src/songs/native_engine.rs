//! The engines of a native song's clip notes and keys: one [`TrackEngine`] for each track and
//! instrument, so that a lane, a fader or a wheel of one track is never heard on another.
//!
//! An instrument is one [`Part`] for a patch that keys play up and down, or one for each
//! different sound of a drum kit. How its notes are played (level, voices, mono, drums that
//! cut each other) is what the patch says of itself ([`Manner`]), as for a MIDI file. The
//! strip in here is what the **voices** read (macros, pitch, mute, the instrument's volume);
//! what comes out goes through the track's own ([`TrackStrips`](super::TrackStrips)).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::catalog::{self, NodeSpec, ParamSpec};
use cubed_dsp::live::{self, ParamEdit};
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::Touch;
use cubed_tracker::native::{Glides, Kit, KitKey, PatchInfo};
use serde_json::Value;

use super::native_bank::BLOCK;
use super::native_lane::Lane;
use crate::midi::part::{Part, PartBuild};
use crate::midi::strip::{Strip, MACROS};
use crate::midi::voice::{NoteStart, Pace, HELD};
use crate::midi::{Manner, Playing, StripValues, Vibrato};

/// Notes a key may have sounding: the one struck and the one before, dying away.
const PER_KEY: usize = 2;
/// The most voices one sound of a kit is built with, however many keys share it.
const DRUM_VOICES: usize = 16;
/// The most parameters of an engine that lanes move at once.
pub(super) const MAX_MOVED: usize = cubed_tracker::native::clip::MAX_PARAM_TARGETS;
/// Edits by hand that are remembered as where a lane started from (they may still glide).
const RECENT: usize = 4;

// ------------------------------------------------------------- what is built

/// An instrument for one track, to be built.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineNeed {
    pub track: u8,
    /// 1-130.
    pub slot: u8,
    pub patch: Arc<str>,
    /// The slot's volume, 0-2.
    pub volume: f32,
    /// The keys that are played, a bit each: a kit is built for these. (A patch without a kit
    /// plays them all, whatever is here.)
    pub pitches: u128,
    /// The strings its notes are on, where that is more than the patch has voices, so that each
    /// can have its own; 0 where it is not.
    pub strings: u8,
}

impl EngineNeed {
    /// What `strings` is for a patch whose notes are on so many of them.
    pub(super) fn strings_for(patch: &str, strings: u8) -> u8 {
        let enough = |voices: usize| voices >= strings as usize;
        if enough(1) || kit_of(patch).is_some() {
            return 0;
        }
        let info = PatchInfo::parse(patch);
        // (A patch that cannot be read is not played.)
        let voices = info.map_or(usize::MAX, |info| Manner::of_patch(&info, patch).voices());
        if enough(voices) {
            0
        } else {
            strings
        }
    }

    /// Builds it. **Takes milliseconds a sound and allocates: off the audio thread.**
    pub fn build(&self, rate: f32, seed: u64) -> Result<Box<TrackEngine>, String> {
        TrackEngine::build(self, rate, seed).map(Box::new)
    }

    /// How many synth engines it is: one, or one for each different sound of a kit.
    pub fn engines(&self) -> usize {
        match kit_of(&self.patch) {
            Some(kit) => sounds_of(&kit, self.pitches).len(),
            None => 1,
        }
    }
}

/// The kit in a patch, if it is one.
pub(super) fn kit_of(patch: &str) -> Option<Arc<Kit>> {
    // (Most patches have none, and a patch can be megabytes of samples.)
    if !patch.contains("\"kit\"") {
        return None;
    }
    PatchInfo::parse(patch).ok()?.kit
}

/// A sound of a kit, and the keys that play it.
struct KitSound<'a> {
    first: &'a KitKey,
    set: Vec<&'a (String, String, Value)>,
    keys: Vec<u8>,
    voices: usize,
}

/// The different sounds behind these keys of a kit: keys with one patch, set the same, in the
/// same place and with the same sends share an engine.
fn sounds_of(kit: &Kit, pitches: u128) -> Vec<KitSound<'_>> {
    let mut sounds: Vec<KitSound> = Vec::new();
    for key in kit.keys.iter().filter(|k| pitches >> k.pitch & 1 == 1) {
        let mut set: Vec<_> = key.set.iter().collect();
        set.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        let sends = |k: &KitKey| (k.playing.reverb, k.playing.chorus);
        let same = |s: &&mut KitSound| {
            s.first.patch == key.patch
                && s.first.pan == key.pan
                && sends(s.first) == sends(key)
                && s.set == set
        };
        if let Some(sound) = sounds.iter_mut().find(same) {
            sound.keys.push(key.pitch);
            sound.voices = (sound.voices + key.playing.polyphony).min(DRUM_VOICES);
            continue;
        }
        sounds.push(KitSound {
            first: key,
            set,
            keys: vec![key.pitch],
            voices: key.playing.polyphony.max(1),
        });
    }
    sounds
}

/// The patch of a kit's key with what the key changes in it.
fn key_patch(kit: &Kit, sound: &KitSound) -> Result<String, String> {
    let name = &sound.first.patch;
    let patch = kit
        .patch(name)
        .ok_or_else(|| format!("the kit has no patch '{name}'"))?;
    if sound.set.is_empty() {
        return Ok(patch.to_string());
    }
    let mut doc = PatchDoc::from_json(patch).map_err(|e| format!("patch '{name}': {e}"))?;
    let mut nodes = doc.nodes();
    // (An effect goes by its type as well as by a name of its own.)
    for mut effect in doc.effects() {
        effect.name = effect.type_name.clone();
        nodes.push(effect);
    }
    for (node, key, value) in sound.set.iter().copied() {
        let found = nodes
            .iter()
            .find(|n| n.id == *node)
            .or_else(|| nodes.iter().find(|n| n.name == *node));
        // What the patch does not have is not changed.
        let Some(found) = found else {
            continue;
        };
        let option = catalog::node_spec(&found.type_name)
            .and_then(|spec| Some(&spec.params[spec.param_index(key)?]))
            .and_then(|p| p.options.iter().position(|o| Some(*o) == value.as_str()));
        let value = option.map_or_else(|| value.clone(), Value::from);
        let _ = doc.set_param(&found.id, key, &value);
    }
    Ok(doc.to_json())
}

// ------------------------------------------------------- parameters on lanes

/// A parameter that a lane moves, or that is on its way back.
#[derive(Clone, Copy)]
struct Moved {
    node: u128,
    param: u16,
    spec: &'static ParamSpec,
    /// How far it may go in a block, as a share of its range; 0 for one that steps.
    speed: f32,
    /// What it is without a lane: the patch's value, with what was changed by hand since.
    base: f32,
    /// Where it is now, and where a lane wants it in this block: places in its range, or
    /// values for one that steps.
    now: f32,
    to: Option<f32>,
    /// What the engine was told last, which it is not told again.
    told: Option<f32>,
    /// A macro moves it when no lane does: the engine takes it back there, not to `base`.
    of_macro: bool,
}

impl Moved {
    fn place(&self, value: f32) -> f32 {
        if self.speed == 0.0 {
            value
        } else {
            self.spec.position(value)
        }
    }
}

/// The parameters of one engine that lanes move. Each block: [`rule`](Self::rule) for every
/// lane there is, then [`run`](Self::run), which moves them all, back to where they were if no
/// lane asked for them.
pub(super) struct MovedParams {
    list: Vec<Moved>,
    recent: [Option<(u128, u16, f32)>; RECENT],
    last: usize,
}

impl MovedParams {
    pub(super) fn new() -> MovedParams {
        MovedParams {
            list: Vec::with_capacity(MAX_MOVED),
            recent: [None; RECENT],
            last: 0,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// A lane wants a parameter at this place (see [`ParamLane`]).
    pub(super) fn rule(&mut self, engine: &mut AudioEngine, lane: &ParamLane, at: f32) {
        let same = |m: &&mut Moved| (m.node, m.param) == (lane.node, lane.param);
        if let Some(moved) = self.list.iter_mut().find(same) {
            moved.to = Some(at);
            return;
        }
        if self.list.len() >= MAX_MOVED {
            return;
        }
        let Some(value) = engine.param_value(lane.node, lane.param) else {
            return;
        };
        // An edit by hand may still be on its way.
        let by_hand = self
            .recent
            .iter()
            .flatten()
            .find(|r| (r.0, r.1) == (lane.node, lane.param));
        let spec = lane.spec();
        let mut moved = Moved {
            node: lane.node,
            param: lane.param,
            spec,
            speed: lane.speed,
            base: by_hand.map_or(value, |r| spec.sanitize(r.2)),
            now: 0.0,
            to: Some(at),
            told: None,
            of_macro: engine.hold_from_macro(lane.node, lane.param, true),
        };
        moved.now = moved.place(value);
        self.list.push(moved);
    }

    /// Moves everything by a block. `at_once`: nothing of the engine sounded before it, so
    /// there is nothing to spare.
    pub(super) fn run(&mut self, engine: &mut AudioEngine, at_once: bool) {
        let mut i = 0;
        while i < self.list.len() {
            let moved = &mut self.list[i];
            // One that a macro moves goes back to the macro.
            let asked = moved.to.is_some();
            let of_macro = engine.hold_from_macro(moved.node, moved.param, asked);
            if of_macro && !moved.of_macro {
                // The macro has it only now: the engine takes the lane's place for its own.
                let base = ParamEdit::new(moved.node, moved.param, moved.base);
                let _ = engine.edit_param_at_rest(base);
            }
            moved.of_macro = of_macro;
            if moved.of_macro && !asked {
                self.list.swap_remove(i);
                continue;
            }
            let to = moved.to.unwrap_or_else(|| moved.place(moved.base));
            if at_once || moved.speed == 0.0 {
                moved.now = to;
            } else {
                moved.now += (to - moved.now).clamp(-moved.speed, moved.speed);
            }
            let home = moved.to.is_none() && moved.now == to;
            let value = if home {
                moved.base
            } else if moved.speed == 0.0 {
                moved.now
            } else {
                moved.spec.value_at(moved.now)
            };
            if moved.told != Some(value) {
                moved.told = Some(value);
                let _ = engine.automate_param(moved.node, moved.param, value);
            }
            if home {
                self.list.swap_remove(i);
            } else {
                moved.to = None;
                i += 1;
            }
        }
    }

    /// An edit by hand: true if a lane has the parameter, and the edit is only what it goes
    /// back to.
    pub(super) fn edit(&mut self, edit: &ParamEdit) -> bool {
        if edit.is_route() {
            return false;
        }
        let known = Some((edit.node, edit.param));
        let at = self
            .recent
            .iter()
            .position(|r| r.map(|r| (r.0, r.1)) == known);
        let at = at.unwrap_or_else(|| {
            self.last = (self.last + 1) % RECENT;
            self.last
        });
        self.recent[at] = Some((edit.node, edit.param, edit.value));
        let same = |m: &&mut Moved| (m.node, m.param) == (edit.node, edit.param);
        let Some(moved) = self.list.iter_mut().find(same) else {
            return false;
        };
        moved.base = moved.spec.sanitize(edit.value);
        // (The engine keeps it for when its macro has let go of it, too.)
        !moved.of_macro
    }
}

/// Which parameter a lane moves: a node of an instrument's patch by its number, its type and
/// the parameter's place in the type's list. [`new`](Self::new) refuses what lanes do not move.
#[derive(Clone, Copy, Debug)]
pub struct ParamLane {
    pub slot: u8,
    pub node: u128,
    pub param: u16,
    spec: &'static NodeSpec,
    speed: f32,
}

impl PartialEq for ParamLane {
    fn eq(&self, o: &ParamLane) -> bool {
        (self.slot, self.node, self.param) == (o.slot, o.node, o.param)
            && self.spec.type_name == o.spec.type_name
    }
}

impl ParamLane {
    /// `None` for a type or a parameter that is not there, or that is not automatable
    /// ([`catalog::automation`]).
    pub fn new(slot: u8, node: u128, type_name: &str, param: u16) -> Option<ParamLane> {
        let spec = catalog::node_spec(type_name)?;
        let known = spec.params.get(param as usize)?;
        let speed = match catalog::automation(spec.type_name, known)? {
            catalog::Automation::Smooth => catalog::automation_speed(spec.type_name, known),
            catalog::Automation::Step => 0.0,
        };
        Some(ParamLane {
            slot,
            node,
            param,
            spec,
            speed,
        })
    }

    /// The node's type as a number for a wire: its place in [`catalog::all_specs`].
    pub fn type_number(&self) -> u16 {
        catalog::all_specs()
            .position(|spec| spec.type_name == self.spec.type_name)
            .unwrap_or(0) as u16
    }

    /// [`new`](Self::new) with the type as [`type_number`](Self::type_number) gave it.
    pub fn from_number(slot: u8, node: u128, type_number: u16, param: u16) -> Option<ParamLane> {
        let spec = catalog::all_specs().nth(type_number as usize)?;
        ParamLane::new(slot, node, spec.type_name, param)
    }

    pub(super) fn spec(&self) -> &'static ParamSpec {
        &self.spec.params[self.param as usize]
    }

    /// It holds one value until the next.
    pub fn steps(&self) -> bool {
        self.speed == 0.0
    }

    /// Where a value is on the lane: a place in the parameter's range, or the value itself for
    /// one that steps. Any number in a file is held to what the parameter can be.
    pub(super) fn place(&self, value: f32) -> f32 {
        let spec = self.spec();
        let value = spec.sanitize(value);
        if self.steps() {
            value
        } else {
            spec.position(value)
        }
    }

    /// The value a place stands for: the inverse of `place`.
    pub(super) fn value(&self, at: f32) -> f32 {
        if self.steps() {
            at
        } else {
            self.spec().value_at(at)
        }
    }
}

// ----------------------------------------------------------------- the engine

/// How the notes of an instrument are played.
enum Sounds {
    Keys(Keys),
    /// By key.
    Kit(Box<[Option<Hit>; 128]>),
}

struct Keys {
    playing: Playing,
    transpose: f32,
    mono: bool,
    legato: bool,
    glide: f32,
    glides: Glides,
    line: f32,
}

#[derive(Clone, Copy)]
struct Hit {
    part: usize,
    playing: Playing,
    note: f32,
    group: u8,
}

/// One synth engine of an instrument.
pub(super) struct Sound {
    pub(super) part: Part,
    pub(super) moved: MovedParams,
    /// What it was built of, to know it again when the instrument is built anew; `None` once
    /// it was turned by hand, and is something else.
    print: Option<u64>,
    voices: usize,
    /// It rendered the last block.
    ran: bool,
}

/// An instrument on one track. See the module docs.
pub struct TrackEngine {
    pub(super) track: u8,
    pub(super) slot: u8,
    sounds: Sounds,
    pub(super) parts: Vec<Sound>,
    /// What the voices read. It is written for the block as far as the notes need it.
    pub(super) strip: Strip,
    /// The patch's macros, with what was changed by hand; and what the song's cells made of
    /// them since (`Mxx` and its ramps).
    macro_base: [f32; MACROS],
    pub(super) macros: [Lane<16>; MACROS],
    /// The key struck last, which a mono patch glides from.
    pub(super) last_key: Option<u8>,
    /// It has just been put in: notes that are under way are to be started on it.
    pub(super) fresh: bool,
    /// Its patch plays recordings and the computer's input.
    pub(super) listens: bool,
    /// How much of the track's recordings and of the input it is given, 0 to 1, at both ends of
    /// the block: less than all while it takes over from another engine or hands on to one. (Only
    /// of a patch that listens.)
    pub(super) given: [f32; 2],
}

/// What becomes of a note on an instrument.
pub(super) struct Strike {
    pub(super) part: usize,
    pub(super) start: NoteStart,
}

impl TrackEngine {
    fn build(need: &EngineNeed, rate: f32, seed: u64) -> Result<TrackEngine, String> {
        let at = format!("track {}, instrument {:02}", need.track + 1, need.slot);
        let info = PatchInfo::parse(&need.patch).map_err(|e| format!("{at}: {e}"))?;
        let pace = Pace::new(rate);
        let seed = seed
            .wrapping_add(need.slot as u64)
            .wrapping_add((need.track as u64 + 1) << 16);
        let mut parts: Vec<Sound> = Vec::new();
        let mut listens = false;
        let sounds = match &info.kit {
            Some(kit) => {
                let mut hits: Box<[Option<Hit>; 128]> = Box::new([None; 128]);
                for sound in sounds_of(kit, need.pitches) {
                    let patch = key_patch(kit, &sound).map_err(|e| format!("{at}: {e}"))?;
                    let first = Manner::of_playing(&sound.first.playing, &patch);
                    let build = PartBuild {
                        channel: need.track,
                        patch: &patch,
                        name: &sound.first.name,
                        playing: first.playing,
                        polyphony: sound.voices,
                        strings: 0,
                        // A drum is tuned, not bent.
                        vibrato: Vibrato {
                            rate: 1.0,
                            depth: 0.0,
                            delay: 0.0,
                            wheel: 0.0,
                        },
                        wheel: &[],
                        pan: sound.first.pan,
                        patch_gain: false,
                        seed: seed.wrapping_add((sound.first.pitch as u64) << 32),
                    };
                    for &key in &sound.keys {
                        let Some(kit_key) = kit.key(key) else {
                            continue;
                        };
                        hits[key as usize] = Some(Hit {
                            part: parts.len(),
                            playing: Manner::of_playing(&kit_key.playing, "").playing,
                            note: kit_key.note,
                            group: kit_key.group,
                        });
                    }
                    parts.push(Sound::build(&build, &pace).map_err(|e| format!("{at}: {e}"))?);
                }
                Sounds::Kit(hits)
            }
            None => {
                let manner = Manner::of_patch(&info, &need.patch);
                let build = PartBuild {
                    channel: need.track,
                    patch: &need.patch,
                    name: &info.name,
                    playing: manner.playing,
                    polyphony: manner.voices(),
                    strings: need.strings as usize,
                    vibrato: manner.vibrato,
                    wheel: &manner.wheel,
                    pan: 0.0,
                    patch_gain: false,
                    seed,
                };
                parts.push(Sound::build(&build, &pace).map_err(|e| format!("{at}: {e}"))?);
                listens = parts[0].part.listens();
                Sounds::Keys(Keys {
                    playing: manner.playing,
                    transpose: manner.transpose,
                    // (Its one voice is held open for what it hears, and keys only move it.)
                    mono: manner.mono || listens,
                    legato: manner.legato || listens,
                    glide: manner.glide,
                    glides: manner.glides,
                    line: match manner.mono || listens {
                        true => 0.0,
                        false => manner.line,
                    },
                })
            }
        };
        let macro_base = match (&sounds, parts.first()) {
            (Sounds::Keys(_), Some(sound)) => sound.part.macro_values(),
            _ => info.macro_values.map(|v| v.clamp(0.0, 1.0)),
        };
        let mut strip = Strip::new(rate);
        let volume = if need.volume.is_finite() {
            need.volume.clamp(0.0, 2.0)
        } else {
            1.0
        };
        strip.set_gain(volume);
        Ok(TrackEngine {
            track: need.track,
            slot: need.slot,
            sounds,
            parts,
            strip,
            macro_base,
            macros: macro_base.map(|v| Lane::new(v, 0.0, 1.0, 1e-4)),
            last_key: None,
            fresh: true,
            listens,
            given: [1.0; 2],
        })
    }

    pub fn track(&self) -> u8 {
        self.track
    }

    pub fn slot(&self) -> u8 {
        self.slot
    }

    /// The synth engines it is made of.
    pub fn engines(&self) -> usize {
        self.parts.len()
    }

    /// Whether a key of it sounds.
    pub fn has_key(&self, pitch: u8) -> bool {
        match &self.sounds {
            Sounds::Keys(_) => pitch < 128,
            Sounds::Kit(hits) => hits.get(pitch as usize).is_some_and(Option::is_some),
        }
    }

    pub fn is_kit(&self) -> bool {
        matches!(self.sounds, Sounds::Kit(_))
    }

    pub(super) fn is_awake(&self) -> bool {
        self.parts.iter().any(|s| s.part.is_awake())
    }

    /// Whether anything was heard of it in the last block.
    pub(super) fn is_heard(&self) -> bool {
        self.parts.iter().any(|s| s.part.is_heard())
    }

    /// Whether a note that is under way may be started in its middle.
    pub(super) fn holds_notes(&self) -> bool {
        matches!(&self.sounds, Sounds::Keys(k) if !k.playing.one_shot)
    }

    /// How many notes it can hold at a time.
    pub(super) fn voices(&self) -> usize {
        self.parts.iter().map(|s| s.part.polyphony()).sum()
    }

    pub(super) fn is_mono(&self) -> bool {
        matches!(&self.sounds, Sounds::Keys(k) if k.mono)
    }

    /// Whether a note glides by itself, struck while another is held or not.
    pub(super) fn glides(&self, held: bool) -> bool {
        matches!(&self.sounds, Sounds::Keys(k) if k.glides.now(k.mono, held))
    }

    /// How far the breath gives way between two notes of a line, in dB, if somebody blows it.
    pub(super) fn line(&self) -> Option<f32> {
        match &self.sounds {
            Sounds::Keys(k) if k.line > 0.0 => Some(k.line),
            _ => None,
        }
    }

    pub(super) fn is_legato(&self) -> bool {
        matches!(&self.sounds, Sounds::Keys(k) if k.legato)
    }

    /// The note a key makes, struck this hard (1-127), of which the patch is told as much as
    /// `touch` says (0-1).
    pub(super) fn strike(&self, pitch: u8, velocity: u8, touch: f32) -> Option<Strike> {
        let velocity = velocity.clamp(1, 127);
        let start = |playing: &Playing, note: f32, per_key: usize| NoteStart {
            key: pitch,
            note,
            velocity: velocity as f32 / 127.0 * touch,
            level: playing.level(velocity),
            glide: 0.0,
            glide_frames: 1.0,
            one_shot: playing.one_shot,
            group: 0,
            per_key,
            gate: HELD,
            preview: false,
            live: false,
            string: 0,
            touch: Touch::NONE,
            away: 0.0,
        };
        match &self.sounds {
            Sounds::Keys(k) => Some(Strike {
                part: 0,
                start: start(&k.playing, pitch as f32 + k.transpose, PER_KEY),
            }),
            Sounds::Kit(hits) => {
                let hit = (*hits.get(pitch as usize)?)?;
                let mut start = start(&hit.playing, hit.note, hit.playing.polyphony.max(1));
                start.group = hit.group;
                Some(Strike {
                    part: hit.part,
                    start,
                })
            }
        }
    }

    /// Makes a note of a mono patch slide from a key, in the patch's own time.
    pub(super) fn glide_from(&self, from: u8, start: &mut NoteStart, pace: &Pace) {
        let Sounds::Keys(k) = &self.sounds else {
            return;
        };
        if k.glide > 0.0 {
            start.glide = from as f32 + k.transpose - start.note;
            start.glide_frames = pace.frames(k.glide.max(0.002)).max(2.0);
        }
    }

    /// Writes what the voices read up to a frame of the block, then says where it goes from
    /// there: the strip's volume (which is only how loud a voice is thought to be), the macros
    /// and the pitch.
    pub(super) fn set(&mut self, frame: usize, values: &StripValues) {
        self.strip.fill(frame);
        self.strip.set(values);
    }

    /// The macros where neither a lane nor a hand has them, over the 32 frames from `frame`.
    pub(super) fn base_macros(&self, frame: u64) -> [f32; MACROS] {
        std::array::from_fn(|m| self.macros[m].value_at(frame))
    }

    /// The macros back to the patch's: the song starts, or is somewhere else.
    pub(super) fn reset_macros(&mut self, head: u64) {
        for (lane, base) in self.macros.iter_mut().zip(self.macro_base) {
            lane.cancel_from(head);
            lane.set(head, base);
        }
    }

    /// An edit by hand, as the slot's shared engine takes it.
    pub(super) fn edit(&mut self, head: u64, edit: ParamEdit) {
        if edit.node == live::PATCH {
            if !edit.value.is_finite() {
                return;
            }
            match edit.param {
                live::PATCH_GAIN => self.strip.set_gain(edit.value.clamp(0.0, 2.0)),
                p if (live::PATCH_MACRO0..live::PATCH_MACRO0 + MACROS as u16).contains(&p) => {
                    let m = (p - live::PATCH_MACRO0) as usize;
                    self.macro_base[m] = edit.value.clamp(0.0, 1.0);
                    self.macros[m].set(head, self.macro_base[m]);
                    self.parts.iter_mut().for_each(|sound| sound.print = None);
                }
                _ => {}
            }
            return;
        }
        // The sounds of a kit are patches of their own: the one around them, which is what the
        // document changes, is played by nobody, though its nodes may have the names of theirs.
        if matches!(self.sounds, Sounds::Kit(_)) {
            return;
        }
        for sound in &mut self.parts {
            // (A sound without the node has nothing to change. One at rest has nothing to glide
            // or to duck, and would do it under its next note.)
            let awake = sound.part.is_awake();
            let engine = sound.part.engine();
            let taken = sound.moved.edit(&edit)
                || match awake {
                    true => engine.edit_param(edit).is_ok(),
                    false => engine.edit_param_at_rest(edit).is_ok(),
                };
            if taken {
                sound.print = None;
            }
        }
    }

    /// Takes over the sounds of the engine it stands in for that are the same, with the notes
    /// they are playing. What is different stays in `old`. True if every sound that was
    /// playing has come over.
    pub(super) fn adopt(&mut self, old: &mut TrackEngine) -> bool {
        let (mut all, mut any) = (true, false);
        for was in old.parts.iter_mut().filter(|s| s.part.is_awake()) {
            let same = |s: &&mut Sound| {
                was.print.is_some() && s.print == was.print && s.voices <= was.voices
            };
            match self.parts.iter_mut().find(same) {
                Some(now) => {
                    std::mem::swap(now, was);
                    any = true;
                }
                None => all = false,
            }
        }
        if any {
            self.last_key = old.last_key;
            self.given = old.given;
            self.strip.go_on_from(&old.strip);
            std::mem::swap(&mut self.macros, &mut old.macros);
        }
        all
    }

    /// Moves the parameters the lanes hold, for the sounds that play.
    pub(super) fn run_params(&mut self) {
        for sound in &mut self.parts {
            if sound.part.is_awake() && !sound.moved.is_empty() {
                let ran = sound.ran;
                sound.moved.run(sound.part.engine(), !ran);
            }
        }
    }

    /// A lane has one of its parameters at this place.
    pub(super) fn rule(&mut self, lane: &ParamLane, at: f32) {
        for sound in self.parts.iter_mut().filter(|s| s.part.is_awake()) {
            sound.moved.rule(sound.part.engine(), lane, at);
        }
    }

    /// Everything of the block that starts at `head` is rendered.
    pub(super) fn next_block(&mut self, head: u64) {
        for lane in &mut self.macros {
            lane.skip(head, BLOCK);
        }
        let idle = !self.is_awake();
        self.strip.next_block(idle);
        for sound in &mut self.parts {
            sound.ran = sound.part.is_awake();
        }
    }
}

impl Sound {
    fn build(build: &PartBuild, pace: &Pace) -> Result<Sound, String> {
        let mut hasher = DefaultHasher::new();
        build.patch.hash(&mut hasher);
        build.pan.to_bits().hash(&mut hasher);
        let sends = (build.playing.reverb, build.playing.chorus);
        (sends.0.to_bits(), sends.1.to_bits()).hash(&mut hasher);
        let vibrato = [
            build.vibrato.rate,
            build.vibrato.depth,
            build.vibrato.delay,
            build.vibrato.wheel,
        ];
        vibrato.map(f32::to_bits).hash(&mut hasher);
        build.wheel.len().hash(&mut hasher);
        Ok(Sound {
            part: Part::build(build, pace)?,
            moved: MovedParams::new(),
            print: Some(hasher.finish()),
            voices: build.polyphony.max(build.strings),
            ran: false,
        })
    }
}

const _: () = assert!(BLOCK == crate::midi::BLOCK);
