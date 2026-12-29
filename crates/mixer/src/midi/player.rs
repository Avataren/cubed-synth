//! [`MidiSongPlayer`]: a MIDI file as a song.

use std::sync::Arc;

use cubed_dsp::Beat;
use cubed_midi::file::Format;
use cubed_midi::{LoopRegion, Message, MidiFile, Sequence, Sequencer, CHANNELS};

use super::bank::MidiBank;
use super::desk::{Desk, SongSounds};
use super::sends::peak;
use super::synth::{Instrument, MidiSynth, MissingSounds, SynthOptions};
use super::BLOCK;
use crate::song::{SongControl, SongLoop, SongStatus};
use crate::songs::{SongData, SongPlayer};
use crate::source::SourceEvent;

/// Rows of a beat of a quarter note, and ticks of a row, as trackers count.
const ROWS_PER_QUARTER: u64 = 4;
const TICKS_PER_ROW: u64 = 6;
/// The bars and rows a status can carry.
const LAST_PLACE: u64 = 4095;
/// A song is over once its last notes have been this quiet for this long, or
/// after the longest a tail is waited for.
const TAIL_QUIET: f32 = 1e-4;
const TAIL_QUIET_SECONDS: f32 = 0.25;
const LONGEST_TAIL_SECONDS: f32 = 12.0;

/// Plays a [`Sequence`] on a [`MidiSynth`]: the player behind `songs::open_song`
/// for MIDI files.
///
/// A place in the song is a bar (`order`, and `pattern`) and a sixteenth in it
/// (`row`). The channels are MIDI's sixteen. An instrument, for a preview, is an
/// index into [`instruments`](Self::instruments), from 1.
pub struct MidiSongPlayer {
    desk: Desk,
    sounds: SongSounds,
    sequencer: Sequencer,
    /// The transport runs, the last notes' dying away included.
    playing: bool,
    looped: bool,
    repeat: SongLoop,
    /// A seek found notes sounding: they fade out for a block before the song
    /// goes on, so that they take no voices from the notes there.
    cut: bool,
    /// Frames since the song's last event, and how many of them were quiet.
    tail: Option<(f32, f32)>,
    over: bool,
    /// The bar and row last reached, and how many were.
    place: (u16, u16),
    rows: u32,
}

impl MidiSongPlayer {
    /// Reads a file (`.mid`, `.kar`, `.rmi`) and builds its synth. `subsong` is the
    /// bar to start at, or in a file of several pieces (format 2) the piece.
    /// Allocates and takes its time: off the audio thread.
    pub fn open(
        bytes: &[u8],
        bank: &MidiBank,
        rate: f32,
        subsong: usize,
        options: &SynthOptions,
    ) -> Result<MidiSongPlayer, String> {
        let file =
            MidiFile::parse(bytes).map_err(|e| format!("Cannot read this MIDI file: {e}"))?;
        let pieces = file.format == Format::Sequential && file.tracks.len() > 1;
        let sequence = if pieces {
            Sequence::of_track(&file, subsong.min(file.tracks.len() - 1))
        } else {
            Sequence::new(&file)
        };
        let mut player = MidiSongPlayer::new(Arc::new(sequence), bank, rate, options)?;
        if !pieces && subsong > 0 {
            player.seek(subsong.min(LAST_PLACE as usize) as u16, 0);
        }
        Ok(player)
    }

    /// Builds the synth for a song, stopped at its start and going round (see
    /// [`SongPlayer::set_looped`]). Off the audio thread.
    pub fn new(
        sequence: Arc<Sequence>,
        bank: &MidiBank,
        rate: f32,
        options: &SynthOptions,
    ) -> Result<MidiSongPlayer, String> {
        let sounds = SongSounds::new(sequence.clone(), rate, options);
        let synth = sounds.build(bank)?;
        let mut sequencer = Sequencer::new(sequence, rate as f64);
        sequencer.set_looped(true);
        Ok(MidiSongPlayer {
            desk: Desk::new(synth),
            sounds,
            sequencer,
            playing: false,
            looped: true,
            repeat: SongLoop::None,
            cut: false,
            tail: None,
            over: false,
            place: (0, 0),
            rows: 0,
        })
    }

    pub fn sequence(&self) -> &Arc<Sequence> {
        self.sequencer.sequence()
    }

    pub fn synth(&self) -> &MidiSynth {
        &self.desk.synth
    }

    /// What it takes to build the song's synth on other sounds, for
    /// [`SongData::Synth`].
    pub fn sounds(&self) -> &SongSounds {
        &self.sounds
    }

    /// Whether a synth that was replaced is still to be fetched, with [`SongData::Nothing`].
    pub fn is_changing(&self) -> bool {
        self.desk.is_changing()
    }

    pub fn title(&self) -> Option<&str> {
        self.sequence().title()
    }

    /// What the song plays on: a preview's instrument 1 is the first.
    pub fn instruments(&self) -> impl ExactSizeIterator<Item = &Instrument> {
        self.desk.synth.instruments()
    }

    /// What was played and is not built: nothing for the song itself, unless the
    /// bank has no such sound, but notes can be sent to its synth as well.
    pub fn missing(&self) -> &Arc<MissingSounds> {
        self.desk.synth.missing()
    }

    /// Plays this much faster than written.
    pub fn set_tempo_scale(&mut self, scale: f64) {
        self.sequencer.set_tempo_scale(scale);
        let speed = self.sequencer.tempo_scale();
        self.desk
            .synth
            .follow_song(speed, self.sequencer.looped().is_some());
    }

    /// The tick a row of a bar starts at.
    fn tick_of(&self, bar: u16, row: u64) -> u64 {
        let sequence = self.sequence();
        let quarter = sequence.tempo().ticks_per_quarter();
        let start = sequence.bars().tick_of(bar as u64, 0);
        start
            .saturating_add(row * quarter / ROWS_PER_QUARTER)
            .min(sequence.end())
    }

    fn seek(&mut self, bar: u16, row: u16) {
        self.sequencer.seek_tick(self.tick_of(bar, row as u64));
        self.cut = self.desk.synth.voices() > 0;
        self.tail = None;
        self.over = false;
        self.place = self.locate().0;
    }

    fn set_repeat(&mut self) {
        let region = match self.repeat {
            SongLoop::None => None,
            SongLoop::Pattern { order } => Some(LoopRegion {
                start: self.tick_of(order, 0),
                end: self.tick_of(order.saturating_add(1), 0),
            }),
            SongLoop::Range { order, row0, row1 } => {
                let (first, last) = (row0.min(row1) as u64, row0.max(row1) as u64);
                Some(LoopRegion {
                    start: self.tick_of(order, first),
                    end: self.tick_of(order, last + 1),
                })
            }
        };
        if region.is_none() || !self.sequencer.set_loop(region) {
            self.sequencer.set_looped(self.looped);
        }
        let speed = self.sequencer.tempo_scale();
        self.desk
            .synth
            .follow_song(speed, self.sequencer.looped().is_some());
    }

    /// The bar and row the song is at, and the tick of the row.
    fn locate(&self) -> ((u16, u16), u8) {
        let sequence = self.sequence();
        let position = self.sequencer.position();
        let quarter = sequence.tempo().ticks_per_quarter().max(1);
        let bar = position.bar.bar;
        let into = position.tick - sequence.bars().tick_of(bar, 0).min(position.tick);
        let ticks = into * ROWS_PER_QUARTER * TICKS_PER_ROW / quarter;
        let place = (
            bar.min(LAST_PLACE) as u16,
            (ticks / TICKS_PER_ROW).min(LAST_PLACE) as u16,
        );
        (place, (ticks % TICKS_PER_ROW) as u8)
    }

    fn follow_place(&mut self) {
        let place = self.locate().0;
        if place != self.place {
            self.place = place;
            self.rows = self.rows.wrapping_add(1);
        }
    }

    /// After the song's last event: whether the notes have died away.
    fn follow_tail(&mut self, loudest: f32, frames: usize) {
        if !self.playing || self.sequencer.is_playing() || self.over {
            return;
        }
        let rate = self.desk.synth.sample_rate();
        let (mut all, mut quiet) = self.tail.unwrap_or((0.0, 0.0));
        let seconds = frames as f32 / rate;
        all += seconds;
        quiet = if loudest < TAIL_QUIET {
            quiet + seconds
        } else {
            0.0
        };
        self.tail = Some((all, quiet));
        self.over = quiet >= TAIL_QUIET_SECONDS || all >= LONGEST_TAIL_SECONDS;
    }
}

/// The song's beat over the block that is played next.
fn beat_ahead(sequencer: &Sequencer, rate: f32) -> Beat {
    let (now, then) = sequencer.beats(BLOCK);
    if !sequencer.is_playing() {
        return Beat::standing(now.bpm, rate);
    }
    let beat = Beat::running(now.bpm, now.place, rate);
    then.map_or(beat, |then| {
        beat.then(then.frame, Beat::running(then.bpm, then.place, rate))
    })
}

impl SongPlayer for MidiSongPlayer {
    fn channels(&self) -> usize {
        CHANNELS
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut loudest = 0.0f32;
        let rate = self.desk.synth.sample_rate();
        let (sequencer, cut) = (&mut self.sequencer, &mut self.cut);
        self.desk
            .render(left, right, |synth: &mut MidiSynth, _, left, right| {
                let beat = if std::mem::take(cut) {
                    synth.silence();
                    Beat::standing(sequencer.position().bpm, rate)
                } else {
                    let beat = beat_ahead(sequencer, rate);
                    sequencer.advance_numbered(BLOCK, |frame, number, event| {
                        synth.song_event(frame, number, event);
                    });
                    beat
                };
                synth.render_on(Some(beat), left, right);
                loudest = loudest.max(peak(left, right));
            });
        // A chunk served from the block before has no peak of its own.
        for (l, r) in left.iter().zip(right.iter()) {
            loudest = loudest.max(l.abs()).max(r.abs());
        }
        self.follow_tail(loudest, left.len());
        if self.playing {
            self.follow_place();
        }
    }

    fn beat(&self) -> Option<Beat> {
        Some(self.desk.beat)
    }

    /// The song has come to its end and its last notes have died away.
    fn ended(&self) -> bool {
        self.over
    }

    /// The sequencer goes round by itself, so an end is for good.
    fn finished(&self) -> bool {
        self.over
    }

    fn control(&mut self, control: SongControl) {
        if self.desk.control(control) {
            return;
        }
        match control {
            SongControl::Play => {
                if !self.playing {
                    self.playing = true;
                    self.tail = None;
                    self.over = false;
                    self.sequencer.play();
                    self.follow_place();
                }
            }
            SongControl::Stop => {
                self.playing = false;
                self.over = false;
                self.sequencer.stop();
            }
            SongControl::Seek { order, row } => {
                self.seek(order, row);
                if self.playing {
                    // From a tail the song goes on again.
                    self.sequencer.play();
                }
            }
            SongControl::Loop(repeat) => {
                self.repeat = repeat;
                self.set_repeat();
            }
            SongControl::PreviewOn {
                instrument,
                note,
                velocity,
                duration,
            } => {
                let velocity = if velocity.is_finite() { velocity } else { 0.0 };
                if let Some(index) = (instrument as usize).checked_sub(1) {
                    self.desk.synth.preview_on(index, note, velocity, duration);
                }
            }
            SongControl::PreviewOff => self.desk.synth.preview_off(),
            SongControl::SendEffects(on) => self.desk.synth.set_effects(on),
            // A tempo for the bar the song is in; the rest of the song keeps its
            // proportions to it. 0 is the song's own.
            SongControl::Timing { tempo, .. } => {
                let written = self.sequencer.position().bpm / self.sequencer.tempo_scale();
                let scale = if tempo == 0 || written <= 0.0 {
                    1.0
                } else {
                    tempo as f64 / written
                };
                self.set_tempo_scale(scale);
            }
            _ => {}
        }
    }

    /// A message for the song's synth, on top of the song.
    fn event(&mut self, event: SourceEvent) {
        if let SourceEvent::Midi([status, data1, data2]) = event {
            if let Some(message) = Message::from_parts(status, data1, data2) {
                self.desk.synth.message(0, message);
            }
        }
    }

    /// Takes a [`SongData::Synth`], and gives back one that was replaced.
    fn deliver(&mut self, data: &mut SongData) {
        match std::mem::take(data) {
            SongData::Synth(synth) => {
                *data = self.desk.change(Some(synth)).into();
            }
            SongData::Nothing => *data = self.desk.change(None).into(),
            other => *data = other,
        }
    }

    fn song_sounds(&self) -> Option<SongSounds> {
        Some(self.sounds.clone())
    }

    fn set_looped(&mut self, on: bool) {
        self.looped = on;
        self.set_repeat();
    }

    fn status(&self) -> SongStatus {
        let ((bar, row), tick) = self.locate();
        SongStatus {
            playing: self.playing,
            preview: self.desk.synth.preview().is_some(),
            order: bar,
            pattern: bar,
            row,
            tick,
            speed: TICKS_PER_ROW as u8,
            tempo: self.sequencer.position().bpm.round().clamp(1.0, 511.0) as u16,
            rows: self.rows,
            frames: self.desk.frames,
            ..SongStatus::default()
        }
    }

    fn levels(&self, out: &mut [f32]) -> f32 {
        self.desk.levels(out)
    }

    fn set_scopes(&mut self, on: bool) {
        self.desk.set_scopes(on);
    }

    fn scope(&self, channel: usize, out: &mut [f32]) -> usize {
        self.desk.scope(channel, out)
    }
}
