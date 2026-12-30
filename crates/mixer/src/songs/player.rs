//! Song formats under live control: the trait a format implements, and the source that
//! makes any such player a controllable, readable voice.
//!
//! A tracker editor plays the song it edits and wants the same of every format: start,
//! stop, seek, repeat part of it, mute and solo channels, hear a note of an instrument, see
//! where the song is and how loud each channel is, and have an edit land in the song while
//! it plays. [`SongPlayer`] is what a format's player has to offer for that; [`PlayerSong`]
//! turns one into a [`Source`] that takes `SourceEvent::Song(SongControl)`, publishes its
//! state to a [`SongProbe`] after every block (`Source::song_reader`) and keeps its voice
//! for as long as the editor has the song open. Modules (`ModuleSong` in `songs.rs`) keep
//! their own player's probe; every other format is one `impl SongPlayer` (see "Adding a song
//! format" in the README).

use std::sync::Arc;

use cubed_dsp::Beat;

use super::{LiveControl, SongData};
use crate::midi::SongSounds;
use crate::probe::SongProbe;
use crate::song::{SongControl, SongReader, SongStatus, SONG_LEVEL_SLOTS, SONG_MAX_CHANNELS};
use crate::song_meters::MeterCells;
use crate::source::{Source, SourceEvent};

/// The most frames a player is asked for at once; longer blocks are split, so a player's
/// buffers never grow past what its warm-up sized them for.
pub const CHUNK: usize = 256;

/// A format's player, as [`PlayerSong`] drives it on the audio thread: none of these may
/// allocate, lock or block (build and warm the player up off the audio thread).
pub trait SongPlayer: Send + 'static {
    /// The song's channels (tracks, voices) at most 32: what `levels` and `scope` index.
    fn channels(&self) -> usize;

    /// The most channels an edit while it plays may give it.
    fn most_channels(&self) -> usize {
        self.channels()
    }

    /// Writes the next `left.len()` frames (`CHUNK` at most) over `left` and `right`:
    /// silence while the transport is stopped.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]);

    /// The song's beat over the frames `render` wrote last: where they are in the song and how
    /// fast it goes, or the tempo it has while it is stopped. `None` for a format that has no
    /// beat to tell: other sounds then play at the tempo the host has set.
    fn beat(&self) -> Option<Beat> {
        None
    }

    /// Where the beat of the song that plays beside it is, from the next frame on, for what is
    /// no song itself.
    fn follow(&mut self, beat: &Beat) {
        let _ = beat;
    }

    /// As [`Source::hear`]: what comes in at the computer's input, for the next `render`.
    fn hear(&mut self, left: &[f32], right: &[f32]) {
        let _ = (left, right);
    }

    /// As [`Source::listens`].
    fn listens(&self) -> bool {
        false
    }

    /// Whether the song has come to its end, or round once: with `Looped(false)` the song
    /// then stops at the top. Reset by a seek.
    fn ended(&self) -> bool;

    /// A transport change or live edit. `Looped` and `Scopes` never arrive here (the
    /// adapter keeps the first, and tells the player through [`set_looped`](Self::set_looped),
    /// and calls [`set_scopes`](Self::set_scopes) for the second); a control the format has no
    /// use for is ignored.
    fn control(&mut self, control: SongControl);

    /// An event that is not a song control, such as a MIDI message for the synth of a MIDI
    /// song. Must not allocate.
    fn event(&mut self, event: SourceEvent) {
        let _ = event;
    }

    /// Takes a finished block of a song that is edited while it plays, and leaves what it
    /// replaced in its place, to be freed off the audio thread. A format without any leaves
    /// the block as it is. Must neither allocate nor free.
    fn deliver(&mut self, data: &mut SongData) {
        let _ = data;
    }

    /// The meters it writes, if it has any ([`SongReader::meters`]).
    fn meters(&self) -> Option<Arc<MeterCells>> {
        None
    }

    /// As [`Source::song_sounds`].
    fn song_sounds(&self) -> Option<SongSounds> {
        None
    }

    /// What is set by hand on a song that is edited, whether it plays or not: a track's strip,
    /// a key, the metronome. Must not allocate.
    fn live(&mut self, control: LiveControl) {
        let _ = control;
    }

    /// The host's `SongControl::Looped`: whether the song starts again from the top at its end.
    /// The adapter acts on it by itself (it stops a controlled song at the top when `ended`);
    /// a player whose own end depends on it (the native song's sequencer ends a song that is
    /// not looped where the DAW does, a jump back included) overrides this. The player starts
    /// with the `looped` the adapter was made with. Must not allocate.
    fn set_looped(&mut self, on: bool) {
        let _ = on;
    }

    /// Whether the song has stopped for good, whatever `looped` says: [`ended`](Self::ended) is
    /// true as well, and a loop does not take it back (a native song's jump past the end of its
    /// order list, which the DAW stops at looped or not; a song told not to loop after its
    /// sequencer has run past its wrap). The adapter then ends an uncontrolled song's voice and
    /// stops a controlled song at the top, as for a song that is not looped; a player that goes
    /// round by itself (`ended` is then "round once") leaves it false.
    fn finished(&self) -> bool {
        false
    }

    /// Where the song is. `version` is the adapter's to fill.
    fn status(&self) -> SongStatus;

    /// Each channel's recent peak into `out[..channels]`, linear, after the player's own
    /// gain (the loudest frame of the latest block, falling away after it; a muted channel
    /// reads 0); returns the note preview's.
    fn levels(&self, out: &mut [f32]) -> f32;

    /// Switches the per-channel scope data on or off (a player that has none ignores it).
    fn set_scopes(&mut self, on: bool) {
        let _ = on;
    }

    /// The frames `channel` made in the block `render` just wrote (mono; at most that
    /// many), into `out`; returns how many. 0 for a format that has no per-channel sound
    /// (its scopes then read empty).
    fn scope(&self, channel: usize, out: &mut [f32]) -> usize {
        let _ = (channel, out);
        0
    }
}

/// A [`SongPlayer`] as a mixer source. See the module docs.
pub struct PlayerSong<P: SongPlayer> {
    player: P,
    probe: Arc<SongProbe>,
    /// Under transport control: the voice never ends by itself.
    controlled: bool,
    /// The song starts again from the top at its end.
    looped: bool,
    scopes: bool,
    channels: usize,
    scratch: [f32; CHUNK],
    /// The song's beat over the frames that were rendered last.
    beat: Option<Beat>,
}

impl<P: SongPlayer> PlayerSong<P> {
    /// `controlled` keeps the voice for as long as the host wants it (at the end of a song
    /// that does not repeat the transport stops at the top); otherwise the voice ends with
    /// the song. `looped` makes the song go round. The player is built (and warmed up) by
    /// the caller, off the audio thread.
    pub fn new(player: P, controlled: bool, looped: bool) -> PlayerSong<P> {
        let channels = player.channels().min(SONG_MAX_CHANNELS);
        let song = PlayerSong {
            // (A block may bring more channels.)
            probe: SongProbe::with_meters(channels, player.most_channels(), player.meters()),
            beat: player.beat(),
            player,
            controlled,
            looped,
            scopes: false,
            channels,
            scratch: [0.0; CHUNK],
        };
        song.publish();
        song
    }

    /// Publishes the player's state: the position and the levels.
    fn publish(&self) {
        let status = self.player.status();
        self.probe.publish_position(&status);
        let mut levels = [0.0; SONG_LEVEL_SLOTS];
        levels[SONG_MAX_CHANNELS] = self.player.levels(&mut levels[..self.channels]);
        self.probe.publish_block(status.frames, &levels);
    }

    fn write_scopes(&mut self, frames: usize) {
        for channel in 0..self.channels {
            let got = self.player.scope(channel, &mut self.scratch[..frames]);
            self.probe.write_scope(channel, &self.scratch[..got]);
        }
    }

    /// The player, for the host's tests and tools.
    pub fn player(&self) -> &P {
        &self.player
    }
}

impl<P: SongPlayer> Source for PlayerSong<P> {
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
        let n = left.len().min(right.len());
        let mut at = 0;
        let mut more = true;
        while at < n {
            let k = (n - at).min(CHUNK);
            self.player
                .render(&mut left[at..at + k], &mut right[at..at + k]);
            let beat = self.player.beat();
            self.beat = match self.beat.filter(|_| at > 0).zip(beat) {
                Some((before, beat)) => Some(before.and_then(at, beat)),
                None => beat,
            };
            if self.scopes {
                self.write_scopes(k);
            }
            at += k;
            if self.player.ended() && (!self.looped || self.player.finished()) {
                if self.controlled {
                    // The song ran out: stop at the top, and keep the voice.
                    self.player.control(SongControl::Stop);
                    self.player.control(SongControl::Seek { order: 0, row: 0 });
                } else {
                    more = false;
                }
            }
        }
        self.publish();
        more
    }

    fn event(&mut self, event: SourceEvent) {
        let SourceEvent::Song(control) = event else {
            self.player.event(event);
            return;
        };
        match control {
            SongControl::Looped(on) => {
                self.looped = on;
                self.player.set_looped(on);
            }
            SongControl::Scopes(on) => {
                self.scopes = on;
                self.probe.set_scopes(on);
                self.player.set_scopes(on);
            }
            other => self.player.control(other),
        }
    }

    /// A block may bring another number of tracks: they are published from the next block on.
    fn deliver(&mut self, data: &mut SongData) {
        self.player.deliver(data);
        self.channels = self.player.channels().min(SONG_MAX_CHANNELS);
        self.probe.set_channels(self.channels);
    }

    fn song_sounds(&self) -> Option<SongSounds> {
        self.player.song_sounds()
    }

    fn live(&mut self, control: LiveControl) {
        self.player.live(control);
    }

    fn song_reader(&self) -> Option<Arc<dyn SongReader>> {
        Some(self.probe.clone())
    }

    fn beat(&self) -> Option<Beat> {
        self.beat
    }

    fn follow(&mut self, beat: &Beat) {
        self.player.follow(beat);
    }

    fn hear(&mut self, left: &[f32], right: &[f32]) {
        self.player.hear(left, right);
    }

    fn listens(&self) -> bool {
        self.player.listens()
    }
}

impl<P: SongPlayer> Drop for PlayerSong<P> {
    fn drop(&mut self) {
        self.probe.set_alive(false);
    }
}
