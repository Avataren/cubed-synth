//! Songs as sources: AHX and HivelyTracker modules, Adlib Tracker II
//! modules, SID songs, and MOD, S3M and XM modules, each played by its
//! cubed-synth player.
//!
//! The DAW's native synth songs (`.cmod`) are here too ([`open_native`], and
//! [`NativeSongPlayer`] under it): the tracker's `NativePlayer` sequences them and the
//! synth voice bank ([`VoiceBank`], with its automation [`Lane`]s and voice [`Pool`])
//! plays them, one synth engine per instrument, voices handed out to the tracks as
//! the DAW's song bank hands them out.
//!
//! MIDI files ([`open_midi`]) play on the synth of [`crate::midi`]. [`import_midi`] makes a
//! native song of one, to edit, and [`export_midi`] a file of a native song.

use std::sync::Arc;

use cubed_ahx::player::AhxPlayer;
use cubed_dsp::Beat;
use cubed_opl::a2::player::A2Player;
use cubed_sid::{SidSong, SidSongPlayer};
use cubed_tracker::{Loop, Player, PlayerOptions, Probe};

use crate::midi::{MidiBank, MidiSet, MidiSongPlayer, SynthOptions};
use crate::song::{SongControl, SongInstrument, SongLoop, SongReader, SongStatus};
use crate::source::{Source, SourceEvent};

mod a2m;
mod ahx;
mod audition;
mod midi_export;
pub(crate) mod midi_import;
mod native;
mod native_audio;
mod native_bank;
mod native_chain;
mod native_click;
mod native_compare;
mod native_deck;
mod native_engine;
mod native_follow;
mod native_lane;
mod native_live;
mod native_meters;
mod native_moves;
mod native_play;
mod native_reach;
mod native_row;
mod native_rows;
mod native_strips;
mod native_tape;
mod player;
mod psid;
mod sid;

pub use crate::song_meters::EffectMeter;
pub use a2m::A2mPlayer;
pub use ahx::AhxSongPlayer;
pub use audition::OplAuditionSource;
pub use midi_export::{export_midi, ExportOptions, ExportReport, Exported, Guessed, Shared};
pub use midi_import::{
    import_midi, import_midi_into, midi_notes, midi_song_info, ImportOptions, ImportReport,
    Imported, Lost, MidiNotes, MidiSongInfo, MidiTrackInfo, Replaced,
};
pub use native::{
    native_warnings, open_native, open_native_bytes, open_native_with, NativeSongPlayer,
    LIVE_CELL_MAX_ORDER_ROWS,
};
pub use native_audio::{AudioPlay, AudioPlayClip, AudioPlayTrack};
pub use native_bank::{
    gate_lead_frames, lead_frames, ramp_anchor_frames, slots_to_build, used_slots, Allocation,
    BankSink, BankSlot, CellEngine, LaneKind, NativeBuild, NoteRecord, Pool, VoiceBank,
    BLOCK as NATIVE_BLOCK, MAX_VOICES as NATIVE_MAX_VOICES,
};
pub use native_chain::{
    chain_bytes, chain_plans, read_chain, ChainBox, ChainPlan, ChainStep, ChainWay, EffectPlan,
    KeyOf, Place,
};
pub use native_engine::{EngineNeed, ParamLane, TrackEngine};
pub use native_follow::{
    PatchShelf, SongFollow, SongStep, SongUpdate, StepDone, FETCH_AFTER_SECONDS,
};
pub use native_lane::{Ev, Lane, Seg};
pub use native_live::{LiveControl, MonitorMode, SongData, SongProgram};
pub use native_moves::TrackMoves;
pub use native_play::{
    ClipPlay, LaneNodes, LanePlay, LaneTarget, LanesPlay, Needed, SongNeeds, SongPlay, Spot,
    TrackPlay,
};
pub use native_reach::SongReach;
pub use native_row::SongRow;
pub use native_rows::{RowSpan, RowSpans, TICKS_PER_ROW};
pub use native_strips::{CellPath, CellPaths, SongSends, StripUse, TrackStrips};
pub use player::{PlayerSong, SongPlayer, CHUNK as PLAYER_CHUNK};
pub use psid::PsidSongPlayer;
pub use sid::SidPlayer;

/// The most frames a player is asked for at once; longer blocks are split,
/// so the players' buffers never grow past what the warm-up sized them for.
const CHUNK: usize = 256;
/// Frames played (and thrown away) before a song starts, so buffers that
/// grow on first use have grown before the audio thread plays it.
const WARM_UP_FRAMES: usize = 4096;
/// AHX's stereo separation for `.ahx` files (HVL files carry their own).
const AHX_STEREO_MODE: u8 = 2;

/// A song file format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SongFormat {
    /// AHX (`.ahx`) and HivelyTracker (`.hvl`) modules.
    Ahx,
    /// Adlib Tracker II modules (`.a2m`), on an emulated OPL3.
    A2m,
    /// cubed-synth's SID songs (`.asid`), on an emulated SID.
    Sid,
    /// ProTracker modules and their relatives (`.mod`).
    Mod,
    /// Scream Tracker 3 modules (`.s3m`), AdLib instruments included.
    S3m,
    /// FastTracker 2 modules (`.xm`).
    Xm,
    /// The another_synth DAW's native synth songs (`.cmod`: a ZIP of one `song.json`, or that
    /// JSON), played by a synth engine per instrument ([`open_native`]).
    Native,
    /// MIDI files (`.mid`, karaoke `.kar`, and `.rmi`), played by a synth engine per
    /// sound ([`open_midi`]).
    Midi,
}

impl SongFormat {
    /// The format a file extension names, in any case.
    pub fn from_extension(extension: &str) -> Option<SongFormat> {
        match extension.to_ascii_lowercase().as_str() {
            "ahx" | "hvl" => Some(SongFormat::Ahx),
            "a2m" => Some(SongFormat::A2m),
            "asid" => Some(SongFormat::Sid),
            "mod" => Some(SongFormat::Mod),
            "s3m" => Some(SongFormat::S3m),
            "xm" => Some(SongFormat::Xm),
            "cmod" => Some(SongFormat::Native),
            "mid" | "midi" | "kar" | "rmi" => Some(SongFormat::Midi),
            _ => None,
        }
    }
}

/// How a song plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SongOptions {
    /// The subsong (0 is the main song) for formats that have them. For a
    /// module, the order (position in its song) to start at, for modules
    /// that hold several tunes; a native song starts at that order too. A MIDI
    /// file starts at that bar, and one of several pieces (format 2) plays that
    /// piece.
    pub subsong: usize,
    /// Play on round the song's own loop; otherwise the voice ends when the
    /// song comes to its end.
    pub looped: bool,
    /// Modules: stereo width, 0 (mono) to 1 (the pans as written). None
    /// plays the module's own: 0.75 for MODs written for the Amiga's
    /// hard-panned channels, 1 otherwise.
    pub stereo_separation: Option<f32>,
    /// AHX and HVL: play through `cubed_ahx`'s band-limited ("hi-fi") oscillators instead of the replayer's
    /// own, which read their wave tables nearest-neighbour and so alias on high notes (as the original
    /// does). On by default; off is the reference render byte for byte. The tables the song needs are built
    /// while the player is built, never on the audio thread.
    pub ahx_hifi: bool,
    /// SID songs and PSID tunes: the chip they play on, as `SongControl::SidChip`'s `model`
    /// (`SID_CHIP_OWN`, the song's own, by default; `SID_CHIP_6581`, `SID_CHIP_8580`).
    pub sid_model: u8,
    /// SID songs and PSID tunes: which 6581, as `SongControl::SidChip`'s `revision` (an index of
    /// `SID_REVISIONS`; 0, the default, is R3).
    pub sid_revision: u8,
    /// MIDI files: the sounds they are played on. [`SongData::Synth`] changes them while a
    /// song plays.
    pub midi_set: MidiSet,
    /// MIDI files: with the reverb and the chorus they ask for, the default, or without.
    /// [`SongControl::SendEffects`] changes it while a song plays.
    pub midi_effects: bool,
}

impl Default for SongOptions {
    fn default() -> Self {
        Self {
            subsong: 0,
            looped: true,
            stereo_separation: None,
            ahx_hifi: true,
            sid_model: crate::song::SID_CHIP_OWN,
            sid_revision: 0,
            midi_set: MidiSet::Studio,
            midi_effects: true,
        }
    }
}

/// `SongControl::SidChip`'s codes as `cubed_sid`'s choice: the model (`None`, the song's own) and the
/// 6581 revision (`None`, the default). Codes it does not know are the defaults.
pub fn sid_chip(
    model: u8,
    revision: u8,
) -> (
    Option<cubed_sid::SidModel>,
    Option<cubed_sid::revision::DieRevision>,
) {
    use crate::song::{SID_CHIP_6581, SID_CHIP_8580, SID_REVISIONS};
    let model = match model {
        SID_CHIP_6581 => Some(cubed_sid::SidModel::Sid6581),
        SID_CHIP_8580 => Some(cubed_sid::SidModel::Sid8580),
        _ => None,
    };
    let revision = SID_REVISIONS
        .get(revision as usize)
        .filter(|name| !name.is_empty())
        .and_then(|name| cubed_sid::revision::DieRevision::from_name(name));
    (model, revision)
}

/// A song ready to play at `sample_rate`. Build it off the audio thread: it
/// parses the file and warms the player up.
pub fn open_song(
    format: SongFormat,
    bytes: &[u8],
    sample_rate: f32,
    options: SongOptions,
) -> Result<Box<dyn Source>, String> {
    Ok(match format {
        SongFormat::Ahx => Box::new(AhxSong::new(bytes, sample_rate, options)?),
        SongFormat::A2m => Box::new(A2mSong::new(bytes, sample_rate, options)?),
        SongFormat::Sid => Box::new(SidSongSource::new(bytes, sample_rate, options)?),
        SongFormat::Mod | SongFormat::S3m | SongFormat::Xm => {
            open_module_song(format, bytes, sample_rate, options, false)?
        }
        SongFormat::Native => {
            open_native_bytes(bytes, sample_rate, options, false, &NativeBuild::default())?
        }
        SongFormat::Midi => open_midi(
            bytes,
            options.midi_set.bank(),
            sample_rate,
            options,
            false,
            &SynthOptions::default(),
        )?,
    })
}

/// A MOD, S3M or XM file as a song under live control, ready to play at
/// `sample_rate`. It is a [`Source`] like any other, and the host also
/// [steers](SongControl) it with `SourceEvent::Song` and reads it back through
/// `Source::song_reader`. `stopped` opens it under transport control and stopped:
/// it makes no sound until `SongControl::Play` (a note preview or a seek works
/// meanwhile), and its voice never ends by itself, so an editor keeps one voice for
/// as long as it has the module open; at the end of a song that does not repeat
/// (`SongOptions::looped` false or `SongControl::Looped(false)`) the transport
/// stops at the top instead. With `stopped` false it is `open_song`'s: it plays at
/// once, and ends where the song does (when not looped).
///
/// Build it off the audio thread (it prepares every sample, rings and tables).
/// Errors for the other formats.
pub fn open_module_song(
    format: SongFormat,
    bytes: &[u8],
    sample_rate: f32,
    options: SongOptions,
    stopped: bool,
) -> Result<Box<dyn Source>, String> {
    let format = match format {
        SongFormat::Mod => cubed_tracker::Format::Mod,
        SongFormat::S3m => cubed_tracker::Format::S3m,
        SongFormat::Xm => cubed_tracker::Format::Xm,
        _ => return Err("not a tracker module format (MOD, S3M, XM)".into()),
    };
    let module = cubed_tracker::load_format(format, bytes)?;
    Ok(open_module(module, sample_rate, options, stopped))
}

/// A song file of any format that can be put under live control, ready to play at
/// `sample_rate`: what a host that only has the file's bytes (the worklet) opens. A source
/// like [`open_module_song`]'s: it takes `SourceEvent::Song(SongControl)` and gives a
/// `song_reader`; `stopped` opens it stopped and its voice never ends by itself.
///
/// MOD, S3M and XM modules (see [`open_module_song`]), Adlib Tracker II songs ([`open_a2m`])
/// AHX/HVL songs ([`open_ahx`]), SID songs ([`open_sid`]; a `.asid`), PSID/RSID tunes ([`open_psid_at`]; a
/// `.sid`, told by its magic), the DAW's native synth songs ([`open_native_bytes`]; a `.cmod`: a ZIP or its
/// plain JSON, built with `NativeBuild::default()`: a host that wants another build opens it itself) and MIDI
/// files ([`open_midi`], on the bank of this crate).
pub fn open_controlled_song(
    format: SongFormat,
    bytes: &[u8],
    sample_rate: f32,
    options: SongOptions,
    stopped: bool,
) -> Result<Box<dyn Source>, String> {
    open_controlled_song_at(format, bytes, sample_rate, options, stopped, 0.0)
}

/// [`open_controlled_song`] for a host that starts a PSID tune `start` seconds in (its code is run to there
/// while it builds; a tune's seek is a rebuild). Every other format starts where it starts and ignores `start`.
/// A `.sid` plays the subsong `options.subsong`, 0-based, as given.
pub fn open_controlled_song_at(
    format: SongFormat,
    bytes: &[u8],
    sample_rate: f32,
    options: SongOptions,
    stopped: bool,
    start: f64,
) -> Result<Box<dyn Source>, String> {
    match format {
        SongFormat::Mod | SongFormat::S3m | SongFormat::Xm => {
            open_module_song(format, bytes, sample_rate, options, stopped)
        }
        SongFormat::A2m => {
            let song = cubed_opl::a2::parse(bytes)
                .map_err(|e| format!("Cannot read this A2M module: {e}"))?;
            open_a2m(song, sample_rate, options, stopped)
        }
        SongFormat::Ahx => {
            let song = cubed_ahx::format::parse(bytes).map_err(|e| e.to_string())?;
            open_ahx(song, sample_rate, options, stopped)
        }
        // A `.sid` (PSID, RSID: a C64 program) or a `.asid` (cubed-synth's own SID songs).
        SongFormat::Sid if cubed_sid::psid::looks_like_psid(bytes) => {
            let mut player = PsidSongPlayer::new(bytes, sample_rate, Some(options.subsong), start)?;
            player.control(SongControl::SidChip {
                model: options.sid_model,
                revision: options.sid_revision,
            });
            if !stopped {
                player.control(SongControl::Play);
            }
            Ok(Box::new(PlayerSong::new(player, stopped, true)))
        }
        SongFormat::Sid => {
            let song = SidSong::parse(bytes).map_err(|e| e.to_string())?;
            open_sid(song, sample_rate, options, stopped)
        }
        SongFormat::Native => open_native_bytes(
            bytes,
            sample_rate,
            options,
            stopped,
            &NativeBuild::default(),
        ),
        SongFormat::Midi => open_midi(
            bytes,
            options.midi_set.bank(),
            sample_rate,
            options,
            stopped,
            &SynthOptions::default(),
        ),
    }
}

/// A MIDI file as a song under live control (see [`open_controlled_song`]), on the sounds of
/// `bank` (whatever set `options` name). Not looped, it ends when its last notes have died away; looped, it goes round by
/// the file's own loop points if it has any. Builds a synth engine for each sound the song
/// uses: do it off the audio thread. A host that wants the title or the instruments makes the
/// [`MidiSongPlayer`] itself and puts it in a [`PlayerSong`].
pub fn open_midi(
    bytes: &[u8],
    bank: &MidiBank,
    sample_rate: f32,
    options: SongOptions,
    stopped: bool,
    synth: &SynthOptions,
) -> Result<Box<dyn Source>, String> {
    let mut player = MidiSongPlayer::open(bytes, bank, sample_rate, options.subsong, synth)?;
    player.set_looped(options.looped);
    player.control(SongControl::SendEffects(options.midi_effects));
    if !stopped {
        player.control(SongControl::Play);
    }
    Ok(Box::new(PlayerSong::new(player, stopped, options.looped)))
}

/// An Adlib Tracker II song the host already holds (an edited one) as a song under live
/// control: see [`open_controlled_song`]. `options.subsong` is the order to start at.
/// Builds the player and plays its first moments to warm it up: do it off the audio thread.
/// An error says why the song cannot play (its order list holds no pattern).
pub fn open_a2m(
    song: cubed_opl::a2::A2mSong,
    sample_rate: f32,
    options: SongOptions,
    stopped: bool,
) -> Result<Box<dyn Source>, String> {
    let mut player = A2mPlayer::new(song, sample_rate)?;
    if options.subsong > 0 {
        player.control(SongControl::Seek {
            order: options.subsong.min(u16::MAX as usize) as u16,
            row: 0,
        });
    }
    if !stopped {
        player.control(SongControl::Play);
    }
    Ok(Box::new(PlayerSong::new(player, stopped, options.looped)))
}

/// An AHX or HVL song the host already holds (an edited one) as a song under live control: see
/// [`open_controlled_song`]. `options.subsong` is the subsong to start. Builds the player and
/// plays its first moments to warm it up: do it off the audio thread. An error says why the
/// engine cannot play the song.
pub fn open_ahx(
    song: cubed_ahx::format::Song,
    sample_rate: f32,
    options: SongOptions,
    stopped: bool,
) -> Result<Box<dyn Source>, String> {
    let mut player =
        AhxSongPlayer::with_hifi(song, sample_rate, options.subsong, options.ahx_hifi)?;
    if !stopped {
        player.control(SongControl::Play);
    }
    Ok(Box::new(PlayerSong::new(player, stopped, options.looped)))
}

/// A SID song the host already holds (an edited one) as a song under live control: see
/// [`open_controlled_song`]. `options.subsong` is the subsong to start. A SID song starts stopped
/// (its preview mode); `stopped` false plays it at once. Build it off the audio thread.
pub fn open_sid(
    song: SidSong,
    sample_rate: f32,
    options: SongOptions,
    stopped: bool,
) -> Result<Box<dyn Source>, String> {
    let mut player = SidPlayer::new(song, sample_rate, options.subsong)?;
    player.control(SongControl::SidChip {
        model: options.sid_model,
        revision: options.sid_revision,
    });
    if !stopped {
        player.control(SongControl::Play);
    }
    Ok(Box::new(PlayerSong::new(player, stopped, options.looped)))
}

/// A PSID or RSID tune (a `.sid`: a C64 program) under live control, play-only: `Play`, `Stop`, mute and solo
/// by voice, the position in seconds, levels and scopes (see `SongPlayer` for PSID in the README). `subsong` is
/// 0-based (`None`: the file's start song) and `seconds` where in it the tune starts (the tune's code is run to
/// there: a seek is a build, never a control). **Runs the tune's init routine and the seek: build it off the audio
/// thread.** A BASIC RSID or a file the player cannot run is an error that says why.
pub fn open_psid_at(
    bytes: &[u8],
    sample_rate: f32,
    subsong: Option<usize>,
    seconds: f64,
    stopped: bool,
) -> Result<Box<dyn Source>, String> {
    let mut player = PsidSongPlayer::new(bytes, sample_rate, subsong, seconds)?;
    if !stopped {
        player.control(SongControl::Play);
    }
    Ok(Box::new(PlayerSong::new(player, stopped, true)))
}

/// An Adlib instrument to play by hand: a voice that takes `SourceEvent::NoteOn`, `NoteOff` and
/// `AllNotesOff`, and `SongControl::SetInstrument` to change the instrument under the notes
/// that sound (an instrument editor's keyboard). `voices` (1-18) notes sound at once. It
/// never ends by itself and costs nothing while silent. Makes a chip: do it off the audio
/// thread.
pub fn open_opl_audition(
    instrument: &SongInstrument,
    sample_rate: f32,
    voices: usize,
) -> Box<dyn Source> {
    Box::new(OplAuditionSource::new(sample_rate, instrument, voices))
}

/// [`open_module_song`] for a module the host already holds (an edited one).
pub fn open_module(
    module: cubed_tracker::Module,
    sample_rate: f32,
    options: SongOptions,
    stopped: bool,
) -> Box<dyn Source> {
    Box::new(ModuleSong::new(module, sample_rate, options, stopped))
}

/// Calls `render` on chunks of at most [`CHUNK`] frames.
fn chunked(left: &mut [f32], right: &mut [f32], mut render: impl FnMut(&mut [f32], &mut [f32])) {
    let n = left.len().min(right.len());
    let mut at = 0;
    while at < n {
        let k = (n - at).min(CHUNK);
        render(&mut left[at..at + k], &mut right[at..at + k]);
        at += k;
    }
}

fn warm_up(mut render: impl FnMut(&mut [f32], &mut [f32])) {
    let (mut left, mut right) = ([0.0; CHUNK], [0.0; CHUNK]);
    for _ in 0..WARM_UP_FRAMES / CHUNK {
        render(&mut left, &mut right);
    }
}

struct AhxSong {
    player: AhxPlayer,
    looped: bool,
}

impl AhxSong {
    fn new(bytes: &[u8], sample_rate: f32, options: SongOptions) -> Result<AhxSong, String> {
        let mut player = AhxPlayer::new(bytes, sample_rate.round() as u32, AHX_STEREO_MODE)?;
        player.set_hifi(options.ahx_hifi);
        player.play();
        warm_up(|l, r| {
            player.render(l, r);
        });
        if !player.restart(options.subsong) {
            player.restart(0);
        }
        player.play();
        Ok(AhxSong {
            player,
            looped: options.looped,
        })
    }
}

impl Source for AhxSong {
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
        chunked(left, right, |l, r| {
            self.player.render(l, r);
        });
        self.looped || !self.player.song_end_reached()
    }
}

struct A2mSong {
    player: A2Player,
    looped: bool,
}

impl A2mSong {
    fn new(bytes: &[u8], sample_rate: f32, options: SongOptions) -> Result<A2mSong, String> {
        let mut player = A2Player::new(bytes, sample_rate as f64)?;
        player.play();
        warm_up(|l, r| {
            player.render(l, r);
        });
        player.seek(0, 0);
        Ok(A2mSong {
            player,
            looped: options.looped,
        })
    }
}

impl Source for A2mSong {
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
        chunked(left, right, |l, r| {
            self.player.render(l, r);
        });
        self.looped || !self.player.song_end_reached()
    }
}

struct SidSongSource {
    player: SidSongPlayer,
    looped: bool,
}

impl SidSongSource {
    fn new(bytes: &[u8], sample_rate: f32, options: SongOptions) -> Result<SidSongSource, String> {
        let song = SidSong::parse(bytes).map_err(|e| e.to_string())?;
        let model = song.model;
        // Its buffers are sized when it is built: no warm-up needed.
        let mut player =
            SidSongPlayer::with_model(song, model, sample_rate as f64, options.subsong)
                .map_err(|e| e.to_string())?;
        let (model, revision) = sid_chip(options.sid_model, options.sid_revision);
        player.set_chip(model, revision);
        Ok(SidSongSource {
            player,
            looped: options.looped,
        })
    }
}

impl Source for SidSongSource {
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
        chunked(left, right, |l, r| {
            self.player.render(l);
            r.copy_from_slice(l);
        });
        self.looped || !self.player.looped()
    }

    /// A song played as music takes one control: another chip.
    fn event(&mut self, event: crate::source::SourceEvent) {
        if let crate::source::SourceEvent::Song(SongControl::SidChip { model, revision }) = event {
            let (model, revision) = sid_chip(model, revision);
            self.player.set_chip(model, revision);
        }
    }
}

/// A tracker module, played by cubed-tracker (which allocates nothing once
/// built, so it needs no warm-up), with a probe the host reads and
/// `SongControl`s it can send.
struct ModuleSong {
    player: Player,
    probe: Arc<Probe>,
    /// Under transport control: the voice never ends by itself.
    controlled: bool,
    rate: f32,
}

impl ModuleSong {
    fn new(
        module: cubed_tracker::Module,
        sample_rate: f32,
        options: SongOptions,
        stopped: bool,
    ) -> ModuleSong {
        let probe = Probe::new(module.channels);
        let mut player = Player::new(
            module,
            sample_rate,
            PlayerOptions {
                looped: options.looped,
                stereo_separation: options.stereo_separation,
                ..Default::default()
            },
        );
        if options.subsong > 0 {
            player.seek(options.subsong, 0);
        }
        if stopped {
            player.stop();
        }
        player.attach_probe(probe.clone());
        ModuleSong {
            player,
            probe,
            controlled: stopped,
            rate: sample_rate,
        }
    }

    fn control(&mut self, control: SongControl) {
        let player = &mut self.player;
        match control {
            SongControl::Play => player.play(),
            SongControl::Stop => player.stop(),
            SongControl::Seek { order, row } => player.seek(order as usize, row as usize),
            SongControl::Loop(repeat) => player.set_loop(match repeat {
                SongLoop::None => Loop::None,
                SongLoop::Pattern { order } => Loop::Pattern(order as usize),
                SongLoop::Range { order, row0, row1 } => Loop::Range {
                    order: order as usize,
                    row0: row0 as usize,
                    row1: row1 as usize,
                },
            }),
            SongControl::Mute { channel, on } => player.set_mute(channel as usize, on),
            SongControl::Solo { channel, on } => player.set_solo(channel as usize, on),
            SongControl::MuteMask(mask) => player.set_mute_mask(mask),
            SongControl::SoloMask(mask) => player.set_solo_mask(mask),
            SongControl::PreviewOn {
                instrument,
                note,
                velocity,
                duration,
            } => {
                player.preview_on(instrument, note, velocity, duration);
            }
            SongControl::PreviewOff => player.preview_off(),
            SongControl::Looped(on) => player.set_looped(on),
            SongControl::Scopes(on) => self.probe.set_scopes(on),
            SongControl::SetCell(cell) => {
                player.set_cell(
                    cell.pattern as usize,
                    cell.row as usize,
                    cell.channel as usize,
                    cubed_tracker::Cell {
                        note: match cell.note {
                            0 => cubed_tracker::Note::None,
                            255 => cubed_tracker::Note::Off,
                            midi => cubed_tracker::Note::On(midi),
                        },
                        period: cell.period,
                        instrument: cell.instrument,
                        volume: cell.volume,
                        effect: cell.effect,
                        param: cell.param,
                    },
                );
            }
            // Other formats': a module's instruments, timing and order list are a new song.
            SongControl::SetInstrument(_)
            | SongControl::Timing { .. }
            | SongControl::SetOrder { .. }
            | SongControl::SetRestart(_)
            | SongControl::SetTableRow { .. }
            | SongControl::SeekVoice { .. }
            | SongControl::VoiceLoop { .. }
            | SongControl::SidChip { .. }
            | SongControl::SendEffects(_)
            | SongControl::Meters(_)
            | SongControl::SetPatchParam { .. } => {}
        }
    }
}

impl Source for ModuleSong {
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
        let more = self.player.render(left, right);
        if !more && self.controlled {
            // The song ran out: stop at the top, and keep the voice.
            self.player.stop();
            self.player.seek(0, 0);
            return true;
        }
        more
    }

    fn event(&mut self, event: SourceEvent) {
        if let SourceEvent::Song(control) = event {
            self.control(control);
        }
    }

    fn song_reader(&self) -> Option<Arc<dyn SongReader>> {
        Some(self.probe.clone())
    }

    /// (A module says how fast it goes, not where its bars are.)
    fn beat(&self) -> Option<Beat> {
        let tempo = self.probe.status().tempo as f64;
        Some(Beat::standing(tempo, self.rate))
    }
}

impl From<cubed_tracker::Status> for SongStatus {
    fn from(s: cubed_tracker::Status) -> SongStatus {
        SongStatus {
            playing: s.playing,
            preview: s.preview,
            order: s.order,
            pattern: s.pattern,
            row: s.row,
            tick: s.tick,
            speed: s.speed,
            tempo: s.tempo,
            rows: s.rows,
            frames: s.frames,
            version: s.version,
            voices: Default::default(),
            count_in: 0,
        }
    }
}

/// A module song's probe is its reader.
impl SongReader for Probe {
    fn status(&self) -> SongStatus {
        Probe::status(self).into()
    }

    fn channels(&self) -> usize {
        Probe::channels(self)
    }

    fn levels(&self, out: &mut [f32]) -> usize {
        Probe::levels(self, out)
    }

    fn scope(&self, channel: usize, out: &mut [f32]) -> usize {
        Probe::scope(self, channel, out)
    }

    fn scope_position(&self, channel: usize) -> u64 {
        Probe::scope_position(self, channel)
    }

    fn scopes_enabled(&self) -> bool {
        Probe::scopes_enabled(self)
    }

    fn alive(&self) -> bool {
        Probe::alive(self)
    }
}
