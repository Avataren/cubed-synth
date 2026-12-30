//! What reaches a native song while it plays, besides [`SongControl`](crate::song::SongControl):
//! finished blocks, each in exchange for the one it replaces ([`SongData`]), and controls that
//! are plain values ([`LiveControl`]). A MIDI song takes one block too, another synth.

use std::sync::Arc;

use cubed_tracker::native::tab::Play;
use cubed_tracker::native::{Meter, NativeProgram, Output, Returns, Strip};

use super::native_audio::AudioPlay;
use super::native_bank::CellEngine;
use super::native_chain::{ChainBox, Place};
use super::native_engine::TrackEngine;
use super::native_moves::TrackMoves;
use super::native_play::{ClipPlay, LanesPlay, SongPlay};
use super::native_strips::{CellPaths, SongSends};
use crate::midi::MidiSynth;

/// A block of a song, built off the audio thread, for
/// [`NativeSongPlayer::deliver`](super::NativeSongPlayer::deliver): the player takes what is in
/// it and leaves what it replaced, or [`SongData::Nothing`], to be freed where it came from.
///
/// Patterns are by their place in the program the player has at the time.
#[derive(Default)]
pub enum SongData {
    /// Nothing. Delivered, it fetches an engine that has faded out, if there is one, or effects
    /// that have: what was replaced last is fetched so, some 10 ms after it was.
    #[default]
    Nothing,
    /// The notes of a track in a pattern; `None`: it has none any more. (The engine for a new
    /// instrument comes before it.)
    Clip {
        pattern: u16,
        track: u8,
        clip: Option<Arc<ClipPlay>>,
    },
    Lanes {
        pattern: u16,
        track: u8,
        lanes: Option<Arc<LanesPlay>>,
    },
    /// An instrument for the clips and keys of a track, and for its cells on a drum kit.
    Engine(Box<TrackEngine>),
    /// An engine for cells: a slot's, or a track's own on it.
    Cells(CellEngine),
    /// Which engines the tracks' cells play on and where their strips are. Before the engines
    /// it names.
    Paths(Box<CellPaths>),
    /// The reverb and the chorus.
    Sends(Box<SongSends>),
    /// The effects on a track or on the song, built with those of them the player has not got
    /// ([`SongFollow::chain`](super::SongFollow::chain)). They fade in, and those that are gone
    /// fade out: [`Nothing`](Self::Nothing) fetches them some 10 ms later. The way of the track's
    /// cells to it comes before ([`Paths`](Self::Paths)).
    Chain(Box<ChainBox>),
    /// The patterns' cells, the order list, the start tempo and the number of tracks.
    Program(Box<SongProgram>),
    /// The clips of recorded sound; `None`: the song has none any more. (The engine for a track
    /// that is new to them comes before it.) A clip that is under way and still there goes on
    /// without a break.
    ///
    /// Its places are those of the program the player has: after a [`Program`](Self::Program) no
    /// clip starts until this has come, too, and then what has begun meanwhile comes in.
    Audio(Option<Arc<AudioPlay>>),
    /// For a MIDI song: a synth for the same song on other sounds
    /// ([`SongSounds`](crate::midi::SongSounds)). It takes over within a block, in the middle
    /// of what is played, and the one before dies away. [`Nothing`](Self::Nothing) fetches that
    /// half a second later.
    Synth(Box<MidiSynth>),
}

impl From<Option<Box<MidiSynth>>> for SongData {
    fn from(synth: Option<Box<MidiSynth>>) -> SongData {
        synth.map_or(SongData::Nothing, SongData::Synth)
    }
}

impl SongData {
    /// What it is, for a log.
    pub fn name(&self) -> &'static str {
        match self {
            SongData::Nothing => "Nothing",
            SongData::Clip { .. } => "Clip",
            SongData::Lanes { .. } => "Lanes",
            SongData::Engine(_) => "Engine",
            SongData::Cells(_) => "Cells",
            SongData::Paths(_) => "Paths",
            SongData::Sends(_) => "Sends",
            SongData::Chain(_) => "Chain",
            SongData::Program(_) => "Program",
            SongData::Audio(_) => "Audio",
            SongData::Synth(_) => "Synth",
        }
    }
}

/// See [`SongData::Program`].
pub struct SongProgram {
    pub program: NativeProgram,
    /// The clips and lanes, by the patterns of `program`.
    pub play: SongPlay,
    /// Patterns the song had before keep the clips and lanes they have, whatever `play` says
    /// of them: only new patterns need any in it.
    pub keep: bool,
    /// Tracks are at other places than before, with all the player has of them: its engines and
    /// effects, and what sounds. `None`: whatever is new at a place, the player has the same there.
    pub moves: Option<TrackMoves>,
}

/// What is set on a playing song by hand, or by an edit that needs no block. Tracks count from 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LiveControl {
    /// A track's faders.
    Strip { track: u8, strip: Strip },
    /// The reverb and the chorus all tracks send to.
    Returns(Returns),
    /// The song's own level and limiter; `None`: it has none.
    Output(Option<Output>),
    /// Rows of a beat and of a bar, of the song or of one pattern (which then has its own).
    Meter { pattern: Option<u16>, meter: Meter },
    /// A key on a track, played by an instrument the track has an engine of
    /// ([`NativeBuild::armed`](super::NativeBuild::armed)), 1-127 strong, of which the patch is
    /// told as much as `touch` says (0-1, that of the clip it is played along with). It is heard
    /// on a muted track, too.
    KeyOn {
        track: u8,
        slot: u8,
        pitch: u8,
        velocity: u8,
        touch: f32,
    },
    /// A key that is played as a note of a tab is: on a string, hammered on to from the key before
    /// on it, bent, muted. It lasts for `len` ticks at the song's tempo, which its bend is spread
    /// over, or until it is let go of, if that is sooner; 0: until then, and a bend takes a beat.
    Pluck {
        track: u8,
        slot: u8,
        pitch: u8,
        velocity: u8,
        touch: f32,
        len: u16,
        play: Play,
    },
    /// Lets go of a key; `pitch` 255: of all of the track.
    KeyOff { track: u8, pitch: u8 },
    /// The pitch wheel, in semitones. While it is in hand the track's lane rests; not a number
    /// gives it back.
    Bend { track: u8, semitones: f32 },
    /// A macro (0-3) by hand, 0-1, likewise.
    Macro { track: u8, index: u8, value: f32 },
    /// The pedal that holds the keys.
    Pedal { track: u8, down: bool },
    /// A click on every beat, this loud (0-2); 0 is off.
    Metronome { level: f32 },
    /// The next `Play` counts so many beats first; 0: it does not.
    CountIn { beats: u8 },
    /// The notes of these tracks (a bit each) that sound now, those of cells and those that ring
    /// on, are not heard any more; held notes of clips are. For tracks that were muted, just
    /// before the song has others in their places.
    Hush { tracks: u32 },
    /// The most notes of clips and keys at once.
    NoteLimit(u16),
    /// Whether a track that plays recordings hears the computer's input
    /// ([`Source::hear`](crate::source::Source::hear)) as well. It is heard on a muted track, too,
    /// as keys by hand are, and whether the song plays or not.
    Monitor { track: u8, mode: MonitorMode },
    /// A number an effect of a chain is set to, by its place among
    /// [`EffectKind::params`](crate::effects::EffectKind::params). It glides there.
    Effect {
        place: Place,
        id: u32,
        param: u8,
        value: f32,
    },
    /// The switch of an effect.
    EffectOff { place: Place, id: u32, off: bool },
    /// What a chain lifts the sound by before its first effect and brings it down again behind the
    /// last, in dB, and the switch for all of it.
    ChainHead {
        place: Place,
        input_db: f32,
        off: bool,
    },
    /// The song's loudness and its true peak are measured from now on
    /// ([`SongReader::meters`](crate::SongReader::meters)). A song that starts does this by itself.
    MeterReset,
    /// Shows what the effects of a place do, and keeps the sound behind the one with this number
    /// ([`SongReader::watched`](crate::SongReader::watched)). `None`: nobody looks.
    Watch(Option<(Place, u32)>),
    /// To compare by ear. `true`: the song is heard without its effects, but with its level and
    /// its soft limiter; `false`: with them. Each at so many dB, 0 at most: nothing is lifted.
    /// `None`: as it is. It takes 20 ms from one to the other. The meters are not touched by it.
    Compare(Option<(bool, f32)>),
    /// What this effect listens to is heard in the place of what it makes, until the song is
    /// stopped or another one is asked for.
    Listen(Option<u32>),
}

/// See [`LiveControl::Monitor`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MonitorMode {
    /// Only its clips.
    #[default]
    Off,
    /// Both.
    With,
    /// Only the input, while the track is recorded over: its clips rest.
    Only,
}
