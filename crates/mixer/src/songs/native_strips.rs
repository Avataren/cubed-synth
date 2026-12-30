//! The strips of a native song's tracks: volume, pan and two sends for what a track plays,
//! and which way the sound of a track's **cells** goes to reach its strip.
//!
//! Cells play on their slot's engine, which all tracks that name the slot share, so a
//! track's sound is not there by itself behind the engine. [`CellPaths::plan`] says for each
//! track and slot what the least is that will do:
//!
//! | the track's strip | nobody else plays the slot | other tracks do |
//! |---|---|---|
//! | untouched, no lanes | as ever ([`CellPath::Plain`]) | as ever |
//! | volume only | the slot's engine through the strip ([`CellPath::Strip`]) | the volume goes into the track's voices ([`CellPath::Voices`]), or an engine of its own if an effect of the patch hears how loud it is played |
//! | pan, sends, pitch, macros, parameters, effects, or another track listens to it | the slot's engine through the strip | an engine of the track's own ([`CellPath::Own`]), through the strip |
//!
//! Only the last builds anything. A strip that is at rest changes no sample, so a song's
//! tracks may be sent through theirs before anybody touches them.
//!
//! ```text
//! engine (cells: slot volume in the voices) -> strip -+-> song sum -> song volume (Gxx)
//!                                                     +-> reverb, chorus -> song sum
//! ```

use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::Beat;
use cubed_tracker::native::{NativeProgram, NativeSong, Returns, Target, MAX_TRACKS};

use super::native_bank::{BLOCK, SLOTS};
use super::native_chain::{chain_plans, Place};
use super::native_moves::TrackMoves;
use crate::midi::sends::Send;
use crate::midi::strip::{level_keep, Lane, Strip, MACROS};
use crate::midi::{MidiBank, SendSpec, StripValues};

/// "No track" in the per-slot table.
const NONE: u8 = 0xFF;

/// What a track asks of its strip, anywhere in the song: what is not at rest, or has a lane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StripUse {
    pub volume: bool,
    /// The pan, a send, the pitch, a macro, a parameter or effects: what the voices of an engine
    /// that others play as well cannot have for themselves. Also for a track that an effect of
    /// another one listens to: it is to hear that track alone.
    pub rest: bool,
}

impl StripUse {
    /// What each track of a song asks for by its strip and its lanes.
    pub fn of_song(song: &NativeSong) -> [StripUse; MAX_TRACKS] {
        let mut uses = [StripUse::default(); MAX_TRACKS];
        if let Some(studio) = &song.studio {
            for (used, strip) in uses.iter_mut().zip(&studio.tracks) {
                let values = strip
                    .as_ref()
                    .map_or_else(Default::default, StripValues::from);
                used.add(&values);
            }
        }
        for pattern in &song.patterns {
            for (used, track) in uses.iter_mut().zip(&pattern.tracks) {
                let lanes = track.lanes.iter().flat_map(|lanes| &lanes.list);
                for lane in lanes.filter(|lane| !lane.points.is_empty()) {
                    match lane.target {
                        Target::Volume => used.volume = true,
                        _ => used.rest = true,
                    }
                }
            }
        }
        for (place, plan) in chain_plans(song) {
            let track = match place {
                Place::Track(track) => 1 << track,
                Place::Song => 0,
            };
            for t in tracks_of(track | plan.keys()) {
                uses[t as usize].rest = true;
            }
        }
        uses
    }

    /// Adds what a strip set to `values` asks for.
    pub fn add(&mut self, values: &StripValues) {
        let rest = StripValues::default();
        self.volume |= values.volume != rest.volume;
        self.rest |= StripValues {
            volume: rest.volume,
            ..*values
        } != rest;
    }

    fn is_untouched(&self) -> bool {
        !self.volume && !self.rest
    }
}

/// The tracks of a mask with a bit each.
fn tracks_of(mask: u32) -> impl Iterator<Item = u8> + Clone {
    (0..MAX_TRACKS as u8).filter(move |t| mask >> t & 1 == 1)
}

/// How what a track's cells play on a slot reaches the mix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellPath {
    /// The slot's engine, straight to the song's sum.
    Plain,
    /// The slot's engine, which plays for this track alone, through the track's strip.
    Strip,
    /// The slot's engine, with the track's volume in the level of its voices: before the
    /// patch's effects, and so before an echo of what was played louder.
    Voices,
    /// An engine for this track and slot alone, through the track's strip.
    Own,
}

/// The paths of all tracks of cells. Making one allocates; the bank takes over what it says
/// without ([`VoiceBank::set_paths`](super::VoiceBank::set_paths)).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellPaths {
    /// By slot: the track whose strip the slot's engine goes through.
    strip: [u8; SLOTS + 1],
    /// By slot: the tracks whose volume goes into their voices.
    voices: [u32; SLOTS + 1],
    /// Tracks and slots with an engine of their own, in order.
    own: Vec<(u8, u8)>,
}

impl Default for CellPaths {
    /// Everything plain.
    fn default() -> CellPaths {
        CellPaths {
            strip: [NONE; SLOTS + 1],
            voices: [0; SLOTS + 1],
            own: Vec::new(),
        }
    }
}

impl CellPaths {
    /// The least that gives every track the strip it asks for. `follows_level` says of a slot
    /// whether an effect of its patch works differently on a louder sound
    /// ([`follows_level`](CellPaths::follows_level)); it is asked only where it matters.
    pub fn plan(
        program: &NativeProgram,
        uses: &[StripUse; MAX_TRACKS],
        mut follows_level: impl FnMut(u8) -> bool,
    ) -> CellPaths {
        let mut paths = CellPaths::default();
        let tracks = tracks_of;
        let asks = |t: u8| uses[t as usize];
        for (slot, users) in slot_users(program).into_iter().enumerate() {
            if tracks(users).all(|t| asks(t).is_untouched()) {
                continue;
            }
            let into_voices = tracks(users)
                .filter(|&t| asks(t).volume && !asks(t).rest)
                .fold(0u32, |mask, t| mask | 1 << t);
            let plain = tracks(users)
                .filter(|&t| asks(t).is_untouched())
                .fold(0u32, |mask, t| mask | 1 << t);
            // Who stays on the slot's engine.
            let mut stay = plain | into_voices;
            if stay.count_ones() > 1 && into_voices != 0 && follows_level(slot as u8) {
                stay = plain;
            }
            if stay == 0 {
                stay = 1 << users.trailing_zeros();
            }
            if stay.count_ones() == 1 {
                let track = stay.trailing_zeros() as u8;
                if !asks(track).is_untouched() {
                    paths.strip[slot] = track;
                }
            } else {
                paths.voices[slot] = stay & into_voices;
            }
            paths
                .own
                .extend(tracks(users & !stay).map(|t| (t, slot as u8)));
        }
        paths
    }

    /// The path of a track on a slot.
    pub fn path(&self, track: u8, slot: u8) -> CellPath {
        let at = slot as usize;
        if self.own.contains(&(track, slot)) {
            CellPath::Own
        } else if at <= SLOTS && self.strip[at] == track {
            CellPath::Strip
        } else if at <= SLOTS && self.voices[at] >> (track & 31) & 1 == 1 {
            CellPath::Voices
        } else {
            CellPath::Plain
        }
    }

    /// The tracks and slots that need an engine of their own.
    pub fn own(&self) -> &[(u8, u8)] {
        &self.own
    }

    /// Whether every track plays as a song without strips does.
    pub fn is_plain(&self) -> bool {
        *self == CellPaths::default()
    }

    /// The tracks are at other places, with the engines they have to themselves. **Allocates.**
    pub(super) fn move_tracks(&mut self, moves: &TrackMoves) {
        for (strip, voices) in self.strip.iter_mut().zip(&mut self.voices) {
            *strip = moves.to(*strip);
            *voices = moves.mask(*voices);
        }
        self.own.retain(|(track, _)| !moves.is_gone(*track));
        for (track, _) in &mut self.own {
            *track = moves.to(*track);
        }
        self.own.sort_unstable();
    }

    /// The slot's engine plays for nobody; those that tracks have to themselves stay.
    pub(super) fn leave(&mut self, slot: u8) {
        (self.strip[slot as usize], self.voices[slot as usize]) = (NONE, 0);
    }

    /// Every track that plays the slot has an engine to itself, and the slot's plays for nobody.
    pub(super) fn part(&mut self, slot: u8, users: u32) {
        self.leave(slot);
        self.own.retain(|(_, own)| *own != slot);
        self.own.extend(tracks_of(users).map(|track| (track, slot)));
        self.own.sort_unstable();
    }

    /// A slot's engine that plays through the effects of a track (`chained`, a bit each) stays
    /// with that track, whoever plays the slot now: what rings in it would be heard through the
    /// effects of another track, or without any. The others get engines to themselves.
    pub(super) fn stay_with(&mut self, before: &CellPaths, chained: u32, users: &[u32]) {
        for slot in 1..=SLOTS as u8 {
            let Some(track) = before.strip_of(slot).filter(|t| chained >> t & 1 == 1) else {
                continue;
            };
            if self.strip_of(slot) != Some(track) {
                self.part(slot, users[slot as usize] & !(1 << track));
                self.strip[slot as usize] = track;
            }
        }
    }

    /// The track whose strip a slot's engine goes through.
    pub(super) fn strip_of(&self, slot: u8) -> Option<u8> {
        let track = *self.strip.get(slot as usize)?;
        (track != NONE).then_some(track)
    }

    /// The tracks that have their volume in the voices of a slot's engine.
    pub(super) fn voices_of(&self, slot: u8) -> u32 {
        self.voices.get(slot as usize).copied().unwrap_or(0)
    }

    /// Whether an effect of a patch works differently on a louder sound: one that is
    /// switched on and bends or measures the level. A volume before it is another sound.
    pub fn follows_level(patch: &str) -> bool {
        let Ok(doc) = PatchDoc::from_json(patch) else {
            return true;
        };
        let effects = doc.effects();
        effects.iter().any(|effect| {
            let bends = match effect.type_name.as_str() {
                "chorus" | "delay" | "freeverb" | "convolver" | "stereo_width" | "equalizer"
                | "space" | "motion" => false,
                // The dynamics, what distorts, the drive of a rotary speaker and of a tape;
                // and one that is new here is taken for one of them.
                _ => true,
            };
            bends && number(&doc, &effect.id, "active") != 0.0
        })
    }
}

/// A parameter as a number; a switch that is on is 1.
fn number(doc: &PatchDoc, node: &str, key: &str) -> f64 {
    match doc.get_param(node, key) {
        Ok(serde_json::Value::Bool(on)) => on as u8 as f64,
        Ok(value) => value.as_f64().unwrap_or(1.0),
        Err(_) => 1.0,
    }
}

/// By slot (0 to 130), the tracks whose cells name it, a bit each.
pub(super) fn slot_users(program: &NativeProgram) -> [u32; SLOTS + 1] {
    let mut users = [0u32; SLOTS + 1];
    for pattern in 0..program.pattern_count() {
        let rows = program.pattern_rows(pattern).unwrap_or(0);
        let tracks = program.pattern_tracks(pattern).unwrap_or(0);
        for row in 0..rows {
            for track in 0..tracks.min(MAX_TRACKS) {
                let step = program.step(pattern, row, track);
                if let Some(slot) = step.and_then(|step| step.instrument) {
                    if (1..=SLOTS as u8).contains(&slot) {
                        users[slot as usize] |= 1 << track;
                    }
                }
            }
        }
    }
    users
}

/// The strips of a song's tracks and the two effects they send to.
///
/// For each block: [`fill`](Self::fill) and [`set`](Self::set) where a value moves (or
/// neither), the engines through the strips, [`run_sends`](Self::run_sends), and
/// [`next_block`](Self::next_block). Nothing after [`new`](Self::new) allocates.
pub struct TrackStrips {
    strips: Vec<Strip>,
    /// How much of each macro of a track's cells is its strip's rather than the cells' own: 1
    /// while a lane or a hand has it, 0 else, and on its way between them.
    ruled: Vec<[Lane; MACROS]>,
    keep: f32,
    sends: Option<Box<SongSends>>,
    returns: Returns,
}

/// The reverb and the chorus the tracks of a song share. Building them allocates a few hundred
/// kilobytes, so a song has them once a track sends to one.
pub struct SongSends {
    reverb: Send,
    chorus: Send,
    /// What they are set to.
    now: Returns,
}

impl SongSends {
    pub fn new(reverb: &SendSpec, chorus: &SendSpec, rate: f32) -> Result<SongSends, String> {
        Ok(SongSends {
            reverb: Send::new(reverb, rate)?,
            chorus: Send::new(chorus, rate)?,
            now: Returns::default(),
        })
    }

    /// Sets what a song says of them. What is as it was is left alone: a song that says nothing
    /// has the effects of the bank as they are. Allocates nothing.
    pub fn set(&mut self, to: &Returns) {
        let was = std::mem::replace(&mut self.now, *to);
        if to.reverb != was.reverb {
            self.reverb.set_level(to.reverb);
        }
        if to.chorus != was.chorus {
            self.chorus.set_level(to.chorus);
        }
        for (key, new, old) in [
            ("style", to.style as f32, was.style as f32),
            ("decay", to.decay, was.decay),
            ("predelay", to.predelay, was.predelay),
            ("high_cut", to.tone, was.tone),
        ] {
            if new != old {
                self.reverb.set_param(key, new);
            }
        }
    }

    /// The two that MIDI files are played with.
    pub fn of_the_bank(rate: f32) -> Result<SongSends, String> {
        let settings = MidiBank::general_midi().settings();
        SongSends::new(&settings.reverb, &settings.chorus, rate)
    }
}

impl TrackStrips {
    /// Strips at rest for as many tracks as a song can have. `sends` is the reverb and the
    /// chorus, for a song that uses them: building them allocates a few hundred kilobytes.
    pub fn new(rate: f32, sends: Option<(&SendSpec, &SendSpec)>) -> Result<TrackStrips, String> {
        let mut strip = Strip::new(rate);
        strip.set(&StripValues::default());
        let sends = match sends {
            Some((reverb, chorus)) => Some(Box::new(SongSends::new(reverb, chorus, rate)?)),
            None => None,
        };
        let ruled = std::array::from_fn(|_| Lane::new(0.0));
        Ok(TrackStrips {
            strips: vec![strip; MAX_TRACKS],
            ruled: vec![ruled; MAX_TRACKS],
            keep: level_keep(rate),
            sends,
            returns: Returns::default(),
        })
    }

    /// Puts in the effects the tracks send to and gives back those that were there.
    pub fn set_sends(&mut self, sends: Option<Box<SongSends>>) -> Option<Box<SongSends>> {
        let old = std::mem::replace(&mut self.sends, sends);
        self.set_returns(&self.returns.clone());
        old
    }

    /// How the effects are set, those that are there and those that come. (What comes over a
    /// wire may be no number, or far off.)
    pub fn set_returns(&mut self, returns: &Returns) {
        self.returns = returns.within_limits();
        if let Some(sends) = &mut self.sends {
            sends.set(&self.returns);
        }
    }

    /// The tracks are at other places. (Or a track would come from the level of another.)
    pub fn move_tracks(&mut self, moves: &TrackMoves) {
        moves.sort(&mut self.strips);
        moves.sort(&mut self.ruled);
    }

    /// Where a track's strip goes from the frame it is written to: in 4 ms, or at once while
    /// the track is silent.
    pub fn set(&mut self, track: usize, values: &StripValues) {
        if let Some(strip) = self.strips.get_mut(track) {
            strip.set(values);
        }
    }

    /// The same, with the macros of the track's cells: a number is where a lane or a hand has
    /// one, not a number leaves it to the cells.
    pub(super) fn steer(&mut self, track: usize, values: &StripValues, macros: [f32; MACROS]) {
        let (Some(strip), Some(ruled)) = (self.strips.get_mut(track), self.ruled.get_mut(track))
        else {
            return;
        };
        strip.set(values);
        for (m, value) in macros.into_iter().enumerate() {
            if value.is_nan() {
                ruled[m].set(0.0, strip.idle);
                continue;
            }
            strip.macros[m].set(value, strip.idle || ruled[m].rests_at(0.0));
            ruled[m].set(1.0, strip.idle);
        }
    }

    /// Something of a silent track starts to sound: from here on its strip glides.
    pub(super) fn wake(&mut self, track: usize) {
        if let Some(strip) = self.strips.get_mut(track) {
            strip.idle = false;
        }
    }

    /// Writes a track's strip up to a frame of the block.
    pub fn fill(&mut self, track: usize, frame: usize) {
        let to = frame.min(BLOCK);
        if let (Some(strip), Some(ruled)) = (self.strips.get_mut(track), self.ruled.get_mut(track))
        {
            let from = strip.filled;
            if from < to {
                strip.fill(to);
                for lane in ruled {
                    lane.fill(from, to, self.keep);
                }
            }
        }
    }

    /// Writes the strips of these tracks, a bit each, to the end of the block. The others
    /// need not be: nothing goes through them.
    pub(crate) fn fill_tracks(&mut self, tracks: u32) {
        for t in 0..self.strips.len() {
            if tracks >> t & 1 == 1 {
                self.fill(t, BLOCK);
            }
        }
    }

    /// What lanes and hands make of a macro of a track's cells over the block, written: where
    /// it is, and how much of it counts. `None`: nothing.
    pub(super) fn cell_macro(&self, track: usize, m: usize) -> Option<(&Lane, &Lane)> {
        let ruled = &self.ruled[track][m];
        let none = ruled.rests_at(0.0) && ruled.at[0] == 0.0;
        (!none).then(|| (&self.strips[track].macros[m], ruled))
    }

    /// The volume of a track over the block, written.
    pub(super) fn volume(&self, track: usize) -> Option<&Lane> {
        self.strips.get(track).map(Strip::volume)
    }

    pub(super) fn strip(&self, track: usize) -> &Strip {
        &self.strips[track]
    }

    /// Puts an engine's block through a track's strip and sends its share to the effects.
    /// `reverb` and `chorus` are how much of the sends the patch takes.
    pub(crate) fn place(
        &mut self,
        track: usize,
        (reverb, chorus): (f32, f32),
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
    ) {
        let strip = &self.strips[track];
        strip.place(left, right);
        let Some(sends) = &mut self.sends else {
            return;
        };
        for (send, lane, scale) in [
            (&mut sends.reverb, &strip.reverb, reverb),
            (&mut sends.chorus, &strip.chorus, chorus),
        ] {
            if scale == 0.0 || (lane.is_flat(0, BLOCK) && lane.at[0] == 0.0) {
                continue;
            }
            for i in 0..BLOCK {
                let amount = lane.at[i] * scale;
                send.left[i] += left[i] * amount;
                send.right[i] += right[i] * amount;
            }
        }
    }

    /// As [`place`](Self::place), with how much of the reverb and of the chorus is taken at the
    /// start of the block and at its end.
    pub(super) fn place_between(
        &mut self,
        track: usize,
        [reverb, chorus]: [(f32, f32); 2],
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
    ) {
        if reverb.0 == reverb.1 && chorus.0 == chorus.1 {
            return self.place(track, (reverb.0, chorus.0), left, right);
        }
        let strip = &self.strips[track];
        strip.place(left, right);
        let Some(sends) = &mut self.sends else {
            return;
        };
        for (send, lane, (from, to)) in [
            (&mut sends.reverb, &strip.reverb, reverb),
            (&mut sends.chorus, &strip.chorus, chorus),
        ] {
            for i in 0..BLOCK {
                let scale = from + (to - from) * (i + 1) as f32 / BLOCK as f32;
                let amount = lane.at[i] * scale;
                send.left[i] += left[i] * amount;
                send.right[i] += right[i] * amount;
            }
        }
    }

    /// Adds what comes back from the reverb and the chorus.
    ///
    /// `beat` is where the song's is in the block, for an echo that follows it.
    pub fn run_sends(&mut self, beat: &Beat, left: &mut [f32; BLOCK], right: &mut [f32; BLOCK]) {
        if let Some(sends) = &mut self.sends {
            sends.reverb.beat(beat);
            sends.chorus.beat(beat);
            sends.reverb.run(left, right);
            sends.chorus.run(left, right);
        }
    }

    pub fn has_sends(&self) -> bool {
        self.sends.is_some()
    }

    /// The block is over. `sounding` has a bit for each track of which something still
    /// sounds; the strip of any other jumps to its values instead of gliding.
    pub fn next_block(&mut self, sounding: u32) {
        for (t, strip) in self.strips.iter_mut().enumerate() {
            let idle = sounding >> t & 1 == 0;
            strip.next_block(idle);
            if idle {
                self.ruled[t].iter_mut().for_each(Lane::arrive);
            }
        }
    }
}
