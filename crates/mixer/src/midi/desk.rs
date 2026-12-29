//! A [`MidiSynth`] as a player drives it: blocks of any length, mute and solo,
//! levels and scopes; and another synth in its place while it plays.

use std::borrow::Cow;
use std::sync::Arc;

use cubed_dsp::Beat;
use cubed_midi::sequence::Sequence;

use super::bank::MidiBank;
use super::general::MidiSet;
use super::recordings::Recordings;
use super::synth::{MidiSynth, SynthBuild, SynthOptions};
use super::BLOCK;
use crate::song::SongControl;
use crate::songs::PLAYER_CHUNK;

/// How long a synth that was replaced is heard on, fading.
const LEAVE_SECONDS: f32 = 0.4;
/// The blocks in which it still holds its keys, some 10 ms: until the notes of the next one have
/// begun, so that there is no hole between the two.
const LINGER: usize = 4;

/// What the synth of a song is made of, but for the bank: to build it again on other sounds.
#[derive(Clone)]
pub struct SongSounds {
    sequence: Arc<Sequence>,
    rate: f32,
    options: SynthOptions,
}

impl SongSounds {
    pub fn new(sequence: Arc<Sequence>, rate: f32, options: &SynthOptions) -> SongSounds {
        SongSounds {
            sequence,
            rate,
            options: *options,
        }
    }

    /// The synth for the song on the sounds of `bank`. Off the audio thread, as all of these.
    pub fn build(&self, bank: &MidiBank) -> Result<MidiSynth, String> {
        self.finish(self.begin(Cow::Borrowed(bank))?)
    }

    /// The same an engine at a time: [`SynthBuild::step`] until none is left, then
    /// [`finish`](Self::finish).
    pub fn begin<'a>(&self, bank: Cow<'a, MidiBank>) -> Result<SynthBuild<'a>, String> {
        SynthBuild::new(bank, self.sequence.patches(), self.rate, &self.options)
    }

    /// On one of the sets there are. Quicker than on its [`bank`](MidiSet::bank) if that has not
    /// been read yet.
    pub fn begin_on(&self, set: MidiSet) -> Result<SynthBuild<'static>, String> {
        self.begin(set.bank_for(self.sequence.patches()))
    }

    pub fn finish(&self, build: SynthBuild) -> Result<MidiSynth, String> {
        let mut synth = build.finish()?;
        synth.read_lines(&self.sequence);
        if let Recordings::On { megabytes } = self.options.recordings {
            synth.rehearse(&self.sequence, megabytes);
        }
        Ok(synth)
    }
}

/// The synths beside the one that plays.
#[derive(Default)]
struct Change {
    /// The one that takes over next.
    next: Option<Box<MidiSynth>>,
    /// The one before, which dies away, and how many blocks of it have been heard since.
    leaving: Option<(Box<MidiSynth>, usize)>,
    /// One that is silent now, to be fetched and freed.
    gone: Option<Box<MidiSynth>>,
}

pub(super) struct Desk {
    pub synth: MidiSynth,
    change: Change,
    left: [f32; BLOCK],
    right: [f32; BLOCK],
    /// How much of the block has been handed out.
    read: usize,
    /// The song's beat over the frames that were handed out last.
    pub beat: Beat,
    mutes: u32,
    solos: u32,
    /// What each channel made of the frames handed out last, while the scopes
    /// are on.
    scopes: Vec<[f32; PLAYER_CHUNK]>,
    scopes_on: bool,
    scope_frames: usize,
    pub frames: u64,
}

impl Desk {
    pub(super) fn new(synth: MidiSynth) -> Desk {
        Desk {
            synth,
            change: Change::default(),
            left: [0.0; BLOCK],
            right: [0.0; BLOCK],
            read: BLOCK,
            beat: Beat::default(),
            mutes: 0,
            solos: 0,
            scopes: vec![[0.0; PLAYER_CHUNK]; cubed_midi::CHANNELS],
            scopes_on: false,
            scope_frames: 0,
            frames: 0,
        }
    }

    /// Hands out the next frames, `PLAYER_CHUNK` at most; `block` renders a block
    /// whenever one is needed, the first of whose frames is that one of those asked for.
    pub(super) fn render(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        mut block: impl FnMut(&mut MidiSynth, usize, &mut [f32; BLOCK], &mut [f32; BLOCK]),
    ) {
        let n = left.len().min(right.len()).min(PLAYER_CHUNK);
        let mut at = 0;
        while at < n {
            if self.read == BLOCK {
                self.take_turns();
                block(&mut self.synth, at, &mut self.left, &mut self.right);
                self.leave();
                self.read = 0;
            }
            let k = (n - at).min(BLOCK - self.read);
            let from = self.read..self.read + k;
            let beat = self.synth.beat().after(self.read);
            self.beat = match at {
                0 => beat,
                _ => self.beat.and_then(at, beat),
            };
            left[at..at + k].copy_from_slice(&self.left[from.clone()]);
            right[at..at + k].copy_from_slice(&self.right[from.clone()]);
            if self.scopes_on {
                for (channel, scope) in self.scopes.iter_mut().enumerate() {
                    let made = &self.synth.scope(channel as u8)[from.clone()];
                    scope[at..at + k].copy_from_slice(made);
                }
            }
            self.read += k;
            at += k;
        }
        self.scope_frames = n;
        self.frames += n as u64;
    }

    /// Another synth for the same song, which takes over with the next block, or as soon as one
    /// that was replaced a moment ago is silent. Returns one that is not needed any more: `None`
    /// fetches one too. Neither allocates nor frees.
    pub(super) fn change(&mut self, next: Option<Box<MidiSynth>>) -> Option<Box<MidiSynth>> {
        let unheard = next.and_then(|next| self.change.next.replace(next));
        unheard.or_else(|| self.change.gone.take())
    }

    /// Whether a synth is still to be fetched, or will be.
    pub(super) fn is_changing(&self) -> bool {
        let Change {
            next,
            leaving,
            gone,
        } = &self.change;
        next.is_some() || leaving.is_some() || gone.is_some()
    }

    /// Before a block: the next synth takes over.
    fn take_turns(&mut self) {
        let change = &mut self.change;
        if change.leaving.is_some() {
            return;
        }
        if let Some(mut old) = change.next.take() {
            std::mem::swap(&mut self.synth, &mut *old);
            self.synth.take_over(&old);
            change.leaving = Some((old, 0));
        }
    }

    /// After a block: what is left of the synth before goes into it.
    fn leave(&mut self) {
        let change = &mut self.change;
        let Some((synth, heard)) = &mut change.leaving else {
            return;
        };
        if *heard == LINGER {
            synth.let_go();
        }
        let blocks = (LEAVE_SECONDS * synth.sample_rate() / BLOCK as f32).ceil();
        let over = *heard as f32 >= blocks || (*heard > LINGER && synth.is_silent());
        if over {
            // It waits here until somebody fetches it, and the next change with it.
            if change.gone.is_none() {
                change.gone = change.leaving.take().map(|(synth, _)| synth);
            }
            return;
        }
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        synth.render_on(Some(self.synth.beat()), &mut l, &mut r);
        for i in 0..BLOCK {
            let gain = (1.0 - (*heard as f32 + i as f32 / BLOCK as f32) / blocks).max(0.0);
            self.left[i] += l[i] * gain * gain;
            self.right[i] += r[i] * gain * gain;
        }
        *heard += 1;
    }

    /// Mute and solo; false for a control that is about something else.
    pub(super) fn control(&mut self, control: SongControl) -> bool {
        let bit = |mask: u32, channel: u8, on: bool| {
            let bit = 1u32.checked_shl(channel as u32).unwrap_or(0);
            if on {
                mask | bit
            } else {
                mask & !bit
            }
        };
        match control {
            SongControl::Mute { channel, on } => self.mutes = bit(self.mutes, channel, on),
            SongControl::Solo { channel, on } => self.solos = bit(self.solos, channel, on),
            SongControl::MuteMask(mask) => self.mutes = mask,
            SongControl::SoloMask(mask) => self.solos = mask,
            _ => return false,
        }
        let heard = if self.solos != 0 {
            self.solos
        } else {
            !self.mutes
        };
        self.synth.set_audible(heard as u16);
        true
    }

    /// Each channel's level into `out`; returns the preview's.
    pub(super) fn levels(&self, out: &mut [f32]) -> f32 {
        for (out, level) in out.iter_mut().zip(self.synth.levels()) {
            *out = *level;
        }
        self.synth.preview().unwrap_or(0.0)
    }

    pub(super) fn set_scopes(&mut self, on: bool) {
        self.scopes_on = on;
        self.scope_frames = 0;
        self.synth.set_scopes(on);
    }

    pub(super) fn scope(&self, channel: usize, out: &mut [f32]) -> usize {
        let Some(scope) = self.scopes.get(channel).filter(|_| self.scopes_on) else {
            return 0;
        };
        let n = out.len().min(self.scope_frames);
        out[..n].copy_from_slice(&scope[..n]);
        n
    }
}
