//! The sounds that MIDI songs are played on ([`MidiSet`]), changed while a song plays: the song
//! goes on, and only the synth under it is another one.
//!
//! That synth is built here an engine at a time, so that whoever calls can make sound in between:
//! the worker that plays a song ahead does, and then nothing breaks off.

use cubed_mixer::midi::{MidiSet, SongSounds, SynthBuild};
use cubed_mixer::songs::SongData;
use cubed_mixer::{Command, Source, VoiceId};

use crate::{say_error, state, State};

#[derive(Default)]
pub struct Sounds {
    /// What the MIDI songs built from now on are played on.
    pub set: MidiSet,
    /// Without the reverb and the chorus that they ask for.
    pub dry: bool,
    /// By source slot: what the synth of a MIDI song is made of but for the sounds.
    songs: Vec<Option<SongSounds>>,
    change: Option<Change>,
}

/// A synth that is being built for a song.
struct Change {
    source: u32,
    voice: VoiceId,
    build: SynthBuild<'static>,
    /// All of its engines are there.
    built: bool,
}

impl Sounds {
    pub fn new(sources: usize) -> Sounds {
        Sounds {
            songs: (0..sources).map(|_| None).collect(),
            ..Sounds::default()
        }
    }

    /// Source slot `source` holds `song` from now on.
    pub fn keep(&mut self, source: u32, song: &dyn Source) {
        if let Some(slot) = self.songs.get_mut(source as usize) {
            *slot = song.song_sounds();
        }
    }

    /// It is about to hold something else.
    pub fn forget(&mut self, source: u32) {
        if let Some(slot) = self.songs.get_mut(source as usize) {
            *slot = None;
        }
        self.change.take_if(|change| change.source == source);
    }

    fn begin(&mut self, source: u32, voice: VoiceId, set: MidiSet) -> Result<(), String> {
        let song = self.songs.get(source as usize).and_then(Option::as_ref);
        let song = song.ok_or_else(|| format!("no MIDI song in source slot {source}"))?;
        let build = song.begin_on(set)?;
        self.change = Some(Change {
            source,
            voice,
            build,
            built: false,
        });
        Ok(())
    }

    /// Builds one engine more, and after the last the synth around them. Then there is something:
    /// the command that hands it over.
    fn step(&mut self) -> Result<Option<Command>, String> {
        let Some(change) = &mut self.change else {
            return Ok(None);
        };
        if !change.built {
            change.built = change.build.step()? == 0;
            return Ok(None);
        }
        let song = self.songs.get(change.source as usize);
        let (Some(Some(song)), Some(change)) = (song, self.change.take()) else {
            return Ok(None);
        };
        let synth = song.finish(change.build)?;
        Ok(Some(Command::SongData {
            voice: change.voice,
            data: Box::new(SongData::Synth(Box::new(synth))),
        }))
    }
}

/// The sounds that the MIDI songs built from now on are played on (`cw_prepare_song` and
/// `cw_prepare_module`), by `MidiSet::code`: 0 our own.
#[no_mangle]
pub extern "C" fn cw_prepare_midi_set(set: u32) {
    state().sounds.set = midi_set(set).unwrap_or_default();
}

/// Whether the MIDI songs built from now on have the reverb and the chorus they ask for: 1, as it
/// is at first, or 0. A song that plays is told with `SongControl::SendEffects`.
#[no_mangle]
pub extern "C" fn cw_prepare_midi_effects(on: u32) {
    state().sounds.dry = on == 0;
}

fn midi_set(code: u32) -> Option<MidiSet> {
    MidiSet::from_code(u8::try_from(code).ok()?)
}

/// The MIDI song in source slot `source`, which plays on `voice`, is to be played on the sounds
/// `set` (`MidiSet::code`). Returns 1 if that has begun: `cw_song_sounds_step` does the rest. A
/// change that was under way is given up. 0, with the reason at `cw_error`, for what is no MIDI
/// song, or a set that is not known.
#[no_mangle]
pub extern "C" fn cw_song_sounds(source: u32, voice: f64, set: u32) -> u32 {
    let s = state();
    s.released.clear();
    s.error.clear();
    s.sounds.change = None;
    let set = midi_set(set).ok_or_else(|| format!("there is no set {set} of MIDI sounds"));
    let begun = set.and_then(|set| s.sounds.begin(source, VoiceId(voice as u64), set));
    match begun {
        Ok(()) => 1,
        Err(why) => {
            say_error(s, &why);
            0
        }
    }
}

/// Builds one engine for the change that `cw_song_sounds` began, 5 to 60 ms of work. Returns 1 while
/// there is more to do. 0: the song has its new sounds from the next block on, or, with a reason at
/// `cw_error`, keeps those it has.
#[no_mangle]
pub extern "C" fn cw_song_sounds_step() -> u32 {
    let s = state();
    s.released.clear();
    s.error.clear();
    match s.sounds.step() {
        Ok(Some(command)) => {
            s.mixer.apply(command);
            free_returned(s);
        }
        Ok(None) => {}
        Err(why) => {
            s.sounds.change = None;
            say_error(s, &why);
        }
    }
    s.sounds.change.is_some() as u32
}

/// Frees the synth that a song on `voice` was played on before, half a second of sound or more after
/// the change. Until then it is still heard, and nothing comes back.
#[no_mangle]
pub extern "C" fn cw_song_sounds_free(voice: f64) {
    let s = state();
    s.released.clear();
    s.mixer.apply(Command::SongData {
        voice: VoiceId(voice as u64),
        data: Box::new(SongData::Nothing),
    });
    free_returned(s);
}

/// What the mixer gives back in a message is freed in the message.
fn free_returned(s: &mut State) {
    s.mixer.take_returned(drop);
}
