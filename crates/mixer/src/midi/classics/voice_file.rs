//! A file of an instrument as a list of sounds, for a program that keeps such files: what is in
//! it, and the patch of one of them.
//!
//! [`voice_bank`](super::voice_bank) makes a bank of a file, to play a song on it. A bank has 128
//! programs, and a file may hold more: a Prophet-5's memory has 200, a collection for the DX7
//! thousands.
//!
//! The bytes are anybody's. A file that is not what it says gives an error, and so does a single
//! sound that is out of the instrument's bounds, when it is asked for.

use serde_json::{json, Value};

use super::super::presets::PresetSource;
use super::super::{dx7_bank, Dx7Voice};
use super::{own, Classic, Voice, ALL};

/// A sound as its file has it, and what the file cannot say of it.
#[derive(Clone, Copy, Debug, Default)]
pub struct FileSound<'a> {
    /// Its place in the file, from 0.
    pub index: usize,
    /// Its name, where the one of the file is not wanted: the formats of some instruments have
    /// none.
    pub name: Option<&'a str>,
    /// How much louder it is made, in dB.
    pub db: f32,
    /// All voices of the instrument play the key together. A switch of the Juno-106 that is not
    /// stored with a patch; the others keep it in the sound, and it does nothing to them.
    pub unison: bool,
}

/// The sounds of a file.
pub struct VoiceFile {
    voices: Voices,
}

enum Voices {
    Dx7(Vec<Dx7Voice>),
    Classic(&'static Classic, Vec<Voice>),
}

impl VoiceFile {
    /// The largest file that is looked at.
    pub const MOST_BYTES: usize = 4 << 20;
    /// The most sounds a file may have.
    pub const MOST_SOUNDS: usize = 8192;
    /// How much louder or softer than the file has it a sound can be made, in dB.
    pub const MOST_DB: f32 = 24.0;

    /// Reads a file of a DX7 or of one of the classic synths, known by what is in it. The error
    /// is for a person: what is wrong with the file.
    pub fn read(file: &[u8]) -> Result<VoiceFile, String> {
        if file.is_empty() {
            return Err("the file is empty".into());
        }
        if file.len() > Self::MOST_BYTES {
            let most = Self::MOST_BYTES >> 20;
            return Err(format!("the file is larger than {most} MB"));
        }
        let voices = Self::voices(file)?;
        let file = VoiceFile { voices };
        if file.len() > Self::MOST_SOUNDS {
            let most = Self::MOST_SOUNDS;
            return Err(format!("there are more than {most} sounds in it"));
        }
        Ok(file)
    }

    fn voices(file: &[u8]) -> Result<Voices, String> {
        for classic in ALL {
            let voices = (classic.read)(file)?;
            if !voices.is_empty() {
                return Ok(Voices::Classic(classic, voices));
            }
        }
        let none = "there are no DX7 voices in it";
        match Dx7Voice::read(file) {
            Ok(voices) => Ok(Voices::Dx7(voices)),
            Err(e) if e == none => Err("there are no sounds in it that this synth reads".into()),
            Err(e) => Err(e),
        }
    }

    /// Whose sounds they are.
    pub fn source(&self) -> PresetSource {
        match &self.voices {
            Voices::Dx7(_) => PresetSource::Dx7,
            Voices::Classic(classic, _) => classic.source,
        }
    }

    pub fn len(&self) -> usize {
        match &self.voices {
            Voices::Dx7(voices) => voices.len(),
            Voices::Classic(_, voices) => voices.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What the sound at a place is called: the name in the file, or its place on the instrument
    /// ("A11", "Tone 3"). A name of blanks is empty.
    pub fn name(&self, index: usize) -> Option<&str> {
        match &self.voices {
            Voices::Dx7(voices) => voices.get(index).map(Dx7Voice::name),
            Voices::Classic(_, voices) => voices.get(index).map(|v| v.name.as_str()),
        }
    }

    /// What the file says of the sound at a place and this synth has nothing for, a sentence each,
    /// for a person: an instrument of a tracker may do more than a node. Nothing, mostly. (A
    /// reader puts them in the voice, as `lost`.)
    pub fn left_out(&self, index: usize) -> Vec<String> {
        let lost = match &self.voices {
            Voices::Dx7(_) => None,
            Voices::Classic(_, voices) => {
                voices.get(index).and_then(|v| v.voice["lost"].as_array())
            }
        };
        let text = |what: &Value| what.as_str().map(str::to_string);
        lost.into_iter().flatten().filter_map(text).collect()
    }

    /// Whether the sound at a place can be played: some number of it may be one that the
    /// instrument does not have.
    pub fn check(&self, index: usize) -> Result<(), String> {
        match &self.voices {
            // (Its reader takes the nearest number that there is.)
            Voices::Dx7(voices) => voices.get(index).map(|_| ()).ok_or_else(|| lost(index)),
            Voices::Classic(classic, voices) => {
                let voice = voices.get(index).ok_or_else(|| lost(index))?;
                (classic.program)(&voice.voice).map(|_| ())
            }
        }
    }

    /// The patch of a sound as JSON text, as [`preset_json`](super::super::preset_json) gives
    /// those that come with the program.
    pub fn patch(&self, sound: &FileSound) -> Result<String, String> {
        let index = sound.index;
        let own_name = self.name(index).ok_or_else(|| lost(index))?;
        let name = match sound.name.unwrap_or(own_name) {
            "" => format!("Sound {}", index + 1),
            name => name.to_string(),
        };
        let db = if sound.db.is_finite() {
            sound.db.clamp(-Self::MOST_DB, Self::MOST_DB)
        } else {
            0.0
        };
        let bank = match &self.voices {
            Voices::Dx7(voices) => {
                let voice = voices[index].clone().called(&name);
                dx7_bank("", &[voice], &[10f32.powf(db / 20.0)])?
            }
            Voices::Classic(classic, voices) => {
                let voice = &voices[index].voice;
                let voice = match (classic.source, sound.unison) {
                    (PresetSource::Juno106, true) => json!({ "patch": voice, "unison": true }),
                    // The file of a pattern names no tempo: it goes at the song's.
                    (PresetSource::Tb303, _) => {
                        let mut voice = voice.clone();
                        if let Some(voice) = voice.as_object_mut() {
                            voice.insert("follows".into(), json!("key"));
                        }
                        voice
                    }
                    _ => voice.clone(),
                };
                let sound: Value = json!({ "name": name, "voice": voice, "db": db });
                classic.bank_of("", &[sound], Vec::new())?
            }
        };
        let program = bank.programs().first().ok_or_else(|| lost(index))?;
        let id = format!("file_{}", index + 1);
        own(self.source(), &bank.song_patch(program), &id)
    }
}

fn lost(index: usize) -> String {
    format!("the file has no sound {}", index + 1)
}

#[cfg(test)]
mod tests;
