//! [`MidiSynth`]: sixteen channels of synth engines, played by MIDI messages.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use cubed_dsp::{Beat, BeatClock, Touch};
use cubed_midi::sequence::PatchUse;
use cubed_midi::{Channels, Event, KeyEvent, Message, Receiver, CHANNELS};
use cubed_tracker::native::Glides;

use super::bank::{Drum, Kit, MidiBank, Playing, Program, Sound, Vibrato, WheelSetting};
use super::ending::Mix;
use super::master::Master;
use super::part::{Claim, Part, PartBuild, CHOKE_SECONDS, STEAL_SECONDS};
use super::recordings::{Library, PartSound, Recordings, Rehearsal};
use super::sends::{peak, Send};
use super::strip::Strip;
use super::voice::{NoteStart, Pace, HELD};
use super::BLOCK;

mod lines;
mod recorded;

use lines::Players;

/// Notes one melodic key may have sounding: the one struck and the one before.
const PER_KEY: usize = 2;
/// The most voices one drum engine is built with, however many keys share it.
const DRUM_VOICES: usize = 16;
/// The most engines a synth is built with, and how many of them each channel is
/// sure of. An engine is a few megabytes and milliseconds, and a small file can ask
/// for every program on every channel; no song needs as many as this.
const MOST_ENGINES: usize = 192;
const CHANNEL_ENGINES: usize = 8;
/// What the soft pedal leaves of a note's velocity.
const SOFT_PEDAL: f32 = 0.67;
/// The longest glide the portamento time controller gives.
const LONGEST_GLIDE_SECONDS: f32 = 2.0;
/// Events of keys one message can make: every key of every channel let go.
const MOST_KEY_EVENTS: usize = CHANNELS * 128 + CHANNELS;
/// How fast the channel levels fall: 24 dB a second.
const METER_FALL_DB: f32 = 24.0;

/// How a [`MidiSynth`] is built.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SynthOptions {
    /// Notes that may sound at once over all channels; past that the least missed
    /// voice makes room. What bounds the cost of a song: 64 unless told
    /// otherwise, and 48 in a browser, where a voice costs half as much again.
    pub max_voices: usize,
    /// A note that was let go is given up once it has died away to this many dB under the mix.
    /// `None` lets every voice ring to its end. For a computer that is too slow otherwise: at 72,
    /// where by a model of masking nobody hears it, it saves 2 % of what a song costs, at 66 3 %,
    /// and at 54, where quiet moments lose their tails, 6 to 9 %.
    pub unheard_db: Option<f32>,
    /// Two synths built from the same bank, sounds and seed play the same
    /// samples.
    pub seed: u64,
    /// Whether a song's notes that come again are played from memory: for a song that
    /// goes round. Off unless told otherwise. (A synth that is played live has nothing
    /// to look ahead at, and makes every note.)
    pub recordings: Recordings,
}

impl Default for SynthOptions {
    fn default() -> SynthOptions {
        SynthOptions {
            max_voices: if cfg!(target_arch = "wasm32") { 48 } else { 64 },
            unheard_db: None,
            seed: 0x006D_6964_6900,
            recordings: Recordings::Off,
        }
    }
}

/// A sound a synth was built with: a program or a drum kit on a channel.
#[derive(Clone, Debug, PartialEq)]
pub struct Instrument {
    /// The name of what plays, which is another program's where the bank does
    /// not have the one asked for.
    pub name: String,
    pub channel: u8,
    pub drums: bool,
    pub program: u8,
}

/// The program a channel is set to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Selection {
    drums: bool,
    bank: (u8, u8),
    program: u8,
}

/// A built instrument: how notes reach its parts.
struct Built {
    info: Instrument,
    /// What a channel is set to when it plays this. Two banks can lead to one
    /// sound.
    answers: Vec<Selection>,
    sound: BuiltSound,
}

enum BuiltSound {
    Melodic(Melodic),
    /// By key.
    Drums(Vec<Option<Hit>>),
}

#[derive(Clone, Copy)]
struct Melodic {
    part: usize,
    playing: Playing,
    transpose: f32,
    mono: bool,
    legato: bool,
    glide: f32,
    glides: Glides,
    bend: Option<f32>,
    /// How far the breath gives way between two notes of a line, in dB; 0 for an instrument that
    /// has a voice for every note.
    line: f32,
}

#[derive(Clone, Copy)]
struct Hit {
    part: usize,
    playing: Playing,
    note: f32,
    group: u8,
}

/// The keys that are down on a channel whose program plays one note at a time,
/// the latest last. (The channel's own mono mode is the receiver's business.)
#[derive(Clone, Copy, Default)]
struct KeysDown {
    keys: [u8; 16],
    count: usize,
}

impl KeysDown {
    fn remove(&mut self, key: u8) {
        let mut kept = 0;
        for i in 0..self.count {
            if self.keys[i] != key {
                self.keys[kept] = self.keys[i];
                kept += 1;
            }
        }
        self.count = kept;
    }

    fn add(&mut self, key: u8) {
        self.remove(key);
        if self.count == self.keys.len() {
            self.keys.copy_within(1.., 0);
            self.count -= 1;
        }
        self.keys[self.count] = key;
        self.count += 1;
    }

    fn last(&self) -> Option<u8> {
        self.keys[..self.count].last().copied()
    }
}

/// Which instrument a channel plays.
#[derive(Clone, Copy)]
struct Route {
    selection: Selection,
    built: Option<usize>,
    /// The instrument is the one selected, not a stand-in.
    exact: bool,
    down: KeysDown,
    /// The key struck last, where a program's own glide starts.
    last_key: Option<u8>,
}

impl Route {
    const NONE: Route = Route {
        // No channel can be set to this, so the first look finds a change.
        selection: Selection {
            drums: false,
            bank: (255, 255),
            program: 255,
        },
        built: None,
        exact: false,
        down: KeysDown {
            keys: [0; 16],
            count: 0,
        },
        last_key: None,
    };
}

/// The sounds that were asked for and not built, for a host to read from any
/// thread. It has one place per channel: the latest is there.
#[derive(Debug, Default)]
pub struct MissingSounds {
    /// Bit 31 set, then the selection.
    selected: [AtomicU32; CHANNELS],
    keys: [[AtomicU32; 4]; CHANNELS],
}

impl MissingSounds {
    fn add(&self, channel: usize, selection: Selection, key: u8) {
        let word = 1 << 31
            | (selection.drums as u32) << 21
            | (selection.bank.0 as u32) << 14
            | (selection.bank.1 as u32) << 7
            | selection.program as u32;
        if self.selected[channel].swap(word, Ordering::Relaxed) != word {
            for part in &self.keys[channel] {
                part.store(0, Ordering::Relaxed);
            }
        }
        self.keys[channel][(key / 32) as usize & 3].fetch_or(1 << (key % 32), Ordering::Release);
    }

    /// What is missing, in the form [`MidiSynth::new`] takes: build a synth with
    /// these as well and nothing is.
    pub fn list(&self) -> Vec<PatchUse> {
        (0..CHANNELS)
            .filter_map(|c| {
                let keys = (0..4).fold(0u128, |keys, i| {
                    keys | (self.keys[c][i].load(Ordering::Acquire) as u128) << (32 * i)
                });
                let word = self.selected[c].load(Ordering::Relaxed);
                (word >> 31 == 1).then_some(PatchUse {
                    drums: word >> 21 & 1 == 1,
                    bank_msb: (word >> 14 & 0x7F) as u8,
                    bank_lsb: (word >> 7 & 0x7F) as u8,
                    program: (word & 0x7F) as u8,
                    channels: 1 << c,
                    keys,
                })
            })
            .collect()
    }
}

/// A sixteen-channel synth that takes MIDI messages and renders stereo. See the
/// [module docs](super).
///
/// Building one is for any thread but the audio thread. After that nothing here
/// allocates, locks or panics, whatever the messages hold.
pub struct MidiSynth {
    rate: f32,
    pace: Pace,
    clock: BeatClock,
    receiver: Receiver,
    strips: Vec<Strip>,
    routes: [Route; CHANNELS],
    built: Vec<Built>,
    parts: Vec<Part>,
    /// Where each channel's parts are.
    channel_parts: [(usize, usize); CHANNELS],
    max_voices: usize,
    notes_started: u64,
    /// What a message did to the keys, until it is dealt with.
    key_events: Vec<KeyEvent>,
    reverb: Send,
    chorus: Send,
    mix: Mix,
    master: Master,
    levels: [f32; CHANNELS],
    meter_keep: f32,
    /// The channels' sound, in mono, while somebody looks at it.
    scopes: Vec<[f32; BLOCK]>,
    scopes_on: bool,
    missing: Arc<MissingSounds>,
    /// What the parts are to a recording.
    sounds: Vec<PartSound>,
    library: Option<Box<Library>>,
    /// The song's event that is being dealt with, by its number.
    event: Option<u32>,
    /// The song is gone through without a sound.
    rehearsal: Option<Box<Rehearsal>>,
    players: Players,
}

impl MidiSynth {
    /// Builds the engines for `sounds`: a song's
    /// [`Sequence::patches`](cubed_midi::Sequence::patches), or a list made by
    /// hand. A program or drum the bank has nothing for is left out, and so are
    /// those past the 192nd engine. Allocates and takes its time (a few
    /// milliseconds a sound): off the audio thread.
    pub fn new(
        bank: &MidiBank,
        sounds: &[PatchUse],
        rate: f32,
        options: &SynthOptions,
    ) -> Result<MidiSynth, String> {
        if !(rate.is_finite() && rate >= 1000.0) {
            return Err(format!("a synth cannot run at a sample rate of {rate}"));
        }
        let pace = Pace::new(rate);
        let mut plan = Plan {
            bank,
            built: Vec::new(),
            parts: Vec::new(),
            room: 0,
        };
        let mut channel_parts = [(0, 0); CHANNELS];
        for channel in 0..CHANNELS as u8 {
            let from = plan.parts.len();
            plan.room = MOST_ENGINES - CHANNEL_ENGINES * (CHANNELS - 1 - channel as usize);
            for sound in sounds.iter().filter(|s| s.channels >> channel & 1 == 1) {
                plan.add(channel, sound);
            }
            channel_parts[channel as usize] = (from, plan.parts.len());
        }
        let mut parts = Vec::with_capacity(plan.parts.len());
        let mut sounds: Vec<PartSound> = Vec::with_capacity(plan.parts.len());
        for (i, planned) in plan.parts.iter().enumerate() {
            let part = Part::build(
                &PartBuild {
                    channel: planned.channel,
                    patch: &bank.patch_json(planned.sound),
                    name: bank.patch_name(planned.sound),
                    playing: planned.playing,
                    polyphony: planned.polyphony,
                    strings: 0,
                    vibrato: planned.vibrato,
                    wheel: planned.wheel,
                    pan: planned.pan,
                    patch_gain: true,
                    seed: options.seed.wrapping_add(i as u64),
                },
                &pace,
            )?;
            let same = |p: &PlannedPart| p.sound == planned.sound && p.vibrato == planned.vibrato;
            let first = plan.parts[..i].iter().position(same);
            let mut patch = *part.recorded();
            if planned.mono || planned.line {
                patch.takes = 0;
            }
            sounds.push(PartSound {
                sound: first.map_or(i as u16, |first| sounds[first].sound),
                patch,
            });
            parts.push(part);
        }
        let settings = bank.settings();
        let receiver = Receiver::new();
        let mut synth = MidiSynth {
            rate,
            pace,
            clock: BeatClock::new(rate),
            receiver,
            strips: vec![Strip::new(rate); CHANNELS],
            routes: [Route::NONE; CHANNELS],
            built: plan.built,
            parts,
            channel_parts,
            max_voices: options.max_voices.max(1),
            notes_started: 0,
            key_events: Vec::with_capacity(MOST_KEY_EVENTS),
            reverb: Send::new(&settings.reverb, rate)?,
            chorus: Send::new(&settings.chorus, rate)?,
            mix: Mix::new(options.unheard_db),
            master: Master::new(settings.level, rate),
            levels: [0.0; CHANNELS],
            meter_keep: 10f32.powf(-METER_FALL_DB / 20.0 * BLOCK as f32 / rate),
            scopes: vec![[0.0; BLOCK]; CHANNELS],
            scopes_on: false,
            missing: Arc::default(),
            sounds,
            library: None,
            event: None,
            rehearsal: None,
            players: Players::default(),
        };
        for channel in 0..CHANNELS {
            synth.follow(channel);
        }
        Ok(synth)
    }

    pub fn sample_rate(&self) -> f32 {
        self.rate
    }

    /// What the synth was built with: every program and kit of every channel.
    pub fn instruments(&self) -> impl ExactSizeIterator<Item = &Instrument> {
        self.built.iter().map(|b| &b.info)
    }

    /// The instrument a channel plays now: an index into
    /// [`instruments`](Self::instruments).
    pub fn instrument_of(&self, channel: u8) -> Option<usize> {
        self.routes.get(channel as usize)?.built
    }

    /// The engines, one for each program of a channel and each drum.
    pub fn engines(&self) -> usize {
        self.parts.len()
    }

    /// The state of the channels.
    pub fn channels(&self) -> &Channels {
        &self.receiver.channels
    }

    /// What was played and is not built. Keep it to look at while the synth
    /// plays.
    pub fn missing(&self) -> &Arc<MissingSounds> {
        &self.missing
    }

    /// Notes sounding now, those dying away included.
    pub fn voices(&self) -> usize {
        self.parts.iter().map(Part::sounding).sum()
    }

    /// Whether nothing sounds and no effect rings: the next block is zeros.
    pub fn is_silent(&self) -> bool {
        self.parts.iter().all(|p| !p.is_awake())
            && self.reverb.is_silent()
            && self.chorus.is_silent()
    }

    /// Each channel's recent peak, after its volume and pan and before the
    /// output stage.
    pub fn levels(&self) -> &[f32; CHANNELS] {
        &self.levels
    }

    pub fn set_scopes(&mut self, on: bool) {
        self.scopes_on = on;
        for scope in &mut self.scopes {
            scope.fill(0.0);
        }
    }

    /// The last block of a channel, `(left + right) / 2` where
    /// [`levels`](Self::levels) reads it; zeros while the scopes are off.
    pub fn scope(&self, channel: u8) -> &[f32; BLOCK] {
        &self.scopes[(channel & 0x0F) as usize]
    }

    /// The channels that are heard, a bit each. The others go on playing
    /// underneath, so a channel comes back in the middle of its notes.
    pub fn set_audible(&mut self, channels: u16) {
        for (c, strip) in self.strips.iter_mut().enumerate() {
            strip.set_audible(channels >> c & 1 == 1);
        }
    }

    // ----- what comes in -----------------------------------------------------

    /// Takes a message at `frame` of the block that is rendered next. The frames
    /// of the messages of a block count up; one that goes back counts as the one
    /// before it.
    pub fn message(&mut self, frame: usize, message: Message) {
        let message = message.plain();
        match message.channel() {
            Some(channel) => {
                let channel = (channel & 0x0F) as usize;
                self.write(channel, frame);
                self.receive(|receiver, sink| receiver.message(message, sink));
                self.follow(channel);
                if let Message::PolyPressure { key, pressure, .. } = message {
                    if let Some(rehearsal) = &mut self.rehearsal {
                        rehearsal.press(channel, key & 0x7F);
                    }
                    for part in self.parts_of(channel) {
                        self.parts[part].press(key & 0x7F, pressure & 0x7F);
                    }
                }
            }
            None => {
                self.write_all(frame);
                self.receive(|receiver, sink| receiver.message(message, sink));
                self.follow_all();
            }
        }
        self.play_keys();
    }

    /// Takes a system exclusive, without its `F0` and `F7`.
    pub fn sysex(&mut self, frame: usize, data: &[u8]) {
        self.event(frame, Event::SysEx(data));
    }

    /// Takes what a [`Sequencer`](cubed_midi::Sequencer) hands out.
    pub fn event(&mut self, frame: usize, event: Event<'_>) {
        if let Event::Message(message) = event {
            return self.message(frame, message);
        }
        self.write_all(frame);
        self.receive(|receiver, sink| receiver.event(event, sink));
        self.follow_all();
        self.play_keys();
    }

    /// Fades out every note at once, in two milliseconds. Notes that are held go
    /// on being held for the pedals and the keys. The reverb rings on.
    pub fn silence(&mut self) {
        for channel in 0..CHANNELS {
            self.silence_channel(channel);
        }
    }

    /// Plays a note of an instrument, by its index in
    /// [`instruments`](Self::instruments), whatever is muted; one before it is
    /// cut. `velocity` is 0 to 1. After `duration` frames it lets go; 0 holds it.
    pub fn preview_on(&mut self, instrument: usize, note: u8, velocity: f32, duration: u32) {
        self.preview_off();
        let Some(built) = self.built.get(instrument) else {
            return;
        };
        let channel = built.info.channel as usize;
        let velocity = (velocity.clamp(0.0, 1.0) * 127.0).round().max(1.0) as u8;
        let start = match &built.sound {
            BuiltSound::Melodic(m) => Some((m.part, m.note(note & 0x7F, velocity))),
            BuiltSound::Drums(hits) => {
                hits[(note & 0x7F) as usize].map(|h| (h.part, h.note(note & 0x7F, velocity)))
            }
        };
        if let Some((part, start)) = start {
            let start = NoteStart {
                preview: true,
                gate: if duration == 0 { HELD } else { duration },
                ..start
            };
            self.write(channel, 0);
            self.start(part, start);
        }
    }

    pub fn preview_off(&mut self) {
        for part in &mut self.parts {
            let strip = &self.strips[part.channel as usize];
            part.release_preview(strip.filled, strip, &self.pace);
        }
    }

    /// The beat of the block that was rendered last.
    pub fn beat(&self) -> Beat {
        self.pace.beat
    }

    /// The recent peak of the note being previewed, while it sounds.
    pub fn preview(&self) -> Option<f32> {
        self.parts.iter().filter(|p| p.is_awake()).find_map(|part| {
            let loud = part.preview()?;
            Some(loud * self.strips[part.channel as usize].level())
        })
    }

    // ----- what goes out -----------------------------------------------------

    /// Renders the next block over `left` and `right`.
    pub fn render(&mut self, left: &mut [f32; BLOCK], right: &mut [f32; BLOCK]) {
        self.render_on(None, left, right);
    }

    /// The same with the song's beat over the block, for the patches that follow it. Without a
    /// word of it (`None`) it goes on from where it was, at the tempo it had.
    pub fn render_on(
        &mut self,
        beat: Option<Beat>,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
    ) {
        self.pace.beat = self.clock.tell(beat, BLOCK);
        left.fill(0.0);
        right.fill(0.0);
        for channel in 0..CHANNELS {
            self.render_channel(channel, left, right);
        }
        self.reverb.beat(&self.pace.beat);
        self.chorus.beat(&self.pace.beat);
        self.reverb.run(left, right);
        self.chorus.run(left, right);
        if self.mix.hides_voices() {
            let lost_under = self.mix.lost_under(peak(left, right));
            for strip in &mut self.strips {
                strip.lost_under = lost_under;
            }
        }
        self.master.run(left, right);
        self.breathe_out();
        if let Some(library) = &mut self.library {
            library.next_block();
        }
    }

    fn render_channel(
        &mut self,
        channel: usize,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
    ) {
        let strip = &mut self.strips[channel];
        let level = &mut self.levels[channel];
        *level *= self.meter_keep;
        if *level < 1e-3 {
            *level = 0.0;
        }
        let (from, to) = self.channel_parts[channel];
        let parts = &mut self.parts[from..to];
        if parts.iter().all(|p| !p.is_awake()) {
            strip.next_block(true);
            if self.scopes_on {
                self.scopes[channel].fill(0.0);
            }
            return;
        }

        strip.fill(BLOCK);
        let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        for part in parts.iter_mut() {
            if !part.render_with(strip, &self.pace, self.library.as_deref_mut()) {
                continue;
            }
            strip.place(&mut part.left, &mut part.right);
            for i in 0..BLOCK {
                l[i] += part.left[i];
                r[i] += part.right[i];
            }
            for (send, lane, scale) in [
                (&mut self.reverb, &strip.reverb, part.reverb),
                (&mut self.chorus, &strip.chorus, part.chorus),
            ] {
                if scale == 0.0 || (lane.is_flat(0, BLOCK) && lane.at[0] == 0.0) {
                    continue;
                }
                for i in 0..BLOCK {
                    let amount = lane.at[i] * scale;
                    send.left[i] += part.left[i] * amount;
                    send.right[i] += part.right[i] * amount;
                }
            }
        }
        for i in 0..BLOCK {
            left[i] += l[i];
            right[i] += r[i];
        }
        *level = level.max(peak(&l, &r));
        if self.scopes_on {
            for (i, x) in self.scopes[channel].iter_mut().enumerate() {
                *x = 0.5 * (l[i] + r[i]);
            }
        }
        strip.next_block(parts.iter().all(|p| !p.is_awake()));
    }

    // ----- inside ------------------------------------------------------------

    fn parts_of(&self, channel: usize) -> std::ops::Range<usize> {
        let (from, to) = self.channel_parts[channel];
        from..to
    }

    /// Writes a channel's lanes up to the frame of an event about it.
    fn write(&mut self, channel: usize, frame: usize) {
        self.strips[channel].fill(frame.min(BLOCK - 1));
    }

    fn write_all(&mut self, frame: usize) {
        for channel in 0..CHANNELS {
            self.write(channel, frame);
        }
    }

    /// Hands something to the receiver and keeps the key events it makes.
    fn receive(&mut self, take: impl FnOnce(&mut Receiver, &mut dyn FnMut(KeyEvent))) {
        let events = &mut self.key_events;
        take(&mut self.receiver, &mut |event| {
            if events.len() < events.capacity() {
                events.push(event);
            }
        });
    }

    fn follow_all(&mut self) {
        for channel in 0..CHANNELS {
            self.follow(channel);
        }
    }

    /// Takes over a channel's state after a message.
    fn follow(&mut self, channel: usize) {
        let c = &self.receiver.channels[channel as u8];
        let selection = Selection {
            drums: c.drums,
            bank: (c.bank_msb, c.bank_lsb),
            program: c.program,
        };
        if self.routes[channel].selection != selection {
            self.select(channel, selection);
        }
        let bend = match self.routes[channel].built.map(|b| &self.built[b].sound) {
            Some(BuiltSound::Melodic(sound)) => sound.bend,
            _ => None,
        };
        self.strips[channel].follow(&self.receiver.channels, channel, bend);
        if let Some(rehearsal) = &mut self.rehearsal {
            rehearsal.changed(channel, &self.strips[channel]);
        }
    }

    /// Finds what plays a program. One that was not built is played by the
    /// nearest thing the channel has: another bank's version of it, one of its
    /// family, what the channel played before, anything. A drum channel without
    /// its kit takes another kit, and never a melodic sound or the other way
    /// round.
    fn select(&mut self, channel: usize, selection: Selection) {
        let before = self.routes[channel].built;
        let mut best: Option<(u8, usize)> = None;
        for (i, built) in self.built.iter().enumerate() {
            if built.info.channel as usize != channel || built.info.drums != selection.drums {
                continue;
            }
            let program = |f: &dyn Fn(u8) -> bool| built.answers.iter().any(|a| f(a.program));
            let distance = if built.answers.contains(&selection) {
                0
            } else if program(&|p| p == selection.program) {
                1
            } else if program(&|p| p / 8 == selection.program / 8) {
                2
            } else if before == Some(i) {
                3
            } else {
                4
            };
            if best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, i));
            }
        }
        let route = &mut self.routes[channel];
        route.selection = selection;
        route.built = best.map(|(_, i)| i);
        route.exact = best.is_some_and(|(distance, _)| distance == 0);
        route.down = KeysDown::default();
        self.stop_line(channel);
    }

    /// Deals with what the last message did to the keys.
    fn play_keys(&mut self) {
        let mut events = std::mem::take(&mut self.key_events);
        // Of keys that come up together none is left to go back to: a mono note
        // must not slide to one of them as it ends.
        for event in &events {
            if let KeyEvent::Off { channel, key, .. } | KeyEvent::Held { channel, key } = *event {
                let down = &mut self.routes[channel as usize].down;
                if down.last() != Some(key) {
                    down.remove(key);
                }
            }
        }
        for event in &events {
            match *event {
                KeyEvent::On {
                    channel,
                    key,
                    velocity,
                    glide_from,
                } => self.note_on(channel as usize, key, velocity, glide_from),
                KeyEvent::Off { channel, key, .. } => self.note_off(channel as usize, key),
                KeyEvent::Held { channel, key } => self.note_held(channel as usize, key),
                KeyEvent::Slide {
                    channel,
                    from,
                    to,
                    velocity,
                    glide,
                } => self.note_slide(channel as usize, from, to, velocity, glide),
                // The kit knows its groups, and they are cut as a drum is struck. But
                // no end will come for a key the receiver cut, so a held drum that is
                // in no group of the kit ends here.
                KeyEvent::Cut { channel, key } => self.note_off(channel as usize, key),
                KeyEvent::Silence { channel } => self.silence_channel(channel as usize),
            }
        }
        events.clear();
        self.key_events = events;
    }

    fn note_on(&mut self, channel: usize, key: u8, velocity: u8, glide_from: Option<u8>) {
        let route = &mut self.routes[channel];
        if !route.exact {
            self.missing.add(channel, route.selection, key);
        }
        let Some(built) = route.built else {
            return;
        };
        match &self.built[built].sound {
            BuiltSound::Melodic(sound) => {
                let sound = *sound;
                let last = route.last_key.replace(key);
                let held = route.down.last().filter(|_| sound.mono);
                if sound.mono {
                    route.down.add(key);
                }
                let velocity = self.softened(channel, velocity);
                let mut start = sound.note(key, velocity);
                let own_glide = sound.glide > 0.0 && sound.glides.now(sound.mono, held.is_some());
                if let Some(from) = glide_from.or(last.filter(|_| own_glide)) {
                    self.glide(channel, &sound, from, &mut start);
                }
                if let Some(held) = held {
                    if sound.legato && self.slide(sound.part, held, &start) {
                        return;
                    }
                }
                if sound.mono {
                    self.cut_open(sound.part);
                }
                if sound.line > 0.0 && !sound.mono {
                    return self.blow(channel, &sound, start);
                }
                self.start(sound.part, start);
            }
            BuiltSound::Drums(hits) => {
                let Some(hit) = hits[(key & 0x7F) as usize] else {
                    if route.exact {
                        self.missing.add(channel, route.selection, key);
                    }
                    return;
                };
                if let Some(rehearsal) = self.rehearsal.as_mut().filter(|_| hit.group != 0) {
                    rehearsal.choke(channel, hit.group, key, CHOKE_SECONDS);
                } else if hit.group != 0 {
                    for part in self.parts_of(channel) {
                        let strip = &self.strips[channel];
                        self.parts[part].choke(hit.group, key, strip.filled, strip, &self.pace);
                    }
                }
                self.start(hit.part, hit.note(key, velocity));
            }
        }
    }

    fn note_off(&mut self, channel: usize, key: u8) {
        if self.go_back(channel, key) || self.breathe_on(channel, key) {
            return;
        }
        if let Some(rehearsal) = &mut self.rehearsal {
            return rehearsal.release(channel, key, self.pace.shortest_gate);
        }
        // The note may be of a program the channel has left.
        for part in self.parts_of(channel) {
            let strip = &self.strips[channel];
            self.parts[part].release(key, strip.filled, strip, &self.pace);
        }
    }

    fn note_held(&mut self, channel: usize, key: u8) {
        if self.go_back(channel, key) {
            return;
        }
        for part in self.parts_of(channel) {
            self.parts[part].pedal(key);
        }
    }

    /// A key came up on a program that plays one note at a time: the note goes
    /// back to the key that is still down, if there is one.
    fn go_back(&mut self, channel: usize, key: u8) -> bool {
        let route = &mut self.routes[channel];
        let was_last = route.down.last() == Some(key);
        route.down.remove(key);
        let (true, Some(back), Some(built)) = (was_last, route.down.last(), route.built) else {
            return false;
        };
        let BuiltSound::Melodic(sound) = self.built[built].sound else {
            return false;
        };
        route.last_key = Some(back);
        let mut to = sound.note(back, 1);
        if sound.glide > 0.0 || self.receiver.channels[channel as u8].portamento {
            self.glide(channel, &sound, key, &mut to);
        }
        // The level stays that of the note it is.
        self.parts[sound.part].keep_level(key, &mut to);
        self.slide(sound.part, key, &to)
    }

    /// The receiver carries a note over to another key: the channel is in mono
    /// mode, or portamento control tied two notes.
    fn note_slide(&mut self, channel: usize, from: u8, to: u8, velocity: u8, glide: bool) {
        let route = &mut self.routes[channel];
        let Some(built) = route.built else {
            return;
        };
        let BuiltSound::Melodic(sound) = self.built[built].sound else {
            return;
        };
        route.last_key = Some(to);
        if sound.mono {
            route.down.remove(from);
            route.down.add(to);
        }
        let mut start = sound.note(to, self.softened(channel, velocity));
        if glide || (sound.mono && sound.glide > 0.0) {
            self.glide(channel, &sound, from, &mut start);
        }
        if sound.line > 0.0 && !sound.mono && self.blow_on(channel, &sound, from, &start) {
            return;
        }
        if sound.legato && self.slide(sound.part, from, &start) {
            return;
        }
        if let Some(rehearsal) = &mut self.rehearsal {
            rehearsal.release(channel, from, self.pace.shortest_gate);
        }
        // Without legato, or when the note was taken away meanwhile.
        for part in self.parts_of(channel) {
            let strip = &self.strips[channel];
            self.parts[part].release(from, strip.filled, strip, &self.pace);
        }
        self.start(sound.part, start);
    }

    fn silence_channel(&mut self, channel: usize) {
        self.routes[channel].down = KeysDown::default();
        self.stop_line(channel);
        if let Some(rehearsal) = &mut self.rehearsal {
            return rehearsal.silence(channel, STEAL_SECONDS);
        }
        for part in self.parts_of(channel) {
            let strip = &self.strips[channel];
            self.parts[part].silence(strip.filled, strip, &self.pace);
        }
    }

    fn softened(&self, channel: usize, velocity: u8) -> u8 {
        if self.receiver.channels[channel as u8].soft {
            ((velocity as f32 * SOFT_PEDAL) as u8).max(1)
        } else {
            velocity
        }
    }

    /// Makes a note glide from a key, in the channel's portamento time or, where
    /// that is not set, the program's.
    fn glide(&self, channel: usize, sound: &Melodic, from: u8, start: &mut NoteStart) {
        let time = self.receiver.channels[channel as u8].portamento_time;
        let seconds = if time == 0 && sound.glide > 0.0 {
            sound.glide
        } else {
            LONGEST_GLIDE_SECONDS * (time as f32 / 127.0).powf(2.5)
        };
        start.glide = from as f32 + sound.transpose - start.note;
        start.glide_frames = self.pace.frames(seconds.max(0.002)).max(2.0);
    }

    fn slide(&mut self, part: usize, from: u8, to: &NoteStart) -> bool {
        let channel = self.parts[part].channel as usize;
        if let Some(rehearsal) = &mut self.rehearsal {
            let held = rehearsal.holds(channel, from);
            rehearsal.slide(channel, from, to.key);
            return held;
        }
        let strip = &self.strips[channel];
        self.parts[part].slide(from, to, strip.filled, strip, &self.pace)
    }

    fn cut_open(&mut self, part: usize) {
        if self.rehearsal.is_some() {
            // (A program that plays one note at a time is not recorded.)
            return;
        }
        let strip = &self.strips[self.parts[part].channel as usize];
        self.parts[part].cut_open(strip.filled, strip, &self.pace);
    }

    /// Starts a note where its channel's lanes are written to. Returns the voice, unless it has to
    /// wait for one.
    fn start(&mut self, part: usize, start: NoteStart) -> Option<usize> {
        let channel = self.parts[part].channel as usize;
        let frame = self.strips[channel].filled;
        if let Some(rehearsal) = &mut self.rehearsal {
            let of = (part, &self.sounds[part]);
            let strokes = self.parts[part].strokes(&start);
            rehearsal.start(of, channel, &start, &self.strips[channel], strokes);
            return None;
        }
        if self.voices() >= self.max_voices {
            self.make_room(frame);
        }
        self.notes_started += 1;
        let strip = &mut self.strips[channel];
        strip.idle = false;
        let voice = self.parts[part].start(frame, start, self.notes_started, strip, &self.pace);
        if let Some(voice) = voice {
            self.cue(part, voice, &start);
        }
        voice
    }

    /// Gives up the least missed voice of the whole synth.
    fn make_room(&mut self, frame: usize) {
        let mut least: Option<(usize, usize, Claim)> = None;
        for (p, part) in self.parts.iter().enumerate() {
            let strip = &self.strips[part.channel as usize];
            let Some((v, claim)) = part.least_missed(strip, &self.pace) else {
                continue;
            };
            let less = |(_, _, (kind, loud)): &(usize, usize, Claim)| {
                claim.0 < *kind || (claim.0 == *kind && claim.1 < *loud)
            };
            if least.as_ref().is_none_or(less) {
                least = Some((p, v, claim));
            }
        }
        if let Some((p, v, _)) = least {
            let channel = self.parts[p].channel as usize;
            self.write(channel, frame);
            let strip = &self.strips[channel];
            self.parts[p].take(v, strip.filled, strip, &self.pace);
        }
    }
}

impl Melodic {
    fn note(&self, key: u8, velocity: u8) -> NoteStart {
        NoteStart {
            key,
            note: key as f32 + self.transpose,
            velocity: velocity as f32 / 127.0,
            level: self.playing.level(velocity),
            glide: 0.0,
            glide_frames: 1.0,
            one_shot: self.playing.one_shot,
            group: 0,
            per_key: PER_KEY,
            gate: HELD,
            preview: false,
            live: false,
            string: 0,
            touch: Touch::NONE,
            away: 0.0,
        }
    }
}

impl Hit {
    fn note(&self, key: u8, velocity: u8) -> NoteStart {
        NoteStart {
            key,
            note: self.note,
            velocity: velocity as f32 / 127.0,
            level: self.playing.level(velocity),
            glide: 0.0,
            glide_frames: 1.0,
            one_shot: self.playing.one_shot,
            group: self.group,
            per_key: self.playing.polyphony,
            gate: HELD,
            preview: false,
            live: false,
            string: 0,
            touch: Touch::NONE,
            away: 0.0,
        }
    }
}

/// The engines to build and who plays them.
struct Plan<'a> {
    bank: &'a MidiBank,
    built: Vec<Built>,
    parts: Vec<PlannedPart<'a>>,
    /// The parts there may be with those of the channel that is being planned.
    room: usize,
}

struct PlannedPart<'a> {
    channel: u8,
    sound: &'a Sound,
    playing: Playing,
    polyphony: usize,
    mono: bool,
    /// Its notes go on from one another.
    line: bool,
    vibrato: Vibrato,
    wheel: &'a [WheelSetting],
    pan: f32,
}

impl<'a> Plan<'a> {
    fn add(&mut self, channel: u8, wanted: &PatchUse) {
        let selection = Selection {
            drums: wanted.drums,
            bank: (wanted.bank_msb & 0x7F, wanted.bank_lsb & 0x7F),
            program: wanted.program & 0x7F,
        };
        if wanted.drums {
            if let Some(kit) = self.bank.kit(selection.program) {
                self.add_kit(channel, selection, kit, wanted.keys);
            }
        } else if let Some(program) =
            self.bank
                .program(selection.bank.0, selection.bank.1, selection.program)
        {
            self.add_program(channel, selection, program);
        }
    }

    fn add_program(&mut self, channel: u8, selection: Selection, program: &'a Program) {
        let known = |b: &&mut Built| {
            let BuiltSound::Melodic(m) = &b.sound else {
                return false;
            };
            b.info.channel == channel
                && self.parts[m.part].sound == &program.sound
                && b.info.name == program.name
                && b.info.program == program.program
        };
        if let Some(built) = self.built.iter_mut().find(known) {
            built.answers.push(selection);
            return;
        }
        if self.parts.len() >= self.room {
            return;
        }
        let polyphony = if program.mono {
            1
        } else {
            program.playing.polyphony
        };
        self.built.push(Built {
            info: Instrument {
                name: program.name.clone(),
                channel,
                drums: false,
                program: program.program,
            },
            answers: vec![selection],
            sound: BuiltSound::Melodic(Melodic {
                part: self.parts.len(),
                playing: program.playing,
                transpose: program.transpose,
                mono: program.mono,
                legato: program.legato,
                glide: program.glide,
                glides: program.glides,
                bend: program.bend,
                line: program.line,
            }),
        });
        self.parts.push(PlannedPart {
            channel,
            sound: &program.sound,
            playing: program.playing,
            polyphony,
            mono: program.mono,
            line: program.line > 0.0,
            vibrato: program.vibrato,
            wheel: &program.wheel,
            pan: 0.0,
        });
    }

    fn add_kit(&mut self, channel: u8, selection: Selection, kit: &'a Kit, keys: u128) {
        let known =
            |b: &Built| b.info.drums && b.info.channel == channel && b.info.program == kit.program;
        let at = self.built.iter().position(known).unwrap_or_else(|| {
            self.built.push(Built {
                info: Instrument {
                    name: kit.name.clone(),
                    channel,
                    drums: true,
                    program: kit.program,
                },
                answers: Vec::new(),
                sound: BuiltSound::Drums(vec![None; 128]),
            });
            self.built.len() - 1
        });
        self.built[at].answers.push(selection);
        for key in (0..128u8).filter(|k| keys >> k & 1 == 1) {
            let Some(drum) = kit.drum(key) else {
                continue;
            };
            let BuiltSound::Drums(hits) = &mut self.built[at].sound else {
                continue;
            };
            if hits[key as usize].is_some() {
                continue;
            }
            let Some(part) = drum_part(&mut self.parts, self.room, channel, drum) else {
                continue;
            };
            hits[key as usize] = Some(Hit {
                part,
                playing: drum.playing,
                note: drum.note,
                group: drum.group,
            });
        }
    }
}

/// The part that plays a drum: one with the same sound in the same place if there
/// is one, so that drums that differ in pitch alone share an engine. `None` if there
/// is no room for another.
fn drum_part<'a>(
    parts: &mut Vec<PlannedPart<'a>>,
    room: usize,
    channel: u8,
    drum: &'a Drum,
) -> Option<usize> {
    let same = |p: &PlannedPart| {
        p.channel == channel
            && *p.sound == drum.sound
            && p.pan == drum.pan
            && (p.playing.reverb, p.playing.chorus) == (drum.playing.reverb, drum.playing.chorus)
    };
    if let Some(i) = parts.iter().position(same) {
        let more = parts[i].polyphony + drum.playing.polyphony;
        parts[i].polyphony = more.min(DRUM_VOICES.max(parts[i].polyphony));
        return Some(i);
    }
    if parts.len() >= room {
        return None;
    }
    parts.push(PlannedPart {
        channel,
        sound: &drum.sound,
        playing: drum.playing,
        polyphony: drum.playing.polyphony,
        mono: false,
        line: false,
        vibrato: Vibrato {
            rate: 1.0,
            depth: 0.0,
            delay: 0.0,
            wheel: 0.0,
        },
        wheel: &[],
        pan: drum.pan,
    });
    Some(parts.len() - 1)
}
