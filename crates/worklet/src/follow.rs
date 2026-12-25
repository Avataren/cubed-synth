//! A native song that is edited while it plays, beyond what a command carries: another version
//! of it is written at `cw_file_buffer`, and the player is brought there a step at a time
//! ([`SongFollow`]), one engine built in each message, so that the render callback waits for one
//! at most.

use std::collections::VecDeque;

use cubed_mixer::songs::{
    open_native_with, NativeBuild, PatchShelf, SongData, SongFollow, SongOptions, SongStep,
    SongUpdate, StepDone, FETCH_AFTER_SECONDS,
};
use cubed_mixer::{Command, Mixer, Source, VoiceId};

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
    voice: VoiceId,
    /// The frame from which a replaced engine can be fetched.
    fetch_at: u64,
}

impl Followed {
    /// Opens the song under live control, and keeps what it takes to follow it.
    pub fn open(
        bytes: &[u8],
        rate: f32,
        options: SongOptions,
        stopped: bool,
        build: &NativeBuild,
    ) -> Result<(Box<dyn Source>, Followed), String> {
        let mut shelf = PatchShelf::default();
        let song = shelf.read(bytes)?;
        let followed = Followed {
            follow: SongFollow::new(song.clone(), build.clone(), rate),
            shelf,
            steps: VecDeque::new(),
            voice: VoiceId(0),
            fetch_at: 0,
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
    ) -> Result<(), String> {
        // (Taken first: what was said of an update that fails is not said of the next.)
        let armed = std::mem::take(&mut asked.armed);
        let heard = std::mem::take(&mut asked.heard);
        let turned = std::mem::take(&mut asked.turned);
        let song = self.shelf.read(bytes)?;
        self.voice = voice;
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
    pub fn step(&mut self, mixer: &mut Mixer) -> (usize, Result<(), String>) {
        while let Some(step) = self.steps.front() {
            if matches!(step, SongStep::Fetch) && mixer.frame() < self.fetch_at {
                break;
            }
            let built = step.builds();
            let fetches = matches!(step, SongStep::Fetch);
            let step = self.steps.pop_front().expect("it was there");
            let voice = self.voice;
            match self.follow.take(step) {
                Ok(StepDone::Control(control)) => {
                    mixer.apply(Command::SongLive { voice, control });
                }
                Ok(StepDone::Data(data)) => {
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
}
