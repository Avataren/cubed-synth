//! The voice of an instrument that is blown goes from one note on to the next.

use super::{NoteStart, Pace, Part, Strip, Voice};
use crate::midi::lines::Tie;

/// A key that came up before the next came down has this long until its note does end, whatever
/// happened to the next one: seconds.
const PATIENCE: f32 = 0.01;

impl Part {
    /// The voice that holds a note, by its number.
    pub(crate) fn voice_of(&self, order: u64) -> Option<usize> {
        let ours = |v: &Voice| v.order == order && v.is_held() && v.is_sounding();
        self.voices.iter().position(ours)
    }

    /// The next note goes on from the one of a voice, `seconds` of the song from `frame`, with a
    /// dip of `depth` dB between them.
    pub(crate) fn expect(
        &mut self,
        v: usize,
        frame: usize,
        seconds: f32,
        tie: &Tie,
        depth: f32,
        pace: &Pace,
    ) {
        let breath = &mut self.voices[v].breath;
        breath.expect(frame, seconds, tie, depth, pace.rate);
    }

    /// No note goes on from this one after all.
    pub(crate) fn forget_next(&mut self, order: u64) {
        if let Some(v) = self.voice_of(order) {
            self.voices[v].breath.forget_next();
        }
    }

    /// The key came up, and the note goes on for `seconds` of the song, when the next takes it
    /// over. False if it is not there.
    pub(crate) fn hold_until(
        &mut self,
        key: u8,
        seconds: f32,
        frame: usize,
        strip: &Strip,
        pace: &Pace,
    ) -> bool {
        let Some(v) = self.open_note(key) else {
            return false;
        };
        self.write(v, frame, strip, pace);
        let frames = pace.frames(seconds.max(0.0) / pace.speed + PATIENCE);
        self.voices[v].close_after(frames as u32);
        true
    }

    /// Carries the note of a key on to the next without a stroke of the tongue. `dip` is how far
    /// the breath gives way from now on, in dB, and how much of that there is time for, where
    /// it could not begin before. Returns the voice, unless the note is not there.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn go_on(
        &mut self,
        from: u8,
        to: &NoteStart,
        dip: Option<(f32, f32)>,
        order: u64,
        frame: usize,
        strip: &Strip,
        pace: &Pace,
    ) -> Option<usize> {
        let ours = |v: &Voice| v.is_open() && v.is_sounding() && plays(v, from);
        let v = self.voices.iter().position(ours)?;
        self.write(v, frame, strip, pace);
        self.voices[v].go_on(to, dip, order, pace);
        self.lanes.velocities_mut()[v] = to.velocity;
        self.lanes.carry(v, to.note);
        self.lanes.join(v);
        Some(v)
    }

    /// Strikes a note anew on the voice of the one before it, which may have been let go.
    pub(crate) fn tongue(
        &mut self,
        from: u8,
        to: &NoteStart,
        order: u64,
        frame: usize,
        strip: &Strip,
        pace: &Pace,
    ) -> Option<usize> {
        let ours = |v: &Voice| v.is_sounding() && plays(v, from) && !v.is_played();
        let all = self.voices.iter().enumerate().filter(|(_, v)| ours(v));
        // (The last one of that key.)
        let (v, _) = all.max_by_key(|(_, v)| v.order)?;
        let (voice, vibrato) = (&mut self.voices[v], &self.vibrato);
        let mut breath = voice.breath;
        breath.arrive(frame, None, pace.rate);
        voice.again(v, frame, *to, order, strip, vibrato, pace, &mut self.lanes);
        voice.breath = breath;
        (self.awake, self.quiet) = (true, 0);
        Some(v)
    }
}

fn plays(voice: &Voice, key: u8) -> bool {
    voice.start.key == key && !voice.start.preview
}
