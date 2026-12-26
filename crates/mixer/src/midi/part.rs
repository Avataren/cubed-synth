//! One synth engine and the notes it plays: a program on a channel, or a drum.
//!
//! The engine has a few more voices than the sound may use. A note that finds
//! the limit reached takes the voice missed least, which fades out over two
//! milliseconds while the new note starts at once on a spare one; the faded
//! voice is then reset and is a spare in its turn. Only when a whole chord is
//! taken at the same moment and the spares run out does a note wait for a fade
//! to end, a block or so.

use cubed_dsp::audio_engine::native::{AudioEngine, BetweenVoices};
use cubed_dsp::live::ParamEdit;
use cubed_dsp::patch_edit::{NodeInfo, PatchDoc};
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::AutomationFrame;

use super::bank::{Playing, Vibrato, WheelSetting};
use super::ending;
use super::recordings::{Cue, Key, Library, Patch, TakeLanes};
use super::sends::peak;
use super::strip::{Strip, MACROS};
use super::voice::{NoteStart, Pace, Source, Stage, Voice, HELD};
use super::BLOCK;

/// Voices past the polyphony, for notes that start while a taken voice fades.
const SPARE_VOICES: usize = 3;
/// How long a voice that is taken for another note, or silenced, takes to fade.
pub(crate) const STEAL_SECONDS: f32 = 0.002;
/// How long a drum cut off by another of its group takes.
pub(crate) const CHOKE_SECONDS: f32 = 0.006;
/// How long the oldest of several notes on one key takes, once there are more
/// than it may have.
const RESTRIKE_SECONDS: f32 = 0.03;
/// Nodes whose every key is a string or a tine of its own: struck again it goes on from
/// there. A second one beside it, at the same pitch, would come in or out of step with the
/// first, and equal strokes be 6 dB apart.
const ONE_TO_A_KEY: [&str; 2] = ["piano", "tines"];
/// How long a note played from a recording takes to go when its patch is changed under it, and
/// one whose recording does not say how it ends.
const PATCH_SECONDS: f32 = 0.006;
const NO_END_SECONDS: f32 = 0.05;
/// A block louder than this is a patch that blew up, not music.
const LOUDEST: f32 = 1e6;
/// How long an instrument's own effects may be silent and still have an echo to
/// come.
const EFFECT_TAIL_SECONDS: f32 = 2.5;
/// A note this young is not taken for another.
const NEW_NOTE_SECONDS: f32 = 0.03;

/// How long the last swing of a key takes to give way to the next stroke: a hammer stops a
/// short string at once, and a long one hardly.
fn give_way(key: u8) -> f32 {
    (RESTRIKE_SECONDS * ((60.0 - key as f32) / 12.0).exp2()).clamp(0.012, 0.25)
}

/// How little a voice would be missed: the smaller, the less. The first number
/// is the kind of voice, the second how loud it is.
pub(crate) type Claim = (u8, f32);

/// What a part is built from.
pub(crate) struct PartBuild<'a> {
    pub channel: u8,
    pub patch: &'a str,
    /// What the patch is called, for messages.
    pub name: &'a str,
    pub playing: Playing,
    pub polyphony: usize,
    pub vibrato: Vibrato,
    pub wheel: &'a [WheelSetting],
    /// -1 to 1.
    pub pan: f32,
    /// The patch's own output gain counts. (Not in a song, where the slot's volume is in
    /// its place, for cells as for keys.)
    pub patch_gain: bool,
    pub seed: u64,
}

pub(crate) struct Part {
    pub channel: u8,
    engine: AudioEngine,
    lanes: AutomationFrame,
    voices: Vec<Voice>,
    polyphony: usize,
    vibrato: Vibrato,
    /// The effects' settings on the wheel, and where each one is.
    wheel: Vec<(WheelSetting, f32)>,
    /// The gains of the sides, and how far the pan narrows a stereo sound; `None`
    /// at the centre.
    pan: Option<(f32, f32, f32)>,
    pub reverb: f32,
    pub chorus: f32,
    has_effects: bool,
    patch_gain: bool,
    /// The patch has a node of [`ONE_TO_A_KEY`].
    one_to_a_key: bool,
    /// What the patch is to a recording. No takes at all once somebody has had the engine in
    /// hand: from then on it plays live.
    recorded: Patch,
    /// The engine runs: a voice sounds, or the patch's effects ring on.
    awake: bool,
    quiet: u32,
    pub left: [f32; BLOCK],
    pub right: [f32; BLOCK],
}

impl Part {
    /// Builds the engine and runs it a few blocks, so that whatever grows on
    /// first use has grown. Allocates: off the audio thread.
    pub(crate) fn build(build: &PartBuild, pace: &Pace) -> Result<Part, String> {
        let polyphony = build.polyphony.max(1);
        let count = polyphony + SPARE_VOICES;
        let (engine, lanes) = with_deterministic(build.seed, || -> Result<_, String> {
            let mut engine = AudioEngine::new_empty(pace.rate, 1, BLOCK);
            engine.init_with_patch_voices(build.patch, count)?;
            engine.enable_voice_taps();
            let mut lanes = AutomationFrame::with_dimensions(count, MACROS, BLOCK);
            lanes.enable_gain_lanes();
            warm_up(&mut engine, &mut lanes, count);
            Ok((engine, lanes))
        })
        .map_err(|e| format!("patch '{}': {e}", build.name))?;
        let has_effects = !engine.effect_ids().is_empty();
        let doc = PatchDoc::from_json(build.patch).unwrap_or_else(|_| PatchDoc::new(""));
        let mut recorded = Patch::of(build.name, &doc);
        if engine.oversampling() > 1 {
            recorded.takes = 0;
        }
        let pan = (build.pan != 0.0).then(|| {
            let angle = (build.pan + 1.0) * std::f32::consts::FRAC_PI_4;
            let (right, left) = angle.sin_cos();
            let centre = std::f32::consts::SQRT_2;
            (left * centre, right * centre, build.pan.abs())
        });
        Ok(Part {
            channel: build.channel,
            engine,
            lanes,
            voices: vec![Voice::new(); count],
            polyphony,
            vibrato: build.vibrato,
            wheel: build.wheel.iter().map(|w| (*w, f32::NAN)).collect(),
            pan,
            reverb: build.playing.reverb,
            chorus: build.playing.chorus,
            has_effects,
            patch_gain: build.patch_gain,
            one_to_a_key: {
                let one = |node: &NodeInfo| ONE_TO_A_KEY.contains(&node.type_name.as_str());
                doc.nodes().iter().any(one)
            },
            recorded,
            awake: false,
            quiet: 0,
            left: [0.0; BLOCK],
            right: [0.0; BLOCK],
        })
    }

    pub(crate) fn polyphony(&self) -> usize {
        self.polyphony
    }

    /// What its patch is to a recording.
    pub(crate) fn recorded(&self) -> &Patch {
        &self.recorded
    }

    pub(crate) fn is_awake(&self) -> bool {
        self.awake
    }

    /// Whether anything was heard of it in the last block, or a note is on it: not while it only
    /// waits for what its effects may still bring.
    pub(crate) fn is_heard(&self) -> bool {
        self.awake && self.quiet == 0
    }

    /// Notes that sound and are not being faded out, and notes about to: those
    /// that wait for a voice.
    pub(crate) fn sounding(&self) -> usize {
        let notes = |v: &Voice| v.is_sounding() as usize + v.next.is_some() as usize;
        self.voices.iter().map(notes).sum()
    }

    /// Writes one voice up to the frame of an event about it.
    fn write(&mut self, v: usize, frame: usize, strip: &Strip, pace: &Pace) {
        self.voices[v].fill(v, frame, strip, &self.vibrato, pace, &mut self.lanes);
    }

    /// Writes and gives up the voices `which` picks.
    fn fade(
        &mut self,
        frame: usize,
        seconds: f32,
        strip: &Strip,
        pace: &Pace,
        which: impl Fn(&Voice) -> bool,
    ) {
        for v in 0..self.voices.len() {
            if self.voices[v].stage != Stage::Free && which(&self.voices[v]) {
                self.give_up(v, frame, seconds, strip, pace);
            }
        }
    }

    /// Writes a voice and fades it out. One that began at this very frame has
    /// nothing to fade and is free at once.
    fn give_up(&mut self, v: usize, frame: usize, seconds: f32, strip: &Strip, pace: &Pace) {
        if self.voices[v].begins_at(frame) {
            self.voices[v].rest(v, &mut self.lanes);
            return;
        }
        self.write(v, frame, strip, pace);
        self.voices[v].give_up(pace.frames(seconds));
    }

    /// How many notes the key of a note may have sounding, and how long the oldest takes to go for
    /// one more.
    pub(crate) fn strokes(&self, note: &NoteStart) -> (usize, f32) {
        if self.one_to_a_key {
            (1, give_way(note.key))
        } else {
            (note.per_key, RESTRIKE_SECONDS)
        }
    }

    /// Starts a note at `frame`, taking a voice from another if need be. Returns the voice, unless
    /// the note has to wait for one.
    pub(crate) fn start(
        &mut self,
        frame: usize,
        note: NoteStart,
        order: u64,
        strip: &Strip,
        pace: &Pace,
    ) -> Option<usize> {
        let same_key = |v: &Voice| v.is_sounding() && v.start.key == note.key;
        let (most, seconds) = self.strokes(&note);
        if self.voices.iter().filter(|v| same_key(v)).count() >= most {
            let oldest = self.voices.iter().filter(|v| same_key(v)).map(|v| v.order);
            if let Some(oldest) = oldest.min() {
                self.fade(frame, seconds, strip, pace, |v| v.order == oldest);
            }
        }
        if self.sounding() >= self.polyphony {
            self.take_one(frame, strip, pace);
        }
        self.awake = true;
        self.quiet = 0;
        // With no voice free, one that began in this block and is given up already:
        // it has not been played yet. Else a flood of notes would have them all wait.
        let unheard = |v: &Voice| v.is_fading() && v.fresh;
        let free = self.voices.iter().position(|v| v.stage == Stage::Free);
        if let Some(v) = free.or_else(|| self.voices.iter().position(unheard)) {
            self.voices[v].begin(v, frame, note, order, strip, pace, &mut self.lanes);
            return Some(v);
        }
        // It waits for a voice that is fading: one nothing waits for yet, else the
        // one whose note has waited longest, which is then never heard.
        let waiting = |v: &Voice| v.next.map_or(0, |(_, order)| order);
        let next = self
            .voices
            .iter_mut()
            .filter(|v| v.is_fading())
            .min_by_key(|v| waiting(v));
        if let Some(voice) = next {
            voice.next = Some((note, order));
            // Whatever it was fading for, there is a note waiting now.
            voice.give_up(pace.frames(STEAL_SECONDS));
        }
        None
    }

    /// Tells a voice that began in this block where its sound comes from.
    pub(crate) fn cue(&mut self, v: usize, cue: Cue, key: Option<Key>) {
        self.voices[v].source = match (cue, key) {
            (Cue::Keep(take), Some(key)) => Source::Kept(take, key),
            (Cue::Play(head), Some(key)) => Source::Played(head, key),
            _ => Source::Live,
        };
    }

    /// The voice of this part that would be missed least.
    pub(crate) fn least_missed(&self, strip: &Strip, pace: &Pace) -> Option<(usize, Claim)> {
        // The lowest note carries the harmony.
        let lowest = self
            .voices
            .iter()
            .filter(|v| v.is_sounding() && v.is_open() && !v.start.one_shot)
            .map(|v| v.start.key)
            .min();
        let new = pace.frames(NEW_NOTE_SECONDS) as u32;
        let level = if strip.is_audible() {
            strip.level()
        } else {
            0.0
        };
        self.voices
            .iter()
            .enumerate()
            .filter(|(_, v)| v.is_sounding())
            .map(|(i, v)| {
                let kind = if v.start.preview || (v.start.live && v.is_open()) {
                    4
                } else if v.age < new && v.is_open() {
                    3
                } else if !v.is_open() || v.start.one_shot {
                    0
                } else if v.pedalled {
                    1
                } else if Some(v.start.key) == lowest {
                    3
                } else {
                    2
                };
                (i, (kind, v.loud * level))
            })
            .min_by(|(i, a), (j, b)| {
                let by_order = || self.voices[*i].order.cmp(&self.voices[*j].order);
                a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then_with(by_order)
            })
    }

    pub(crate) fn take(&mut self, v: usize, frame: usize, strip: &Strip, pace: &Pace) {
        self.give_up(v, frame, STEAL_SECONDS, strip, pace);
    }

    fn take_one(&mut self, frame: usize, strip: &Strip, pace: &Pace) {
        if let Some((v, _)) = self.least_missed(strip, pace) {
            self.take(v, frame, strip, pace);
        }
    }

    /// Lets go of a key's note.
    pub(crate) fn release(&mut self, key: u8, frame: usize, strip: &Strip, pace: &Pace) {
        for v in 0..self.voices.len() {
            if let Some((next, _)) = &mut self.voices[v].next {
                if next.key == key && !next.one_shot && !next.preview {
                    next.gate = pace.shortest_gate;
                }
            }
            let voice = &self.voices[v];
            let ours = voice.is_open() && voice.start.key == key;
            if ours && !voice.start.one_shot && !voice.start.preview {
                self.write(v, frame, strip, pace);
                self.voices[v].release(pace);
            }
        }
    }

    /// Lets go of the note being previewed.
    pub(crate) fn release_preview(&mut self, frame: usize, strip: &Strip, pace: &Pace) {
        for v in 0..self.voices.len() {
            if let Some((next, _)) = &mut self.voices[v].next {
                if next.preview {
                    next.gate = pace.shortest_gate;
                }
            }
            if self.voices[v].is_open() && self.voices[v].start.preview {
                self.write(v, frame, strip, pace);
                self.voices[v].release(pace);
            }
        }
    }

    // ----- notes by their number ---------------------------------------------
    //
    // A song knows each note it struck by the `order` it was given: two may be on one key,
    // and one may be on another key by the time it ends.

    /// Whether the note is there and nothing has let go of it.
    pub(crate) fn holds(&self, order: u64) -> bool {
        self.voices.iter().any(|v| {
            (v.is_held() && v.is_sounding() && v.order == order)
                || v.next
                    .is_some_and(|(next, o)| o == order && next.gate == HELD)
        })
    }

    /// Lets go of a note. (A drum that plays to its end is left alone.)
    pub(crate) fn release_note(&mut self, order: u64, frame: usize, strip: &Strip, pace: &Pace) {
        for v in 0..self.voices.len() {
            let voice = &mut self.voices[v];
            if let Some((next, o)) = &mut voice.next {
                if *o == order && !next.one_shot {
                    next.gate = pace.shortest_gate;
                }
            }
            if voice.order == order && voice.is_open() && !voice.start.one_shot {
                self.write(v, frame, strip, pace);
                self.voices[v].release(pace);
            }
        }
    }

    /// Carries a note over to another key without a new attack; false if it is not held any
    /// more. `level` keeps the one it has if it is `None`.
    pub(crate) fn slide_note(
        &mut self,
        order: u64,
        to: &NoteStart,
        level: Option<f32>,
        frame: usize,
        strip: &Strip,
        pace: &Pace,
    ) -> bool {
        for v in 0..self.voices.len() {
            if let Some((next, _)) = self.voices[v].next.as_mut().filter(|(_, o)| *o == order) {
                let level = level.unwrap_or(next.level);
                *next = NoteStart {
                    level,
                    velocity: next.velocity,
                    ..*to
                };
                return true;
            }
            if self.voices[v].order == order && self.voices[v].is_held() {
                self.write(v, frame, strip, pace);
                let level = level.unwrap_or(self.voices[v].start.level);
                self.voices[v].slide(&NoteStart { level, ..*to });
                return true;
            }
        }
        false
    }

    /// Gives a note another level, softly.
    pub(crate) fn set_note_level(
        &mut self,
        order: u64,
        level: f32,
        frame: usize,
        strip: &Strip,
        pace: &Pace,
    ) {
        for v in 0..self.voices.len() {
            if let Some((next, _)) = self.voices[v].next.as_mut().filter(|(_, o)| *o == order) {
                next.level = level;
            }
            if self.voices[v].order == order && self.voices[v].is_sounding() {
                self.write(v, frame, strip, pace);
                self.voices[v].set_level(level, frame);
            }
        }
    }

    /// Only a pedal holds this note from now on.
    pub(crate) fn pedal_note(&mut self, order: u64) {
        for voice in &mut self.voices {
            voice.pedalled |= voice.is_open() && voice.order == order;
        }
    }

    /// The engine, for a lane or a hand that moves a parameter. What was recorded of its notes is
    /// not what it plays from now on.
    pub(crate) fn engine(&mut self) -> &mut AudioEngine {
        self.recorded.takes = 0;
        &mut self.engine
    }

    /// The patch's own values of the macros.
    pub(crate) fn macro_values(&self) -> [f32; MACROS] {
        self.engine.macro_values()
    }

    /// Only a pedal holds this key's note from now on.
    pub(crate) fn pedal(&mut self, key: u8) {
        for voice in &mut self.voices {
            voice.pedalled |= voice.is_open() && voice.start.key == key;
        }
    }

    /// Aftertouch of one key.
    pub(crate) fn press(&mut self, key: u8, pressure: u8) {
        for voice in &mut self.voices {
            if voice.is_open() && voice.start.key == key && !voice.start.preview {
                voice.press(pressure);
            }
        }
    }

    /// The held note of a key, if the part has it.
    fn open_note(&self, key: u8) -> Option<usize> {
        let ours =
            |v: &Voice| v.is_held() && v.is_sounding() && v.start.key == key && !v.start.preview;
        self.voices.iter().position(ours)
    }

    /// Carries the note of key `from` over to `to` without a new attack; false if
    /// there is no such note.
    pub(crate) fn slide(
        &mut self,
        from: u8,
        to: &NoteStart,
        frame: usize,
        strip: &Strip,
        pace: &Pace,
    ) -> bool {
        let Some(v) = self.open_note(from) else {
            return false;
        };
        self.write(v, frame, strip, pace);
        self.voices[v].slide(to);
        true
    }

    /// Gives `to` the level of the note of key `from`, which it carries on.
    pub(crate) fn keep_level(&self, from: u8, to: &mut NoteStart) {
        if let Some(v) = self.open_note(from) {
            to.level = self.voices[v].start.level;
        }
    }

    /// Fades out the notes that are held open, for one that takes their place. One
    /// that still waits for a voice would start beside it, so it is dropped.
    pub(crate) fn cut_open(&mut self, frame: usize, strip: &Strip, pace: &Pace) {
        self.drop_waiting();
        self.fade(frame, CHOKE_SECONDS, strip, pace, |v| {
            v.is_open() && !v.start.preview
        });
    }

    /// Cuts the drums of a group, but not those of `key`.
    pub(crate) fn choke(&mut self, group: u8, key: u8, frame: usize, strip: &Strip, pace: &Pace) {
        self.fade(frame, CHOKE_SECONDS, strip, pace, |v| {
            v.start.group == group && v.start.key != key && !v.start.preview
        });
    }

    fn drop_waiting(&mut self) {
        for voice in &mut self.voices {
            if voice.next.is_some_and(|(next, _)| !next.preview) {
                voice.next = None;
            }
        }
    }

    /// Fades out every voice whose note is none of these.
    pub(crate) fn silence_but(
        &mut self,
        kept: impl Fn(u64) -> bool,
        frame: usize,
        strip: &Strip,
        pace: &Pace,
    ) {
        self.fade(frame, STEAL_SECONDS, strip, pace, |v| {
            !v.start.preview && !kept(v.order)
        });
    }

    /// Silences everything, notes that wait for a voice included.
    pub(crate) fn silence(&mut self, frame: usize, strip: &Strip, pace: &Pace) {
        self.drop_waiting();
        self.fade(frame, STEAL_SECONDS, strip, pace, |v| !v.start.preview);
    }

    fn follow_wheel(&mut self, wheel: f32) {
        for (setting, now) in &mut self.wheel {
            let up = if setting.steps {
                (wheel >= 0.5) as u8 as f32
            } else {
                wheel
            };
            let to = setting.rest + (setting.full - setting.rest) * up;
            if to != *now {
                *now = to;
                // (The bank was checked: the patch has it.)
                let edit = ParamEdit::new(setting.node, setting.param, to);
                let _ = self.engine.edit_param(edit);
            }
        }
    }

    /// Whether the note being previewed still sounds, and its recent peak.
    pub(crate) fn preview(&self) -> Option<f32> {
        let ours = |v: &&Voice| v.stage != Stage::Free && v.start.preview;
        self.voices.iter().find(ours).map(|v| v.loud)
    }

    /// Renders the block into `left` and `right`; false if there is nothing in it.
    /// The strip's lanes are written.
    pub(crate) fn render(&mut self, strip: &Strip, pace: &Pace) -> bool {
        self.render_with(strip, pace, None)
    }

    /// The same with the song's recordings, for a part whose notes were [cued](Self::cue).
    pub(crate) fn render_with(
        &mut self,
        strip: &Strip,
        pace: &Pace,
        mut library: Option<&mut Library>,
    ) -> bool {
        if !self.awake {
            return false;
        }
        for v in 0..self.voices.len() {
            if self.voices[v].stage != Stage::Free {
                self.write(v, BLOCK, strip, pace);
                if !self.voices[v].is_played() {
                    self.voices[v].fill_macros(v, strip, &mut self.lanes);
                }
            }
        }
        if let Some(library) = library.as_deref_mut() {
            self.look_at_recordings(library, strip, pace);
        }
        self.follow_wheel(strip.macros[0].at[BLOCK - 1]);
        let (left, right) = (&mut self.left, &mut self.right);
        if let Some(library) = library.as_deref_mut() {
            let played = |v: &Voice| v.stage == Stage::Free || v.is_played();
            let idle = !self.has_effects && self.voices.iter().all(played);
            let mut host = Tape {
                voices: &mut self.voices,
                gains: self.lanes.gain_lanes(),
                ratios: self.lanes.frequencies(),
                library,
                no_end: pace.frames(NO_END_SECONDS),
            };
            if idle {
                // Nothing for the engine to do.
                left.fill(0.0);
                right.fill(0.0);
                host.add(left, right);
                if self.patch_gain && self.engine.instrument_gain() != 1.0 {
                    let gain = self.engine.instrument_gain();
                    for x in left.iter_mut().chain(right) {
                        *x *= gain;
                    }
                }
            } else {
                let gain = self.patch_gain;
                self.engine
                    .process_with_frame_between(&self.lanes, gain, &mut host, left, right);
            }
        } else if self.patch_gain {
            self.engine
                .process_with_frame_instrument(&self.lanes, left, right);
        } else {
            self.engine
                .process_with_frame(&self.lanes, 1.0, left, right);
        }
        let top = peak(&self.left, &self.right);
        // (`peak` is infinite for a block with a NaN in it.)
        if top > LOUDEST {
            // Something in the patch blew up. The block is silent and the next
            // note starts on a voice that was reset. (An effect of the patch's
            // own that holds on to it keeps the part silent.)
            self.left.fill(0.0);
            self.right.fill(0.0);
            for v in 0..self.voices.len() {
                self.free(v);
            }
        }
        self.settle(strip, pace, library);

        if self.voices.iter().any(|v| v.stage != Stage::Free) || top > 1e-5 {
            self.quiet = 0;
        } else {
            self.quiet += 1;
            let tail = if self.has_effects {
                EFFECT_TAIL_SECONDS * pace.rate / BLOCK as f32
            } else {
                0.0
            };
            self.awake = self.quiet as f32 <= tail;
        }
        if let Some((l, r, narrow)) = self.pan {
            for (left, right) in self.left.iter_mut().zip(&mut self.right) {
                let middle = 0.5 * (*left + *right);
                *left = (*left + (middle - *left) * narrow) * l;
                *right = (*right + (middle - *right) * narrow) * r;
            }
        }
        top > 0.0
    }

    fn free(&mut self, v: usize) {
        // (The patch of a note from a recording is at rest already.)
        if !self.voices[v].is_played() {
            self.engine.reset_voice(v);
        }
        self.voices[v].rest(v, &mut self.lanes);
    }

    /// Before a block, its lanes written: ends the recording of a note that is not what it began as, and fades out a
    /// played one whose patch or macros were moved under its key.
    fn look_at_recordings(&mut self, library: &mut Library, strip: &Strip, pace: &Pace) {
        let recorded = self.recorded;
        for voice in &mut self.voices {
            match voice.source {
                Source::Live => {}
                Source::Kept(take, key) => {
                    let still = recorded.takes > 0 && voice.holds_still();
                    if !(still && key.holds(recorded.macros, strip)) {
                        library.kept(take, false);
                        voice.source = Source::Live;
                    }
                }
                Source::Played(_, key) => {
                    let moved = voice.is_open() && !key.holds(recorded.macros, strip);
                    if recorded.takes == 0 || moved {
                        voice.give_up(pace.frames(PATCH_SECONDS));
                    }
                }
            }
        }
    }

    /// What the engine made of a voice in the last block: its peak, and whether it goes on.
    fn sound_of(&self, v: usize) -> (f32, bool) {
        if let Source::Played(head, _) = &self.voices[v].source {
            return (head.peak, !head.is_over());
        }
        let peak = self.engine.voice_peaks().get(v).copied().unwrap_or(0.0);
        (peak, self.engine.voice_active(v))
    }

    /// After a block: frees the voices that are done, and starts the notes that
    /// waited for them.
    fn settle(&mut self, strip: &Strip, pace: &Pace, mut library: Option<&mut Library>) {
        for v in 0..self.voices.len() {
            if self.voices[v].stage == Stage::Free {
                continue;
            }
            let (peak, goes_on) = self.sound_of(v);
            let voice = &mut self.voices[v];
            voice.loud = peak.max(voice.loud * 0.9);
            // (A take is over when it is, whatever its key does.)
            let ended = !goes_on && (!voice.is_open() || voice.is_played());
            if voice.is_spent() || ended {
                if let (Source::Kept(take, _), Some(library)) =
                    (voice.source, library.as_deref_mut())
                {
                    library.kept(take, !voice.is_fading());
                }
                let next = voice.next.take();
                self.free(v);
                if let Some((note, order)) = next {
                    self.voices[v].begin(v, 0, note, order, strip, pace, &mut self.lanes);
                }
                continue;
            }
            if voice.is_played() {
                voice.next_block(pace);
                continue;
            }
            let engine = &self.engine;
            if let Some(frames) =
                ending::unheard(voice, peak, strip, pace, || engine.voice_has_more(v))
            {
                voice.give_up(frames);
            }
            voice.next_block(pace);
        }
    }
}

/// What is between a part's voices and its effects while a song keeps recordings.
struct Tape<'a> {
    voices: &'a mut [Voice],
    gains: &'a [f32],
    ratios: &'a [f32],
    library: &'a mut Library,
    /// How long a note takes to go whose take does not say how it ends.
    no_end: f32,
}

impl Voice {
    /// The frame of this block its note begins at.
    fn first_frame(&self) -> usize {
        if self.fresh {
            BLOCK - (self.age as usize).min(BLOCK)
        } else {
            0
        }
    }
}

impl BetweenVoices for Tape<'_> {
    fn heard(&mut self, voice: usize, left: &[f32], right: &[f32]) {
        let voice = &mut self.voices[voice];
        let Source::Kept(take, _) = voice.source else {
            return;
        };
        let (Ok(left), Ok(right)) = (left.try_into(), right.try_into()) else {
            return;
        };
        let from = voice.first_frame();
        if !(self.library).keep(take, left, right, from, voice.closed_at) {
            voice.source = Source::Live;
        }
    }

    fn add(&mut self, left: &mut [f32], right: &mut [f32]) {
        let (Ok(left), Ok(right)) = (
            <&mut [f32; BLOCK]>::try_from(left),
            <&mut [f32; BLOCK]>::try_from(right),
        ) else {
            return;
        };
        for (v, voice) in self.voices.iter_mut().enumerate() {
            if voice.stage == Stage::Free {
                continue;
            }
            let lanes = TakeLanes {
                from: voice.first_frame(),
                closed: voice.closed_at,
                gain: &self.gains[v * BLOCK..(v + 1) * BLOCK],
                ratio: voice.bent.then(|| &self.ratios[v * BLOCK..(v + 1) * BLOCK]),
            };
            if let Source::Played(head, _) = &mut voice.source {
                if !self.library.play(head, &lanes, left, right) {
                    voice.give_up(self.no_end);
                }
            }
        }
    }
}

/// Opens every voice's gate for one sample at no level, plays a few blocks and
/// puts the voices to rest.
fn warm_up(engine: &mut AudioEngine, lanes: &mut AutomationFrame, voices: usize) {
    let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
    for v in 0..voices {
        for (m, value) in [0.0, 0.5, 0.5, 0.0].into_iter().enumerate() {
            lanes.set_macro_value(v, m, value);
        }
        lanes.set_voice_values(v, 0.0, 440.0, 1.0, 1.0);
        lanes.gain_lane_mut(v).fill(0.0);
        lanes.gates_mut()[v * BLOCK] = 1.0;
    }
    for _ in 0..4 {
        engine.process_with_frame_instrument(lanes, &mut left, &mut right);
        lanes.gates_mut().fill(0.0);
    }
    for v in 0..voices {
        engine.reset_voice(v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi::{Manner, MidiBank, StripValues};
    use crate::songs::{BankSlot, NativeBuild, VoiceBank};
    use cubed_dsp::patch_edit::PatchDoc;
    use cubed_tracker::native::{NativeCommand, NativeCtx, PatchInfo};
    use serde_json::{json, Value};

    fn effects(change: impl Fn(&mut serde_json::Map<String, Value>)) -> usize {
        let mut patch = PatchDoc::new("test").into_value();
        change(patch["synthState"].as_object_mut().unwrap());
        let mut engine = AudioEngine::new_empty(48_000.0, 1, BLOCK);
        engine
            .init_with_patch_voices(&patch.to_string(), 2)
            .unwrap();
        engine.effect_ids().len()
    }

    /// What a bank's patches rely on: the DAW's chain of eight is only for patches
    /// that say nothing.
    #[test]
    fn a_patch_with_an_empty_chain_builds_no_effects() {
        let none = effects(|synth| {
            synth.insert("effectChain".into(), json!([]));
        });
        assert_eq!(none, 0);
        let fixed = effects(|synth| {
            synth.remove("effectChain");
        });
        assert_eq!(fixed, 8);
    }

    fn part(patch: &str, seed: u64, pace: &Pace) -> (Part, Manner) {
        let info = PatchInfo::parse(patch).unwrap();
        let manner = Manner::of_patch(&info, patch);
        let build = PartBuild {
            channel: 0,
            patch,
            name: &info.name,
            playing: manner.playing,
            polyphony: manner.voices(),
            vibrato: manner.vibrato,
            wheel: &manner.wheel,
            pan: 0.0,
            patch_gain: false,
            seed,
        };
        (Part::build(&build, pace).unwrap(), manner)
    }

    /// A strip at rest.
    fn strip() -> Strip {
        let mut strip = Strip::new(48_000.0);
        strip.set(&StripValues::default());
        strip.idle = false;
        strip
    }

    fn note(manner: &Manner, key: u8, velocity: u8, per_key: usize) -> NoteStart {
        NoteStart {
            key,
            note: key as f32 + manner.transpose,
            velocity: velocity as f32 / 127.0,
            level: manner.playing.level(velocity),
            glide: 0.0,
            glide_frames: 1.0,
            one_shot: manner.playing.one_shot,
            group: 0,
            per_key,
            gate: HELD,
            preview: false,
            live: false,
        }
    }

    /// The power of the next blocks.
    fn run(part: &mut Part, strip: &mut Strip, pace: &Pace, blocks: usize) -> f32 {
        let mut sum = 0.0;
        for _ in 0..blocks {
            strip.fill(BLOCK);
            part.render(strip, pace);
            strip.place(&mut part.left, &mut part.right);
            sum += power(&part.left, &part.right);
            strip.next_block(false);
        }
        sum
    }

    /// A note of a patch as a key or a clip plays it.
    fn key(patch: &str, key: u8, velocity: u8, blocks: usize, seed: u64) -> f32 {
        let (pace, mut strip) = (Pace::new(48_000.0), strip());
        let (mut part, manner) = part(patch, seed, &pace);
        part.start(0, note(&manner, key, velocity, 1), 1, &strip, &pace);
        run(&mut part, &mut strip, &pace, blocks)
    }

    /// The same note from a cell of a song.
    fn cell(patch: &str, key: u8, velocity: u8, blocks: usize) -> f32 {
        let slot = BankSlot {
            slot: 1,
            patch: patch.into(),
            volume: 1.0,
        };
        let mut bank = VoiceBank::build(&[slot], 48_000.0, &NativeBuild::default()).unwrap();
        let ctx = NativeCtx {
            time: 0.0,
            order: 0,
            pattern: 0,
            row: 0,
            track: 0,
            instrument: 1,
            tick_seconds: 0.02,
        };
        let note = NativeCommand::NoteOn {
            midi: key as f64,
            velocity,
            frequency: 440.0 * ((key as f64 - 69.0) / 12.0).exp2(),
            pan: None,
            offset: None,
        };
        bank.command(0, &ctx, &note);
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        (0..blocks)
            .map(|block| {
                bank.render_block((block * BLOCK) as u64, &mut left, &mut right);
                power(&left, &right)
            })
            .sum()
    }

    fn power(left: &[f32; BLOCK], right: &[f32; BLOCK]) -> f32 {
        left.iter().chain(right).map(|x| x * x).sum()
    }

    /// Under the pedal most sounds may ring twice on a key. A string or a tine is one: equal
    /// strokes on it stay equally loud, however fast.
    #[test]
    fn a_string_struck_again_does_not_ring_beside_itself() {
        let bank = MidiBank::general_midi();
        let pace = Pace::new(48_000.0);
        let mut heard = Vec::new();
        for (program, most) in [(0, 1), (4, 1), (11, 2)] {
            let program = bank.programs().iter().find(|p| p.program == program);
            let patch = bank.song_patch(program.unwrap());
            for key in [40, 76] {
                let mut strip = strip();
                let (mut part, manner) = part(&patch, 1, &pace);
                let mut levels = Vec::new();
                for order in 1..=16 {
                    part.start(0, note(&manner, key, 90, 2), order, &strip, &pace);
                    assert_eq!(part.sounding(), most.min(order as usize), "{key}");
                    // 0.11 s.
                    levels.push(10.0 * run(&mut part, &mut strip, &pace, 41).log10());
                }
                let (low, high) = (levels[4..].iter())
                    .fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
                heard.push((most, key, high - low));
            }
        }
        for (most, key, apart) in heard {
            assert!(most == 2 || apart < 3.0, "{key}: {apart:.1} dB apart");
        }
        // A short string is stopped at once, a long one hardly.
        assert!(give_way(108) >= 0.01 && give_way(76) < 0.02 && give_way(28) > 0.15);
        assert!(give_way(0) <= 0.25 && give_way(255) >= 0.01);
    }

    /// One reader of `playing` and one law of levels: the loudest programs of the bank are
    /// three times full scale, and a cell gives them that as a key does.
    #[test]
    fn a_key_and_a_cell_are_equally_loud() {
        let bank = MidiBank::general_midi();
        let mut programs: Vec<_> = bank.programs().iter().collect();
        programs.sort_by(|a, b| b.playing.gain.total_cmp(&a.playing.gain));
        assert!(programs[0].playing.gain > 3.0);
        let mut compared = 0;
        // The loudest, and every third of the bank in its own order: which ones that are does
        // not change with their levels.
        let loudest = programs.iter().copied().take(6);
        for program in loudest.chain(bank.programs().iter().step_by(3)) {
            let patch = bank.song_patch(program);
            for velocity in [127, 90, 40] {
                let db = |a: f32, b: f32| 10.0 * (a / b).log10();
                let [level, second, third] = [1, 2, 3].map(|s| key(&patch, 60, velocity, 190, s));
                // (Not a noise, which is another each time.)
                if db(level, second).abs() > 0.1 || db(level, third).abs() > 0.1 {
                    continue;
                }
                let apart = db(cell(&patch, 60, velocity, 190), level);
                compared += 1;
                // (The click of a flute's key is so short that it is 0.64 dB.)
                assert!(
                    apart.abs() < 0.7,
                    "{} at {velocity}: a cell is {apart:.2} dB louder",
                    program.name
                );
            }
        }
        assert!(compared > 40, "{compared}");
    }
}
