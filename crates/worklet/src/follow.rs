//! A native song that is edited while it plays, beyond what a command carries: another version
//! of it is written at `cw_file_buffer`, and the player is brought there a step at a time
//! ([`SongFollow`]), one engine built in each message, so that the render callback waits for one
//! at most.
//!
//! Its recorded sounds are not in what is written there, but were sent before it, or come after
//! ([`Recordings`]): the clips of one that is not there yet are silent, and get it when it comes.

use std::collections::VecDeque;
use std::sync::Arc;

use cubed_mixer::songs::{
    open_native_with, read_chain, AudioPlay, NativeBuild, PatchShelf, SongData, SongFollow,
    SongOptions, SongStep, SongUpdate, StepDone, FETCH_AFTER_SECONDS,
};
use cubed_mixer::{Command, Mixer, Source, VoiceId};
use cubed_tracker::native::SongTimes;

use crate::recordings::Recordings;

/// What the next native song or update is given besides its bytes; used once, but for the
/// limits.
#[derive(Default)]
pub struct Asked {
    pub armed: Vec<(u8, u8)>,
    pub heard: Vec<u8>,
    pub turned: Vec<u8>,
    /// The most engines and notes at once; 0: the build's own.
    pub engine_limit: usize,
    pub note_limit: usize,
}

impl Asked {
    /// How the next song is built.
    pub fn build(&mut self, extra_slots: Vec<u8>) -> NativeBuild {
        let own = NativeBuild::default();
        let pick = |asked: usize, own: usize| if asked == 0 { own } else { asked };
        NativeBuild {
            extra_slots,
            armed: std::mem::take(&mut self.armed),
            engine_limit: pick(self.engine_limit, own.engine_limit),
            note_limit: pick(self.note_limit, own.note_limit),
            ..own
        }
    }
}

/// A song the page edits, in a source slot.
pub struct Followed {
    follow: SongFollow,
    shelf: PatchShelf,
    steps: VecDeque<SongStep>,
    /// The voice that plays it, once one does.
    voice: Option<VoiceId>,
    /// The frame from which a replaced engine can be fetched.
    fetch_at: u64,
    /// How often effects that fade out are to be fetched, and from which frame on.
    leaving: usize,
    leaving_at: u64,
    /// The recorded clips the player has, while a sound of theirs is missing.
    waits: Option<Arc<AudioPlay>>,
    /// They have got a sound that the player has not: it had no voice then.
    late: bool,
}

/// Whether a clip has no sound yet.
fn lacks(play: &AudioPlay) -> bool {
    let mut tracks = play.tracks();
    tracks.any(|t| t.clips.iter().any(|c| c.recording.is_missing()))
}

impl Followed {
    /// Opens the song under live control, and keeps what it takes to follow it.
    pub fn open(
        bytes: &[u8],
        rate: f32,
        options: SongOptions,
        stopped: bool,
        build: &NativeBuild,
        recordings: &Recordings,
    ) -> Result<(Box<dyn Source>, Followed), String> {
        let mut shelf = PatchShelf::default();
        let mut song = shelf.read(bytes)?;
        recordings.fill_song(&mut song);
        let audio = song.audio.as_ref();
        let waits = audio.is_some_and(|a| a.recordings.iter().any(|r| r.is_missing()));
        let waits = waits.then(|| AudioPlay::new(&song, &SongTimes::new(&song), rate));
        let followed = Followed {
            follow: SongFollow::new(song.clone(), build.clone(), rate),
            shelf,
            steps: VecDeque::new(),
            voice: None,
            fetch_at: 0,
            leaving: 0,
            leaving_at: 0,
            waits: waits.flatten().map(Arc::new).filter(|play| lacks(play)),
            late: false,
        };
        let player = open_native_with(song, rate, options, stopped, build)?;
        Ok((player, followed))
    }

    /// Reads the song as it is now, for the player on `voice`. What an update before it had
    /// left to do is done by this one.
    pub fn update(
        &mut self,
        bytes: &[u8],
        voice: VoiceId,
        asked: &mut Asked,
        extra_slots: Vec<u8>,
        recordings: &Recordings,
    ) -> Result<(), String> {
        // (Taken first: what was said of an update that fails is not said of the next.)
        let armed = std::mem::take(&mut asked.armed);
        let heard = std::mem::take(&mut asked.heard);
        let turned = std::mem::take(&mut asked.turned);
        let mut song = self.shelf.read(bytes)?;
        recordings.fill_song(&mut song);
        self.voice = Some(voice);
        self.steps = self.follow.update(SongUpdate {
            song,
            armed,
            extra_slots,
            heard,
            turned,
        })?;
        Ok(())
    }

    /// Whether the song is as it is to be, and what is left is only to get engines back that were
    /// replaced.
    pub fn is_done(&self) -> bool {
        self.steps
            .iter()
            .all(|step| matches!(step, SongStep::Fetch))
    }

    /// Goes on with the update until something was built. How many steps are left, and why an
    /// engine could not be built, if one could not.
    pub fn step(
        &mut self,
        mixer: &mut Mixer,
        recordings: &Recordings,
    ) -> (usize, Result<(), String>) {
        let Some(voice) = self.voice else {
            return (0, Ok(()));
        };
        while let Some(step) = self.steps.front() {
            if matches!(step, SongStep::Fetch) && mixer.frame() < self.fetch_at {
                break;
            }
            let built = step.builds();
            let fetches = matches!(step, SongStep::Fetch);
            let step = self.steps.pop_front().expect("it was there");
            match self.follow.take(step) {
                Ok(StepDone::Control(control)) => {
                    mixer.apply(Command::SongLive { voice, control });
                }
                Ok(StepDone::Data(mut data)) => {
                    self.take_note(&mut data, recordings);
                    let data: Box<SongData> = Box::new(data);
                    mixer.apply(Command::SongData { voice, data });
                }
                Err(why) => return (self.steps.len(), Err(why)),
            }
            if !fetches {
                let wait = FETCH_AFTER_SECONDS * mixer.config().sample_rate;
                self.fetch_at = mixer.frame() + wait as u64;
            }
            if built {
                break;
            }
        }
        (self.steps.len(), Ok(()))
    }

    /// Brings the player on `voice` to the edited effects of one place (`chain_bytes`). While an
    /// update is under way they wait for their turn in it ([`step`](Self::step)).
    pub fn chain(&mut self, bytes: &[u8], voice: VoiceId, mixer: &mut Mixer) -> Result<(), String> {
        let (place, chain) = read_chain(bytes)?;
        self.voice = Some(voice);
        let steps = self.follow.chain_steps(place, chain.as_ref());
        let leaves = steps.iter().filter(|step| step.leaves()).count();
        if !self.is_done() {
            let fetches = |step: &SongStep| matches!(step, SongStep::Fetch);
            let last = self.steps.iter().rposition(|step| !fetches(step));
            let mut later = self.steps.split_off(last.map_or(0, |last| last + 1));
            self.steps.extend(steps.into_iter().map(SongStep::Chain));
            self.steps.append(&mut later);
            self.steps.extend((0..leaves).map(|_| SongStep::Fetch));
            return Ok(());
        }
        let rate = mixer.config().sample_rate;
        for step in steps {
            let data = Box::new(SongData::Chain(step.build(rate)));
            mixer.apply(Command::SongData { voice, data });
        }
        self.leaving += leaves;
        self.leaving_at = mixer.frame() + (FETCH_AFTER_SECONDS * rate) as u64;
        Ok(())
    }

    /// Fetches effects that have faded out. Whether there are more to be fetched.
    pub fn tidy(&mut self, mixer: &mut Mixer) -> bool {
        let Some(voice) = self.voice.filter(|_| self.leaving > 0) else {
            return false;
        };
        if mixer.frame() >= self.leaving_at {
            self.leaving -= 1;
            let data = Box::new(SongData::Nothing);
            mixer.apply(Command::SongData { voice, data });
        }
        self.leaving > 0
    }

    /// Whether `voice` plays it.
    pub fn is_played_by(&self, voice: VoiceId) -> bool {
        self.voice == Some(voice)
    }

    /// `voice` has begun to play it: the player gets what came since it was built.
    pub fn play(&mut self, voice: VoiceId, mixer: &mut Mixer) {
        self.voice = Some(voice);
        if std::mem::take(&mut self.late) {
            if let Some(play) = self.waits.clone() {
                self.give(play, mixer);
            }
        }
    }

    /// Gives a block that is on its way to the player the sounds that are there, and remembers it
    /// if one is missing.
    pub fn take_note(&mut self, data: &mut SongData, recordings: &Recordings) {
        let SongData::Audio(audio) = data else {
            return;
        };
        if let Some(play) = audio {
            recordings.fill(play);
        }
        self.waits = audio.clone().filter(|play| lacks(play));
        self.late = false;
    }

    /// A sound has come: if it is one of those the clips lack, the player gets them with it.
    pub fn recording_came(&mut self, recordings: &Recordings, mixer: &mut Mixer) {
        let Some(mut play) = self.waits.take() else {
            return;
        };
        let found = recordings.fill(&mut play);
        // (Kept as long as something is missing, or the player has not got it.)
        self.late |= found && self.voice.is_none();
        if self.late || lacks(&play) {
            self.waits = Some(play.clone());
        }
        if found && !self.late {
            self.give(play, mixer);
        }
    }

    fn give(&mut self, play: Arc<AudioPlay>, mixer: &mut Mixer) {
        if !lacks(&play) {
            self.waits = None;
        }
        if let Some(voice) = self.voice {
            let data = Box::new(SongData::Audio(Some(play)));
            mixer.apply(Command::SongData { voice, data });
        }
    }
}
