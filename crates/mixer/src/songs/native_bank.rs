//! The synth voice bank of a native (`.cmod`) song: one [`AudioEngine`] per
//! instrument slot the song plays, its voices handed out to the tracks as the
//! another_synth DAW's song bank hands them out, and the sequencer's
//! time-stamped commands turned into per-sample automation of each voice.
//!
//! The sequencer ([`NativePlayer`](cubed_tracker::native::NativePlayer)) is
//! pure: it says, in song seconds, what each track's voice is told to do
//! ([`NativeCommand`]). The bank is what the DAW's `TrackerSongBank`,
//! `PooledInstrument` and `TrackVoiceRegistry` are: which voice a note takes
//! (round robin, then the oldest), when the voice it replaces drops its gate (5 ms
//! before), the retrigger pulse of a stolen voice, per-voice gain, macros on
//! every voice of an instrument, pan as macro 0 of one voice. It is checked
//! against the DAW itself: `tests/native_bank.rs` compares the automation it
//! schedules with what the DAW's real bank writes to its `AudioParam`s for 86
//! songs.
//!
//! # How it runs
//!
//! The host asks for blocks of 128 frames. Before each, it lets the sequencer
//! run ahead to `head + 128 + LEAD` ([`VoiceBank::lead_frames`]) and the bank
//! takes the commands ([`VoiceBank::command`], or a [`BankSink`] as the
//! sequencer's observer): they land in per-voice [`Lane`]s (gate, pitch, gain,
//! four macros) as events at their frames. [`VoiceBank::render_block`] then
//! writes each awake engine's lanes into its `AutomationFrame`, runs the engine
//! and mixes it. Nothing on the render or command path allocates, locks or
//! blocks; everything is built by [`VoiceBank::build`].
//!
//! # Where it differs from the DAW (on purpose)
//!
//! * Events are placed to the sample, not to the browser's 128-frame quanta
//!   (the gain lane is per sample too, the DAW's is read once per quantum).
//! * Gain ramps start where the command is, never at the previous event of
//!   any age (the DAW's multi-second glide after a long hold is an artefact of
//!   the `AudioParam`; a ramp to a different level asked for with no event
//!   before it within 100 ms is a step).
//! * Mute and solo are a 64-sample fade of the voice, not a dropped note: a
//!   muted track keeps its voices, so unmuting in the middle of a note is right.
//! * A key-off for which the track has no voice at all is ignored (the DAW then
//!   releases voice number = track number, and for two in a row cancels
//!   everything scheduled on the instrument: stray-key-off quirks).
//! * The sequencer's first row after a Play or a Seek starts on the frame the
//!   transport cut the voices at, where the DAW's comes a look-ahead later, so a
//!   voice that was gated pulses its gate for that first note.
//! * The look-ahead is about 20 ms, not the DAW's 500 ms.
//!
//! # Strips and settings of a patch
//!
//! Two things a song of the DAW does not have, and which change nothing where they are not
//! used:
//!
//! * A track may have a **strip** (volume, pan, sends): [`VoiceBank::set_paths`] says how its
//!   cells get there, [`native_strips`](super::native_strips) why, and
//!   [`VoiceBank::render_tracks`] takes the strips.
//! * A patch may carry a **`playing`** ([`NoteLaw`]). Its cells then have the level, the
//!   transposition and the velocity a key of that strength gives them. What a note is struck
//!   with and what is done to it since are two things for such a slot: the volume column is a
//!   velocity ([`VoiceBank::velocity`]), whatever the patch makes of one, and `Cxx`, a slide or a
//!   cut is a level on top of it. (The sequencer tells them apart where it is told to:
//!   `NativePlayer::set_apart`.) The slot's volume and the gain come after the hold at full
//!   scale, which without `playing` is around both.
//! * An engine can be put into a playing bank and one taken out ([`VoiceBank::attach`]), and a
//!   lane or a wheel of a track moves the pitch, the macros and the parameters of the engines
//!   that play for that track alone.
//!
//! What is kept, quirks included: a voice that is stolen leaves its track
//! "owning" it (see [`VoiceBank::command`]).

use std::sync::Arc;

use cubed_dsp::audio_engine::native::{AudioEngine, EditError};
use cubed_dsp::live::{self, ParamEdit};
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::{AutomationFrame, Beat};
use cubed_tracker::native::{
    InterpKind, MacroGlide, NativeCommand, NativeCtx, NativeObserver, NativeOptions, NativeProgram,
    NativeSong, PatchInfo, PitchEnd, RowInfo, VolumeEnd, MAX_TRACKS,
};

use super::native_chain::Chains;
use super::native_engine::{MovedParams, ParamLane};
use super::native_lane::{Ev, Lane};
use super::native_moves::TrackMoves;
use super::native_strips::{CellPaths, TrackStrips};
use crate::midi::strip::Strip;
use crate::midi::voice::exp2;
use crate::synth::NoteLaw;

/// The engine renders blocks of this many frames.
pub const BLOCK: usize = 128;
/// Macros per voice.
const MACROS: usize = 4;
/// Voices a song instrument has at most (the DAW's pooled engine).
pub const MAX_VOICES: usize = 8;
/// The highest instrument slot.
pub(super) const SLOTS: usize = 130;
/// "No voice" in the per-track tables.
const NONE: u8 = 0xFF;

/// A muted voice fades out, an unmuted one in, this much of full scale per sample.
const MUTE_FADE_STEP: f32 = 1.0 / 64.0;
/// The slot volume glides to a new value this much per sample (0 to 2 in 10 ms).
const VOLUME_STEP: f32 = 1.0 / 256.0;
/// An engine whose output stays under this is silent.
const SILENCE: f32 = 1e-5;
/// A preview voice (or a track) whose peak is over this is audible.
const AUDIBLE: f32 = 1e-4;
/// Blocks past the estimated tail an engine stays awake.
const TAIL_MARGIN_BLOCKS: u32 = 4;
/// How fast the pitch of a voice follows a lane or a wheel: the time constant.
const BEND_SECONDS: f32 = 0.002;
/// How long an engine that another one stands in for takes to fade.
const LEAVE_SECONDS: f32 = 0.005;
/// Engines that can be put in after the build, besides the ones for every slot.
const LATE_ENGINES: usize = 192;

/// The 5 ms the DAW drops a gate before the next note, and the pulse it gives a
/// stolen voice: `max(128, ceil(0.005 * rate))` frames (240 at 48 kHz).
pub fn gate_lead_frames(rate: f32) -> u64 {
    ((0.005 * rate as f64).ceil() as u64).max(BLOCK as u64)
}

/// How far ahead of the block being rendered the sequencer runs:
/// `max(gate lead + 256, ceil(0.020 * rate))` frames (960 at 48 kHz). It must
/// cover the gate lead and two blocks so a gate-low is never in the past when
/// it is written, and it is kept short so a lane only ever waits for a
/// handful of events.
pub fn lead_frames(rate: f32) -> u64 {
    (gate_lead_frames(rate) + 256).max((0.020 * rate as f64).ceil() as u64)
}

/// A volume ramp is only taken from the previous gain event when that is no
/// older than this (100 ms): longer ago, the ramp is a step.
pub fn ramp_anchor_frames(rate: f32) -> u64 {
    (0.100 * rate as f64).ceil() as u64
}

// ============================================================================
// Building
// ============================================================================

/// One instrument slot to build an engine for.
#[derive(Clone, Debug)]
pub struct BankSlot {
    /// 1..=130, the number a cell's instrument column names.
    pub slot: u8,
    /// The patch (the DAW's patch JSON).
    pub patch: Arc<str>,
    /// The slot's mixer volume, 0..=2.
    pub volume: f32,
}

/// How a native song is built and played.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeBuild {
    /// Play pitches as the pre-fix DAW did (MIDI 59 and up at 245 Hz, slides
    /// and vibrato in period units): the oracle of the DAW's own event streams
    /// and nothing a song should ask for. `false` is equal temperament.
    pub daw_pitch: bool,
    /// Engines are built with a random generator seeded `seed + slot`, so the
    /// same song at the same rate renders the same bits.
    pub seed: u64,
    /// The most voices an instrument gets (the patch's own count, 1 to 8, is
    /// held to it); the bank adds one more, for previews.
    pub voice_limit: usize,
    /// Build an engine for every slot with a patch, whether or not a cell
    /// names it (see [`slots_to_build`]). Off: only the slots the song uses
    /// and `extra_slots`.
    pub build_unused_slots: bool,
    /// Slots to build besides the ones the song uses: the ones a session has
    /// previewed.
    pub extra_slots: Vec<u8>,
    /// The tracks and slots that keys play, so that there is an engine for them
    /// ([`TrackEngine`](super::TrackEngine)) whether a clip needs it or not.
    pub armed: Vec<(u8, u8)>,
    /// The most synth engines the song may have: what does not fit is left out and says so
    /// ([`SongNeeds::left_out`](super::SongNeeds)). The engines that cells play on a slot are
    /// never left out.
    pub engine_limit: usize,
    /// The most notes of clips and keys that sound at once.
    pub note_limit: usize,
}

impl Default for NativeBuild {
    fn default() -> Self {
        NativeBuild {
            daw_pitch: false,
            seed: 0x5EED_0000,
            voice_limit: MAX_VOICES,
            build_unused_slots: false,
            extra_slots: Vec::new(),
            armed: Vec::new(),
            engine_limit: if cfg!(target_arch = "wasm32") {
                96
            } else {
                192
            },
            note_limit: if cfg!(target_arch = "wasm32") { 48 } else { 64 },
        }
    }
}

impl NativeBuild {
    /// The sequencer's options for this build.
    pub fn player_options(&self, looped: bool) -> NativeOptions {
        NativeOptions {
            looped,
            daw_pitch: self.daw_pitch,
        }
    }
}

/// The slots a program plays: every instrument id any of its steps names
/// (1..=130), ascending.
pub fn used_slots(program: &NativeProgram) -> Vec<u8> {
    let mut used = [false; SLOTS + 1];
    for pattern in 0..program.pattern_count() {
        let rows = program.pattern_rows(pattern).unwrap_or(0);
        let tracks = program.pattern_tracks(pattern).unwrap_or(0);
        for row in 0..rows {
            for track in 0..tracks {
                if let Some(slot) = program
                    .step(pattern, row, track)
                    .and_then(|step| step.instrument)
                {
                    if (1..=SLOTS as u8).contains(&slot) {
                        used[slot as usize] = true;
                    }
                }
            }
        }
    }
    (1..=SLOTS as u8).filter(|&s| used[s as usize]).collect()
}

/// The engines a song needs, as [`BankSlot`]s: the slots its cells name
/// (`used_slots`) and `build.extra_slots` (or every filled slot with
/// `build.build_unused_slots`), keeping the ones that have a patch.
pub fn slots_to_build(
    song: &NativeSong,
    program: &NativeProgram,
    build: &NativeBuild,
) -> Vec<BankSlot> {
    let mut wanted = [false; SLOTS + 1];
    if build.build_unused_slots {
        wanted.iter_mut().for_each(|w| *w = true);
    } else {
        for slot in used_slots(program) {
            wanted[slot as usize] = true;
        }
        for &slot in &build.extra_slots {
            if (1..=SLOTS as u8).contains(&slot) {
                wanted[slot as usize] = true;
            }
        }
    }
    // A slot number is an instrument id: when several slots carry the same number
    // the LAST one whose patch exists is the instrument (the DAW's `syncSlots` fills
    // its map in slot order, so a later slot of that number replaces an earlier one);
    // the volume is the last one set on that id by a slot that names a patch at all
    // (`useTrackerSongHost.syncSongBankFromSlots`, which does not look the patch up).
    let mut patches: [Option<Arc<str>>; SLOTS + 1] = std::array::from_fn(|_| None);
    let mut volumes = [1.0f32; SLOTS + 1];
    for slot in &song.slots {
        let number = slot.slot as usize;
        let Some(id) = slot.patch_id.as_deref().filter(|id| !id.is_empty()) else {
            continue;
        };
        if !(1..=SLOTS).contains(&number) {
            continue;
        }
        volumes[number] = slot.volume_f64() as f32;
        if let Some(patch) = song.patch(id) {
            patches[number] = Some(Arc::clone(patch));
        }
    }
    (1..=SLOTS)
        .filter(|&number| wanted[number])
        .filter_map(|number| {
            Some(BankSlot {
                slot: number as u8,
                patch: patches[number].take()?,
                volume: volumes[number],
            })
        })
        .collect()
}

// ============================================================================
// The voice pool
// ============================================================================

/// What the pool answered for a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allocation {
    /// The voice the note takes.
    pub voice: usize,
    /// The voice was taken from a note that was still held (the retrigger pulse).
    pub stolen_held: bool,
}

/// Which voice of an instrument a note takes: the DAW's `PooledInstrument`
/// (`allocateVoice`, `findNextFreeVoice`, `releaseVoice`, `markVoiceActive`) in
/// frames.
///
/// Round robin: from the voice after the one given last, the first that is not
/// held and was never released or was released at least the patch's longest
/// envelope release (plus 100 ms) ago; the next note starts looking after it.
/// None free: the voice used longest ago (first on a tie) is taken, and says
/// whether it was still held.
#[derive(Clone, Debug)]
pub struct Pool {
    n: usize,
    rr: usize,
    held: [bool; MAX_VOICES],
    last_used: [u64; MAX_VOICES],
    /// 0 = never released (a release at frame 0 reads as never, as in the DAW).
    release: [u64; MAX_VOICES],
    max_release: u64,
}

impl Pool {
    /// A pool of `n` voices (1..=8) whose released voices are free again after
    /// `max_release_frames`.
    pub fn new(n: usize, max_release_frames: u64) -> Pool {
        Pool {
            n: n.clamp(1, MAX_VOICES),
            rr: 0,
            held: [false; MAX_VOICES],
            last_used: [0; MAX_VOICES],
            release: [0; MAX_VOICES],
            max_release: max_release_frames,
        }
    }

    /// A pool in a given state (for a test that replays the DAW's own pool).
    pub fn with_state(
        max_release_frames: u64,
        rr: usize,
        voices: &[(bool, u64, u64)], // held, last used, released
    ) -> Pool {
        let mut pool = Pool::new(voices.len(), max_release_frames);
        pool.rr = rr % pool.n;
        for (i, &(held, last_used, release)) in voices.iter().enumerate().take(MAX_VOICES) {
            pool.held[i] = held;
            pool.last_used[i] = last_used;
            pool.release[i] = release;
        }
        pool
    }

    pub fn voices(&self) -> usize {
        self.n
    }
    /// The voice the next search starts at.
    pub fn round_robin(&self) -> usize {
        self.rr
    }
    pub fn is_held(&self, voice: usize) -> bool {
        self.held.get(voice).copied().unwrap_or(false)
    }
    pub fn last_used(&self, voice: usize) -> u64 {
        self.last_used.get(voice).copied().unwrap_or(0)
    }
    pub fn released_at(&self, voice: usize) -> u64 {
        self.release.get(voice).copied().unwrap_or(0)
    }

    /// The voice a note at `frame` takes. A voice that is stolen is released at
    /// `frame` (as the DAW's is) and must be [`mark_active`](Self::mark_active)d
    /// by the caller, which also moves the note onto it.
    pub fn allocate(&mut self, frame: u64) -> Allocation {
        for offset in 0..self.n {
            let candidate = (self.rr + offset) % self.n;
            let released = self.release[candidate];
            if !self.held[candidate]
                && (released == 0 || frame >= released.saturating_add(self.max_release))
            {
                self.rr = (candidate + 1) % self.n;
                return Allocation {
                    voice: candidate,
                    stolen_held: false,
                };
            }
        }
        // None free: the voice used longest ago, the first of equals.
        let mut oldest = 0;
        let mut oldest_used = u64::MAX;
        for voice in 0..self.n {
            if self.last_used[voice] < oldest_used {
                oldest_used = self.last_used[voice];
                oldest = voice;
            }
        }
        let stolen_held = self.held[oldest];
        self.release(oldest, frame);
        Allocation {
            voice: oldest,
            stolen_held,
        }
    }

    /// `releaseVoice`: the voice is no longer held and, if it was, released at
    /// `frame`. A voice that is not held keeps the release time it has.
    pub fn release(&mut self, voice: usize, frame: u64) {
        if voice < self.n && self.held[voice] {
            self.held[voice] = false;
            self.release[voice] = frame;
        }
    }

    /// `markVoiceActive`: a note starts on the voice at `frame`.
    pub fn mark_active(&mut self, voice: usize, frame: u64) {
        if voice < self.n {
            self.held[voice] = true;
            self.last_used[voice] = frame;
            self.release[voice] = 0;
        }
    }

    /// `cancelScheduledNotes` / the transport: no voice is held; release times
    /// and the order of use stay. `restart` also puts the round robin back at 0.
    pub fn clear_held(&mut self, restart: bool) {
        self.held = [false; MAX_VOICES];
        if restart {
            self.rr = 0;
        }
    }
}

// ============================================================================
// Voices and instruments
// ============================================================================

/// Notes that wait on one voice at once, at most: the commands run about 20 ms
/// ahead of the block and a voice starts a note per row (a row is never under
/// 9 ms), so two or three. A fourth waiting note makes the oldest count as started.
const REBINDS: usize = 4;

/// A note that will start on a voice at `frame`, for `track`, struck with `velocity`.
#[derive(Clone, Copy)]
struct Rebind {
    frame: u64,
    track: u8,
    velocity: f32,
    hushed: bool,
}

/// The lanes of one engine voice, and who it is playing for.
struct Voice {
    gate: Lane<16>,
    pitch: Lane<32>,
    /// The note's own level 0..=2 (a retrigger's velocity can be 255/127), not
    /// yet times the slot volume.
    gain: Lane<32>,
    /// What the note was struck with, or the volume column says since, for a patch with a
    /// `playing`: its level is by the patch's law, and `gain` comes on top.
    struck: Lane<8>,
    macros: [Lane<16>; MACROS],
    /// The track whose note this voice is sounding (`NONE`: none yet, or the
    /// preview). It changes at the frame the next track's note STARTS, not when
    /// the command arrives: until then the voice is the old track's, and so is
    /// its mute fade.
    track: u8,
    /// How that note was struck, 0 to 1, for a patch with a `playing`.
    velocity: f32,
    /// The track's volume at the end of the last block, where it is in the voice's level.
    fader: f32,
    /// How audible the voice is now: 1 plays, 0 is muted, moving by
    /// `MUTE_FADE_STEP` per sample.
    mute_fade: f32,
    /// What it sounds is not heard any more: silent until a note starts on it.
    hushed: bool,
    /// Notes handed over and not started yet, oldest first. From each one's frame
    /// the voice belongs to its track and the fade is at that track's target, so
    /// the first note of a muted track is silent from its first sample, and a
    /// live note of another track is neither cut nor let through before.
    rebinds: [Rebind; REBINDS],
    rebind_len: usize,
    /// A transport cut dropped this voice's gate at `head` while it was high; a
    /// note that starts before this frame has no gate lead of room after the cut
    /// and pulses the gate instead (0: no cut to wait for).
    cut_until: u64,
    /// The gain block in the frame is the constant the lanes hold.
    gain_clean: bool,
    /// Whose note the voice was sounding over the last block it was filled for: segment `s`
    /// starts at sample `seg_at[s]` and is `seg_track[s]`'s (segment 0 starts at sample 0; a
    /// note that starts in the block starts a segment). What a track's scope is made of.
    seg_at: [u8; REBINDS + 1],
    seg_track: [u8; REBINDS + 1],
    seg_len: u8,
}

impl Voice {
    fn new(macro_base: [f32; MACROS]) -> Voice {
        Voice {
            gate: Lane::new(0.0, 0.0, 1.0, 1e-4),
            pitch: Lane::new(440.0, 20.0, 20_000.0, 0.01),
            gain: Lane::new(1.0, 0.0, 2.1, 1e-3),
            struck: Lane::new(1.0, 0.0, 1.0, 1e-3),
            macros: [
                Lane::new(macro_base[0], 0.0, 1.0, 1e-4),
                Lane::new(macro_base[1], 0.0, 1.0, 1e-4),
                Lane::new(macro_base[2], 0.0, 1.0, 1e-4),
                Lane::new(macro_base[3], 0.0, 1.0, 1e-4),
            ],
            track: NONE,
            velocity: 0.0,
            fader: 1.0,
            mute_fade: 1.0,
            hushed: false,
            rebinds: [Rebind {
                frame: 0,
                track: NONE,
                velocity: 0.0,
                hushed: false,
            }; REBINDS],
            rebind_len: 0,
            cut_until: 0,
            gain_clean: false,
            seg_at: [0; REBINDS + 1],
            seg_track: [NONE; REBINDS + 1],
            seg_len: 1,
        }
    }

    fn gate_on(&self) -> bool {
        self.gate.value() > 0.0 || !self.gate.is_idle()
    }

    /// A note for `track` starts on this voice at `frame`.
    fn start_note_at(&mut self, frame: u64, track: u8, velocity: f32) {
        if self.rebind_len == REBINDS {
            self.adopt_oldest();
        }
        self.rebinds[self.rebind_len] = Rebind {
            frame,
            track,
            velocity,
            hushed: false,
        };
        self.rebind_len += 1;
    }

    /// The oldest waiting note has started: the voice is its track's.
    fn adopt_oldest(&mut self) {
        self.track = self.rebinds[0].track;
        self.velocity = self.rebinds[0].velocity;
        self.hushed = self.rebinds[0].hushed;
        self.rebinds.copy_within(1..self.rebind_len, 0);
        self.rebind_len -= 1;
    }

    /// Notes waiting from `head` on were cancelled with the rest of the future;
    /// those that started before it have started.
    fn cancel_notes_from(&mut self, head: u64) {
        while self.rebind_len > 0 && self.rebinds[0].frame < head {
            self.adopt_oldest();
        }
        self.rebind_len = 0;
    }
}

/// Whether a voice sounding `track`'s note is heard under the mute mask: the
/// preview voice and a voice that has played for no track always are.
fn is_heard(preview: bool, track: u8, audible: u32) -> bool {
    preview || track as usize >= MAX_TRACKS || (audible >> track) & 1 != 0
}

/// An engine and everything the bank keeps for it.
struct Instrument {
    slot: u8,
    engine: AudioEngine,
    frame: AutomationFrame,
    /// `n + 1` voices: the pooled ones, then the preview voice.
    voices: Vec<Voice>,
    n: usize,
    pool: Pool,
    /// A glide is active in the patch: a mono instrument keeps its gate
    /// through a note on the same voice.
    portamento: bool,
    /// The slot's mixer volume, 0..=2 (the target) and where it is now.
    slot_volume: f32,
    vol_cur: f32,
    macro_base: [f32; MACROS],
    /// How the patch says its notes are played, if it does, and how much it takes of its
    /// track's reverb and chorus.
    law: Option<NoteLaw>,
    sends: (f32, f32),
    /// The patch is a drum kit's, which only previews play here.
    kit: bool,
    /// The parameters that lanes move, if it plays for one track alone.
    moved: MovedParams,
    /// How far off their notes the voices are by the track's pitch, in semitones, and
    /// whether that, or a lane's macros (a bit each), are in the frame.
    bend: f32,
    bend_keep: f32,
    bent: bool,
    steered: u8,
    ratio: [f32; BLOCK],
    /// It rendered the last block.
    ran: bool,
    /// Another engine stands in for it: it fades from 1 to 0 and is then out of use.
    leaving: Option<f32>,
    leave_step: f32,
    /// The track this engine plays for alone; `NONE`: the slot's, for every other track.
    own: u8,
    /// The track plays on the slot's engine again: this one gets no more notes.
    past: bool,
    /// The track whose strip the engine's output goes through (`NONE`: none), and the
    /// tracks whose volume goes into their voices.
    strip: u8,
    fader_tracks: u32,
    /// The voice each track last started on this instrument (`NONE`): where
    /// its pitch, volume and pan commands go.
    last_voice: [u8; MAX_TRACKS],
    /// Quiet blocks (no gate, no sound) after which the engine sleeps, and how
    /// many it has had.
    tail_blocks: u32,
    quiet_blocks: u32,
    /// The last block had a sound in it.
    loud: bool,
    awake: bool,
    left: [f32; BLOCK],
    right: [f32; BLOCK],
    /// Scratch: a voice's gain lane before the mix, the slot volume per sample.
    scratch: [f32; BLOCK],
    vol_buf: [f32; BLOCK],
}

impl Instrument {
    fn build(slot: &BankSlot, rate: f32, build: &NativeBuild) -> Result<Instrument, String> {
        if !(1..=SLOTS as u8).contains(&slot.slot) {
            return Err(format!("instrument slot {} is not 1 to {SLOTS}", slot.slot));
        }
        let name = format!("instrument {:02}", slot.slot);
        let info = PatchInfo::parse(&slot.patch).map_err(|e| format!("{name}: {e}"))?;
        let n = info
            .daw_voices
            .min(build.voice_limit.min(MAX_VOICES))
            .max(1);
        let seed = build.seed.wrapping_add(slot.slot as u64);
        let patch = Arc::clone(&slot.patch);

        // The engine, its voices (the pooled ones and the preview voice), the
        // taps, and a few blocks to grow whatever grows on first use: all
        // inside one seeded scope, so the random impulse responses and velocity
        // tables are the same every time.
        let built = with_deterministic(seed, || -> Result<_, String> {
            let mut engine = AudioEngine::new_empty(rate, 1, BLOCK);
            engine.init_with_patch_voices(&patch, n + 1)?;
            engine.enable_voice_taps();
            let macro_base = engine.macro_values();
            let mut frame = AutomationFrame::with_dimensions(n + 1, MACROS, BLOCK);
            frame.enable_gain_lanes();
            warm_up(&mut engine, &mut frame, n + 1, macro_base);
            for voice in 0..=n {
                if info.gate_strikes {
                    engine.reset_voice(voice);
                } else {
                    engine.end_unheard_voice(voice);
                }
            }
            Ok((engine, frame, macro_base))
        })
        .map_err(|e| format!("{name} ({}): {e}", info.name))?;
        let (engine, frame, macro_base) = built;

        let max_release_frames = (rate as f64 * info.max_release_ms / 1000.0).ceil() as u64;
        let tail_blocks =
            ((info.tail_seconds() * rate as f64) / BLOCK as f64).ceil() as u32 + TAIL_MARGIN_BLOCKS;
        let volume = if slot.volume.is_finite() {
            slot.volume.clamp(0.0, 2.0)
        } else {
            1.0
        };
        Ok(Instrument {
            slot: slot.slot,
            engine,
            frame,
            voices: (0..=n).map(|_| Voice::new(macro_base)).collect(),
            n,
            pool: Pool::new(n, max_release_frames),
            portamento: info.portamento,
            slot_volume: volume,
            vol_cur: volume,
            macro_base,
            law: info.playing.as_ref().map(NoteLaw::of_playing),
            sends: info
                .playing
                .as_ref()
                .map_or((1.0, 1.0), |p| (p.reverb, p.chorus)),
            kit: info.kit.is_some(),
            moved: MovedParams::new(),
            bend: 0.0,
            bend_keep: (-1.0 / (BEND_SECONDS * rate)).exp(),
            bent: false,
            steered: 0,
            ratio: [1.0; BLOCK],
            ran: false,
            leaving: None,
            leave_step: 1.0 / (LEAVE_SECONDS * rate),
            own: NONE,
            past: false,
            strip: NONE,
            fader_tracks: 0,
            last_voice: [NONE; MAX_TRACKS],
            tail_blocks,
            quiet_blocks: 0,
            loud: false,
            awake: true,
            left: [0.0; BLOCK],
            right: [0.0; BLOCK],
            scratch: [0.0; BLOCK],
            vol_buf: [0.0; BLOCK],
        })
    }

    /// The track whose strip it goes through, as a bit.
    fn strip_track(&self) -> u32 {
        1u32.checked_shl(self.strip as u32).unwrap_or(0)
    }

    /// The tracks whose notes are not over on its voices, a bit each. (A voice that has a fader
    /// in it may put out nothing though its note goes on; and one that is only told to let go, as
    /// all are when the song jumps, has none.)
    fn voice_tracks(&self) -> u32 {
        let voices = self.voices.iter().enumerate().take(self.n);
        let on = voices.filter(|(v, _)| self.is_on(*v));
        on.fold(0, |mask, (_, voice)| {
            mask | 1u32.checked_shl(voice.track as u32).unwrap_or(0)
        })
    }

    fn is_on(&self, voice: usize) -> bool {
        self.voices[voice].gate.value() > 0.0
            || self.engine.voice_has_more(voice)
            || self.engine.voice_peaks().get(voice) >= Some(&SILENCE)
    }

    /// Whether anything of it was heard in the last block, its strip left aside.
    fn sounds(&self) -> bool {
        self.loud || (0..self.voices.len()).any(|v| self.is_on(v))
    }

    /// Notes how loud each track is before its strip; `sound` is the loudest sample of the
    /// engine's block. Where tracks share the engine, it is told apart by how loud their voices
    /// are, for the effects of the patch are on all of them.
    fn note_bare_peaks(
        &self,
        sound: f32,
        strips: Option<&TrackStrips>,
        peaks: &mut [f32; MAX_TRACKS],
    ) {
        if let Some(peak) = peaks.get_mut(self.strip as usize) {
            *peak = peak.max(sound);
            return;
        }
        let voices = self.engine.voice_peaks();
        let most = voices.iter().fold(0.0f32, |most, p| most.max(*p));
        if most <= 0.0 {
            return;
        }
        let by = sound / most;
        for (voice, p) in self.voices.iter().zip(voices).take(self.n) {
            let track = voice.track as usize;
            let Some(peak) = peaks.get_mut(track).filter(|_| *p > 0.0) else {
                continue;
            };
            // (With its fader in the voices, that is taken out again.)
            let fader = (self.fader_tracks >> (track & 31) & 1 == 1)
                .then(|| strips.and_then(|s| s.volume(track)))
                .flatten()
                .map_or(1.0, |lane| lane.at[BLOCK - 1]);
            if fader > 0.01 {
                *peak = peak.max(p * by / fader);
            }
        }
    }

    fn wake(&mut self) {
        self.awake = true;
        self.quiet_blocks = 0;
    }

    /// `gateOffVoiceAtTime`: the pool forgets the note, the gate drops at `frame`.
    fn release(&mut self, voice: usize, frame: u64) {
        if voice < self.n {
            self.pool.release(voice, frame);
            self.voices[voice].gate.set(frame, 0.0);
            self.wake();
        }
    }

    /// What the patch's transposition makes of a frequency.
    fn tuned(&self, frequency: f64) -> f32 {
        self.law
            .map_or(frequency, |law| frequency * law.tune as f64) as f32
    }

    /// The track this engine plays for and nobody else, whose lanes it follows.
    fn only_track(&self) -> Option<usize> {
        [self.own, self.strip]
            .into_iter()
            .map(usize::from)
            .find(|t| *t < MAX_TRACKS)
    }

    /// The pitch of the track over the block as a factor; false where there is none.
    fn fill_bend(&mut self, strip: Option<&Strip>) -> bool {
        const FLAT: [f32; BLOCK] = [0.0; BLOCK];
        let to = strip.map_or(&FLAT, |strip| &strip.pitch);
        if !self.ran {
            // Nothing sounded: the first note is right at once.
            self.bend = to[0];
        }
        if self.bend == 0.0 && to.iter().all(|x| *x == 0.0) {
            return false;
        }
        for (ratio, to) in self.ratio.iter_mut().zip(to) {
            self.bend = to + (self.bend - to) * self.bend_keep;
            *ratio = exp2(self.bend / 12.0);
        }
        // Within a hundredth of a cent.
        if (self.bend - to[BLOCK - 1]).abs() < 1e-4 {
            self.bend = to[BLOCK - 1];
        }
        true
    }

    /// Writes every lane's block into the engine's frame. `strips` are the tracks', written
    /// for the block, if the song has any.
    /// Where the macros are for the effects, which all voices share, once the frame is filled: a
    /// patch of one voice has its voice's; one of several the instrument's, for a cell moves only
    /// the macros of its own note, unless a lane moves them for all of them.
    fn tell_macros(&mut self, strips: Option<&TrackStrips>) {
        let steering = strips.zip(self.only_track());
        let mut macros = self.macro_base;
        for (m, value) in macros.iter_mut().enumerate() {
            let last = m * BLOCK + BLOCK - 1;
            if self.n == 1 {
                *value = self.frame.macro_buffers()[last];
            } else if let Some((lane, share)) =
                steering.and_then(|(strips, track)| strips.cell_macro(track, m))
            {
                *value += (lane.at[BLOCK - 1] - *value) * share.at[BLOCK - 1];
            }
        }
        self.engine.tell_macros(macros);
    }

    fn fill_frame(&mut self, head: u64, audible: u32, strips: Option<&TrackStrips>) {
        let gliding = self.vol_cur != self.slot_volume;
        if gliding {
            let mut v = self.vol_cur;
            for slot in self.vol_buf.iter_mut() {
                v += (self.slot_volume - v).clamp(-VOLUME_STEP, VOLUME_STEP);
                *slot = v;
            }
            self.vol_cur = v;
        }
        let steering = strips.zip(self.only_track());
        let bent = self.fill_bend(steering.map(|(strips, track)| strips.strip(track)));
        let was_bent = std::mem::replace(&mut self.bent, bent);
        let mut steered = 0u8;
        for m in 0..MACROS {
            let on = steering.is_some_and(|(strips, t)| strips.cell_macro(t, m).is_some());
            steered |= (on as u8) << m;
        }
        let was_steered = std::mem::replace(&mut self.steered, steered);
        for v in 0..=self.n {
            let voice = &mut self.voices[v];
            voice.seg_len = 1;
            voice.seg_at[0] = 0;
            voice.seg_track[0] = voice.track;
            voice
                .gate
                .fill(head, &mut self.frame.gates_mut()[v * BLOCK..][..BLOCK]);
            // (The preview is no track's: it has neither a bend nor a macro of one.)
            let preview = v == self.n;
            let pitch = &mut self.frame.frequencies_mut()[v * BLOCK..][..BLOCK];
            if !preview && (bent || was_bent) {
                voice.pitch.fill_always(head, pitch);
                if bent {
                    for (x, ratio) in pitch.iter_mut().zip(&self.ratio) {
                        *x *= ratio;
                    }
                }
            } else {
                voice.pitch.fill(head, pitch);
            }
            for m in 0..MACROS {
                let out = &mut self.frame.macro_buffers_mut()[(v * MACROS + m) * BLOCK..][..BLOCK];
                if preview || (steered | was_steered) >> m & 1 == 0 {
                    voice.macros[m].fill(head, out);
                    continue;
                }
                voice.macros[m].fill_always(head, out);
                let ruled = steering.and_then(|(strips, t)| strips.cell_macro(t, m));
                if let Some((lane, share)) = ruled {
                    for (i, x) in out.iter_mut().enumerate() {
                        *x += (lane.at[i] - *x) * share.at[i];
                    }
                }
            }

            // Gain: the note's level, times the slot volume, times the mute fade.
            // The fade follows the track whose note the voice is sounding at each
            // sample: the old track's until a waiting note starts, then, at that
            // note's frame, the new track's (the fade jumps to its target there, so
            // a muted track's note is silent from its first sample).
            let mut target = if !voice.hushed && is_heard(preview, voice.track, audible) {
                1.0
            } else {
                0.0
            };
            let fade_at_start = voice.mute_fade;
            let faders = self.fader_tracks;
            // The volume of the track the voice plays for, where that is in its level.
            let fader_of = |track: u8| {
                let ours = !preview && (track as usize) < MAX_TRACKS && faders >> track & 1 == 1;
                strips
                    .filter(|_| ours)
                    .and_then(|strips| strips.volume(track as usize))
            };
            let mut fader = fader_of(voice.track);
            let still = match fader {
                Some(lane) => lane.is_flat(0, BLOCK) && lane.at[0] == voice.fader,
                None => voice.fader == 1.0,
            };
            let moving = gliding || fade_at_start != target || voice.rebind_len > 0 || !still;
            if !moving && voice.gain_clean && voice.gain.is_idle() && voice.struck.is_idle() {
                continue;
            }
            voice.gain.fill_always(head, &mut self.scratch);
            let starts = voice.rebind_len > 0 && voice.rebinds[0].frame < head + BLOCK as u64;
            let moves = gliding || fade_at_start != target || starts || !still;
            if !moves && fader.is_none() && self.law.is_none() {
                // Nothing but the note's own level: what is worked out below, sample for
                // sample, in one go.
                let (volume, fade) = (self.vol_cur, fade_at_start);
                let lane = self.frame.gain_lane_mut(v);
                for (out, x) in lane.iter_mut().zip(&self.scratch) {
                    *out = (*x * volume).min(1.0) * fade;
                }
                voice.gain_clean = voice.rebind_len == 0
                    && voice.gain.is_idle()
                    && voice.gain.played().0 <= head
                    && voice.struck.is_idle()
                    && voice.struck.played().0 <= head;
                continue;
            }
            let mut struck = [0.0; BLOCK];
            if self.law.is_some() {
                voice.struck.fill_always(head, &mut struck);
            }
            let lane = self.frame.gain_lane_mut(v);
            let mut fade = fade_at_start;
            let target_at_start = target;
            // The level a velocity means, worked out once for as long as it stays.
            let mut heard = (f32::NAN, 0.0);
            for i in 0..BLOCK {
                while voice.rebind_len > 0 && voice.rebinds[0].frame <= head + i as u64 {
                    voice.adopt_oldest();
                    // (At most `REBINDS` notes wait, so the segments never run out.)
                    let k = voice.seg_len as usize;
                    voice.seg_at[k] = i as u8;
                    voice.seg_track[k] = voice.track;
                    voice.seg_len += 1;
                    target = if !voice.hushed && is_heard(preview, voice.track, audible) {
                        1.0
                    } else {
                        0.0
                    };
                    fade = target;
                    fader = fader_of(voice.track);
                }
                fade += (target - fade).clamp(-MUTE_FADE_STEP, MUTE_FADE_STEP);
                let volume = if gliding {
                    self.vol_buf[i]
                } else {
                    self.vol_cur
                };
                let level = match &self.law {
                    None => (self.scratch[i] * volume).min(1.0),
                    Some(law) => {
                        if struck[i] != heard.0 {
                            heard = (struck[i], law.level(struck[i]));
                        }
                        heard.1 * self.scratch[i].min(1.0) * volume
                    }
                };
                lane[i] = level * fade;
                if let Some(fader) = fader {
                    lane[i] *= fader.at[i];
                }
            }
            voice.fader = fader.map_or(1.0, |lane| lane.at[BLOCK - 1]);
            if self.law.is_some() {
                self.frame.velocities_mut()[v] = voice.velocity;
            }
            voice.mute_fade = fade;
            // (A note that started in the block has its level event in the block, after
            // `head`, unless it starts on `head` itself: then the block is as constant
            // as the clean flag says.)
            voice.gain_clean = !gliding
                && fade_at_start == target_at_start
                && voice.rebind_len == 0
                && still
                && voice.gain.is_idle()
                && voice.gain.played().0 <= head
                && voice.struck.is_idle()
                && voice.struck.played().0 <= head;
        }
    }
}

/// Renders a few blocks with every voice gated for one sample and every gain lane
/// at 0 (so nothing is heard and the effects see silence), so whatever the engine
/// allocates or caches the first time a voice sounds (a wavetable oscillator's
/// first note allocates; most patches do not) is done now, off the audio thread.
/// Leaves the frame as a silent one.
///
/// The gate is one sample long on purpose. A longer warm-up (the design's four
/// blocks gated, three released) leaves every voice's envelope part-way up its
/// release and the first note on each voice starts from there instead of from
/// silence: no attack, and up to 5 times as loud for the first 40 ms (measured on
/// the DAW's E. Piano and SawBass patches). One sample is enough to take the
/// engine's lazy paths (37 patches of the DAW's songs and bank: no allocation in
/// a note afterwards) and leaves an envelope under 0.5 % of its attack.
///
/// The build ends that release at once (`AudioEngine::end_unheard_voice`). Left alone, every
/// voice of every instrument plays it out together, silent but at full cost: the first
/// seconds of a song just opened took up to five times what they take after a stop, and
/// a browser or a phone that can play the song stuttered at its start. Newer envelopes
/// and what is struck or plucked make a note of that sample too
/// (`PatchInfo::gate_strikes`): their voices start over (`AudioEngine::reset_voice`).
/// (Not the others: their oscillators would start elsewhere, and songs sound different.)
fn warm_up(
    engine: &mut AudioEngine,
    frame: &mut AutomationFrame,
    voices: usize,
    macro_base: [f32; MACROS],
) {
    let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    for v in 0..voices {
        for (m, &value) in macro_base.iter().enumerate() {
            frame.set_macro_value(v, m, value);
        }
        frame.gain_lane_mut(v).fill(0.0);
    }
    for block in 0..7 {
        for v in 0..voices {
            frame.set_voice_values(v, 0.0, 440.0, 0.0, 1.0);
            if block == 0 {
                frame.gates_mut()[v * BLOCK] = 1.0;
            }
        }
        engine.process_with_frame(frame, 1.0, &mut left, &mut right);
    }
    for v in 0..voices {
        frame.set_voice_values(v, 0.0, 440.0, 0.0, 1.0);
        frame.gain_lane_mut(v).fill(1.0);
    }
}

// ============================================================================
// The bank
// ============================================================================

/// Sets a macro, and sends it on to where a ramp ends.
pub(super) fn set_macro<const N: usize>(
    lane: &mut Lane<N>,
    frame: u64,
    value: f64,
    glide: Option<(u64, MacroGlide)>,
) {
    match glide {
        None => lane.set(frame, value as f32),
        Some((until, g)) => match g.kind {
            InterpKind::Linear => {
                lane.set(frame, value as f32);
                lane.linear_to(until, g.target as f32);
            }
            InterpKind::Exponential => {
                lane.set(frame, (value as f32).max(1e-4));
                lane.exp_to(until, (g.target as f32).max(1e-4));
            }
        },
    }
}

/// An engine for the cells of a slot, or of one track on it, that is put into a playing bank
/// ([`VoiceBank::attach`]).
pub struct CellEngine(Box<Instrument>);

impl CellEngine {
    /// `track`: the track it is for alone, else it is the slot's for all others. **Takes
    /// milliseconds and allocates: off the audio thread.**
    pub fn build(
        slot: &BankSlot,
        track: Option<u8>,
        rate: f32,
        build: &NativeBuild,
    ) -> Result<CellEngine, String> {
        let mut instrument = Instrument::build(slot, rate, build)?;
        if let Some(track) = track.filter(|t| (*t as usize) < MAX_TRACKS) {
            instrument.own = track;
        }
        Ok(CellEngine(Box::new(instrument)))
    }

    pub fn slot(&self) -> u8 {
        self.0.slot
    }

    pub fn track(&self) -> Option<u8> {
        (self.0.own != NONE).then_some(self.0.own)
    }

    /// Whether the patch is a drum kit: cells play that on the engines of clips.
    pub(super) fn is_kit(&self) -> bool {
        self.0.kit
    }
}

/// A native song's engines and voices: see the module docs.
pub struct VoiceBank {
    /// (Boxed, so that one can be put in without moving the others or allocating.)
    instruments: Vec<Box<Instrument>>,
    /// Slot -> index in `instruments` + 1; 0 = no engine for the slot.
    slot_map: [u16; SLOTS + 1],
    /// The same by track and slot for the engines a track has to itself, `SLOTS + 1` a
    /// track.
    own_map: Vec<u16>,
    /// By slot, the ways of the last [`set_paths`](Self::set_paths): the track whose strip the
    /// slot's engine goes through, and those with their volume in its voices. For an engine that
    /// is put in after them.
    ways: [(u8, u32); SLOTS + 1],
    /// Per track, the instrument (index) and voice its last note started: the
    /// DAW's `trackVoiceOwner`. Not cleared when another track steals the voice.
    owner: [Option<(u16, u8)>; MAX_TRACKS],
    /// The song's global volume (`Gxx`), a step per command.
    master: Lane<12>,
    master_buf: [f32; BLOCK],
    /// Tracks that are heard: bit `t` of track `t`.
    audible: u32,
    /// Where the song's beat is in the block that is rendered next.
    beat: Beat,
    rate: f64,
    gate_lead: u64,
    ramp_anchor: u64,
    lead: u64,
    /// Per track, the loudest voice it played in the last block.
    peaks: [f32; MAX_TRACKS],
    /// Per track, before its strip and its chain ([`VoiceBank::bare_peaks`]).
    bare_peaks: [f32; MAX_TRACKS],
    preview_peak: f32,
    /// The instrument whose preview voice was started last.
    preview: Option<u16>,
    capture: bool,
    /// Per track, the mono mix of its voices over the last rendered block (`BLOCK` samples a
    /// track), before the engines' effects, written only while `capture` is on: what the
    /// tracks' scopes are made of. Allocated at build.
    scope: Vec<f32>,
    /// The last note-on the pool answered (tests, the Studio's debug view).
    last_note: Option<NoteRecord>,
    notes_started: u64,
}

/// What the pool did for the last note-on or retrigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoteRecord {
    pub slot: u8,
    pub track: u8,
    /// The voice the note took.
    pub voice: u8,
    /// The frame the note starts at.
    pub frame: u64,
    /// The voice was taken from a note that was still held.
    pub stolen_held: bool,
    /// The gate was pulsed (down at the note, up 5 ms later).
    pub pulse: bool,
}

impl VoiceBank {
    /// Builds an engine for each of `slots`. Allocates and takes tens of
    /// milliseconds an engine: off the audio thread. An error names the slot
    /// and patch that failed; a slot named twice is built once (the first).
    pub fn build(slots: &[BankSlot], rate: f32, build: &NativeBuild) -> Result<VoiceBank, String> {
        if !(8_000.0..=384_000.0).contains(&rate) {
            return Err(format!("the sample rate {rate} is not 8000 to 384000 Hz"));
        }
        let mut bank = VoiceBank {
            instruments: Vec::with_capacity(SLOTS + LATE_ENGINES),
            slot_map: [0; SLOTS + 1],
            own_map: vec![0; MAX_TRACKS * (SLOTS + 1)],
            ways: [(NONE, 0); SLOTS + 1],
            owner: [None; MAX_TRACKS],
            master: Lane::new(1.0, 0.0, 1.0, 1e-4),
            master_buf: [1.0; BLOCK],
            audible: u32::MAX,
            beat: Beat::default(),
            rate: rate as f64,
            gate_lead: gate_lead_frames(rate),
            ramp_anchor: ramp_anchor_frames(rate),
            lead: lead_frames(rate),
            peaks: [0.0; MAX_TRACKS],
            bare_peaks: [0.0; MAX_TRACKS],
            preview_peak: 0.0,
            preview: None,
            capture: false,
            scope: vec![0.0; MAX_TRACKS * BLOCK],
            last_note: None,
            notes_started: 0,
        };
        for slot in slots {
            if (1..=SLOTS as u8).contains(&slot.slot) && bank.slot_map[slot.slot as usize] != 0 {
                continue;
            }
            let instrument = Instrument::build(slot, rate, build)?;
            bank.instruments.push(Box::new(instrument));
            bank.slot_map[slot.slot as usize] = bank.instruments.len() as u16;
        }
        Ok(bank)
    }

    /// [`build`](Self::build), with the engines that tracks have to themselves in `paths`
    /// ([`CellPaths::own`]) and every track on its path. A slot that is not in `slots` is
    /// left out for its tracks too.
    pub fn build_with(
        slots: &[BankSlot],
        paths: &CellPaths,
        rate: f32,
        build: &NativeBuild,
    ) -> Result<VoiceBank, String> {
        let mut bank = VoiceBank::build(slots, rate, build)?;
        for &(track, slot) in paths.own() {
            let Some(patch) = slots.iter().find(|s| s.slot == slot) else {
                continue;
            };
            let mut instrument = Instrument::build(patch, rate, build)?;
            instrument.own = track;
            bank.instruments.push(Box::new(instrument));
            bank.own_map[track as usize * (SLOTS + 1) + slot as usize] =
                bank.instruments.len() as u16;
        }
        bank.set_paths(paths);
        Ok(bank)
    }

    /// Puts every track of cells on its path. The engines in `paths` that tracks should have
    /// to themselves are not made here: a track without one plays on the slot's, and
    /// [`lacks`](Self::lacks) says so. A strip at rest changes no sample, so a path that
    /// changes before its strip moves is not heard. An engine a track had to itself and has no
    /// more in `paths` stays for the note that sounds on it. Allocation-free.
    pub fn set_paths(&mut self, paths: &CellPaths) {
        for (slot, way) in self.ways.iter_mut().enumerate() {
            let slot = slot as u8;
            *way = (paths.strip_of(slot).unwrap_or(NONE), paths.voices_of(slot));
        }
        for inst in &mut self.instruments {
            if inst.leaving.is_some() {
                continue;
            }
            if inst.own != NONE {
                inst.strip = inst.own;
                inst.past = !paths.own().contains(&(inst.own, inst.slot));
                continue;
            }
            (inst.strip, inst.fader_tracks) = self.ways[inst.slot as usize];
        }
    }

    /// Puts an engine in while the bank plays, in the place of the one for the same slot, or
    /// the same track and slot, if there is one: that one's notes end in a few milliseconds.
    /// What comes back is an engine that is out of use, or the new one if there is no room.
    /// Notes of a track that gets its first engine of its own end on the slot's, which goes on.
    /// Set the paths before it ([`set_paths`](Self::set_paths)). Allocation-free.
    pub fn attach(&mut self, engine: CellEngine) -> Option<CellEngine> {
        let mut engine = engine.0;
        let (track, slot) = (engine.own, engine.slot);
        let now = if track == NONE {
            self.index_of(slot)
        } else {
            self.own_index(track as usize, slot)
        };
        let mut all = self.instruments.iter();
        let free = all.position(|inst| inst.leaving.is_some_and(|left| left <= 0.0));
        if free.is_none() && self.instruments.len() == self.instruments.capacity() {
            return Some(CellEngine(engine));
        }
        if let Some(now) = now {
            let old = &mut self.instruments[now];
            old.leaving = Some(old.awake as u8 as f32);
            // It is no slot's any more: nothing finds it.
            old.slot = 0;
            for owner in &mut self.owner {
                if owner.is_some_and(|(i, _)| i as usize == now) {
                    *owner = None;
                }
            }
            if self.preview == Some(now as u16) {
                self.preview = None;
            }
        }
        engine.engine.set_voice_capture(self.capture);
        (engine.strip, engine.fader_tracks) = if track != NONE {
            (track, 0)
        } else {
            self.ways[slot as usize]
        };
        let (at, out) = match free {
            Some(at) => (
                at,
                Some(std::mem::replace(&mut self.instruments[at], engine)),
            ),
            None => {
                self.instruments.push(engine);
                (self.instruments.len() - 1, None)
            }
        };
        if track == NONE {
            self.slot_map[slot as usize] = at as u16 + 1;
        } else {
            self.own_map[track as usize * (SLOTS + 1) + slot as usize] = at as u16 + 1;
        }
        out.map(CellEngine)
    }

    /// Whether the slot's patch has a `playing`, so that the sequencer has to keep what a note
    /// was struck with apart from its level.
    pub fn has_law(&self, slot: u8) -> bool {
        let mut all = self.instruments.iter().filter(|i| !i.past);
        slot != 0 && all.any(|i| i.slot == slot && i.law.is_some())
    }

    /// The engines there are, those that fade out included.
    pub fn engines(&self) -> usize {
        self.instruments.len()
    }

    /// The engine a track of cells plays a slot on, if nobody else does.
    fn only_for(&mut self, track: usize, slot: u8) -> Option<&mut Box<Instrument>> {
        let index = self.index_for(track, slot as usize)?;
        let inst = &mut self.instruments[index];
        (inst.only_track() == Some(track)).then_some(inst)
    }

    /// A lane has a parameter of a track's engine at this place in this block.
    pub(super) fn rule_param(&mut self, track: usize, lane: &ParamLane, at: f32) {
        if let Some(inst) = self.only_for(track, lane.slot).filter(|i| i.awake) {
            inst.moved.rule(&mut inst.engine, lane, at);
        }
    }

    /// Moves the parameters the lanes hold, once they all have been told.
    pub(super) fn run_params(&mut self) {
        for inst in &mut self.instruments {
            if inst.awake && !inst.moved.is_empty() {
                let ran = inst.ran;
                inst.moved.run(&mut inst.engine, !ran);
            }
        }
    }

    /// Adds what else sounds on a track (the notes of a clip, keys) to its level and, while the
    /// scopes are on, to its scope.
    pub(super) fn add_to_track(
        &mut self,
        track: usize,
        left: &[f32; BLOCK],
        right: &[f32; BLOCK],
        level: f32,
    ) {
        if let Some(peak) = self.peaks.get_mut(track) {
            *peak = peak.max(level);
        }
        if self.capture && track < MAX_TRACKS {
            let scope = &mut self.scope[track * BLOCK..][..BLOCK];
            for (i, x) in scope.iter_mut().enumerate() {
                *x += 0.5 * (left[i] + right[i]);
            }
        }
    }

    /// The loudest sample of each track in the last block, before its strip and its chain.
    pub(super) fn bare_peaks(&self) -> &[f32; MAX_TRACKS] {
        &self.bare_peaks
    }

    /// Adds what else sounds on a track to that.
    pub(super) fn add_bare_peak(&mut self, track: usize, level: f32) {
        if let Some(peak) = self.bare_peaks.get_mut(track) {
            *peak = peak.max(level);
        }
    }

    /// The tracks and slots of `paths` that should have an engine to themselves and have
    /// none here.
    pub fn lacks<'a>(&'a self, paths: &'a CellPaths) -> impl Iterator<Item = (u8, u8)> + 'a {
        let missing = |&(track, slot): &(u8, u8)| self.own_index(track as usize, slot).is_none();
        paths.own().iter().copied().filter(missing)
    }

    /// The sample rate the bank was built for.
    pub fn sample_rate(&self) -> f32 {
        self.rate as f32
    }

    /// How far ahead of the block being rendered the sequencer should run
    /// (see [`lead_frames`]).
    pub fn lead_frames(&self) -> u64 {
        self.lead
    }

    /// The output frame a song time falls on, as the sequencer's
    /// `frame_at`: the first frame at or after it.
    pub fn frame_at(&self, time: f64) -> u64 {
        (time * self.rate - 1e-6).ceil().max(0.0) as u64
    }

    // ---- queries -----------------------------------------------------------

    /// The slots that have an engine, in the order they were given.
    pub fn slots(&self) -> impl Iterator<Item = u8> + '_ {
        self.instruments.iter().map(|i| i.slot).filter(|s| *s != 0)
    }

    pub fn has_slot(&self, slot: u8) -> bool {
        self.index_of(slot).is_some()
    }

    /// The voices a slot plays with (not counting the preview voice).
    pub fn voice_count(&self, slot: u8) -> Option<usize> {
        self.index_of(slot).map(|i| self.instruments[i].n)
    }

    /// The slot's pool.
    pub fn pool(&self, slot: u8) -> Option<&Pool> {
        self.index_of(slot).map(|i| &self.instruments[i].pool)
    }

    /// The slot's mixer volume (the target of its glide).
    pub fn slot_volume(&self, slot: u8) -> Option<f32> {
        self.index_of(slot).map(|i| self.instruments[i].slot_volume)
    }

    /// The events a voice's lane has not played yet. `voice` `voice_count(slot)`
    /// is the preview voice. The gain lane holds the note's own level: what
    /// the engine hears is `min(1, level * slot volume)`.
    pub fn voice_events(&self, slot: u8, voice: usize, lane: LaneKind) -> &[Ev] {
        let Some(i) = self.index_of(slot) else {
            return &[];
        };
        let Some(voice) = self.instruments[i].voices.get(voice) else {
            return &[];
        };
        match lane {
            LaneKind::Gate => voice.gate.pending(),
            LaneKind::Pitch => voice.pitch.pending(),
            LaneKind::Gain => voice.gain.pending(),
            LaneKind::Macro(m) => voice.macros.get(m as usize).map_or(&[], |l| l.pending()),
        }
    }

    /// The global volume's waiting events.
    pub fn master_events(&self) -> &[Ev] {
        self.master.pending()
    }

    /// The voice a track's last note started, as `(slot, voice)`: what its
    /// next note or key-off releases (see [`command`](Self::command)).
    pub fn owner_of(&self, track: usize) -> Option<(u8, usize)> {
        let (i, v) = (*self.owner.get(track)?)?;
        Some((self.instruments[i as usize].slot, v as usize))
    }

    /// What the pool did for the last note-on or retrigger.
    pub fn last_note(&self) -> Option<NoteRecord> {
        self.last_note
    }

    /// Notes (note-ons and retriggers) the bank has started so far.
    pub fn notes_started(&self) -> u64 {
        self.notes_started
    }

    /// The voice of `slot` a track's pitch, volume and pan commands go to.
    pub fn last_voice_of(&self, slot: u8, track: usize) -> Option<usize> {
        let i = self.index_of(slot)?;
        match *self.instruments[i].last_voice.get(track)? {
            NONE => None,
            v => Some(v as usize),
        }
    }

    /// How many voices the slot's engine renders just now (tests and tools).
    pub fn running_voices(&self, slot: u8) -> Option<usize> {
        let inst = &self.instruments[self.index_of(slot)?];
        Some(
            (0..=inst.n)
                .filter(|&v| inst.engine.voice_active(v))
                .count(),
        )
    }

    /// Whether the slot's engine is running (not asleep).
    pub fn is_awake(&self, slot: u8) -> bool {
        self.index_of(slot)
            .is_some_and(|i| self.instruments[i].awake)
    }

    /// Blocks of silence after which the slot's engine sleeps.
    pub fn tail_blocks(&self, slot: u8) -> Option<u32> {
        self.index_of(slot).map(|i| self.instruments[i].tail_blocks)
    }

    /// The lane overflows over every lane of the bank (events that arrived at
    /// a full lane): 0 in any song the bank is meant to play.
    pub fn lane_overflows(&self) -> u32 {
        let mut total = self.master.overflows();
        for inst in &self.instruments {
            for v in &inst.voices {
                total += v.gate.overflows() + v.pitch.overflows() + v.gain.overflows();
                total += v.struck.overflows();
                total += v.macros.iter().map(|l| l.overflows()).sum::<u32>();
            }
        }
        total
    }

    fn index_of(&self, slot: u8) -> Option<usize> {
        match *self.slot_map.get(slot as usize)? {
            0 => None,
            i => Some(i as usize - 1),
        }
    }

    /// The engine a track has to itself for a slot.
    fn own_index(&self, track: usize, slot: u8) -> Option<usize> {
        if track >= MAX_TRACKS || slot as usize > SLOTS {
            return None;
        }
        match *self.own_map.get(track * (SLOTS + 1) + slot as usize)? {
            0 => None,
            i => Some(i as usize - 1),
        }
    }

    /// The engine a track's cells play a slot on.
    fn index_for(&self, track: usize, slot: usize) -> Option<usize> {
        let slot = u8::try_from(slot).ok()?;
        let own = self.own_index(track, slot);
        own.filter(|&i| !self.instruments[i].past)
            .or_else(|| self.index_of(slot))
    }

    // ---- commands ----------------------------------------------------------

    /// Takes one command of the sequencer for the block starting at `head`
    /// (the first frame not rendered yet); its time becomes a frame at or after
    /// `head`. A command for a slot with no engine, an instrument id no slot
    /// has (`ctx.instrument` 0), or a track past 32 is dropped, as the DAW
    /// drops a command for an instrument it has no patch for.
    ///
    /// * **Note on / retrigger**: the track's previous voice (its owner, on any
    ///   instrument, and the one it last started on this instrument) has its gate
    ///   dropped 5 ms before and is released, never cut: its tail rings on. The
    ///   note takes the pool's voice; a voice taken while still held gets a
    ///   gate pulse (down at the note, up 5 ms later) unless the instrument is
    ///   mono with a glide. Pitch and level are written at the note's frame.
    /// * **Note off**: releases the voice the track owns, on whatever
    ///   instrument it is and whatever instrument the row names (the row may
    ///   name an instrument with no engine, or none). A track that owns none
    ///   releases the voice it last started on the instrument the row names; with
    ///   neither, nothing happens.
    /// * **Pitch, volume, pan**: the voice the track last started on the row's
    ///   instrument; none, dropped. A glide starts at the command's frame
    ///   from the lane's value there and ends at its `until`.
    /// * **Macro**: every voice of the instrument, the preview voice too, on the slot's
    ///   engine and on those tracks have to themselves for it.
    ///
    /// **The DAW's stale owner is kept.** When the pool takes a voice from a
    /// track that still holds it, that track keeps "owning" the voice (the DAW's
    /// `trackVoiceOwner` is not cleared by the steal): its next note-on or key-off
    /// releases the voice while it plays for another track. Only its pitch,
    /// volume and pan commands are cut off (the voice is no longer its last
    /// voice). Songs written in the DAW were tuned by ear to that.
    pub fn command(&mut self, head: u64, ctx: &NativeCtx, command: &NativeCommand) {
        let slot = ctx.instrument as usize;
        if ctx.track >= MAX_TRACKS {
            return;
        }
        let track = ctx.track;
        let frame = self.frame_at(ctx.time).max(head);
        // A key-off asks the track who owns it before it looks at the row's
        // instrument (which may name no engine, or none at all).
        if let NativeCommand::NoteOff { .. } = *command {
            self.note_off(head, frame, track, slot);
            return;
        }
        if slot == 0 || slot > SLOTS {
            return;
        }
        let Some(ii) = self.index_for(track, slot) else {
            return;
        };
        match *command {
            NativeCommand::NoteOn {
                velocity,
                frequency,
                ..
            }
            | NativeCommand::Retrigger {
                velocity,
                frequency,
                ..
            } => {
                self.note_on(head, frame, ii, track, frequency, velocity as f32 / 127.0);
            }
            NativeCommand::NoteOff { .. } => {}
            NativeCommand::Pitch { frequency, end, .. } => {
                let until = match end {
                    PitchEnd::Step => None,
                    PitchEnd::Exponential { until } => Some(self.frame_at(until)),
                };
                let ii = self.sounding_on(ii, track, slot);
                let inst = &mut self.instruments[ii];
                let Some(voice) = last_voice(inst, track) else {
                    return;
                };
                let hz = inst.tuned(frequency);
                let lane = &mut inst.voices[voice].pitch;
                match until {
                    Some(until) if until > frame => {
                        // Glide from where the pitch is now: from the event the
                        // row's first tick wrote at this frame, if there is one.
                        if !lane.has_event_at(frame) {
                            lane.set(frame, lane.value_at(frame));
                        }
                        lane.exp_to(until, hz);
                    }
                    _ => lane.set(frame, hz),
                }
                inst.wake();
            }
            NativeCommand::Volume { volume, end } => {
                let until = match end {
                    VolumeEnd::Linear { until } => Some(self.frame_at(until)),
                    _ => None,
                };
                let anchor = self.ramp_anchor;
                let ii = self.sounding_on(ii, track, slot);
                let inst = &mut self.instruments[ii];
                let Some(voice) = last_voice(inst, track) else {
                    return;
                };
                let lane = &mut inst.voices[voice].gain;
                let g = volume.clamp(0.0, 1.0) as f32;
                match end {
                    VolumeEnd::Step => {
                        lane.cancel_from(frame);
                        lane.set(frame, g);
                    }
                    VolumeEnd::FromPrevious => {
                        lane.cancel_from(frame);
                        // The DAW ramps from the previous event whatever its age; a
                        // ramp between two equal levels is a step to the ear, so it
                        // is written as the DAW writes it, and a longer one is held
                        // back to a step (the module docs).
                        if frame.saturating_sub(lane.last_event_frame()) <= anchor
                            || lane.value_at(frame) == g
                        {
                            lane.linear_to(frame, g);
                        } else {
                            lane.set(frame, g);
                        }
                    }
                    VolumeEnd::Linear { .. } => match until {
                        Some(until) if until > frame => {
                            let here = lane.value_at(frame);
                            lane.cancel_from(frame.saturating_add(1));
                            if !lane.has_event_at(frame) {
                                lane.set(frame, here);
                            }
                            lane.linear_to(until, g);
                        }
                        _ => {
                            lane.cancel_from(frame);
                            lane.set(frame, g);
                        }
                    },
                }
                inst.wake();
            }
            NativeCommand::Pan { pan } => {
                let ii = self.sounding_on(ii, track, slot);
                let inst = &mut self.instruments[ii];
                let Some(voice) = last_voice(inst, track) else {
                    return;
                };
                inst.voices[voice].macros[0].set(frame, ((pan + 1.0) / 2.0).clamp(0.0, 1.0) as f32);
                inst.wake();
            }
            NativeCommand::Macro { index, value, ramp } => {
                let m = index as usize;
                if m >= MACROS {
                    return;
                }
                let glide = ramp.map(|g: MacroGlide| (self.frame_at(g.until), g));
                let ours = |inst: &&mut Box<Instrument>| inst.slot as usize == slot;
                for inst in self.instruments.iter_mut().filter(ours) {
                    for voice in &mut inst.voices {
                        set_macro(&mut voice.macros[m], frame, value, glide);
                    }
                    inst.wake();
                }
            }
            NativeCommand::EnvelopePosition { .. } => {}
        }
    }

    /// The engine a track's last note on a slot is on: the one it plays (`ii`), or the other
    /// while a note from before it changed between its own and the slot's still sounds there.
    fn sounding_on(&self, ii: usize, track: usize, slot: usize) -> usize {
        if self.instruments[ii].last_voice[track] != NONE {
            return ii;
        }
        let holds = |i: &usize| self.instruments[*i].last_voice[track] != NONE;
        let other = self.other_index(ii, track, slot as u8);
        other.filter(holds).unwrap_or(ii)
    }

    /// The slot's engine for a track's own, and the other way round.
    fn other_index(&self, ii: usize, track: usize, slot: u8) -> Option<usize> {
        if self.instruments[ii].own != NONE {
            self.index_of(slot)
        } else {
            self.own_index(track, slot)
        }
    }

    /// The volume column says anew what the note a track holds is struck with, for a slot
    /// whose patch has a law for it. (The tone stays: a voice is struck once.)
    pub fn velocity(&mut self, head: u64, ctx: &NativeCtx, velocity: f64) {
        let slot = ctx.instrument as usize;
        if ctx.track >= MAX_TRACKS || slot == 0 || slot > SLOTS {
            return;
        }
        let Some(ii) = self.index_for(ctx.track, slot) else {
            return;
        };
        let frame = self.frame_at(ctx.time).max(head);
        let ii = self.sounding_on(ii, ctx.track, slot);
        let inst = &mut self.instruments[ii];
        if let (Some(voice), Some(_)) = (last_voice(inst, ctx.track), inst.law) {
            inst.voices[voice].struck.set(frame, velocity as f32);
            inst.wake();
        }
    }

    fn note_on(
        &mut self,
        head: u64,
        frame: u64,
        ii: usize,
        track: usize,
        frequency: f64,
        level: f32,
    ) {
        let gate_at = frame.saturating_sub(self.gate_lead).max(head);

        // The voice the track owns (on any instrument) is released, never cut.
        let mut released = [NONE; 2];
        if let Some((oi, ov)) = self.owner[track].take() {
            self.instruments[oi as usize].release(ov as usize, gate_at);
            if oi as usize == ii {
                released[0] = ov;
            }
        }
        let pulse_len = self.gate_lead;
        let inst = &mut self.instruments[ii];
        // And the one it last started on this instrument (a mono glide keeps it).
        let previous = inst.last_voice[track];
        if previous != NONE && !(inst.portamento && inst.n <= 1) {
            inst.release(previous as usize, gate_at);
            released[1] = previous;
        }

        let allocation = inst.pool.allocate(frame);
        let v = allocation.voice;
        inst.pool.mark_active(v, frame);
        // The gate is dropped a gate lead before the note so the envelope starts
        // again; a note that cannot have that gap pulses the gate (down at the
        // note, up a gate lead later) instead:
        // * a voice taken while still held (unless a mono glide plays legato);
        // * a voice this note's own track released, when the note is too close to
        //   `head` for the release to come a gate lead before it (a command that
        //   arrives late);
        // * a voice whose gate a transport cut dropped at `head` less than a gate
        //   lead ago: the sequencer's first row after a Play or a Seek lands on
        //   `head` itself (the DAW's cut comes its whole look-ahead before its
        //   first row), and the note would erase the gate-low at its own frame.
        let pulse = (allocation.stolen_held && (inst.n > 1 || !inst.portamento))
            || (released.contains(&(v as u8)) && frame < gate_at.saturating_add(pulse_len))
            || frame < inst.voices[v].cut_until;
        let hz = inst.tuned(frequency);
        let voice = &mut inst.voices[v];
        voice.gate.cancel_from(frame);
        if pulse {
            voice.gate.set(frame, 0.0);
            voice.gate.set(frame.saturating_add(pulse_len), 1.0);
        } else {
            voice.gate.set(frame, 1.0);
        }
        voice.pitch.cancel_from(frame);
        voice.pitch.set(frame, hz);
        voice.gain.cancel_from(frame);
        if inst.law.is_some() {
            voice.struck.cancel_from(frame);
            voice.struck.set(frame, level);
            voice.gain.set(frame, 1.0);
        } else {
            voice.gain.set(frame, level);
        }
        voice.start_note_at(frame, track as u8, level.min(1.0));

        // The voice is this track's now and no other track's last voice (the DAW's
        // `setLastVoiceForTrack`). The track it was stolen from KEEPS it as its owner:
        // that is the DAW's stale `trackVoiceOwner` (RECONCILED R12), reproduced on
        // purpose. That track's next note-on or key-off releases this voice while it
        // plays for another track; songs written in the DAW were tuned by ear to it
        // (n03's mono chord, b04 at 0.48 s: the fixtures hold the DAW to it).
        for (t, last) in inst.last_voice.iter_mut().enumerate() {
            if t != track && *last == v as u8 {
                *last = NONE;
            }
        }
        inst.last_voice[track] = v as u8;
        let slot = inst.slot;
        // What is left of a note on the track's other engine is behind the track now.
        if let Some(other) = self.other_index(ii, track, slot) {
            let left = std::mem::replace(&mut self.instruments[other].last_voice[track], NONE);
            if left != NONE {
                self.instruments[other].release(left as usize, gate_at);
            }
        }
        self.notes_started += 1;
        self.last_note = Some(NoteRecord {
            slot,
            track: track as u8,
            voice: v as u8,
            frame,
            stolen_held: allocation.stolen_held,
            pulse,
        });
        self.owner[track] = Some((ii as u16, v as u8));
        self.instruments[ii].wake();
    }

    /// `dispatchNoteOffAtTime`: the voice the track owns, instrument and voice
    /// both; else the voice it last started on the instrument the row names
    /// (`slot`, 0 for none). The DAW's two other answers to a key-off nobody has a
    /// voice for (it releases voice number = track number, or cancels everything the
    /// instrument scheduled) are quirks and are not copied: nothing happens.
    fn note_off(&mut self, head: u64, frame: u64, track: usize, slot: usize) {
        let frame = frame.max(head);
        if let Some((oi, ov)) = self.owner[track].take() {
            let inst = &mut self.instruments[oi as usize];
            inst.release(ov as usize, frame);
            inst.last_voice[track] = NONE;
            return;
        }
        let Some(index) = self.index_for(track, slot) else {
            return;
        };
        let index = self.sounding_on(index, track, slot);
        let inst = &mut self.instruments[index];
        let voice = inst.last_voice[track];
        if voice != NONE {
            inst.release(voice as usize, frame);
            inst.last_voice[track] = NONE;
        }
    }

    /// The song looped to its start and every note is cut at `time`: every voice
    /// of every instrument (the idle ones too) is released, and the tracks'
    /// voices forgotten. The round robin carries on where it was.
    pub fn all_notes_off(&mut self, head: u64, time: f64) {
        let frame = self.frame_at(time).max(head);
        for inst in &mut self.instruments {
            for v in 0..inst.n {
                inst.release(v, frame);
            }
            inst.last_voice = [NONE; MAX_TRACKS];
            inst.wake();
        }
        self.owner = [None; MAX_TRACKS];
    }

    /// `Gxx` / `Hxy`: the song's global volume, 0..=1, from `time`.
    pub fn global_volume(&mut self, head: u64, time: f64, volume: f64) {
        let frame = self.frame_at(time).max(head);
        self.master.set(frame, volume as f32);
    }

    // ---- transport ---------------------------------------------------------

    /// Releases every voice at `head` (their tails ring on) and forgets what the
    /// tracks were playing; the pools start over at voice 0. The sound of a stop,
    /// after [`cancel_future`](Self::cancel_future).
    ///
    /// The gate-low lands on `head`. A voice that was gated remembers it for
    /// `gate_lead_frames`: the sequencer's first row after a Play or a Seek starts on
    /// `head` too, and a note on that voice then pulses its gate (a note that
    /// starts a gate lead or more after `head`, as it does when the host starts the
    /// sequencer that far ahead, has the gap and is not delayed).
    pub fn release_all(&mut self, head: u64) {
        let until = head.saturating_add(self.gate_lead);
        for inst in &mut self.instruments {
            for v in 0..inst.n {
                let voice = &mut inst.voices[v];
                voice.cut_until = if voice.gate.value_at(head) > 0.0 {
                    until
                } else {
                    0
                };
                voice.gate.set(head, 0.0);
            }
            inst.pool.clear_held(true);
            inst.last_voice = [NONE; MAX_TRACKS];
            inst.wake();
        }
        self.owner = [None; MAX_TRACKS];
    }

    /// Drops everything scheduled from `head` on (the look-ahead of a song that
    /// is stopped or moved) on every voice but the preview voices, and the
    /// global volume's.
    pub fn cancel_future(&mut self, head: u64) {
        for inst in &mut self.instruments {
            for v in 0..inst.n {
                let voice = &mut inst.voices[v];
                voice.gate.cancel_from(head);
                voice.pitch.cancel_from(head);
                voice.gain.cancel_from(head);
                voice.struck.cancel_from(head);
                for lane in &mut voice.macros {
                    lane.cancel_from(head);
                }
                voice.cancel_notes_from(head);
            }
            inst.wake();
        }
        self.master.cancel_from(head);
    }

    /// Puts every voice's macros back to the patch's own values at `head`, and
    /// the global volume to 1: the state a song starts from.
    pub fn reset_macros(&mut self, head: u64) {
        for inst in &mut self.instruments {
            let inst = &mut **inst;
            for voice in &mut inst.voices {
                for (m, lane) in voice.macros.iter_mut().enumerate() {
                    lane.cancel_from(head);
                    lane.set(head, inst.macro_base[m]);
                }
            }
            inst.wake();
        }
        self.master.cancel_from(head);
        self.master.set(head, 1.0);
    }

    /// Stop: [`cancel_future`](Self::cancel_future), then [`release_all`](Self::release_all).
    pub fn stop(&mut self, head: u64) {
        self.cancel_future(head);
        self.release_all(head);
    }

    /// Play or seek: a stop, and the macros and volume back to the start.
    pub fn restart(&mut self, head: u64) {
        self.stop(head);
        self.reset_macros(head);
    }

    // ---- mute and solo -----------------------------------------------------

    /// The tracks that are heard (bit `t` = track `t`; solo wins over mute in
    /// the host). A track that is not heard keeps playing underneath: its
    /// voices fade out over 64 samples and back in the same way.
    pub fn set_audible(&mut self, mask: u32) {
        self.audible = mask;
    }

    /// The notes that these tracks have started, or been given to start, are not heard any more,
    /// whether the track is or not. The next ones are.
    pub fn hush(&mut self, tracks: u32) {
        let ours = |track: u8| (track as usize) < MAX_TRACKS && tracks >> track & 1 == 1;
        for inst in &mut self.instruments {
            for voice in &mut inst.voices[..inst.n] {
                voice.hushed |= ours(voice.track);
                for note in &mut voice.rebinds[..voice.rebind_len] {
                    note.hushed |= ours(note.track);
                }
            }
        }
    }

    /// The tracks are at other places, and with them the voices they play and the engines they
    /// have to themselves. The engines that played for a track alone that is gone fade out where
    /// it was; its notes on others do in the block from `head` on, and are let go of behind it.
    /// Allocates nothing.
    pub fn move_tracks(&mut self, head: u64, moves: &TrackMoves) {
        self.own_map.fill(0);
        let faded = head + BLOCK as u64;
        for (i, inst) in self.instruments.iter_mut().enumerate() {
            let alone = if inst.own == NONE {
                inst.strip
            } else {
                inst.own
            };
            if inst.leaving.is_none() && moves.is_gone(alone) {
                if inst.own == NONE {
                    self.slot_map[inst.slot as usize] = 0;
                }
                inst.leaving = Some(inst.awake as u8 as f32);
                inst.slot = 0;
                for owner in &mut self.owner {
                    *owner = owner.filter(|(at, _)| *at as usize != i);
                }
                self.preview = self.preview.filter(|at| *at as usize != i);
            }
            inst.own = moves.to(inst.own);
            inst.strip = moves.to(inst.strip);
            inst.fader_tracks = moves.mask(inst.fader_tracks);
            moves.sort(&mut inst.last_voice);
            for v in 0..inst.n {
                // (The note it is about to start, if there is one, may be of another track.)
                let voice = &mut inst.voices[v];
                let waiting = voice.rebinds[..voice.rebind_len].last();
                if moves.is_gone(waiting.map_or(voice.track, |note| note.track)) {
                    voice.gate.cancel_from(faded);
                    inst.release(v, faded);
                }
                let voice = &mut inst.voices[v];
                voice.track = moves.to(voice.track);
                for note in &mut voice.rebinds[..voice.rebind_len] {
                    note.track = moves.to(note.track);
                }
                for track in &mut voice.seg_track[..voice.seg_len as usize] {
                    *track = moves.to(*track);
                }
            }
            if inst.own != NONE && inst.leaving.is_none() {
                self.own_map[inst.own as usize * (SLOTS + 1) + inst.slot as usize] = i as u16 + 1;
            }
        }
        for (strip, voices) in &mut self.ways {
            (*strip, *voices) = (moves.to(*strip), moves.mask(*voices));
        }
        moves.sort(&mut self.owner);
        self.hush(moves.left_over());
    }

    pub fn audible(&self) -> u32 {
        self.audible
    }

    // ---- preview -----------------------------------------------------------

    /// Plays `note` (MIDI, A4 = 69 = 440 Hz) at `velocity` (0..=1) on the preview
    /// voice of `slot`'s instrument from `head`, for `duration` frames (0: until
    /// [`preview_off`](Self::preview_off)); the preview that was sounding is
    /// released first. Not affected by mute, solo or the transport. `false`: no
    /// engine for the slot.
    pub fn preview_on(
        &mut self,
        head: u64,
        slot: u8,
        note: u8,
        velocity: f32,
        duration: u64,
    ) -> bool {
        let Some(ii) = self.index_of(slot) else {
            return false;
        };
        // A voice that is gated (or about to be) starts the new note with a pulse
        // so the envelope is retriggered; asked before the old preview is released.
        let busy = {
            let inst = &self.instruments[ii];
            inst.voices[inst.n].gate_on()
        };
        self.preview_off(head);
        let pulse = self.gate_lead;
        let inst = &mut self.instruments[ii];
        let hz = inst.tuned(440.0 * ((note as f64 - 69.0) / 12.0).exp2());
        let voice = &mut inst.voices[inst.n];
        voice.gate.cancel_from(head);
        let on_at = if busy {
            voice.gate.set(head, 0.0);
            pulse
        } else {
            0
        };
        voice.gate.set(head.saturating_add(on_at), 1.0);
        if duration > 0 {
            voice
                .gate
                .set(head.saturating_add(on_at).saturating_add(duration), 0.0);
        }
        voice.pitch.cancel_from(head);
        voice.pitch.set(head, hz);
        voice.gain.cancel_from(head);
        if inst.law.is_some() {
            voice.struck.cancel_from(head);
            voice.struck.set(head, velocity.clamp(0.0, 1.0));
            voice.gain.set(head, 1.0);
        } else {
            voice.gain.set(head, velocity.clamp(0.0, 1.0));
        }
        voice.track = NONE;
        voice.velocity = velocity.clamp(0.0, 1.0);
        inst.wake();
        self.preview = Some(ii as u16);
        true
    }

    /// Releases the preview note (if any) at `head`.
    pub fn preview_off(&mut self, head: u64) {
        if let Some(ii) = self.preview.take() {
            let inst = &mut self.instruments[ii as usize];
            let voice = &mut inst.voices[inst.n];
            voice.gate.cancel_from(head);
            voice.gate.set(head, 0.0);
            inst.wake();
        }
    }

    /// A preview voice is sounding: gated, or still above the audible level.
    pub fn preview_active(&self) -> bool {
        self.preview_peak > AUDIBLE
            || self
                .instruments
                .iter()
                .any(|inst| inst.voices[inst.n].gate_on())
    }

    // ---- edits -------------------------------------------------------------

    /// A live parameter edit of `slot`'s instrument (`SongControl::SetPatchParam`):
    /// `PATCH_GAIN` is the slot's **mixer volume** (0..=2, which the voices'
    /// level is multiplied by, gliding there in about 10 ms), `PATCH_MACRO0 + i` a
    /// macro's value on every voice from `head` (and the value a restart goes back
    /// to), anything else the engine's own `edit_param`. Allocation-free.
    ///
    /// The engines tracks have to themselves for the slot take it as well.
    pub fn edit_param(&mut self, head: u64, slot: u8, edit: ParamEdit) -> Result<(), EditError> {
        let mut answer = Err(EditError::UnknownNode);
        let ours = |inst: &&mut Box<Instrument>| slot != 0 && inst.slot == slot;
        for inst in self.instruments.iter_mut().filter(ours) {
            answer = Self::edit_instrument(inst, head, edit);
        }
        answer
    }

    fn edit_instrument(inst: &mut Instrument, head: u64, edit: ParamEdit) -> Result<(), EditError> {
        inst.wake();
        if edit.node == live::PATCH {
            if !edit.value.is_finite() {
                return Ok(());
            }
            match edit.param {
                live::PATCH_GAIN => {
                    inst.slot_volume = edit.value.clamp(0.0, 2.0);
                    return Ok(());
                }
                p if (live::PATCH_MACRO0..live::PATCH_MACRO0 + MACROS as u16).contains(&p) => {
                    let m = (p - live::PATCH_MACRO0) as usize;
                    let value = edit.value.clamp(0.0, 1.0);
                    inst.macro_base[m] = value;
                    // From `head` on; what the song has scheduled ahead (its own macro
                    // change a few ms later, the end of a glide) stays.
                    for voice in &mut inst.voices {
                        voice.macros[m].set(head, value);
                    }
                    inst.engine.set_macro_value(m, value);
                    return Ok(());
                }
                _ => {}
            }
        }
        if inst.moved.edit(&edit) {
            // A lane has it: this is what it goes back to.
            return Ok(());
        }
        inst.engine.edit_param(edit)
    }

    // ---- rendering ---------------------------------------------------------

    /// Says where the song's beat is in the block that is rendered next.
    pub fn set_beat(&mut self, beat: Beat) {
        self.beat = beat;
    }

    /// Renders the block of frames `head..head + 128`: every awake engine's lanes
    /// into its frame, the engine, the mix, the global volume. A block of
    /// silence for a song with no engine. Allocates nothing.
    pub fn render_block(&mut self, head: u64, left: &mut [f32; BLOCK], right: &mut [f32; BLOCK]) {
        self.render_engines(head, left, right, None, None);
        self.apply_song_volume(head, left, right);
    }

    /// [`render_block`](Self::render_block) with the tracks' strips: every track of cells on
    /// its path ([`set_paths`](Self::set_paths)), the sends, and the global volume over it
    /// all. The strips are written to the end of the block, and ready for the next after it.
    /// (A player that puts more through the strips than cells makes these steps itself.)
    pub fn render_tracks(
        &mut self,
        head: u64,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
        strips: &mut TrackStrips,
    ) {
        strips.fill_tracks(self.awake_tracks());
        self.render_engines(head, left, right, Some(strips), None);
        strips.run_sends(&self.beat, left, right);
        self.apply_song_volume(head, left, right);
        strips.next_block(self.sounding_tracks());
    }

    /// The tracks that have an engine awake through their strip or their voices, a bit each:
    /// their strips are read.
    pub fn awake_tracks(&self) -> u32 {
        let awake = self.instruments.iter().filter(|inst| inst.awake);
        awake.fold(0, |mask, inst| {
            mask | inst.fader_tracks | inst.strip_track()
        })
    }

    /// Those among them that something was heard of in the last block, or would have been with
    /// the fader up. (An engine is awake for some time after its last sound, and after every
    /// start and seek of the song, and a strip that glided then would let the first note through
    /// at the volume it had before.)
    pub fn sounding_tracks(&self) -> u32 {
        let awake = self.instruments.iter().filter(|inst| inst.awake);
        awake.fold(0, |mask, inst| {
            let strip = if inst.sounds() { inst.strip_track() } else { 0 };
            mask | strip | inst.voice_tracks() & inst.fader_tracks
        })
    }

    /// Every awake engine's block, over silence; of a track that has a chain, into that.
    pub(super) fn render_engines(
        &mut self,
        head: u64,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
        mut strips: Option<&mut TrackStrips>,
        mut chains: Option<&mut Chains>,
    ) {
        left.fill(0.0);
        right.fill(0.0);
        self.peaks = [0.0; MAX_TRACKS];
        self.bare_peaks = [0.0; MAX_TRACKS];
        self.preview_peak = 0.0;
        if self.capture {
            self.scope.fill(0.0);
        }
        let audible = self.audible;
        for inst in &mut self.instruments {
            let inst = &mut **inst;
            if !inst.awake {
                inst.ran = false;
                continue;
            }
            inst.fill_frame(head, audible, strips.as_deref());
            if inst.engine.has_macro_effects() {
                inst.tell_macros(strips.as_deref());
            }
            inst.frame.set_beat(self.beat);
            inst.ran = true;
            inst.engine
                .process_with_frame(&inst.frame, 1.0, &mut inst.left, &mut inst.right);
            if let Some(left) = &mut inst.leaving {
                for (l, r) in inst.left.iter_mut().zip(&mut inst.right) {
                    *left = (*left - inst.leave_step).max(0.0);
                    *l *= *left;
                    *r *= *left;
                }
                inst.awake = *left > 0.0;
            }
            let strip = strips
                .as_deref()
                .filter(|_| (inst.strip as usize) < MAX_TRACKS)
                .map(|strips| strips.strip(inst.strip as usize));
            let level = strip.map_or(1.0, |strip| strip.level_at(BLOCK - 1));
            let through = strip.is_some();
            let track = inst.strip as usize;
            // (Its level and its scope are those of what comes out of the chain.)
            let chained = through && chains.as_ref().is_some_and(|c| c.has_track(track));
            if self.capture && !chained {
                add_to_scopes(&mut self.scope, inst, strip);
            }
            // (Whether the engine sounds is asked before the strip: a fader that is down
            // does not end a note.)
            let sound = largest(&inst.left).max(largest(&inst.right));
            inst.loud = sound >= SILENCE;
            inst.note_bare_peaks(sound, strips.as_deref(), &mut self.bare_peaks);
            if let Some(chains) = chains.as_deref_mut().filter(|_| through) {
                chains.collect(track, inst.sends, &inst.left, &inst.right, sound);
            }
            if let Some(strips) = strips.as_deref_mut().filter(|_| through && !chained) {
                strips.place(track, inst.sends, &mut inst.left, &mut inst.right);
            }
            if !chained {
                for i in 0..BLOCK {
                    left[i] += inst.left[i];
                    right[i] += inst.right[i];
                }
            }
            // Who made the sound: per track, by the voices' own peaks.
            for (v, &p) in inst
                .engine
                .voice_peaks()
                .iter()
                .enumerate()
                .take(inst.n + 1)
            {
                if v == inst.n {
                    self.preview_peak = self.preview_peak.max(p * level);
                } else if chained {
                    continue;
                } else if let Some(slot) = self.peaks.get_mut(inst.voices[v].track as usize) {
                    *slot = slot.max(p * level);
                }
            }
            // An engine sleeps when nothing is gated and it has been silent for
            // longer than anything it could still ring with (a release, an echo).
            let gated = inst.voices.iter().any(Voice::gate_on);
            if gated || inst.loud {
                inst.quiet_blocks = 0;
            } else {
                inst.quiet_blocks += 1;
                if inst.quiet_blocks >= inst.tail_blocks {
                    inst.awake = false;
                    inst.quiet_blocks = 0;
                }
            }
        }
    }

    /// The song's volume (`Gxx`) over the block, scopes included.
    pub(crate) fn apply_song_volume(
        &mut self,
        head: u64,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
    ) {
        self.master.fill(head, &mut self.master_buf);
        if self.master_buf.iter().any(|&g| g != 1.0) {
            for i in 0..BLOCK {
                left[i] *= self.master_buf[i];
                right[i] *= self.master_buf[i];
            }
            if self.capture {
                // The song's volume is in the scopes as it is in the mix.
                for track in 0..MAX_TRACKS {
                    let scope = &mut self.scope[track * BLOCK..(track + 1) * BLOCK];
                    for (x, g) in scope.iter_mut().zip(&self.master_buf) {
                        *x *= g;
                    }
                }
            }
        }
    }

    /// Advances every lane past the block `head..head + 128` without running an
    /// engine: what [`render_block`](Self::render_block) does to the lanes, for a
    /// test or an offline tool that wants the schedule and not the sound. The
    /// engines do not move on, so a bank that is skipped is not rendered after.
    pub fn skip_block(&mut self, head: u64) {
        for inst in &mut self.instruments {
            for voice in &mut inst.voices {
                // The notes that start in the block have started.
                while voice.rebind_len > 0 && voice.rebinds[0].frame < head + BLOCK as u64 {
                    voice.adopt_oldest();
                }
                voice.gate.skip(head, BLOCK);
                voice.pitch.skip(head, BLOCK);
                voice.gain.skip(head, BLOCK);
                voice.struck.skip(head, BLOCK);
                for lane in &mut voice.macros {
                    lane.skip(head, BLOCK);
                }
            }
        }
        self.master.skip(head, BLOCK);
    }

    // ---- levels and scopes -------------------------------------------------

    /// Per track, the loudest of its voices in the last rendered block: after
    /// the voice's level, the slot volume and the mute fade, before the engine's
    /// effects (so a muted track reads 0 and the tail of a released voice still
    /// counts). Asleep engines read 0.
    pub fn track_peaks(&self) -> &[f32; MAX_TRACKS] {
        &self.peaks
    }

    /// The loudest preview voice in the last rendered block.
    pub fn preview_peak(&self) -> f32 {
        self.preview_peak
    }

    /// Turns the voice captures on or off (the buffers exist already: no allocation).
    /// While on, [`track_scope`](Self::track_scope) holds each track's last block (zeros
    /// until the first block rendered after the switch) and
    /// [`for_each_capture`](Self::for_each_capture) each voice's.
    pub fn set_capture(&mut self, on: bool) {
        self.capture = on;
        self.scope.fill(0.0);
        for inst in &mut self.instruments {
            inst.engine.set_voice_capture(on);
        }
    }

    /// What `track` sounded in the last rendered block, `BLOCK` mono samples: the mix of the
    /// voices that were playing for it (each `(l + r) / 2` of its output after its level, the
    /// slot volume and the mute fade, so a muted track is flat), times the song's volume,
    /// before the instruments' effects (which act on all of an instrument's voices together:
    /// a track cannot have its own share of a reverb). A voice belongs to the track whose
    /// note it is sounding, from that note's first frame: the note of another track that takes
    /// the voice (the pool steals it, or its own track's key-off frees it for the next) moves
    /// the voice's sound to that track at the note's frame, in the middle of a block if need
    /// be, and the old track's scope ends there (what the old note still sounds in the 5 ms
    /// its gate was low before the new note stays on the old track). The song's stale-owner
    /// quirk (a track whose voice was stolen still releases it, see [`command`](Self::command))
    /// moves no sound from one scope to another: the voice's release shows on the track that
    /// has the voice. A sleeping engine has no new sound: its tracks are flat. The preview
    /// has no scope. Empty before [`set_capture`](Self::set_capture)`(true)` and for a track
    /// that does not exist.
    pub fn track_scope(&self, track: usize) -> &[f32] {
        if !self.capture || track >= MAX_TRACKS {
            return &[];
        }
        &self.scope[track * BLOCK..(track + 1) * BLOCK]
    }

    /// Calls `f(track, samples)` for every voice of every awake engine, with the
    /// 128 mono samples (`(l + r) / 2` of its output after its gain) of the last
    /// rendered block; `track` is the one the voice last played for (`None`: no
    /// track yet, or the preview voice). An asleep engine has no new samples:
    /// it is skipped, and its tracks are silent. Nothing before
    /// [`set_capture`](Self::set_capture)`(true)`.
    pub fn for_each_capture(&self, mut f: impl FnMut(Option<u8>, &[f32])) {
        if !self.capture {
            return;
        }
        for inst in &self.instruments {
            if !inst.awake {
                continue;
            }
            for (v, voice) in inst.voices.iter().enumerate() {
                let track = (voice.track != NONE && v < inst.n).then_some(voice.track);
                f(track, inst.engine.voice_capture(v));
            }
        }
    }
}

fn largest(samples: &[f32; BLOCK]) -> f32 {
    samples.iter().fold(0.0, |top, x| x.abs().max(top))
}

/// Adds the pooled voices of an engine that has just rendered a block to the tracks'
/// scopes, each stretch of the block to the track whose note the voice was sounding, at the
/// level of the engine's strip if it goes through one.
fn add_to_scopes(scope: &mut [f32], inst: &Instrument, strip: Option<&Strip>) {
    for (v, voice) in inst.voices.iter().enumerate().take(inst.n) {
        let capture = inst.engine.voice_capture(v);
        if capture.len() < BLOCK {
            continue;
        }
        let segments = voice.seg_len as usize;
        for s in 0..segments {
            let from = voice.seg_at[s] as usize;
            let to = if s + 1 < segments {
                voice.seg_at[s + 1] as usize
            } else {
                BLOCK
            };
            let track = voice.seg_track[s] as usize;
            if let Some(dst) = scope.get_mut(track * BLOCK..(track + 1) * BLOCK) {
                for i in from..to {
                    dst[i] += capture[i] * strip.map_or(1.0, |strip| strip.level_at(i));
                }
            }
        }
    }
}

/// The voice a track's pitch, volume and pan commands go to.
fn last_voice(inst: &Instrument, track: usize) -> Option<usize> {
    match inst.last_voice[track] {
        NONE => None,
        v => Some(v as usize),
    }
}

/// A lane of a voice, for [`VoiceBank::voice_events`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneKind {
    Gate,
    Pitch,
    Gain,
    /// Macro 0..=3.
    Macro(u8),
}

// ============================================================================
// The sequencer's observer
// ============================================================================

/// A [`VoiceBank`] as the sequencer's observer for one block: what a host hands
/// `NativePlayer::advance_to` (`advance_to(head + 128 + lead, &mut sink)`).
/// `on_row` hears the rows (the host's position log).
pub struct BankSink<'a> {
    bank: &'a mut VoiceBank,
    head: u64,
    on_row: Option<&'a mut dyn FnMut(&RowInfo)>,
}

impl<'a> BankSink<'a> {
    /// A sink for the block starting at `head`.
    pub fn new(bank: &'a mut VoiceBank, head: u64) -> BankSink<'a> {
        BankSink {
            bank,
            head,
            on_row: None,
        }
    }

    /// Calls `f` for every row the sequencer starts.
    pub fn on_row(mut self, f: &'a mut dyn FnMut(&RowInfo)) -> BankSink<'a> {
        self.on_row = Some(f);
        self
    }
}

impl NativeObserver for BankSink<'_> {
    fn row(&mut self, info: &RowInfo) {
        if let Some(f) = self.on_row.as_mut() {
            f(info);
        }
    }

    fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
        self.bank.command(self.head, ctx, command);
    }

    fn velocity(&mut self, ctx: &NativeCtx, velocity: f64) {
        self.bank.velocity(self.head, ctx, velocity);
    }

    fn global_volume(&mut self, time: f64, volume: f64) {
        self.bank.global_volume(self.head, time, volume);
    }

    fn all_notes_off(&mut self, time: f64) {
        self.bank.all_notes_off(self.head, time);
    }
}
