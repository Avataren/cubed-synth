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
//! (no cell names it, and the build was not asked for it: `NativeBuild::extra_slots`) cannot be
//! previewed: the host rebuilds the song with the slot added.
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
//! [`LIVE_CELL_MAX_ORDER_ROWS`] rows the edit is ignored, the host rebuilds), `SetPatchParam` (the instrument's slot volume,
//! `ParamEdit { node: PATCH, param: PATCH_GAIN }`; a macro's value; any parameter of the
//! patch), `Timing` (the next row's tempo and speed, a "set now" override: the document's own
//! tempo and speed are a rebuild), mute and solo, loops, preview, the transport. A rebuild (the
//! host opens the edited song into another slot and `swap_commands`): a pattern's rows, the
//! order list or pattern list, tracks added or removed, interpolation ranges, a patch's
//! structure, slot assignments, a fractional tempo, a cell whose instrument has no engine yet.
//!
//! # Compatibility with the DAW
//!
//! The sequencer and the bank are held against the DAW's own event streams and song bank (see
//! `cubed_tracker::native` and `native_bank`). Pitch is equal temperament: the DAW played MIDI
//! 59 (B-3) and every higher note at 245.22 Hz, a bug of its Amiga period model since fixed
//! (`NativeBuild::daw_pitch` plays the old numbers, for comparison).

use cubed_tracker::native::{
    read_cmod, unpack, NativeCommand, NativeCtx, NativeObserver, NativePlayer, NativeProgram,
    NativeSong, PackedCell, RowInfo, MAX_TRACKS,
};
use cubed_tracker::Loop;

use super::native_bank::{slots_to_build, BankSink, NativeBuild, VoiceBank, BLOCK};
use super::player::{PlayerSong, SongPlayer};
use super::SongOptions;
use crate::song::{SongControl, SongLoop, SongStatus, SONG_MAX_CHANNELS};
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
/// Frames of each track's recent sound the player keeps for its scope: four blocks, so a
/// chunk of up to 256 frames still has its start whatever part of the staged block was
/// handed out. A power of two (a ring indexed by frame).
const SCOPE_RING: usize = 4 * BLOCK;
/// The most frames one `scope` call can return: the ring less the staged block.
const SCOPE_MAX: usize = SCOPE_RING - BLOCK;

/// The most rows a live `SetCell` is taken on: past this many rows of order list (every row of
/// every order position: `NativeProgram::order_rows`) the adapter ignores the edit and the host
/// rebuilds the song instead. An edit re-walks those rows (the tone-portamento pass), about a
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
    wraps: &'a mut WrapLog,
    rate: f64,
}

impl NativeObserver for Watch<'_> {
    fn row(&mut self, info: &RowInfo) {
        self.sink.row(info);
    }

    fn command(&mut self, ctx: &NativeCtx, command: &NativeCommand) {
        self.sink.command(ctx, command);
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
        let warnings = native_warnings(&song);
        let slots = slots_to_build(&song, &program, build);
        let bank = VoiceBank::build(&slots, sample_rate, build)?;
        // The patches' text is held by the engines' own structures from here on.
        drop(slots);
        drop(song);

        let live_cells = program.order_rows() <= LIVE_CELL_MAX_ORDER_ROWS;
        let mut seq = NativePlayer::new(program, sample_rate, build.player_options(options.looped));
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
        let tail_frames = longest_tail.min((MAX_TAIL_SECONDS * sample_rate as f64).ceil() as u64);
        let mut player = NativeSongPlayer {
            seq,
            bank,
            rate: sample_rate,
            head: 0,
            played: 0,
            out_l: [0.0; BLOCK],
            out_r: [0.0; BLOCK],
            read: BLOCK,
            log: PositionLog::new(),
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

    fn apply_masks(&mut self) {
        let audible = if self.solo != 0 {
            self.solo
        } else {
            !self.mute
        };
        self.bank.set_audible(audible);
    }

    fn play(&mut self) {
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
        self.wraps.clear();
        self.end = None;
        // Cancels the look-ahead, releases what sounds and puts the macros and the song's
        // volume back to the start.
        self.bank.restart(self.head);
        self.seq.play(self.head);
        self.running = true;
    }

    fn stop(&mut self) {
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
        self.log.clear();
        self.rows = audible.rows;
        self.rest = self.mark_at_sequencer(self.played, audible.rows);
        self.running = false;
        self.end = None;
    }

    fn seek(&mut self, order: usize, row: usize) {
        let rows = self.audible().rows;
        let was_playing = self.is_playing();
        self.bank.restart(self.head);
        if was_playing {
            self.seq.seek(order, row, self.head);
        } else {
            self.seq.stop_at(order, row, self.head);
            self.running = false;
        }
        self.log.clear();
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
        }
        self.bank.release_all(at);
        self.end = Some(at);
    }

    /// Runs the sequencer ahead of the audio, then renders the next block of the bank.
    fn next_block(&mut self) {
        if self.running && self.end.is_none() {
            let until = self.head + BLOCK as u64 + self.bank.lead_frames();
            let rate = self.rate as f64;
            let (log, rows) = (&mut self.log, &mut self.rows);
            let mut on_row = |info: &RowInfo| {
                *rows += 1;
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
                    wraps: &mut self.wraps,
                    rate,
                };
                self.seq.advance_to(until, &mut watch);
            }
            self.settle();
        }
        self.bank
            .render_block(self.head, &mut self.out_l, &mut self.out_r);
        for (peak, &now) in self.track_peaks.iter_mut().zip(self.bank.track_peaks()) {
            *peak = peak.max(now);
        }
        self.preview_peak = self.preview_peak.max(self.bank.preview_peak());
        if self.scopes {
            let at = (self.head % SCOPE_RING as u64) as usize;
            for t in 0..self.channels {
                let block = self.bank.track_scope(t);
                if block.len() == BLOCK {
                    self.scope_ring[t * SCOPE_RING + at..][..BLOCK].copy_from_slice(block);
                }
            }
        }
        self.head += BLOCK as u64;
        self.read = 0;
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
        let heard = self.bank.audible();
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

fn bit(channel: u8) -> u32 {
    1u32.checked_shl(channel as u32).unwrap_or(0)
}

impl SongPlayer for NativeSongPlayer {
    fn channels(&self) -> usize {
        self.channels
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let n = left.len().min(right.len());
        let mut at = 0;
        while at < n {
            if self.read >= BLOCK {
                self.next_block();
            }
            let k = (n - at).min(BLOCK - self.read);
            left[at..at + k].copy_from_slice(&self.out_l[self.read..self.read + k]);
            right[at..at + k].copy_from_slice(&self.out_r[self.read..self.read + k]);
            self.read += k;
            at += k;
        }
        self.played += n as u64;
        self.update_levels(n);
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
                self.bank
                    .preview_on(self.head, instrument, note, velocity, duration as u64);
            }
            SongControl::PreviewOff => self.bank.preview_off(self.head),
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
            }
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
            | SongControl::SidChip { .. } => {}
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
            preview: self.bank.preview_active(),
            order,
            pattern,
            row,
            tick: 0,
            speed,
            tempo,
            rows,
            frames: self.played,
            version: 0,
            voices: Default::default(),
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
