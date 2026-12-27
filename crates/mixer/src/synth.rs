//! A synth patch as a source: cubed-dsp's `AudioEngine` playing a patch saved
//! by the DAW, driven by note events while it plays and edited while it plays.
//!
//! Two kinds of edit reach a playing synth, as `cubed_dsp::patch_edit` makes
//! them from a patch document:
//!
//! - a parameter change is a `SourceEvent::Param`, applied before the next block
//!   and smoothed (`AudioEngine::edit_param`); it allocates nothing;
//! - a structural change (a node or a connection added or removed, an effect
//!   moved) builds a new synth from the edited document where it is allowed to
//!   allocate ([`SynthSource::from_patch_with`], with the notes that are held),
//!   and swaps it in with a crossfade ([`swap_commands`]).
//!
//! # A patch that says how it is played
//!
//! A patch may carry a `playing` (`cubed_tracker::native::Playing`: what a program of the
//! General MIDI bank says beside its patch). Its gain, dynamics and transposition are applied
//! here, by the same [`NoteLaw`] as a song's cells, clips and keys, so a sound is as loud and
//! as high alone as in a song. Its vibrato is not made here, and a patch
//! without `playing` plays as it is: the velocity goes to the patch alone. A note that takes
//! the one voice of a patch from a note still held strikes anew, unless the patch glides or
//! its `playing` ties notes (`mono` with `legato`). (`playing` is read
//! by the tracker crate, so with the `songs` feature.)
//!
//! # The computer's input
//!
//! `SourceEvent::Monitor(true)` lets a player hear what comes in at the computer (a guitar, a
//! voice; `Mixer::set_input`) through a patch that has an `audio_input` node, while its knobs are
//! turned: the synth holds its voice open, at 440 Hz and full velocity. Keys that are played
//! meanwhile move its pitch and velocity (a vocoder is played so), and do not close it. `false`
//! lets go of it, and what rings rings out. ([`SynthBuild::monitor`] for a synth that is rebuilt
//! meanwhile.) A patch without the node takes no notice.

use cubed_dsp::audio_engine::native::AudioEngine;
use cubed_dsp::{AutomationFrame, Beat};

use crate::command::{Command, PlaySource, VoiceId};
use crate::ear::Ear;
use crate::source::{Source, SourceEvent};

/// The engine renders blocks of this many frames.
const ENGINE_BLOCK: usize = 128;
/// The engine's macro lanes per voice.
const MACROS: usize = 4;
/// A one-shot synth ends after this long without moving more than [`SILENCE`], with
/// no note held and no echo due.
const SILENT_SECONDS: f32 = 0.3;
const SILENCE: f32 = 1e-4;

/// A voice taken from a note that still sounds fades out over this many frames (2 ms
/// at 48 kHz) and is reset; the new note starts from silence on the next block.
const STEAL_FADE: usize = 96;
/// The shortest a note holds its gate (1 ms at 48 kHz): one let go of as soon as
/// it is struck is still a note.
const SHORTEST_NOTE: u64 = 48;

/// What a patch's `playing` makes of a note's level and pitch: one rule for the MIDI synth,
/// a song's cells, clips and keys, and a patch played alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NoteLaw {
    pub gain: f32,
    /// How much of the velocity goes to the level: 1 is General MIDI's curve, 0.5 a
    /// straight line, 0 none of it.
    pub dynamics: f32,
    /// What a note's frequency is multiplied by.
    pub tune: f32,
}

impl NoteLaw {
    /// The level a velocity (0 to 1) plays at. Below the softest a key can be struck it
    /// falls to silence, where the dynamics leave the level alone too: a volume of nothing, a
    /// cut and a slide to the bottom end a sound.
    pub(crate) fn level(&self, velocity: f32) -> f32 {
        const SOFTEST: f32 = 1.0 / 127.0;
        let level = |v: f32| self.gain * (v * v).powf(self.dynamics);
        if velocity < SOFTEST {
            level(SOFTEST) * (velocity / SOFTEST).max(0.0)
        } else {
            level(velocity)
        }
    }

    #[cfg(feature = "songs")]
    pub(crate) fn of_playing(playing: &cubed_tracker::native::Playing) -> NoteLaw {
        NoteLaw {
            gain: playing.gain,
            dynamics: playing.dynamics,
            tune: (playing.transpose / 12.0).exp2(),
        }
    }
}

/// What a voice was playing when another note took it.
#[derive(Clone, Copy, Debug)]
struct Fading {
    frequency: f32,
    velocity: f32,
    level: f32,
}

/// One of the engine's voices, as notes are handed out to them.
#[derive(Clone, Copy, Debug)]
struct VoiceState {
    note: Option<u8>,
    gate: bool,
    velocity: f32,
    frequency: f32,
    /// What the note's sound is multiplied by, and where a voice that still sounds is on
    /// the way there.
    level: f32,
    level_now: f32,
    /// When it last started a note, for stealing the oldest.
    started: u64,
    /// Frames until the note is released: one with a duration, or one just let go.
    release_in: Option<u64>,
    /// Frames its gate has been up in this note.
    held: u64,
    /// The note this voice was taken from, which the engine still plays: it fades out in
    /// the next block.
    fading: Option<Fading>,
    /// That block is over: the engine's voice is to be reset.
    faded: bool,
}

const AT_REST: VoiceState = VoiceState {
    note: None,
    gate: false,
    velocity: 0.0,
    frequency: 0.0,
    level: 1.0,
    level_now: 1.0,
    started: 0,
    release_in: None,
    held: 0,
    fading: None,
    faded: false,
};

impl VoiceState {
    /// The key is up: the gate falls with the next block, or as soon as the note
    /// has been one.
    fn let_go(&mut self) {
        if self.gate {
            let rest = SHORTEST_NOTE.saturating_sub(self.held);
            self.release_in = Some(self.release_in.map_or(rest, |r| r.min(rest)));
        }
    }

    /// Whether the note is over with the next block, after sounding.
    fn is_ending(&self) -> bool {
        self.held > 0 && self.release_in.is_some_and(|r| r < ENGINE_BLOCK as u64)
    }

    /// The frames the gate is up in the block that comes next, which it now has
    /// been.
    fn gate_frames(&mut self) -> usize {
        if !self.gate {
            self.held = 0;
            return 0;
        }
        let block = ENGINE_BLOCK as u64;
        self.held += block;
        match self.release_in.as_mut() {
            Some(frames) if *frames < block => {
                let up = *frames as usize;
                self.gate = false;
                self.release_in = None;
                self.held = 0;
                up
            }
            Some(frames) => {
                *frames -= block;
                ENGINE_BLOCK
            }
            None => ENGINE_BLOCK,
        }
    }
}

/// Blocks at the end of a warm-up that run the effects (about 1.6 s at 48 kHz).
pub const EFFECT_TAIL_BLOCKS: u32 = 600;

/// A note that is held, to carry over to a rebuilt synth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldNote {
    pub note: u8,
    pub velocity: f32,
}

/// How to build a synth from a patch (see [`SynthSource::from_patch_with`]).
#[derive(Clone, Debug, Default)]
pub struct SynthBuild {
    /// End the voice once its notes have died away (a sound effect).
    pub one_shot: bool,
    /// Notes to start before the first block: the notes the synth it replaces
    /// is holding.
    pub held: Vec<HeldNote>,
    /// Blocks (128 frames) to render and throw away after starting the held
    /// notes, so their envelopes are past the attack when the synth is swapped
    /// in. A note held for a second wants 100 or so; 0 starts them cold.
    pub warm_blocks: u32,
    /// Whether it hears the computer's input from the start, as after `SourceEvent::Monitor`:
    /// when the synth it replaces does.
    pub monitor: bool,
}

/// A patch played by note events (`SourceEvent::NoteOn` / `NoteOff`). A free
/// voice takes each new note (a silent one, else the longest-released), else the
/// oldest note is stolen.
pub struct SynthSource {
    engine: AudioEngine,
    frame: AutomationFrame,
    voices: Vec<VoiceState>,
    /// The patch's `playing`, if it has one.
    law: Option<NoteLaw>,
    /// That says one note at a time, tied to the one before (`mono` and `legato`).
    ties: bool,
    notes_started: u64,
    /// The last engine block and how much of it has been handed out.
    left: Vec<f32>,
    right: Vec<f32>,
    read: usize,
    /// End once every note is released and the sound has died away.
    one_shot: bool,
    silent_frames: usize,
    /// Where the beat of the song beside it is at the next frame that is handed out, if there is
    /// a word of it.
    beat: Option<Beat>,
    /// Where the output rests: not zero behind a bitcrusher, which has no zero.
    rest: [f32; 2],
    /// The computer's input, for a patch that has a node for it.
    ear: Ear,
    sample_rate: f32,
}

impl SynthSource {
    /// A patch (the DAW's patch JSON) ready to play at `sample_rate`. Build
    /// it off the audio thread.
    pub fn from_patch(json: &str, sample_rate: f32) -> Result<SynthSource, String> {
        let mut engine = AudioEngine::new_for_patch(sample_rate, 8, ENGINE_BLOCK);
        let voices = engine.init_with_patch(json)?;
        let mut source = SynthSource::new(engine, voices, sample_rate);
        source.play_as(json);
        Ok(source)
    }

    /// A patch built for swapping in for a playing synth: with its held notes
    /// started and warmed up (see [`SynthBuild`]). Build it off the audio thread.
    pub fn from_patch_with(
        json: &str,
        sample_rate: f32,
        build: &SynthBuild,
    ) -> Result<SynthSource, String> {
        SynthSource::from_patch_on(json, sample_rate, build, None)
    }

    /// The same for a patch that follows the tempo: `beat` is where the beat is now
    /// (`Mixer::beat`), when the synth is about to be swapped in. The warm-up ends there, so that
    /// a sequence the patch plays goes on where the old synth's is.
    pub fn from_patch_on(
        json: &str,
        sample_rate: f32,
        build: &SynthBuild,
        beat: Option<&Beat>,
    ) -> Result<SynthSource, String> {
        let mut engine = AudioEngine::new_for_patch(sample_rate, 8, ENGINE_BLOCK);
        let voices = engine.init_with_patch(json)?;
        let mut source = SynthSource::idle(engine, voices, sample_rate);
        let warm = build.warm_blocks.max(1) as usize * ENGINE_BLOCK;
        source.beat = beat.map(|beat| beat.before(warm));
        source.one_shot = build.one_shot;
        source.play_as(json);
        for held in &build.held {
            source.note_on(held.note, held.velocity, 0);
        }
        source.monitor(build.monitor);
        // The first block (effects and all) sizes the engine's buffers and plans
        // its graphs; the warm-up blocks go on from there.
        source.pass_block();
        let rest = build.warm_blocks.saturating_sub(1);
        source.advance(rest, EFFECT_TAIL_BLOCKS);
        source.read = ENGINE_BLOCK;
        Ok(source)
    }

    /// Renders `blocks` engine blocks (128 frames each) and throws them away, so
    /// the synth is that much further into the notes it holds, and any
    /// envelope or LFO has got there. The effects are skipped except for the
    /// last `effect_tail` blocks (their tails matter, their history does not),
    /// which makes a long warm-up about twice as fast.
    pub fn advance(&mut self, blocks: u32, effect_tail: u32) {
        let bypassed = blocks.saturating_sub(effect_tail);
        self.engine.set_effects_bypassed(true);
        for _ in 0..bypassed {
            self.pass_block();
        }
        self.engine.set_effects_bypassed(false);
        for _ in bypassed..blocks {
            self.pass_block();
        }
        self.read = ENGINE_BLOCK;
    }

    /// An engine already set up (by code, or from a patch). Build it off the
    /// audio thread: it renders one silent block, so the engine sizes its
    /// buffers and plans its graphs before the audio thread runs it.
    pub fn new(engine: AudioEngine, voices: usize, sample_rate: f32) -> SynthSource {
        let mut source = SynthSource::idle(engine, voices, sample_rate);
        source.render_block(0);
        source.read = ENGINE_BLOCK;
        source
    }

    fn idle(engine: AudioEngine, voices: usize, sample_rate: f32) -> SynthSource {
        let voices = voices.max(1);
        let sample_rate = sample_rate.max(1.0);
        let hears = engine.has_audio_input();
        let mut frame = AutomationFrame::with_dimensions(voices, MACROS, ENGINE_BLOCK);
        frame.enable_gain_lanes();
        SynthSource {
            engine,
            frame,
            voices: vec![AT_REST; voices],
            law: None,
            ties: false,
            notes_started: 0,
            left: vec![0.0; ENGINE_BLOCK],
            right: vec![0.0; ENGINE_BLOCK],
            read: ENGINE_BLOCK,
            one_shot: false,
            silent_frames: 0,
            beat: None,
            rest: [0.0; 2],
            ear: Ear::new(if hears { ENGINE_BLOCK } else { 0 }, sample_rate),
            sample_rate,
        }
    }

    /// Takes over what the patch says of how it is played.
    #[cfg(feature = "songs")]
    fn play_as(&mut self, json: &str) {
        // (Most patches say nothing, and a patch can be megabytes of samples.)
        if !json.contains("\"playing\"") {
            return;
        }
        let info = cubed_tracker::native::PatchInfo::parse(json).ok();
        if let Some(playing) = info.and_then(|info| info.playing) {
            self.law = Some(NoteLaw::of_playing(&playing));
            self.ties = playing.mono && playing.legato;
        }
    }

    #[cfg(not(feature = "songs"))]
    fn play_as(&mut self, _: &str) {}

    /// How many frames late the notes of an oversampled patch come out
    /// (`AudioEngine::voice_latency_frames`; 0 without), for a host that lines
    /// the synth up with something else.
    pub fn voice_latency_frames(&self) -> usize {
        self.engine.voice_latency_frames()
    }

    /// Ends the voice once no note is held and the sound has died away (a
    /// sound effect), instead of waiting for a stop.
    pub fn one_shot(mut self) -> SynthSource {
        self.one_shot = true;
        self
    }

    fn note_on(&mut self, note: u8, velocity: f32, duration: u32) {
        self.notes_started += 1;
        // A silent voice, else one whose note is over, else one that is just being
        // let go, else any: the oldest.
        let sounds = |i: usize| self.engine.voice_active(i);
        let slot = self
            .voices
            .iter()
            .enumerate()
            .min_by_key(|(i, v)| (v.gate, v.gate && !v.is_ending(), sounds(*i), v.started))
            .map_or(0, |(i, _)| i);
        let old = self.voices[slot];
        // A patch of one voice that glides plays legato, as it does in a song: from a note
        // that is held the pitch moves on and the envelopes with it. Any other note a voice
        // is taken from ends first, or the new one would start wherever its envelopes are,
        // often near silence.
        // One that is held open for the input stays open.
        let open = self.ear.is_on() && slot == 0;
        let slides = self.ties || self.engine.glides();
        let tied = self.voices.len() == 1 && slides && !old.is_ending() && old.note != Some(note);
        let legato = tied || open;
        let fading = if old.held > 0 && !legato {
            Some(Fading {
                frequency: old.frequency,
                velocity: old.velocity,
                level: old.level_now,
            })
        } else {
            old.fading
        };
        let velocity = velocity.clamp(0.0, 1.0);
        let level = self.law.map_or(1.0, |law| law.level(velocity));
        let tune = self.law.map_or(1.0, |law| law.tune);
        // What still sounds of the voice goes on under the new note: its level moves.
        let goes_on = fading.is_none() && !old.faded && sounds(slot);
        self.voices[slot] = VoiceState {
            held: 0,
            fading,
            faded: old.faded,
            note: Some(note),
            gate: true,
            velocity,
            frequency: 440.0 * 2f32.powf((note as f32 - 69.0) / 12.0) * tune,
            level,
            level_now: if goes_on { old.level_now } else { level },
            started: self.notes_started,
            release_in: (duration > 0 && !open).then_some(duration as u64),
        };
        self.silent_frames = 0;
    }

    /// Lets go of the keys `which` says.
    fn let_go(&mut self, which: impl Fn(Option<u8>) -> bool) {
        for (i, voice) in self.voices.iter_mut().enumerate() {
            if !which(voice.note) {
                continue;
            }
            if self.ear.is_on() && i == 0 {
                voice.note = None;
            } else {
                voice.let_go();
            }
        }
    }

    /// Holds the voice open for the computer's input, or lets go of it.
    fn monitor(&mut self, on: bool) {
        if on == self.ear.is_on() || !self.ear.is_there() {
            return;
        }
        self.ear.turn(on);
        let voice = &mut self.voices[0];
        if !on {
            // (A key that is still down keeps it.)
            if voice.note.is_none() {
                voice.let_go();
            }
            return;
        }
        voice.release_in = None;
        if !voice.gate {
            let level = self.law.map_or(1.0, |law| law.level(1.0));
            let sounds = self.engine.voice_active(0);
            *voice = VoiceState {
                note: None,
                gate: true,
                velocity: 1.0,
                frequency: 440.0,
                level,
                level_now: if sounds { voice.level_now } else { level },
                ..*voice
            };
        }
        self.silent_frames = 0;
    }

    /// Renders the next engine block, which nobody hears.
    fn pass_block(&mut self) {
        self.render_block(0);
        self.beat = self.beat.map(|beat| beat.after(ENGINE_BLOCK));
    }

    /// Renders the next engine block into `left`/`right`. Its first frame is number `at` of
    /// those that are asked for.
    fn render_block(&mut self, at: usize) {
        if let Some(beat) = &self.beat {
            self.frame.set_beat(beat.after(at));
        }
        for (i, voice) in self.voices.iter_mut().enumerate() {
            let (frequency, velocity) = match voice.fading {
                Some(old) => (old.frequency, old.velocity),
                None => (voice.frequency, voice.velocity),
            };
            let frequency = if frequency > 0.0 { frequency } else { 440.0 };
            self.frame
                .set_voice_values(i, 0.0, frequency, velocity, 1.0);
            if std::mem::take(&mut voice.faded) {
                self.engine.reset_voice(i);
            }
            // The frames of this block the gate is up.
            let lane = self.frame.gain_lane_mut(i);
            let up = if let Some(old) = voice.fading.take() {
                voice.faded = true;
                for (k, gain) in lane.iter_mut().enumerate() {
                    let left = 1.0 - (k + 1) as f32 / STEAL_FADE as f32;
                    *gain = left.max(0.0) * old.level;
                }
                STEAL_FADE
            } else {
                if voice.level_now == voice.level {
                    lane.fill(voice.level);
                } else {
                    let step = (voice.level - voice.level_now) / ENGINE_BLOCK as f32;
                    for (k, gain) in lane.iter_mut().enumerate() {
                        *gain = voice.level_now + step * (k + 1) as f32;
                    }
                    voice.level_now = voice.level;
                }
                voice.gate_frames()
            };
            let gates = self.frame.gates_mut();
            gates[i * ENGINE_BLOCK..][..up].fill(1.0);
        }
        if let Some([left, right]) = self.ear.take() {
            self.engine.set_input(left, right);
        }
        // The patch's macros (glided when they move) and its instrument gain.
        self.engine.fill_macro_values(&mut self.frame);
        self.engine
            .process_with_frame_instrument(&self.frame, &mut self.left, &mut self.right);
        self.read = 0;
    }

    fn held(&self) -> bool {
        self.voices.iter().any(|v| v.gate)
    }
}

impl Source for SynthSource {
    fn follow(&mut self, beat: &Beat) {
        self.beat = Some(*beat);
    }

    fn hear(&mut self, left: &[f32], right: &[f32]) {
        self.ear.hear(left, right);
    }

    fn listens(&self) -> bool {
        self.ear.listens()
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> bool {
        let n = left.len().min(right.len());
        self.ear.begin(n);
        let mut at = 0;
        let mut moved = false;
        while at < n {
            if self.read >= ENGINE_BLOCK {
                self.render_block(at);
            }
            let k = (n - at).min(ENGINE_BLOCK - self.read);
            let (l, r) = (
                &self.left[self.read..self.read + k],
                &self.right[self.read..self.read + k],
            );
            left[at..at + k].copy_from_slice(l);
            right[at..at + k].copy_from_slice(r);
            for (side, rest) in [l, r].into_iter().zip(&mut self.rest) {
                for s in side {
                    if (s - *rest).abs() > SILENCE {
                        *rest = *s;
                        moved = true;
                    }
                }
            }
            self.read += k;
            at += k;
        }
        self.beat = self.beat.map(|beat| beat.after(n));
        if !self.one_shot {
            return true;
        }
        if self.held() || moved || self.engine.is_sounding() {
            self.silent_frames = 0;
            return true;
        }
        self.silent_frames += n;
        // An echo may still be on its way.
        let gap = self.engine.longest_echo() + ENGINE_BLOCK;
        let wait = (SILENT_SECONDS * self.sample_rate).max(gap as f32);
        let ends = self.silent_frames as f32 >= wait;
        if ends && self.rest != [0.0; 2] {
            for side in [left, right] {
                for (i, s) in side[..n].iter_mut().enumerate() {
                    *s *= 1.0 - (i + 1) as f32 / n as f32;
                }
            }
        }
        !ends
    }

    fn event(&mut self, event: SourceEvent) {
        match event {
            SourceEvent::NoteOn {
                note,
                velocity,
                duration,
            } => self.note_on(note, velocity, duration),
            SourceEvent::NoteOff { note } => self.let_go(|held| held == Some(note)),
            SourceEvent::AllNotesOff => self.let_go(|_| true),
            SourceEvent::Monitor(on) => self.monitor(on),
            // A node the patch does not have is nothing to report here.
            SourceEvent::Param(edit) => {
                let _ = self.engine.edit_param(edit);
            }
            // A synth has no transport, and one that takes MIDI is another source
            // (`midi::MidiSynthSource`).
            SourceEvent::Song(_) | SourceEvent::Midi(_) => {}
        }
    }
}

/// (Stands in for what the engine is getting.)
trait HearsInput {
    fn has_audio_input(&self) -> bool {
        false
    }
    fn set_input(&mut self, _: &[f32], _: &[f32]) {}
}
impl HearsInput for AudioEngine {}

/// The commands that replace the synth playing as voice `old` with the one
/// prepared in `new.source` (the host sends `PrepareSource` first, with a
/// [`SynthSource`] built by [`SynthSource::from_patch_with`]): the new voice
/// starts silent and rises to `new.gain` over `fade_frames` while the old one
/// falls away and ends. Send them in one batch, so they take effect at the
/// same block. About 1,500 to 2,500 frames (30 to 50 ms) hides the change.
/// The crossfade is linear: two voices playing the same note with different
/// phases thin out for a moment.
pub fn swap_commands(old: VoiceId, new: PlaySource, fade_frames: u32) -> [Command; 3] {
    [
        Command::PlaySource(PlaySource { gain: 0.0, ..new }),
        Command::FadeVoice {
            voice: new.voice,
            gain: new.gain,
            frames: fade_frames,
        },
        Command::Stop(old, fade_frames),
    ]
}
