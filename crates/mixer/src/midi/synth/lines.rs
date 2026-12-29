//! Notes that go on in the breath of the one before: see [`lines`](crate::midi::lines).

use super::{BuiltSound, Melodic, MidiSynth};
use crate::midi::lines::{Join, Lines, Live, Step, Tie};
use crate::midi::voice::NoteStart;
use crate::midi::BLOCK;
use cubed_midi::Sequence;

/// The lines of all channels.
#[derive(Default)]
pub(super) struct Players {
    /// What is joined in the song that is played, if one is.
    song: Option<Box<Lines>>,
    live: [Live; cubed_midi::CHANNELS],
    /// Frames since the synth was built.
    now: u64,
}

impl MidiSynth {
    /// Looks through the song that will be played for notes that are joined, if a program of it
    /// is one that is blown. Allocates: off the audio thread.
    pub(crate) fn read_lines(&mut self, sequence: &Sequence) {
        let blown = |b: &super::Built| matches!(&b.sound, BuiltSound::Melodic(m) if m.line > 0.0);
        if self.built.iter().any(blown) {
            self.players.song = Some(Box::new(Lines::of(sequence)));
        }
    }

    /// What the event that is being dealt with means to a line.
    fn step(&self, which: impl Fn(&Step) -> bool) -> Option<Step> {
        let (lines, event) = (self.players.song.as_ref()?, self.event?);
        lines.at(event).find(which)
    }

    /// Plays a note of an instrument that is blown.
    pub(super) fn blow(&mut self, channel: usize, sound: &Melodic, start: NoteStart) {
        if self.rehearsal.is_some() {
            // (Nothing of a line is recorded.)
            self.start(sound.part, start);
            return;
        }
        let (mut joins, mut next) = (None, None);
        let step = self.step(|step| matches!(step, Step::Starts { .. }));
        if let Some(Step::Starts { joins: j, next: n }) = step {
            (joins, next) = (j, n);
        }
        let live = self.players.song.is_none();
        if live {
            let state = &self.receiver.channels[channel as u8];
            let pedal = state.sustained() || state.sostenuto;
            let now = self.now_on(channel);
            let hand = self.players.live[channel].strike(&start, now, self.rate, pedal);
            if let Some(back) = hand.back {
                self.start(sound.part, back);
            }
            joins = hand.joins;
        }
        let joined = joins.and_then(|tie| self.join(channel, sound, &start, &tie, live));
        let voice = joined.or_else(|| self.start(sound.part, start));
        if let Some(voice) = voice {
            self.expect(channel, sound, voice, next);
        }
    }

    /// The channel itself carries the note of a key on to another, in mono mode or by portamento
    /// control. False if that key has no note.
    pub(super) fn blow_on(
        &mut self,
        channel: usize,
        sound: &Melodic,
        from: u8,
        start: &NoteStart,
    ) -> bool {
        if self.rehearsal.is_some() {
            return false;
        }
        let step = self.step(|step| matches!(step, Step::Starts { .. }));
        let (joins, next) = match step {
            Some(Step::Starts { joins, next }) => (joins, next),
            _ => (None, None),
        };
        let known = joins.filter(|tie| tie.join == Join::Slurred && tie.from == from);
        let tie = known.unwrap_or(Tie {
            join: Join::Slurred,
            from,
            weight: 0.6,
        });
        let Some(voice) = self.join(channel, sound, start, &tie, known.is_none()) else {
            return false;
        };
        let now = self.now_on(channel);
        self.players.live[channel].carry(from, start, now);
        self.expect(channel, sound, voice, next);
        true
    }

    /// Tells a voice when the next note goes on from its own.
    fn expect(&mut self, channel: usize, sound: &Melodic, voice: usize, next: Option<(f32, Tie)>) {
        if let Some((seconds, tie)) = next {
            let part = &mut self.parts[sound.part];
            let frame = self.strips[channel].filled;
            part.expect(voice, frame, seconds, &tie, sound.line, &self.pace);
        }
    }

    /// Where the channel is written to, in frames since the synth was built.
    fn now_on(&self, channel: usize) -> u64 {
        self.players.now + self.strips[channel].filled as u64
    }

    /// Carries the voice of the note before on to this one; `None` if it is not there any more.
    fn join(
        &mut self,
        channel: usize,
        sound: &Melodic,
        start: &NoteStart,
        tie: &Tie,
        live: bool,
    ) -> Option<usize> {
        let strip = &self.strips[channel];
        let part = &mut self.parts[sound.part];
        let order = self.notes_started + 1;
        let voice = match tie.join {
            Join::Slurred => {
                let dip = live.then_some((sound.line, tie.weight));
                part.go_on(tie.from, start, dip, order, strip.filled, strip, &self.pace)
            }
            Join::Tongued => part.tongue(tie.from, start, order, strip.filled, strip, &self.pace),
        };
        self.notes_started += voice.is_some() as u64;
        voice
    }

    /// A key came up on a channel that is blown. True if its note has not ended with that.
    pub(super) fn breathe_on(&mut self, channel: usize, key: u8) -> bool {
        let Some(sound) = self.blown(channel) else {
            return false;
        };
        if self.rehearsal.is_some() {
            return false;
        }
        if self.players.song.is_none() {
            let now = self.now_on(channel);
            let hand = self.players.live[channel].lift(key, now, self.rate);
            let Some((tie, back)) = hand.joins.zip(hand.back) else {
                return false;
            };
            return self.join(channel, &sound, &back, &tie, true).is_some();
        }
        let ours = |step: &Step| matches!(step, Step::Ends { key: k, .. } if *k == key);
        let Some(Step::Ends { until, .. }) = self.step(ours) else {
            return false;
        };
        let strip = &self.strips[channel];
        self.parts[sound.part].hold_until(key, until, strip.filled, strip, &self.pace)
    }

    /// The program of a channel, if somebody blows it.
    fn blown(&self, channel: usize) -> Option<Melodic> {
        match &self.built[self.routes[channel].built?].sound {
            BuiltSound::Melodic(sound) if sound.line > 0.0 => Some(*sound),
            _ => None,
        }
    }

    /// A block is over.
    pub(super) fn breathe_out(&mut self) {
        self.players.now += BLOCK as u64;
        if self.players.song.is_some() {
            return;
        }
        for channel in 0..cubed_midi::CHANNELS {
            let Some(back) = self.players.live[channel].wait(self.players.now, self.rate) else {
                continue;
            };
            if let Some(sound) = self.blown(channel) {
                self.start(sound.part, back);
            }
        }
    }

    pub(super) fn stop_line(&mut self, channel: usize) {
        self.players.live[channel].stop();
    }
}
