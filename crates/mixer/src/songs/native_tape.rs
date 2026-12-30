//! The recordings of a native song as they play: which clips are under way on each track, and the
//! sound that a track's patch is to hear in a block.
//!
//! A clip starts on the frame a note on its tick would, and from there on goes by its own clock:
//! by seconds, whatever the song's tempo becomes and whichever pattern plays. Every place in a
//! recording is worked out from the frame its beginning falls on, so nothing drifts, and two
//! pieces of one take that follow each other are the take.
//!
//! * **Every edge** has a seam of [`SEAM_SECONDS`] over which one sound goes as the next comes;
//!   the seam at an end reads the recording on. Where a clip is let go before its end (a loop
//!   comes back, the song is stopped, sought or over, an edit takes the clip away) the same seam is
//!   made there and then: up to a block of sound that is still to come is mixed ahead, and nothing
//!   has to be remembered of what is gone.
//! * **Going somewhere.** Where the song starts, is sought or comes back by a loop, clips that are
//!   under way there by the song's clock ([`SongTimes`](cubed_tracker::native::SongTimes)) come in
//!   at the right place. So do those that an edit puts under the place that is heard.
//! * **The computer's input** goes the same way, into the tracks that monitor it.
//!
//! Nothing in here allocates once it is built.

use std::f64::consts::PI;
use std::ops::Range;
use std::sync::Arc;

use cubed_tracker::native::audio::SEAM_SECONDS;
use cubed_tracker::native::{fade_level, MAX_TRACKS};

use super::native_audio::{AudioPlay, Ready};
use super::native_bank::BLOCK;
use super::native_deck::{first_tick, Rows};
use super::native_live::MonitorMode;
use super::native_moves::TrackMoves;
use super::native_rows::{RowSpan, RowSpans, TICKS_PER_ROW};

const ROW: u32 = TICKS_PER_ROW;
/// Clips of one track at once. One more, and the oldest is let go.
const RUNS: usize = 16;
/// How long a track's patch is still held open after the last sound for it: a patch with an
/// envelope does not begin anew for a clip that follows soon.
const LINGER_SECONDS: f32 = 0.5;
/// How long the input takes to come into a track, or to go.
const MONITOR_SECONDS: f32 = 0.005;

/// Two sides of a sound.
pub(super) type Sides<'a> = [&'a [f32]; 2];

/// What happens in a block, for every track.
pub(super) struct Cue<'a> {
    pub(super) rows: &'a Rows,
    /// The rows the sequencer has started, some of them to come.
    pub(super) spans: &'a RowSpans,
    pub(super) head: u64,
    /// The frame the song ends at.
    pub(super) end: Option<u64>,
    /// Everything is to be let go of.
    pub(super) let_go: bool,
    /// The song goes on somewhere else with the first row there is.
    pub(super) seek: bool,
}

/// A clip under way. All in frames of the output.
#[derive(Clone, Copy, Debug)]
struct Run {
    /// Its place among the track's clips.
    clip: usize,
    /// When it began or would have, in seconds of the output.
    begins: f64,
    start: i64,
    end: i64,
    /// Where the first frame of its recording is.
    anchor: i64,
    /// From where on it is heard, and up to where it is mixed.
    enter: i64,
    done: i64,
}

/// What a track has of it.
struct Reel {
    runs: Vec<Run>,
    /// The block's sound, and behind it what has been mixed ahead.
    mix: [Vec<f32>; 2],
    /// Frames of it that may be more than silence.
    mixed: usize,
    /// It is heard: a track that is mute mixes nothing, but goes on counting.
    heard: bool,
    /// Clips that are under way are to be looked for.
    late: bool,
    monitor: MonitorMode,
    /// How much of the input is let in, at both ends of the block.
    open: [f32; 2],
    /// The patch is to be held open, and how long there has been nothing for it.
    wanted: bool,
    idle: usize,
}

impl Reel {
    fn sounds(&self) -> bool {
        !self.runs.is_empty() || self.mixed > 0 || self.is_monitored()
    }

    fn is_monitored(&self) -> bool {
        self.monitor != MonitorMode::Off || self.open != [0.0; 2]
    }
}

/// Reads clips into a mix.
struct Reader {
    rate: f64,
    /// How a sound comes in over a seam. It goes as the same backwards, and the two are 1.
    seam: Vec<f32>,
    scratch: [Vec<f32>; 2],
    levels: Vec<f32>,
}

impl Reader {
    /// The first frame at or after a time, as the sequencer's events are rounded.
    fn frame(&self, time: f64) -> i64 {
        (time * self.rate - 1e-6).ceil() as i64
    }

    /// Adds a clip's sound from a frame on over a stretch of a mix. `goes`: the stretch is the
    /// seam it goes over.
    fn add(&mut self, clip: &Ready, run: &Run, from: i64, mix: [&mut [f32]; 2], goes: bool) {
        let n = mix[0].len();
        let [left, right] = &mut self.scratch;
        let (left, right) = (&mut left[..n], &mut right[..n]);
        let sound = &clip.clip.recording;
        let channels = sound.channels as usize;
        clip.resampler
            .read(&sound.samples, channels, from - run.anchor, left, right);
        let levels = &mut self.levels[..n];
        levels.fill(clip.level);
        if goes {
            let seam = self.seam.iter().rev();
            levels.iter_mut().zip(seam).for_each(|(x, g)| *x *= g);
        }
        let into = (from - run.enter).max(0) as usize;
        if let Some(seam) = self.seam.get(into..) {
            levels.iter_mut().zip(seam).for_each(|(x, g)| *x *= g);
        }
        let to = from + n as i64;
        let long = clip.clip.fade_in * self.rate;
        if long > 0.0 && ((from - run.start) as f64) < long {
            for (i, x) in levels.iter_mut().enumerate() {
                *x *= fade_level((from - run.start + i as i64) as f64 / long) as f32;
            }
        }
        let long = clip.clip.fade_out * self.rate;
        if long > 0.0 && ((run.end - to) as f64) < long {
            for (i, x) in levels.iter_mut().enumerate() {
                *x *= fade_level((run.end - from - i as i64) as f64 / long) as f32;
            }
        }
        for (mix, sound) in mix.into_iter().zip([&*left, &*right]) {
            for ((x, sound), level) in mix.iter_mut().zip(sound).zip(&*levels) {
                *x += sound * level;
            }
        }
    }

    /// Mixes a run up to a frame. The block starts at `head`.
    fn mix(&mut self, reel: &mut Reel, clip: &Ready, run: &mut Run, head: i64, to: i64) {
        let from = run.done.max(head);
        run.done = to.max(from);
        if from < to && reel.heard {
            let at = (from - head) as usize..(to - head) as usize;
            reel.mixed = reel.mixed.max(at.end);
            let mix = reel.mix.each_mut().map(|side| &mut side[at.clone()]);
            self.add(clip, run, from, mix, false);
        }
    }

    /// Mixes a run up to a frame, or to its end before that, and the seam over which it goes.
    fn finish(&mut self, reel: &mut Reel, clip: &Ready, mut run: Run, head: i64, at: i64) {
        let at = at.min(run.end).max(head);
        self.mix(reel, clip, &mut run, head, at);
        // (One that was not heard yet has nothing to go.)
        if reel.heard && at > run.enter {
            let seam = (at - head) as usize..(at - head) as usize + self.seam.len();
            reel.mixed = reel.mixed.max(seam.end);
            let mix = reel.mix.each_mut().map(|side| &mut side[seam.clone()]);
            self.add(clip, &run, at, mix, true);
        }
    }
}

/// See the module docs.
pub(super) struct Tape {
    play: Option<Arc<AudioPlay>>,
    /// The song's patterns are others than those the clips were placed by: none is started.
    stale: bool,
    reels: Vec<Reel>,
    /// The track of `play` that each reel is of: tracks may be at other places already.
    of: [u8; MAX_TRACKS],
    reader: Reader,
    linger: usize,
    /// What the monitors open by in a block.
    turn: f32,
}

impl Tape {
    pub(super) fn new(rate: f32) -> Tape {
        let seam = ((SEAM_SECONDS * rate as f64).round() as usize).max(1);
        let room = BLOCK + seam;
        let reel = |_| Reel {
            runs: Vec::with_capacity(RUNS),
            mix: std::array::from_fn(|_| vec![0.0; room]),
            mixed: 0,
            heard: false,
            late: false,
            monitor: MonitorMode::Off,
            open: [0.0; 2],
            wanted: false,
            idle: 0,
        };
        Tape {
            play: None,
            stale: false,
            of: std::array::from_fn(|t| t as u8),
            reels: (0..MAX_TRACKS).map(reel).collect(),
            reader: Reader {
                rate: rate as f64,
                seam: (0..seam)
                    .map(|i| (0.5 - 0.5 * (PI * (i as f64 + 0.5) / seam as f64).cos()) as f32)
                    .collect(),
                scratch: std::array::from_fn(|_| vec![0.0; room]),
                levels: vec![0.0; room],
            },
            linger: (LINGER_SECONDS * rate) as usize,
            turn: BLOCK as f32 / (MONITOR_SECONDS * rate),
        }
    }

    /// The song has no track for recordings.
    pub(super) fn is_empty(&self) -> bool {
        self.play.is_none()
    }

    /// The instrument that hears the recordings of a track.
    pub(super) fn slot(&self, t: usize) -> Option<u8> {
        let track = self.of[t] as usize;
        self.play.as_ref()?.track(track).map(|(slot, _)| slot)
    }

    /// Whether there is, or was a moment ago, something for the patch of a track to hear, or
    /// there will be in a moment.
    pub(super) fn wants(&self, t: usize) -> bool {
        self.reels[t].wanted
    }

    /// Whether there is something in the block that is made.
    pub(super) fn sounds(&self, t: usize) -> bool {
        self.reels[t].sounds()
    }

    pub(super) fn is_monitored(&self, t: usize) -> bool {
        self.reels[t].is_monitored()
    }

    /// Whether a track monitors the computer's input.
    pub(super) fn listens(&self) -> bool {
        self.reels.iter().any(Reel::is_monitored)
    }

    pub(super) fn set_monitor(&mut self, t: usize, mode: MonitorMode) {
        if let Some(reel) = self.reels.get_mut(t) {
            // (The clips it has rested come in again.)
            reel.late |= reel.monitor == MonitorMode::Only && mode != MonitorMode::Only;
            reel.monitor = mode;
        }
    }

    /// The tracks are at other places, and what sounds of their clips with them. Who monitors
    /// the input is said by hand: that stays with the place.
    pub(super) fn move_tracks(&mut self, moves: &TrackMoves) {
        moves.sort(&mut self.reels);
        moves.sort(&mut self.of);
        let hands: [_; MAX_TRACKS] = std::array::from_fn(|t| {
            let went = &self.reels[moves.to(t as u8) as usize];
            (went.monitor, went.open)
        });
        for (reel, (monitor, open)) in self.reels.iter_mut().zip(hands) {
            (reel.monitor, reel.open) = (monitor, open);
        }
    }

    /// The song has other patterns, or another order of them. The clips for it come next.
    pub(super) fn set_stale(&mut self) {
        self.stale = true;
    }

    /// Takes the clips of an edited song, from the next block on, which starts at `head`; the
    /// old ones come back. A clip under way that is there still goes on by its own clock.
    pub(super) fn swap(
        &mut self,
        play: Option<Arc<AudioPlay>>,
        head: u64,
    ) -> Option<Arc<AudioPlay>> {
        let head = head as i64;
        for (t, reel) in self.reels.iter_mut().enumerate() {
            let was = self.of[t] as usize;
            let old = self.play.as_deref().and_then(|p| p.track(was));
            let new = play.as_deref().and_then(|p| p.track(t));
            let (old, new) = (old.map_or(&[][..], |o| o.1), new.map_or(&[][..], |n| n.1));
            let mut i = 0;
            while i < reel.runs.len() {
                let run = reel.runs[i];
                let was = &old[run.clip];
                let now = new.iter().position(|now| now.clip.goes_on_as(&was.clip));
                let end = |k: usize| self.reader.frame(run.begins + new[k].clip.seconds);
                match now.map(|k| (k, end(k))) {
                    Some((k, _)) if new[k].is_heard_as(was) => {
                        reel.runs[i].clip = k;
                        i += 1;
                    }
                    // The same place in the same sound: as the old goes the new comes.
                    Some((k, end)) if end > head => {
                        self.reader.finish(reel, was, run, head, head);
                        reel.runs[i] = Run {
                            clip: k,
                            end,
                            enter: head,
                            done: head,
                            ..run
                        };
                        i += 1;
                    }
                    _ => {
                        self.reader.finish(reel, was, run, head, head);
                        reel.runs.remove(i);
                    }
                }
            }
            reel.late = !new.is_empty();
        }
        self.stale = false;
        self.of = std::array::from_fn(|t| t as u8);
        std::mem::replace(&mut self.play, play)
    }

    /// Mixes the next block of a track. `heard`: it is not mute, and has an engine.
    pub(super) fn run(&mut self, t: usize, cue: &Cue, heard: bool) {
        let reel = &mut self.reels[t];
        reel.heard = heard;
        let toward = match reel.monitor {
            MonitorMode::Off => -self.turn,
            _ => self.turn,
        };
        reel.open = [reel.open[1], (reel.open[1] + toward).clamp(0.0, 1.0)];
        let mut coming = false;
        let track = self.of[t] as usize;
        let track = self
            .play
            .as_deref()
            .and_then(|p| Some((p, p.track(track)?.1)));
        if let Some((play, clips)) = track {
            let rests = self.stale || reel.monitor == MonitorMode::Only;
            let mut work = Work {
                play,
                clips,
                reel,
                reader: &mut self.reader,
                head: cue.head as i64,
            };
            work.block(cue, rests);
            coming = !rests && cue.spans.iter().any(|row| work.is_ahead(row));
        }
        let reel = &mut self.reels[t];
        if reel.sounds() || coming {
            (reel.wanted, reel.idle) = (true, 0);
        } else if reel.wanted {
            reel.idle += BLOCK;
            reel.wanted = reel.idle < self.linger;
        }
    }

    /// What a patch on a track is to hear in the block, by as much of it as it is `given`, at both
    /// ends of the block. `live` is the computer's input, and `audible` what of the recordings is
    /// not mute, if the patch does not see to that. False: it is silence.
    pub(super) fn feed(
        &self,
        t: usize,
        live: Option<Sides>,
        audible: Option<&[f32; BLOCK]>,
        given: [f32; 2],
        out: [&mut [f32; BLOCK]; 2],
    ) -> bool {
        let reel = &self.reels[t];
        let live = live.filter(|_| reel.open != [0.0; 2]);
        if (reel.mixed == 0 && live.is_none()) || given == [0.0; 2] {
            return false;
        }
        for (side, out) in out.into_iter().enumerate() {
            out.copy_from_slice(&reel.mix[side][..BLOCK]);
            if let Some(audible) = audible {
                out.iter_mut().zip(audible).for_each(|(x, a)| *x *= a);
            }
            if let Some(live) = live {
                let levels = line(reel.open);
                for ((x, live), level) in out.iter_mut().zip(live[side]).zip(levels) {
                    *x += live * level;
                }
            }
            if given != [1.0; 2] {
                out.iter_mut().zip(line(given)).for_each(|(x, g)| *x *= g);
            }
        }
        true
    }

    /// The block was heard.
    pub(super) fn next_block(&mut self) {
        for reel in self.reels.iter_mut().filter(|reel| reel.mixed > 0) {
            for side in &mut reel.mix {
                side.copy_within(BLOCK.., 0);
                let kept = side.len() - BLOCK;
                side[kept..].fill(0.0);
            }
            reel.mixed = reel.mixed.saturating_sub(BLOCK);
        }
    }
}

/// From the first number to the second over a block.
fn line([from, to]: [f32; 2]) -> impl Iterator<Item = f32> {
    let step = (to - from) / BLOCK as f32;
    (1..=BLOCK).map(move |i| from + step * i as f32)
}

/// One track in one block.
struct Work<'a> {
    play: &'a AudioPlay,
    clips: &'a [Ready],
    reel: &'a mut Reel,
    reader: &'a mut Reader,
    head: i64,
}

impl Work<'_> {
    fn block(&mut self, cue: &Cue, rests: bool) {
        let after = cue.head + BLOCK as u64;
        if cue.let_go
            || self.reel.monitor == MonitorMode::Only
            || cue.end.is_some_and(|end| end <= cue.head)
        {
            self.let_go(self.head);
        }
        if let Some(part) = cue.rows.at(0).filter(|p| !p.starts && !p.row.held) {
            if self.reel.late && !rests {
                self.cover(&part.row, self.head);
            }
        }
        for part in cue.rows.iter() {
            let row = &part.row;
            let from = self.head + part.from as i64;
            if part.starts && (row.wrap || cue.seek || self.reel.late) {
                if row.wrap {
                    self.let_go(from);
                }
                // (Until there is a row that says where the song is.)
                self.reel.late = true;
                if !rests && !row.held {
                    self.cover(row, from);
                }
            }
            if row.held || rests {
                continue;
            }
            let tick = |frame: usize| first_tick(row, cue.head + frame as u64, self.reader.rate);
            for k in self.in_row(row, tick(part.from) as u32..tick(part.to) as u32) {
                let into = (self.clips[k].clip.tick - row.row as u32 * ROW) as f64 / ROW as f64;
                let begins = row.time + into * row.sec_per_row;
                self.start(k, begins, self.reader.frame(begins));
            }
        }
        if let Some(end) = cue.end.filter(|end| (cue.head + 1..after).contains(end)) {
            self.let_go(end as i64);
        }
        let mut i = 0;
        while i < self.reel.runs.len() {
            let mut run = self.reel.runs[i];
            let clip = &self.clips[run.clip];
            if run.end < after as i64 {
                self.reel.runs.remove(i);
                self.reader.finish(self.reel, clip, run, self.head, run.end);
            } else {
                self.reader
                    .mix(self.reel, clip, &mut run, self.head, after as i64);
                self.reel.runs[i] = run;
                i += 1;
            }
        }
    }

    /// The clips that start in some ticks of a row.
    fn in_row(&self, row: &RowSpan, ticks: Range<u32>) -> Range<usize> {
        let first = row.row as u32 * ROW;
        let ticks = first + ticks.start..first + ticks.end;
        AudioPlay::starting(self.clips, row.order, ticks)
    }

    /// Whether a clip starts in a row that is not over.
    fn is_ahead(&self, row: &RowSpan) -> bool {
        let (_, end) = row.frames(self.reader.rate);
        !row.held && end as i64 > self.head && !self.in_row(row, 0..ROW).is_empty()
    }

    fn let_go(&mut self, at: i64) {
        while let Some(run) = self.reel.runs.pop() {
            let clip = &self.clips[run.clip];
            self.reader.finish(self.reel, clip, run, self.head, at);
        }
    }

    /// Starts a clip at the frame it is to be heard from.
    fn start(&mut self, k: usize, begins: f64, enter: i64) {
        let runs = &mut self.reel.runs;
        // (A round of rows that are repeated starts it again.)
        let again = runs.iter().position(|run| run.clip == k);
        if let Some(i) = again.or((runs.len() == RUNS).then_some(0)) {
            let old = runs.remove(i);
            let clip = &self.clips[old.clip];
            self.reader.finish(self.reel, clip, old, self.head, enter);
        }
        let clip = &self.clips[k].clip;
        self.reel.runs.push(Run {
            clip: k,
            begins,
            start: self.reader.frame(begins),
            end: self.reader.frame(begins + clip.seconds),
            anchor: self.reader.frame(begins - clip.from),
            enter,
            done: enter,
        });
    }

    /// Starts the clips that are under way at a frame of a row, by the song's clock.
    fn cover(&mut self, row: &RowSpan, at: i64) {
        self.reel.late = false;
        let (times, tick) = (self.play.times(), row.row as u32 * ROW);
        if !times.is_played(row.order, tick) {
            return;
        }
        let here = times.seconds(row.order, tick);
        for (k, ready) in self.clips.iter().enumerate() {
            let Some(start) = ready.start else {
                continue;
            };
            let begins = row.time + (start - here);
            let under = self.reader.frame(begins) < at
                && at < self.reader.frame(begins + ready.clip.seconds);
            if under && !self.reel.runs.iter().any(|run| run.clip == k) {
                self.start(k, begins, at);
            }
        }
    }
}
