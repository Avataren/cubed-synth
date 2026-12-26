//! A [`MidiSynth`] as a player drives it: blocks of any length, mute and solo,
//! levels and scopes.

use cubed_dsp::Beat;

use super::synth::MidiSynth;
use super::BLOCK;
use crate::song::SongControl;
use crate::songs::PLAYER_CHUNK;

pub(super) struct Desk {
    pub synth: MidiSynth,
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
                block(&mut self.synth, at, &mut self.left, &mut self.right);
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
