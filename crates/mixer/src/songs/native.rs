//! The DAW's native synth songs (`.cmod`) under live control: a [`SongPlayer`] over the
//! tracker's sequencer ([`NativePlayer`]) and the synth voice bank ([`VoiceBank`]).
//!
//! The sequencer says, in song seconds, what each track's voice is told to do; the bank turns
//! that into per-sample automation of one synth engine per instrument. This adapter runs them
//! in step with the audio: before each block of 128 frames the sequencer is advanced to
//! `head + 128 + LEAD` (`LEAD` is [`VoiceBank::lead_frames`], about 20 ms), its commands land in
//! the bank's lanes, and the bank renders the block. What the host sees is read from where the
//! audio is, not from where the sequencer is: a log of the rows the sequencer started gives
//! [`status`](SongPlayer::status) the row that is being heard (`played`, the frames handed
//! out), so the look-ahead is invisible.
//!
//! # Channels, levels, preview
//!
//! The channels are the song's tracks (at most 32; a song with more plays the first 32, see
//! [`native_warnings`]). `levels` are each track's loudest voice in the last block (after the
//! voice's gain, the slot volume and the mute fade, before the engine's effects, falling 24 dB a
//! second; a track that is muted, or that a solo leaves out, reads 0), then the preview's. The **preview** (`PreviewOn { instrument, note, velocity,
//! duration }`) is a voice of its own on that instrument's engine, over a stopped or a playing
//! song, whatever is muted; a note is MIDI, 69 is A4. An instrument the song has no engine for
//! (nothing plays it, and the build was not asked for it: `NativeBuild::extra_slots`) cannot be
//! previewed until an update asks for the slot ([`SongFollow`](super::SongFollow)).
//!
//! # Clips, lanes, strips
//!
//! The notes and lanes of a track's clips, and keys played on it, are the [`Deck`]'s: they play
//! by the same rows as the cells, on engines the track has for itself, and what comes out goes
//! through the track's strip with the sound of its cells (on the path
//! [`native_strips`](super::native_strips) finds for it), into the reverb and the chorus, the
//! song's volume (`Gxx`) and at the end its output stage, if the song has one
//! (`Studio::output`). Levels and scopes are behind the strips. A song that has none of it
//! plays as it always did, to the sample, until it is given some.
//!
//! # Recordings and the computer's input
//!
//! What was sung or played into the song ([`AudioPlay`]) is heard by the patch of its track, whose
//! `audio_input` nodes are given it, and goes through that patch, the strip and the lanes as a
//! note does ([`Tape`](super::native_tape::Tape)). So is what comes in just now
//! ([`hear`](SongPlayer::hear)), on the tracks that monitor it ([`LiveControl::Monitor`]), whether
//! the song plays or not. With blocks of 128 frames, a browser's, it is not a frame late in here;
//! with others by up to 127 ([`Ear`]).
//!
//! # Blocks
//!
//! What all those need while the song plays is delivered in finished blocks
//! ([`deliver`](NativeSongPlayer::deliver)) and plain controls
//! ([`live`](NativeSongPlayer::live)). The metronome is behind everything, and heard by nobody
//! but who listens here: no level, no scope and no recording of the song has it.
//!
//! # Scopes
//!
//! `SongControl::Scopes(true)` switches the voices' captures on ([`VoiceBank::set_capture`]):
//! each track's scope is the mix of the voices that play for it ([`VoiceBank::track_scope`]:
//! mono, after the voice's level, the slot volume, the mute fade and the song's volume, before
//! the instrument's effects, which act on all its voices together), summed over every
//! instrument's engine; a sleeping engine adds silence and a muted track is flat. A voice shows
//! on the track whose note it sounds from that note's first frame (see `track_scope` for the
//! stolen voice and the stale-owner quirk). The preview has no scope. They cost nothing while
//! off and change no sample of the audio when on; the frames a scope returns are the ones the
//! last `render` handed out (a sound heard is the sound drawn), and the frames rendered before
//! the switch read flat.
//!
//! # Transport
//!
//! * **Stop** rewinds to the row being *heard*, not the row the sequencer has reached, so `Play`
//!   resumes there and no row of the look-ahead is skipped. The voices are released (their
//!   tails ring on), the look-ahead is dropped, a previewed note goes on.
//! * **Seek** moves to a row from a clean state, whether playing or stopped; out of range
//!   clamps. **Play** starts from the position (a song that has come to its end starts from the
//!   top); the macros start from the patch's own values at every `Play` and `Seek`.
//! * The first row of a `Play` or `Seek` starts on the frame the transport cut at, so a voice
//!   that was sounding pulses its gate for that first note (5 ms).
//! * **Looped.** The sequencer follows the host's `looped` (`SongOptions::looped`, then
//!   `SongControl::Looped` through [`SongPlayer::set_looped`]), so a song that is not looped
//!   ends where the DAW's loop-off ends it: at the end of the order list, at a `Dxx` out of the
//!   last pattern, at a `Bxx` out of the last pattern to itself or earlier, or at a `Bxx` past
//!   the end (which ends a looped song too). The voices are released there and
//!   [`ended`](SongPlayer::ended) turns true (a controlled song then stops at the top, looped or
//!   not); an uncontrolled song (`stopped` false when it was opened) rings its tails out first: up
//!   to 4 seconds, or the longest release plus effect tail of its instruments, if that is shorter,
//!   and its voice ends then, looped or not ([`finished`](SongPlayer::finished)).
//!   `status().playing` is false from the end on. Turning `Looped` off after the sequencer has
//!   already wrapped inside its look-ahead ends the song at the first wrap the audio has not
//!   reached, whichever round that is: what the next round had scheduled is dropped before it is
//!   heard (and turning `Looped` on again does not bring it back).
//!
//! # Live edits
//!
//! Live (allocation-free): `SetCell` (see [`SongCell`](crate::song::SongCell) for the
//! packing; a cell the song reaches after its edit plays as edited, one inside the look-ahead
//! of about 20 ms plays as it was; on a song whose order list is longer than
//! [`LIVE_CELL_MAX_ORDER_ROWS`] rows the edit is ignored), `SetPatchParam` (the instrument's slot volume,
//! `ParamEdit { node: PATCH, param: PATCH_GAIN }`; a macro's value; any parameter of the
//! patch), `Timing` (the next row's tempo and speed, a "set now" override), clips, lanes and
//! strips, mute and solo, loops, preview, the transport. The rest is an update: a pattern's rows,
//! the order list or pattern list, tracks added or removed, interpolation ranges, a patch's
//! structure, slot assignments, the document's own tempo, a cell or a clip whose instrument has
//! no engine yet, a cell the list is too long for. What the edited song needs is built off the
//! audio thread and handed in while the song plays ([`SongFollow`](super::SongFollow),
//! [`deliver`](NativeSongPlayer::deliver)).
//!
//! # Compatibility with the DAW
//!
//! The sequencer and the bank are held against the DAW's own event streams and song bank (see
//! `cubed_tracker::native` and `native_bank`). Pitch is equal temperament: the DAW played MIDI
//! 59 (B-3) and every higher note at 245.22 Hz, a bug of its Amiga period model since fixed
//! (`NativeBuild::daw_pitch` plays the old numbers, for comparison).

use std::sync::Arc;

use cubed_dsp::{Beat, BeatClock};
use cubed_tracker::native::{
    read_cmod, unpack, NativeCommand, NativeCtx, NativeObserver, NativePlayer, NativeProgram,
    NativeSong, Note, Output, PackedCell, RowInfo, SongTimes, VolumeEnd, MAX_TRACKS,
};
use cubed_tracker::Loop;

use super::native_audio::AudioPlay;
use super::native_bank::{set_macro, BankSink, NativeBuild, VoiceBank, BLOCK, SLOTS};
use super::native_chain::{chain_plans, Chains, ChainsGiven, Now};
use super::native_click::{Click, CountIn};
use super::native_compare::Compare;
use super::native_deck::{Block, Deck, KitCell};
use super::native_live::{LiveControl, SongData, SongProgram};
use super::native_meters::Meters;
use super::native_moves::TrackMoves;
use super::native_play::{SongNeeds, SongPlay};
use super::native_rows::{RowSpans, TICKS_PER_ROW};
use super::native_strips::{SongSends, TrackStrips};
use super::player::{PlayerSong, SongPlayer};
use super::SongOptions;
use crate::ear::Ear;
use crate::midi::master::Master;
use crate::song::{SongControl, SongLoop, SongStatus, MAX_COUNT_IN, SONG_MAX_CHANNELS};
use crate::song_meters::MeterCells;
use crate::source::Source;

/// Rows the position log remembers (the rows the sequencer started that are not yet
/// behind the audio: a handful, even at speed 1 and 255 bpm).
const LOG_ROWS: usize = 128;
/// A channel's level falls this many dB a second.
const LEVEL_FALL_DB: f32 = 24.0;
/// A level under this (-60 dB) reads 0.
const LEVEL_FLOOR: f32 = 1e-3;
/// An uncontrolled song rings its tails out for this long at most after its last row.
const MAX_TAIL_SECONDS: f64 = 4.0;
/// With effects of its own, for this long: an echo may be two seconds long.
const CHAIN_TAIL_SECONDS: f64 = 12.0;
/// Frames of each track's recent sound the player keeps for its scope: four blocks, so a
/// chunk of up to 256 frames still has its start whatever part of the staged block was
/// handed out. A power of two (a ring indexed by frame).
const SCOPE_RING: usize = 4 * BLOCK;
/// The most frames one `scope` call can return: the ring less the staged block.
const SCOPE_MAX: usize = SCOPE_RING - BLOCK;

/// The most rows a live `SetCell` is taken on: past this many rows of order list (every row of
/// every order position: `NativeProgram::order_rows`) the adapter ignores the edit and the host
/// updates the song instead. An edit re-walks those rows (the tone-portamento pass), about a
/// microsecond for every thousand in a release build: 0.25 ms at this limit, a tenth of a 128-frame
/// block. Songs are a few hundred rows (the DAW's own 15 here: 64 to 512); the Studio's cap of 4096
/// orders of 64 rows is under it. A host that sends cell edits compares its own song with it (the
/// rows of its order list) before it sends one.
pub const LIVE_CELL_MAX_ORDER_ROWS: usize = 256 * 1024;

/// Where the song is at a frame: a row the sequencer started, with what governed it.
#[derive(Clone, Copy, Debug, Default)]
struct Mark {
    /// The frame the row starts at.
    frame: u64,
    order: u16,
    /// The pattern's index in the program.
    pattern: u16,
    row: u16,
    speed: u8,
    tempo: u16,
    /// Rows started up to and including this one.
    rows: u32,
}

/// The rows the sequencer started that the audio has not outrun, newest last (a ring: it
/// never allocates, and forgets what it cannot need).
struct PositionLog {
    marks: [Mark; LOG_ROWS],
    len: usize,
    next: usize,
}

impl PositionLog {
    fn new() -> PositionLog {
        PositionLog {
            marks: [Mark::default(); LOG_ROWS],
            len: 0,
            next: 0,
        }
    }

    fn clear(&mut self) {
        self.len = 0;
    }

    fn push(&mut self, mark: Mark) {
        self.marks[self.next] = mark;
        self.next = (self.next + 1) % LOG_ROWS;
        self.len = (self.len + 1).min(LOG_ROWS);
    }

    /// The rows are of another program now (see [`RowSpans::relabel`]).
    fn relabel(&mut self, mut place: impl FnMut(u16, u16) -> (u16, u16)) {
        for back in 0..self.len {
            let mark = &mut self.marks[(self.next + LOG_ROWS - 1 - back) % LOG_ROWS];
            (mark.order, mark.pattern) = place(mark.order, mark.pattern);
        }
    }

    /// The newest row that starts at or before `frame`.
    fn at(&self, frame: u64) -> Option<Mark> {
        (0..self.len)
            .map(|back| self.marks[(self.next + LOG_ROWS - 1 - back) % LOG_ROWS])
            .find(|mark| mark.frame <= frame)
    }
}

/// Wraps the log remembers: a round is at least a tick long (about 10 ms at the fastest), so the
/// look-ahead (about 25 ms) holds three at most.
const LOG_WRAPS: usize = 4;

/// The frames at which the sequencer wrapped a looped song back to its top, newest last: the
/// ones the bank has not rendered yet are what a late `Looped(false)` has to cut the next round
/// off at. (The sequencer's own `wrapped_at` is the first wrap since the transport started, which
/// is no use from the second round on.)
struct WrapLog {
    frames: [u64; LOG_WRAPS],
    len: usize,
}

impl WrapLog {
    fn new() -> WrapLog {
        WrapLog {
            frames: [0; LOG_WRAPS],
            len: 0,
        }
    }

    fn clear(&mut self) {
        self.len = 0;
    }

    fn push(&mut self, frame: u64) {
        if self.len == LOG_WRAPS {
            self.frames.copy_within(1.., 0);
            self.len -= 1;
        }
        self.frames[self.len] = frame;
        self.len += 1;
    }

    /// The first wrap at or after `head`, the first frame the bank has not rendered: the end of
    /// the round that is being rendered or the one after.
    fn first_from(&self, head: u64) -> Option<u64> {
        self.frames[..self.len]
            .iter()
            .copied()
            .find(|&frame| frame >= head)
    }
}

/// What the sequencer is handed for a block: the bank's sink, which also notes the frames of the
/// wraps (the only time the sequencer tells `all_notes_off`).
struct Watch<'a> {
    sink: BankSink<'a>,
    /// What cells do on a drum kit is the deck's, and their macros reach its engines too.
    deck: &'a mut Deck,
    kits: &'a [bool; SLOTS + 1],
    /// The level of each track's cells on a kit, which a slide starts from.
    kit_levels: &'a mut [f32; MAX_TRACKS],
    head: u64,
    wraps: &'a mut WrapLog,
    rate: f64,
}

impl Watch<'_> {
    fn kit_command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
        let frame = frame_at(self.rate, ctx.time).max(self.head);
        let (track, slot) = (ctx.track, ctx.instrument);
        let Some(level) = self.kit_levels.get_mut(track) else {
            return;
        };
        match *command {
            NativeCommand::NoteOn { midi, velocity, .. }
            | NativeCommand::Retrigger { midi, velocity, .. } => {
                *level = 1.0;
                if (0.0..128.0).contains(&midi) {
                    let pitch = midi as u8;
                    let what = KitCell::Strike { pitch, velocity };
                    self.deck.cell(frame, track, slot, what);
                }
            }
            NativeCommand::NoteOff { .. } => self.deck.cell(frame, track, slot, KitCell::Off),
            NativeCommand::Volume { volume, end } => {
                let from = std::mem::replace(level, volume as f32);
                // A slide goes a step a tick.
                let steps = match end {
                    VolumeEnd::Linear { until } if ctx.tick_seconds > 0.0 => {
                        ((until - ctx.time) / ctx.tick_seconds)
                            .round()
                            .clamp(1.0, 31.0) as u32
                    }
                    _ => 0,
                };
                for step in 1..steps {
                    let time = ctx.time + step as f64 * ctx.tick_seconds;
                    let to = from + (volume as f32 - from) * step as f32 / steps as f32;
                    let frame = frame_at(self.rate, time).max(self.head);
                    self.deck.cell(frame, track, slot, KitCell::Level(to));
                }
                let time = ctx.time + steps as f64 * ctx.tick_seconds;
                let frame = frame_at(self.rate, time).max(self.head);
                let what = KitCell::Level(volume as f32);
                self.deck.cell(frame, track, slot, what);
            }
            _ => {}
        }
    }

    fn is_kit(&self, slot: u8) -> bool {
        self.kits.get(slot as usize).copied().unwrap_or(false)
    }
}

impl NativeObserver for Watch<'_> {
    fn row(&mut self, info: &RowInfo) {
        self.sink.row(info);
    }

    fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
        if let NativeCommand::Macro { index, value, ramp } = *command {
            let frame = frame_at(self.rate, ctx.time).max(self.head);
            let glide = ramp.map(|g| (frame_at(self.rate, g.until), g));
            for lane in self.deck.macros_of(ctx.instrument, index as usize) {
                set_macro(lane, frame, value, glide);
            }
        } else if self.is_kit(ctx.instrument) {
            self.kit_command(ctx, command);
            return;
        }
        self.sink.command(ctx, command);
    }

    fn velocity(&mut self, ctx: &NativeCtx, velocity: f64) {
        if self.is_kit(ctx.instrument) {
            let frame = frame_at(self.rate, ctx.time).max(self.head);
            let struck = (velocity * 127.0).round().clamp(1.0, 127.0) as u8;
            let what = KitCell::Velocity(struck);
            self.deck.cell(frame, ctx.track, ctx.instrument, what);
            return;
        }
        self.sink.velocity(ctx, velocity);
    }

    fn global_volume(&mut self, time: f64, volume: f64) {
        self.sink.global_volume(time, volume);
    }

    fn filter(&mut self, time: f64, on: bool) {
        self.sink.filter(time, on);
    }

    fn all_notes_off(&mut self, time: f64) {
        self.wraps.push(frame_at(self.rate, time));
        self.sink.all_notes_off(time);
    }
}

/// `NativePlayer::frame_at`'s formula: the first frame at or after a song time, with the
/// DAW's tolerance for a time a rounding error above a frame.
fn frame_at(rate: f64, time: f64) -> u64 {
    (time * rate - 1e-6).ceil().max(0.0) as u64
}

fn tempo_of(bpm: f64) -> u16 {
    bpm.round().clamp(0.0, u16::MAX as f64) as u16
}

/// What a host should tell the user about a song the mixer will play differently from the
/// file: more than 32 tracks (the first 32 play). The mixer has no warning channel of its
/// own (opening a song is a `Result`), so this is asked for; the Studio's document refuses
/// such a song at open, a game's `play_music` plays what it can.
pub fn native_warnings(song: &NativeSong) -> Vec<String> {
    let mut warnings = Vec::new();
    let tracks = song
        .patterns
        .iter()
        .map(|p| p.tracks.len())
        .max()
        .unwrap_or(0);
    if tracks > MAX_TRACKS {
        warnings.push(format!(
            "this song has {tracks} tracks: only the first {MAX_TRACKS} play"
        ));
    }
    warnings
}

/// A native song and its synth voices. See the module docs.
pub struct NativeSongPlayer {
    seq: NativePlayer,
    bank: VoiceBank,
    /// The clips, the lanes and the keys.
    deck: Deck,
    /// The computer's input on its way to the tracks that monitor it, and the frames of it that
    /// the next `render` has.
    ear: Ear,
    came: usize,
    strips: TrackStrips,
    /// The effects on its tracks and on the song.
    chains: Chains,
    meters: Meters,
    /// The song without its effects beside the song with them, while somebody compares.
    compare: Compare,
    /// The song has, or had, something for the deck or the strips: its sound goes through
    /// them. Until then the bank alone makes it.
    mixing: bool,
    /// The song's output stage, while it has one or is on its way to none.
    output: Option<Master>,
    /// The slots whose cells strike the keys of a drum kit.
    kits: [bool; SLOTS + 1],
    kit_levels: [f32; MAX_TRACKS],
    click: Click,
    /// The beats the next `Play` counts first, and those being counted now: the sequencer has
    /// not been started.
    count_in: u32,
    counting: Option<CountIn>,
    /// The frame the song starts on after it was counted in.
    starts_at: u64,
    /// The tracks and slots the song has no engine for.
    left_out: Vec<(u8, u8)>,
    rate: f32,
    /// The first frame the bank has not rendered.
    head: u64,
    /// Frames handed out: the audio is at this frame, `head - played` frames of it are staged.
    played: u64,
    out_l: [f32; BLOCK],
    out_r: [f32; BLOCK],
    /// Frames of the staged block already handed out (`BLOCK`: none is staged).
    read: usize,
    log: PositionLog,
    /// The rows around the audio in time, for what plays between them.
    spans: RowSpans,
    /// The song's beat, which goes on while the song is stopped; over the staged block; and over
    /// the frames the last `render` handed out.
    clock: BeatClock,
    staged: Beat,
    heard: Beat,
    /// Where the sequencer wrapped a looped song to its top lately (forgotten by `Play` and `Seek`;
    /// a stopped song is not advanced, so `Stop` has nothing to forget).
    wraps: WrapLog,
    /// Where the song is while no logged row is at or before `played`: where a stop or a seek
    /// left it (the position `Play` starts at).
    rest: Mark,
    /// Rows the sequencer has started (the look-ahead's included), as the next row's count.
    rows: u32,
    mute: u32,
    solo: u32,
    /// The transport was started and not stopped.
    running: bool,
    /// The frame the song ends at, once the sequencer has told (its end, a `Bxx` past the end,
    /// or a wrap that `Looped(false)` came too late for): the voices were released there and
    /// the sequencer is no longer advanced.
    end: Option<u64>,
    looped: bool,
    /// Tails ring out after the end (a song that was not opened under transport control).
    ring_out: bool,
    tail_frames: u64,
    track_levels: [f32; SONG_MAX_CHANNELS],
    preview_level: f32,
    /// The loudest the blocks rendered since the last `render` returned.
    track_peaks: [f32; SONG_MAX_CHANNELS],
    preview_peak: f32,
    channels: usize,
    /// The song is short enough for a live cell edit (see [`LIVE_CELL_MAX_ORDER_ROWS`]).
    live_cells: bool,
    warnings: Vec<String>,
    /// The channel scopes are on (`SongPlayer::set_scopes`): the bank captures its voices and
    /// every rendered block is copied into `scope_ring`.
    scopes: bool,
    /// `SCOPE_RING` frames of each track, `scope_ring[t * SCOPE_RING + frame % SCOPE_RING]`
    /// for the frames up to `head`. Allocated at build.
    scope_ring: Vec<f32>,
}

impl NativeSongPlayer {
    /// Builds the song's program and one engine for each instrument a cell uses (and
    /// `build.extra_slots`), drops the song, and makes a player stopped at order
    /// `options.subsong`, or playing from there when `stopped` is false. **Takes tens of
    /// milliseconds an engine: build it off the audio thread.** An error says why the song
    /// cannot play: it has no pattern, is too big, or an instrument's patch does not build
    /// (the message names the slot).
    pub fn new(
        song: NativeSong,
        sample_rate: f32,
        options: SongOptions,
        stopped: bool,
        build: &NativeBuild,
    ) -> Result<NativeSongPlayer, String> {
        let program = NativeProgram::build(&song)?;
        let needs = SongNeeds::of(&song, &program, build);
        let mut warnings = native_warnings(&song);
        warnings.extend(needs.warnings());
        let mut bank = VoiceBank::build_with(&needs.slots, &needs.paths, sample_rate, build)?;
        bank.set_audible(u32::MAX);
        let mut deck = Deck::new(SongPlay::of_song(&song), sample_rate, build.note_limit);
        let mut kits = [false; SLOTS + 1];
        for need in &needs.engines {
            let engine = need.build(sample_rate, build.seed)?;
            kits[need.slot as usize] |= engine.is_kit();
            deck.attach(engine);
        }
        if song.audio.is_some() {
            let audio = AudioPlay::new(&song, &SongTimes::new(&song), sample_rate);
            deck.swap_audio(audio.map(Arc::new), 0);
        }
        let mut strips = TrackStrips::new(sample_rate, None)?;
        strips.set_returns(&song.returns());
        if needs.sends {
            strips.set_sends(Some(Box::new(SongSends::of_the_bank(sample_rate)?)));
        }
        for track in 0..MAX_TRACKS {
            deck.set_strip(track, &song.strip(track));
        }
        let mut chains = Chains::new(sample_rate);
        for (place, plan) in chain_plans(&song) {
            let step = ChainsGiven::default().step(place, &plan);
            chains.open_with(step.build(sample_rate));
        }
        let mixing = !deck.is_empty() || !deck.is_at_rest() || chains.any_track();
        let output = song.output().map(|output| {
            let mut stage = Master::new(output.level, sample_rate);
            stage.set(output.level, output.limiter);
            stage.arrive();
            stage
        });
        let left_out = needs.left_out.clone();
        // The patches' text is held by the engines' own structures from here on.
        drop(needs);
        drop(song);

        let live_cells = program.order_rows() <= LIVE_CELL_MAX_ORDER_ROWS;
        let mut seq = NativePlayer::new(program, sample_rate, build.player_options(options.looped));
        for slot in 1..=SLOTS as u8 {
            seq.set_apart(slot, kits[slot as usize] || bank.has_law(slot));
        }
        if options.subsong > 0 {
            seq.seek(options.subsong, 0, 0);
        }
        let channels = seq.program().tracks().min(SONG_MAX_CHANNELS);
        let longest_tail = bank
            .slots()
            .filter_map(|slot| bank.tail_blocks(slot))
            .max()
            .unwrap_or(0) as u64
            * BLOCK as u64;
        let most_tail = (MAX_TAIL_SECONDS * sample_rate as f64).ceil() as u64;
        // The hall of the sends rings longer than any instrument, and what the deck's do is not
        // known to the bank.
        let tail_frames = if chains.any() {
            chain_tail(sample_rate)
        } else if strips.has_sends() || deck.engines().next().is_some() {
            most_tail
        } else {
            longest_tail.min(most_tail)
        };
        let mut player = NativeSongPlayer {
            seq,
            bank,
            deck,
            ear: Ear::new(BLOCK, sample_rate),
            came: 0,
            strips,
            chains,
            meters: Meters::new(sample_rate),
            compare: Compare::new(sample_rate),
            mixing,
            output,
            kits,
            kit_levels: [1.0; MAX_TRACKS],
            click: Click::new(sample_rate),
            count_in: 0,
            counting: None,
            starts_at: 0,
            left_out,
            rate: sample_rate,
            head: 0,
            played: 0,
            out_l: [0.0; BLOCK],
            out_r: [0.0; BLOCK],
            read: BLOCK,
            log: PositionLog::new(),
            spans: RowSpans::new(sample_rate),
            clock: BeatClock::new(sample_rate),
            staged: Beat::default(),
            heard: Beat::default(),
            wraps: WrapLog::new(),
            rest: Mark::default(),
            rows: 0,
            mute: 0,
            solo: 0,
            running: false,
            end: None,
            looped: options.looped,
            ring_out: !stopped,
            tail_frames,
            track_levels: [0.0; SONG_MAX_CHANNELS],
            preview_level: 0.0,
            track_peaks: [0.0; SONG_MAX_CHANNELS],
            preview_peak: 0.0,
            channels,
            live_cells,
            warnings,
            scopes: false,
            scope_ring: vec![0.0; SONG_MAX_CHANNELS * SCOPE_RING],
        };
        player.rest = player.mark_at_sequencer(0, 0);
        if !stopped {
            player.play();
        }
        Ok(player)
    }

    /// What the song will not do as the file says (see [`native_warnings`]).
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Whether a live `SetCell` is taken: false for a song whose order list is longer than
    /// [`LIVE_CELL_MAX_ORDER_ROWS`] rows, which the host rebuilds instead.
    pub fn accepts_cell_edits(&self) -> bool {
        self.live_cells
    }

    /// The voice bank (tests and tools).
    pub fn bank(&self) -> &VoiceBank {
        &self.bank
    }

    /// The tracks, and the slots on them, that are not heard because the song would have more
    /// engines than it may ([`NativeBuild::engine_limit`]).
    pub fn left_out(&self) -> &[(u8, u8)] {
        &self.left_out
    }

    /// The synth engines there are for clips and keys, and the notes of them that sound.
    pub fn deck_load(&self) -> (usize, usize) {
        let engines = self.deck.engines().map(|e| e.engines()).sum();
        (engines, self.deck.notes())
    }

    /// Whether a track has an engine for the clips and keys of a slot.
    pub fn has_engine(&self, track: u8, slot: u8) -> bool {
        self.deck.has_engine(track as usize, slot)
    }

    /// The clips and lanes that are played.
    pub fn clips(&self) -> &SongPlay {
        self.deck.play()
    }

    /// The beats of the count-in that are left, 0 when none is counted.
    pub fn count_in_left(&self) -> u32 {
        self.counting.map_or(0, |count| count.left())
    }

    /// The rows around the first frame that is not rendered yet, and the few the sequencer is
    /// ahead of it.
    pub fn row_spans(&self) -> &RowSpans {
        &self.spans
    }

    /// The first frame that is not rendered yet.
    pub fn head(&self) -> u64 {
        self.head
    }

    /// The sequencer (tests and tools).
    pub fn sequencer(&self) -> &NativePlayer {
        &self.seq
    }

    /// Frames the song's tails ring for after its end when it was not opened under transport
    /// control.
    pub fn tail_frames(&self) -> u64 {
        self.tail_frames
    }

    /// The sequencer's position and timing as a mark (`frame` is where it is told to stand).
    fn mark_at_sequencer(&self, frame: u64, rows: u32) -> Mark {
        let at = self.seq.position();
        let (bpm, speed) = self.seq.timing();
        Mark {
            frame,
            order: at.order.min(u16::MAX as usize) as u16,
            pattern: at.pattern.min(u16::MAX as usize) as u16,
            row: at.row.min(u16::MAX as usize) as u16,
            speed: speed.min(255) as u8,
            tempo: tempo_of(bpm),
            rows,
        }
    }

    /// The row that is being heard: the newest the sequencer started at or before the frame
    /// the audio is at, else where the song stands.
    fn audible(&self) -> Mark {
        self.log.at(self.played).unwrap_or(self.rest)
    }

    /// The transport is running and the song has not ended in what is heard.
    fn is_playing(&self) -> bool {
        self.running && !self.end.is_some_and(|end| end <= self.played)
    }

    /// How far into its row the audio is, in 256ths.
    fn place_in_row(&self) -> u8 {
        let rate = self.rate as f64;
        let row = self.spans.at(self.played).filter(|_| self.is_playing());
        row.map_or(0, |row| {
            (row.tick_at(self.played, rate) / TICKS_PER_ROW as f64 * 256.0).min(255.0) as u8
        })
    }

    fn apply_masks(&mut self) {
        let audible = if self.solo != 0 {
            self.solo
        } else {
            !self.mute
        };
        self.bank.set_audible(audible);
    }

    fn play(&mut self) {
        // (Asked for this one `Play`, whatever comes of it.)
        let beats = std::mem::take(&mut self.count_in);
        if self.is_playing() {
            return;
        }
        if self.running {
            // The song came to its end: from the top.
            self.seq.stop_at(0, 0, self.head);
            self.rest = self.mark_at_sequencer(self.played, self.audible().rows);
            self.rows = self.rest.rows;
        }
        self.log.clear();
        self.spans.clear();
        self.wraps.clear();
        self.end = None;
        self.meters.reset();
        // Cancels the look-ahead, releases what sounds and puts the macros and the song's
        // volume back to the start.
        self.bank.restart(self.head);
        self.deck.restart(self.head);
        self.kit_levels = [1.0; MAX_TRACKS];
        self.running = true;
        self.counting = self.count_from_here(beats);
        self.starts_at = match &self.counting {
            Some(count) => count.start(),
            None => {
                self.seq.play(self.head);
                0
            }
        };
    }

    /// The beats before the start, if some are asked for: at the tempo and in the meter of the
    /// row the song starts on.
    fn count_from_here(&self, beats: u32) -> Option<CountIn> {
        if beats == 0 {
            return None;
        }
        let at = self.seq.position();
        let meter = self.deck.play().meter(at.pattern);
        let rows = (meter.rows_per_beat as u32).max(1);
        let beat = self.seq.sec_per_row() * rows as f64 * self.rate as f64;
        let bar = (meter.rows_per_bar as u32).max(1);
        let place = at.row as u32 % bar / rows;
        Some(CountIn::new(
            self.head,
            beats,
            beat,
            place,
            bar.div_ceil(rows),
        ))
    }

    fn stop(&mut self) {
        self.chains.listen(None);
        if !self.running {
            return;
        }
        // Back to the row that is being heard, not the one the sequencer has got to; a song
        // that has ended rewinds to its top.
        let audible = self.audible();
        let (order, row) = if self.is_playing() {
            (audible.order as usize, audible.row as usize)
        } else {
            (0, 0)
        };
        self.seq.stop_at(order, row, self.head);
        self.bank.stop(self.head);
        self.deck.stop(self.head);
        self.counting = None;
        self.log.clear();
        self.spans.clear();
        self.rows = audible.rows;
        self.rest = self.mark_at_sequencer(self.played, audible.rows);
        self.running = false;
        self.end = None;
    }

    fn seek(&mut self, order: usize, row: usize) {
        let rows = self.audible().rows;
        let was_playing = self.is_playing();
        self.bank.restart(self.head);
        self.deck.restart(self.head);
        self.kit_levels = [1.0; MAX_TRACKS];
        if was_playing {
            self.seq.seek(order, row, self.head);
        } else {
            self.seq.stop_at(order, row, self.head);
            self.running = false;
            self.counting = None;
        }
        self.log.clear();
        self.spans.clear();
        self.wraps.clear();
        self.end = None;
        self.rows = rows;
        self.rest = self.mark_at_sequencer(self.played, rows);
    }

    /// The sequencer's end, seen from the audio's side: once it has finished (or wrapped while
    /// the song is no longer looped, before the wrap was rendered), the voices are released at
    /// that frame, and it is not advanced again.
    fn settle(&mut self) {
        let finished = if self.seq.finished() {
            self.seq
                .finish_time()
                .map(|time| frame_at(self.rate as f64, time))
        } else {
            None
        };
        // A wrap the bank has not rendered yet is the end of the round that is being heard (or the
        // one after): the sequencer ran past it while the song was looped, so the next round is
        // scheduled already. A wrap behind the head is a round that was heard whole: the sequencer
        // ends the round it is in at its own end, now that it is not looped. Any round's wrap
        // counts, not only the first since the transport started.
        let wrapped = if self.looped {
            None
        } else {
            self.wraps.first_from(self.head)
        };
        let (at, next_round_scheduled) = match (finished, wrapped) {
            (None, None) => return,
            (Some(end), None) => (end, false),
            (None, Some(wrap)) => (wrap, true),
            (Some(end), Some(wrap)) => (end.min(wrap), wrap < end),
        };
        let at = at.max(self.head);
        if next_round_scheduled {
            // The next round is already scheduled behind the wrap: none of it is heard.
            self.bank.cancel_future(at);
            self.deck.cancel_from(at);
        }
        self.spans.cut(at);
        self.bank.release_all(at);
        self.end = Some(at);
    }

    /// Starts the sequencer once the count-in is so far that it is ahead of the audio again.
    /// The beats of the block that are counted.
    fn count(&mut self) -> [Option<(usize, bool)>; 3] {
        let Some(count) = &mut self.counting else {
            return [None; 3];
        };
        let beats = count.beats(self.head);
        let start = count.start();
        if count.left() == 0 && start < self.head + BLOCK as u64 + self.bank.lead_frames() {
            self.seq.play(start);
            // The clicks counted last are as long as the look-ahead: there is no more to count.
            self.counting = None;
        }
        beats
    }

    /// The song's beat over the block that is rendered next: that of the rows the sequencer has
    /// started, up to the end of the song.
    fn beat_ahead(&self) -> Beat {
        let bpm = self.seq.timing().0;
        let stands = Beat::standing(bpm, self.rate);
        let ended = self.end.map(|end| end.saturating_sub(self.head) as usize);
        if !self.running || self.counting.is_some() || ended == Some(0) {
            return stands;
        }
        let beat = self.spans.beat(self.head, BLOCK, bpm);
        match ended.filter(|end| *end < BLOCK) {
            Some(end) => beat.then(end, stands),
            None => beat,
        }
    }

    /// Runs the sequencer ahead of the audio, then renders the next block.
    fn next_block(&mut self) {
        let counted = self.count();
        if self.running && self.end.is_none() && self.counting.is_none() {
            let until = self.head + BLOCK as u64 + self.bank.lead_frames();
            let rate = self.rate as f64;
            let (log, spans, rows) = (&mut self.log, &mut self.spans, &mut self.rows);
            let mut on_row = |info: &RowInfo| {
                *rows += 1;
                spans.push(info);
                log.push(Mark {
                    frame: frame_at(rate, info.time),
                    order: info.order.min(u16::MAX as usize) as u16,
                    pattern: info.pattern.min(u16::MAX as usize) as u16,
                    row: info.row.min(u16::MAX as usize) as u16,
                    speed: info.speed.min(255) as u8,
                    tempo: tempo_of(info.bpm),
                    rows: *rows,
                });
            };
            {
                let mut watch = Watch {
                    sink: BankSink::new(&mut self.bank, self.head).on_row(&mut on_row),
                    deck: &mut self.deck,
                    kits: &self.kits,
                    kit_levels: &mut self.kit_levels,
                    head: self.head,
                    wraps: &mut self.wraps,
                    rate,
                };
                self.seq.advance_to(until, &mut watch);
            }
            self.settle();
        }
        let told = self.beat_ahead();
        self.staged = self.clock.tell(Some(told), BLOCK);
        self.bank.set_beat(self.staged);
        self.deck.set_beat(self.staged);
        self.ear.turn(self.deck.listens());
        let live = self.ear.take();
        let (left, right) = (&mut self.out_l, &mut self.out_r);
        if self.mixing {
            let (deck, bank, strips) = (&mut self.deck, &mut self.bank, &mut self.strips);
            let chains = &mut self.chains;
            deck.prepare(&mut Block {
                head: self.head,
                spans: &self.spans,
                end: self.end,
                sequencer: &self.seq,
                strips,
                bank,
            });
            strips.fill_tracks(bank.awake_tracks() | deck.awake_tracks() | chains.awake_tracks());
            bank.render_engines(self.head, left, right, Some(strips), Some(chains));
            deck.render(self.head, live, strips, bank, chains, left, right);
            if chains.any_track() {
                let now = Now {
                    beat: &self.staged,
                    running: self.running,
                    audible: bank.audible() | deck.live_tracks(),
                };
                chains.run_tracks(&now, strips, bank, left, right);
            }
            strips.run_sends(&self.staged, left, right);
            bank.apply_song_volume(self.head, left, right);
            let sounding = bank.sounding_tracks() | deck.sounding_tracks();
            strips.next_block(sounding | chains.sounding_tracks());
        } else {
            self.bank.render_block(self.head, left, right);
        }
        if self.chains.has_song() || !self.compare.is_out() {
            self.master();
        } else {
            if let Some(stage) = &mut self.output {
                stage.run(left, right);
            }
            self.meters.hear(left, right, self.bank.bare_peaks());
        }
        if self.output.as_ref().is_some_and(Master::is_out) {
            self.output = None;
        }
        self.chains.next_block(&self.meters.cells, self.mixing);
        for (peak, &now) in self.track_peaks.iter_mut().zip(self.bank.track_peaks()) {
            *peak = peak.max(now);
        }
        let preview = self.deck.preview().unwrap_or(0.0);
        self.preview_peak = self.preview_peak.max(self.bank.preview_peak()).max(preview);
        if self.scopes {
            let at = (self.head % SCOPE_RING as u64) as usize;
            for t in 0..self.channels {
                let block = self.bank.track_scope(t);
                if block.len() == BLOCK {
                    self.scope_ring[t * SCOPE_RING + at..][..BLOCK].copy_from_slice(block);
                }
            }
        }
        self.tick(counted);
        self.head += BLOCK as u64;
        self.read = 0;
    }

    /// The song's level, its chain, and its limiter inside that; and what is compared with it.
    fn master(&mut self) {
        let mut sound = (self.out_l, self.out_r);
        let mut stage = self.output.as_mut();
        let stage_in = stage.as_mut();
        let limited = stage_in.map(|stage| stage.run_level(&mut sound.0, &mut sound.1));
        let bare = sound;
        let now = Now {
            beat: &self.staged,
            running: self.running,
            audible: u32::MAX,
        };
        self.chains.run_song(&now, &mut sound, |sound| {
            if let Some((stage, limited)) = stage.as_mut().zip(limited.as_ref()) {
                stage.run_limiter(&mut sound.0, &mut sound.1, limited);
            }
        });
        (self.out_l, self.out_r) = sound;
        let (left, right) = (&mut self.out_l, &mut self.out_r);
        self.meters.hear(left, right, self.bank.bare_peaks());
        self.compare.run((left, right), bare, limited.as_ref());
    }

    /// The clicks of the block, over everything.
    fn tick(&mut self, counted: [Option<(usize, bool)>; 3]) {
        let counting = counted[0].is_some();
        let mut beats = counted;
        if self.click.is_on() && !counting {
            let until = self.end.unwrap_or(u64::MAX).min(self.head + BLOCK as u64);
            let rows = self.spans.within(self.head, until);
            let starts = rows.filter_map(|row| {
                let frame = row.frame_of(0.0, self.rate as f64);
                let meter = self.deck.play().meter(row.pattern as usize);
                let beat = row.row % (meter.rows_per_beat as u16).max(1) == 0;
                let first = row.row % meter.rows_per_bar.max(1) == 0;
                let ours = (self.head..until).contains(&frame) && !row.held;
                // (A bar of 7/8 in quarters has a last beat that is cut short.)
                (ours && (beat || first)).then(|| ((frame - self.head) as usize, first))
            });
            for (place, beat) in beats.iter_mut().zip(starts) {
                *place = Some(beat);
            }
        }
        let (left, right) = (&mut self.out_l, &mut self.out_r);
        self.click.run(&beats, counting, left, right);
    }

    // ----- edits while it plays ---------------------------------------------

    /// Takes what is in a block and leaves what it replaced, to be freed off the audio thread
    /// ([`SongData`]). What does not fit the song (a pattern it has not) stays in the block.
    /// Allocates and frees nothing.
    pub fn deliver(&mut self, data: &mut SongData) {
        match data {
            SongData::Nothing => {}
            SongData::Clip {
                pattern,
                track,
                clip,
            } => {
                let (p, t) = (*pattern as usize, *track as usize);
                *clip = self.deck.play_mut().set_clip(p, t, clip.take());
                self.deck.recheck(bit(*track));
            }
            SongData::Lanes {
                pattern,
                track,
                lanes,
            } => {
                let (p, t) = (*pattern as usize, *track as usize);
                *lanes = self.deck.play_mut().set_lanes(p, t, lanes.take());
            }
            SongData::Engine(_) => {
                let SongData::Engine(engine) = std::mem::take(data) else {
                    return;
                };
                let slot = engine.slot();
                self.kits[slot as usize] = engine.is_kit();
                *data = match self.deck.attach(engine) {
                    Some(old) => SongData::Engine(old),
                    None => SongData::Nothing,
                };
                self.follow_slot(slot);
            }
            SongData::Cells(_) => {
                let SongData::Cells(engine) = std::mem::take(data) else {
                    return;
                };
                let slot = engine.slot();
                self.kits[slot as usize] = engine.is_kit();
                *data = match self.bank.attach(engine) {
                    Some(old) => SongData::Cells(old),
                    None => SongData::Nothing,
                };
                self.follow_slot(slot);
            }
            SongData::Paths(paths) => {
                self.bank.set_paths(paths);
                (1..=SLOTS as u8).for_each(|slot| self.follow_slot(slot));
            }
            SongData::Sends(_) => {
                let SongData::Sends(sends) = std::mem::take(data) else {
                    return;
                };
                if let Some(old) = self.strips.set_sends(Some(sends)) {
                    *data = SongData::Sends(old);
                }
                let most = (MAX_TAIL_SECONDS * self.rate as f64).ceil() as u64;
                self.tail_frames = self.tail_frames.max(most);
            }
            SongData::Chain(_) => {
                let SongData::Chain(chain) = std::mem::take(data) else {
                    return;
                };
                if let Some(old) = self.chains.deliver(chain) {
                    *data = SongData::Chain(old);
                }
                self.tail_frames = self.tail_frames.max(chain_tail(self.rate));
            }
            SongData::Program(program) => self.swap_program(program),
            SongData::Audio(audio) => *audio = self.deck.swap_audio(audio.take(), self.head),
            // (A MIDI song's.)
            SongData::Synth(_) => {}
        }
        if matches!(data, SongData::Nothing) {
            if let Some(engine) = self.deck.spent() {
                *data = SongData::Engine(engine);
            } else if let Some(chain) = self.chains.spent() {
                *data = SongData::Chain(chain);
            }
        }
        self.mixing = true;
    }

    /// The sequencer is told how the slot's patch takes what a note is struck with.
    fn follow_slot(&mut self, slot: u8) {
        let kit = self.kits.get(slot as usize).copied().unwrap_or(false);
        self.seq.set_apart(slot, kit || self.bank.has_law(slot));
    }

    fn swap_program(&mut self, data: &mut SongProgram) {
        if let Some(moves) = &data.moves {
            self.move_tracks(moves);
        }
        self.seq.swap_program(&mut data.program);
        let old = std::mem::take(&mut data.play);
        data.play = self.deck.swap_play(old, data.keep);
        self.deck.wait_for_audio();
        // What was logged is of the old program.
        let (old, new) = (&data.program, self.seq.program());
        let mut last = None::<((u16, u16), (u16, u16))>;
        let mut place = |order: u16, pattern: u16| {
            if let Some((_, to)) = last.filter(|(from, _)| *from == (order, pattern)) {
                return to;
            }
            let key = old.pattern_key(pattern as usize);
            let now = key.and_then(|key| new.pattern_of(key));
            let to = (
                old.order_in(order as usize, new).min(u16::MAX as usize) as u16,
                // (A pattern that is gone plays its row to the end, without notes.)
                now.map_or(u16::MAX, |p| p.min(u16::MAX as usize) as u16),
            );
            last = Some(((order, pattern), to));
            to
        };
        self.spans.relabel(&mut place);
        self.log.relabel(&mut place);
        if self.log.len == 0 {
            self.rest = self.mark_at_sequencer(self.rest.frame, self.rest.rows);
        }
        self.live_cells = new.order_rows() <= LIVE_CELL_MAX_ORDER_ROWS;
        self.channels = new.tracks().min(SONG_MAX_CHANNELS);
    }

    /// The tracks are at other places in the program that is about to be taken, and all there is
    /// of them goes there with them.
    fn move_tracks(&mut self, moves: &TrackMoves) {
        moves.swaps(|a, b| self.seq.swap_tracks(a, b));
        moves.sort(&mut self.kit_levels);
        self.bank.move_tracks(self.head, moves);
        self.deck.move_tracks(moves);
        self.strips.move_tracks(moves);
        self.chains.move_tracks(moves);
        self.meters.move_tracks(moves);
    }

    /// A control that is no [`SongControl`]. Allocates nothing.
    pub fn live(&mut self, control: LiveControl) {
        match control {
            LiveControl::Strip { track, strip } => self.deck.set_strip(track as usize, &strip),
            LiveControl::Returns(returns) => {
                self.strips.set_returns(&returns);
                return;
            }
            LiveControl::Output(output) => {
                self.set_output(output);
                return;
            }
            LiveControl::Meter { pattern, meter } => {
                let pattern = pattern.map(usize::from);
                self.deck.play_mut().set_meter(pattern, meter);
                return;
            }
            LiveControl::KeyOn {
                track,
                slot,
                pitch,
                velocity,
                touch,
            } => self
                .deck
                .key_on(track as usize, slot, pitch, velocity, touch),
            LiveControl::Pluck {
                track,
                slot,
                pitch,
                velocity,
                touch,
                len,
                play,
            } => {
                let note = Note {
                    len,
                    pitch,
                    vel: velocity,
                    play,
                    ..Note::default()
                };
                self.deck.pluck(track as usize, slot, touch, note);
            }
            LiveControl::KeyOff { track, pitch } => self.deck.key_off(track as usize, pitch),
            LiveControl::Bend { track, semitones } => self.deck.set_bend(track as usize, semitones),
            LiveControl::Macro {
                track,
                index,
                value,
            } => self.deck.set_macro(track as usize, index as usize, value),
            LiveControl::Pedal { track, down } => self.deck.set_pedal(track as usize, down),
            LiveControl::Metronome { level } => {
                self.click.set_level(level);
                return;
            }
            LiveControl::CountIn { beats } => {
                self.count_in = beats as u32;
                return;
            }
            LiveControl::Hush { tracks } => {
                self.meters.forget(tracks);
                self.bank.hush(tracks);
                self.deck.hush(tracks);
            }
            LiveControl::NoteLimit(limit) => {
                self.deck.set_note_limit(limit as usize);
                return;
            }
            LiveControl::Monitor { track, mode } => {
                self.deck.set_monitor(track as usize, mode);
                // (From the next `hear` on, not from the next block.)
                self.ear.turn(self.deck.listens());
            }
            LiveControl::Effect {
                place,
                id,
                param,
                value,
            } => return self.chains.set_param(place, id, param, value),
            LiveControl::EffectOff { place, id, off } => {
                return self.chains.set_off(place, id, off)
            }
            LiveControl::ChainHead {
                place,
                input_db,
                off,
            } => return self.chains.set_head(place, input_db, off),
            LiveControl::MeterReset => return self.meters.reset(),
            LiveControl::Watch(what) => return self.chains.watch(what, &self.meters.cells),
            LiveControl::Compare(to) => {
                if !self.chains.has_song() && self.compare.is_out() {
                    self.compare.begin_as(self.output.as_ref());
                }
                return self.compare.set(to, self.rate);
            }
            LiveControl::Listen(id) => return self.chains.listen(id),
        }
        self.mixing = true;
    }

    fn set_output(&mut self, output: Option<Output>) {
        let to = output.unwrap_or(Output {
            level: 1.0,
            limiter: false,
        });
        if output.is_none() && self.output.is_none() {
            return;
        }
        let rate = self.rate;
        let stage = self.output.get_or_insert_with(|| {
            // From no stage at all.
            let mut stage = Master::new(1.0, rate);
            stage.set(1.0, false);
            stage.arrive();
            stage
        });
        // (What comes over a wire may be no number.)
        let level = if to.level.is_finite() {
            to.level.clamp(0.0, 4.0)
        } else {
            1.0
        };
        stage.set(level, to.limiter);
    }

    /// The levels after `frames` frames were handed out: each rises to the loudest block
    /// rendered meanwhile and falls 24 dB a second otherwise.
    fn update_levels(&mut self, frames: usize) {
        let fall = 10f32.powf(-LEVEL_FALL_DB / 20.0 * frames as f32 / self.rate);
        let settle = |level: &mut f32, peak: f32| {
            *level = (*level * fall).max(peak);
            if *level < LEVEL_FLOOR {
                *level = 0.0;
            }
        };
        // (A key by hand is heard on a muted track, and what rings on in its chain.)
        let heard = self.bank.audible() | self.deck.live_tracks();
        let heard = heard | self.chains.sounding_tracks();
        for (t, (level, peak)) in self
            .track_levels
            .iter_mut()
            .zip(&mut self.track_peaks)
            .enumerate()
        {
            settle(level, *peak);
            // A muted track (or one a solo leaves out) reads 0 at once, whatever it last played.
            if (heard >> t) & 1 == 0 {
                *level = 0.0;
            }
            *peak = 0.0;
        }
        settle(&mut self.preview_level, self.preview_peak);
        self.preview_peak = 0.0;
    }
}

fn chain_tail(rate: f32) -> u64 {
    (CHAIN_TAIL_SECONDS * rate as f64).ceil() as u64
}

fn bit(channel: u8) -> u32 {
    1u32.checked_shl(channel as u32).unwrap_or(0)
}

impl SongPlayer for NativeSongPlayer {
    /// (Tracks are added while it plays.)
    fn most_channels(&self) -> usize {
        MAX_TRACKS.min(SONG_MAX_CHANNELS)
    }

    fn deliver(&mut self, data: &mut SongData) {
        NativeSongPlayer::deliver(self, data);
    }

    fn live(&mut self, control: LiveControl) {
        NativeSongPlayer::live(self, control);
    }

    fn channels(&self) -> usize {
        self.channels
    }

    fn meters(&self) -> Option<Arc<MeterCells>> {
        Some(self.meters.cells.clone())
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        // (What nobody brought was silence.)
        let came = self.came.min(n);
        self.came -= came;
        let mut missing = n - came;
        while missing > 0 && self.ear.listens() {
            let silence = [0.0; BLOCK];
            let more = missing.min(BLOCK);
            self.ear.hear(&silence[..more], &silence[..more]);
            missing -= more;
        }
        let mut at = 0;
        while at < n {
            if self.read >= BLOCK {
                self.next_block();
            }
            let k = (n - at).min(BLOCK - self.read);
            let beat = self.staged.after(self.read);
            self.heard = match at {
                0 => beat,
                _ => self.heard.and_then(at, beat),
            };
            left[at..at + k].copy_from_slice(&self.out_l[self.read..self.read + k]);
            right[at..at + k].copy_from_slice(&self.out_r[self.read..self.read + k]);
            self.read += k;
            at += k;
        }
        self.played += n as u64;
        self.update_levels(n);
    }

    fn beat(&self) -> Option<Beat> {
        Some(self.heard)
    }

    fn hear(&mut self, left: &[f32], right: &[f32]) {
        self.came = left.len().min(right.len());
        self.ear.hear(left, right);
    }

    fn listens(&self) -> bool {
        self.ear.listens()
    }

    fn ended(&self) -> bool {
        let tail = if self.ring_out { self.tail_frames } else { 0 };
        self.end
            .is_some_and(|end| end.saturating_add(tail) <= self.played)
    }

    fn finished(&self) -> bool {
        // The end is the sequencer's (it ran out, or a jump went past the last order: the DAW
        // stops there looped or not) or a wrap `Looped(false)` came too late for: not one a loop
        // can take back.
        self.end.is_some()
    }

    fn control(&mut self, control: SongControl) {
        match control {
            SongControl::Play => self.play(),
            SongControl::Stop => self.stop(),
            SongControl::Seek { order, row } => self.seek(order as usize, row as usize),
            SongControl::Loop(repeat) => self.seq.set_loop(match repeat {
                SongLoop::None => Loop::None,
                SongLoop::Pattern { order } => Loop::Pattern(order as usize),
                SongLoop::Range { order, row0, row1 } => Loop::Range {
                    order: order as usize,
                    row0: row0 as usize,
                    row1: row1 as usize,
                },
            }),
            SongControl::Mute { channel, on } => {
                self.mute = if on {
                    self.mute | bit(channel)
                } else {
                    self.mute & !bit(channel)
                };
                self.apply_masks();
            }
            SongControl::Solo { channel, on } => {
                self.solo = if on {
                    self.solo | bit(channel)
                } else {
                    self.solo & !bit(channel)
                };
                self.apply_masks();
            }
            SongControl::MuteMask(mask) => {
                self.mute = mask;
                self.apply_masks();
            }
            SongControl::SoloMask(mask) => {
                self.solo = mask;
                self.apply_masks();
            }
            SongControl::PreviewOn {
                instrument,
                note,
                velocity,
                duration,
            } => {
                let velocity = if velocity.is_finite() {
                    velocity.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let kit = self.kits.get(instrument as usize) == Some(&true);
                let struck = (velocity * 127.0).round().clamp(1.0, 127.0) as u8;
                let long = duration as u64;
                // A drum of a kit, or an instrument only clips play, sounds on the deck.
                if kit && self.deck.preview_on(instrument, note, struck, long) {
                    self.bank.preview_off(self.head);
                    return;
                }
                let bank = &mut self.bank;
                if bank.preview_on(self.head, instrument, note, velocity, long) {
                    self.deck.preview_off();
                } else if self.deck.preview_on(instrument, note, struck, long) {
                    self.bank.preview_off(self.head);
                }
            }
            SongControl::PreviewOff => {
                self.bank.preview_off(self.head);
                self.deck.preview_off();
            }
            SongControl::SetCell(cell) => {
                // A song with a huge order list is a rebuild: the edit would cost more than a
                // block can spare.
                if !self.live_cells {
                    return;
                }
                let live = unpack(&PackedCell {
                    note: cell.note,
                    period: cell.period,
                    instrument: cell.instrument,
                    volume: cell.volume,
                    effect: cell.effect,
                    param: cell.param,
                });
                // A cell outside the program (a pattern, row or track it does not have) is a
                // new song: nothing changes.
                self.seq.program_mut().set_cell(
                    cell.pattern as usize,
                    cell.channel as usize,
                    cell.row as usize,
                    live.to_cell(),
                );
            }
            SongControl::SetPatchParam { instrument, edit } => {
                // An instrument with no engine, a node the patch lacks: nothing to change.
                let _ = self.bank.edit_param(self.head, instrument, edit);
                self.deck.edit(self.head, instrument, edit);
            }
            SongControl::Meters(on) => self.meters.switch(on),
            SongControl::Timing { tempo, speed } => {
                self.seq.set_timing(tempo as f64, speed as u32);
            }
            // The adapter's, and other formats': an order list or a shape edit is a rebuild.
            SongControl::Looped(_)
            | SongControl::Scopes(_)
            | SongControl::SeekVoice { .. }
            | SongControl::VoiceLoop { .. }
            | SongControl::SetInstrument(_)
            | SongControl::SetOrder { .. }
            | SongControl::SetRestart(_)
            | SongControl::SetTableRow { .. }
            | SongControl::SidChip { .. }
            | SongControl::SendEffects(_) => {}
        }
    }

    fn set_looped(&mut self, on: bool) {
        self.looped = on;
        self.seq.set_looped(on);
    }

    fn status(&self) -> SongStatus {
        let (order, pattern, row, speed, tempo, rows) = match self.log.at(self.played) {
            Some(m) => (m.order, m.pattern, m.row, m.speed, m.tempo, m.rows),
            None => {
                // Not started, or stopped: the tempo and speed the song will start with.
                let (bpm, speed) = self.seq.timing();
                let m = self.rest;
                (
                    m.order,
                    m.pattern,
                    m.row,
                    speed.min(255) as u8,
                    tempo_of(bpm),
                    m.rows,
                )
            }
        };
        SongStatus {
            playing: self.is_playing(),
            preview: self.bank.preview_active() || self.deck.preview().is_some(),
            order,
            pattern,
            row,
            tick: self.place_in_row(),
            speed,
            tempo,
            rows,
            frames: self.played,
            version: 0,
            voices: Default::default(),
            count_in: if self.is_playing() {
                let left = self.starts_at.saturating_sub(self.played);
                left.min(MAX_COUNT_IN as u64) as u32
            } else {
                0
            },
        }
    }

    fn levels(&self, out: &mut [f32]) -> f32 {
        let n = out.len().min(self.channels);
        out[..n].copy_from_slice(&self.track_levels[..n]);
        self.preview_level
    }

    fn set_scopes(&mut self, on: bool) {
        if on == self.scopes {
            return;
        }
        self.scopes = on;
        // Frames rendered before the switch are not in the ring: flat, not stale.
        self.scope_ring.fill(0.0);
        self.bank.set_capture(on);
    }

    fn scope(&self, channel: usize, out: &mut [f32]) -> usize {
        if !self.scopes || channel >= self.channels {
            return 0;
        }
        // The frames that end where the audio is (`played`): the chunk `render` just wrote.
        let n = out
            .len()
            .min(SCOPE_MAX)
            .min(self.played.min(SCOPE_MAX as u64) as usize);
        let first = self.played - n as u64;
        let ring = &self.scope_ring[channel * SCOPE_RING..(channel + 1) * SCOPE_RING];
        for (i, o) in out[..n].iter_mut().enumerate() {
            *o = ring[((first + i as u64) % SCOPE_RING as u64) as usize];
        }
        n
    }
}

/// A native song the host already holds (an edited one, or one it read) as a song under live
/// control: see [`open_controlled_song`](super::open_controlled_song). Builds one engine for
/// each instrument a cell uses, so it **takes tens of milliseconds an engine: do it off the
/// audio thread** (on the web, before the song must sound). `options.subsong` is the order to
/// start at; `options.looped` whether the song goes round at its end. With `stopped` it is
/// silent until `SongControl::Play` and its voice never ends by itself (at the end of a song
/// that is not looped the transport stops at the top); without, it plays at once and ends where
/// the song does, after its tails ring out.
pub fn open_native(
    song: NativeSong,
    sample_rate: f32,
    options: SongOptions,
    stopped: bool,
) -> Result<Box<dyn Source>, String> {
    open_native_with(song, sample_rate, options, stopped, &NativeBuild::default())
}

/// [`open_native`] with how the song is built (the voice limit, the seed of the random
/// tables, the slots to build besides the ones the song uses, the DAW's old pitch).
pub fn open_native_with(
    song: NativeSong,
    sample_rate: f32,
    options: SongOptions,
    stopped: bool,
    build: &NativeBuild,
) -> Result<Box<dyn Source>, String> {
    let player = NativeSongPlayer::new(song, sample_rate, options, stopped, build)?;
    Ok(Box::new(PlayerSong::new(player, stopped, options.looped)))
}

/// [`open_native_with`] for a `.cmod` file's bytes (the ZIP the DAW writes, or its plain JSON).
/// The error is the reader's own: it says what is wrong with the file.
pub fn open_native_bytes(
    bytes: &[u8],
    sample_rate: f32,
    options: SongOptions,
    stopped: bool,
    build: &NativeBuild,
) -> Result<Box<dyn Source>, String> {
    open_native_with(read_cmod(bytes)?, sample_rate, options, stopped, build)
}
