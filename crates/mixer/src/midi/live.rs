//! A MIDI synth that is played: by a keyboard, or by a game.

use cubed_dsp::Beat;
use cubed_midi::message::cc;
use cubed_midi::sequence::PatchUse;
use cubed_midi::{Message, CHANNELS, DRUM_CHANNEL};
use serde_json::Value;

use super::bank::MidiBank;
use super::desk::Desk;
use super::synth::{Instrument, MidiSynth, MissingSounds, SynthOptions};
use super::BLOCK;
use crate::song::{SongControl, SongStatus};
use crate::songs::{PlayerSong, SongPlayer};
use crate::source::SourceEvent;

/// What a live synth can play: it builds these sounds and no others.
///
/// The first sound of a channel is the one the channel starts on. As in General
/// MIDI, channel 10 (9 here) is for drums; another channel with a kit becomes a
/// drum channel by bank 127.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveSounds {
    uses: Vec<PatchUse>,
}

impl LiveSounds {
    pub fn new() -> LiveSounds {
        LiveSounds::default()
    }

    /// Adds a program of `bank` (most and least significant byte) for a channel.
    pub fn program(mut self, channel: u8, bank: (u8, u8), program: u8) -> LiveSounds {
        self.uses.push(PatchUse {
            drums: false,
            bank_msb: bank.0,
            bank_lsb: bank.1,
            program,
            channels: 1 << (channel & 0x0F),
            keys: u128::MAX,
        });
        self
    }

    /// Adds a drum kit for a channel, with the drums on `keys` (a bit each):
    /// every drum is an engine or a share in one.
    pub fn kit(mut self, channel: u8, program: u8, keys: u128) -> LiveSounds {
        let channel = channel & 0x0F;
        self.uses.push(PatchUse {
            drums: true,
            bank_msb: if channel == DRUM_CHANNEL { 0 } else { 127 },
            bank_lsb: 0,
            program,
            channels: 1 << channel,
            keys,
        });
        self
    }

    /// Reads a list as JSON, for a host that sends it:
    ///
    /// ```json
    /// {"programs": [{"channel": 0, "program": 4, "bank": 8}],
    ///  "kits": [{"channel": 9, "program": 0, "keys": [36, 38, 42]}]}
    /// ```
    ///
    /// `bank` is a number or `[msb, lsb]`, 0 if left out; a kit without `keys` has
    /// them all.
    pub fn parse(json: &str) -> Result<LiveSounds, String> {
        let root: Value =
            serde_json::from_str(json).map_err(|e| format!("the sounds are not JSON: {e}"))?;
        let mut sounds = LiveSounds::new();
        for entry in list(&root, "programs")? {
            let bank = match &entry["bank"] {
                Value::Null => (0, 0),
                Value::Array(both) if both.len() == 2 => (
                    byte(&both[0], entry, "bank")?,
                    byte(&both[1], entry, "bank")?,
                ),
                one => (byte(one, entry, "bank")?, 0),
            };
            let channel = channel(entry)?;
            if channel == DRUM_CHANNEL {
                return Err(format!("channel 9 plays drums, not a program: {entry}"));
            }
            let program = byte(&entry["program"], entry, "program")?;
            sounds = sounds.program(channel, bank, program);
        }
        for entry in list(&root, "kits")? {
            let mut keys = 0u128;
            match &entry["keys"] {
                Value::Null => keys = u128::MAX,
                Value::Array(list) => {
                    for key in list {
                        keys |= 1 << byte(key, entry, "keys")?;
                    }
                }
                _ => return Err(format!("'keys' is a list of keys: {entry}")),
            }
            let program = match &entry["program"] {
                Value::Null => 0,
                program => byte(program, entry, "program")?,
            };
            sounds = sounds.kit(channel(entry)?, program, keys);
        }
        Ok(sounds)
    }

    /// The sounds in the form [`MidiSynth::new`] takes.
    pub fn uses(&self) -> &[PatchUse] {
        &self.uses
    }
}

fn list<'a>(root: &'a Value, key: &str) -> Result<&'a [Value], String> {
    match &root[key] {
        Value::Null => Ok(&[]),
        Value::Array(list) => Ok(list),
        other => Err(format!("'{key}' is not a list: {other}")),
    }
}

fn byte(value: &Value, entry: &Value, key: &str) -> Result<u8, String> {
    value
        .as_u64()
        .filter(|x| *x < 128)
        .map(|x| x as u8)
        .ok_or_else(|| format!("'{key}' is 0 to 127: {entry}"))
}

fn channel(entry: &Value) -> Result<u8, String> {
    byte(&entry["channel"], entry, "channel")
        .ok()
        .filter(|c| (*c as usize) < CHANNELS)
        .ok_or_else(|| format!("'channel' is 0 to 15: {entry}"))
}

/// The voice of a live MIDI synth: a [`Source`](crate::Source) like a song.
///
/// It takes `SourceEvent::Midi`, and `NoteOn`, `NoteOff` and `AllNotesOff` as notes
/// of channel 0, which start with the block they reach the audio thread in. Mute,
/// solo, scopes and note previews work as for a song (`SourceEvent::Song`). It
/// never ends by itself, and costs next to nothing while it is silent.
pub type MidiSynthSource = PlayerSong<MidiLivePlayer>;

impl MidiSynthSource {
    /// Builds the synth. Off the audio thread.
    pub fn build(
        bank: &MidiBank,
        sounds: &LiveSounds,
        rate: f32,
        options: &SynthOptions,
    ) -> Result<MidiSynthSource, String> {
        let player = MidiLivePlayer::new(bank, sounds, rate, options)?;
        Ok(PlayerSong::new(player, true, true))
    }
}

/// What is behind a [`MidiSynthSource`].
pub struct MidiLivePlayer {
    desk: Desk,
    /// Frames until each key of channel 0 comes up by itself; 0 is not at all.
    release_in: [u32; 128],
    /// Where the beat of the song beside it is at the next frame, if there is a word of it.
    beat: Option<Beat>,
}

impl MidiLivePlayer {
    fn new(
        bank: &MidiBank,
        sounds: &LiveSounds,
        rate: f32,
        options: &SynthOptions,
    ) -> Result<MidiLivePlayer, String> {
        // Who plays it listens to each note, and nothing goes on beside it for long.
        let options = SynthOptions {
            unheard_db: None,
            ..*options
        };
        let mut synth = MidiSynth::new(bank, sounds.uses(), rate, &options)?;
        let mut set = 0u16;
        for sound in sounds.uses() {
            if set & sound.channels != 0 {
                continue;
            }
            set |= sound.channels;
            let channel = sound.channels.trailing_zeros() as u8;
            for (controller, value) in [
                (cc::BANK_MSB, sound.bank_msb),
                (cc::BANK_LSB, sound.bank_lsb),
            ] {
                synth.message(
                    0,
                    Message::ControlChange {
                        channel,
                        controller,
                        value,
                    },
                );
            }
            let program = sound.program;
            synth.message(0, Message::ProgramChange { channel, program });
        }
        Ok(MidiLivePlayer {
            desk: Desk::new(synth),
            release_in: [0; 128],
            beat: None,
        })
    }

    /// What it was built with.
    pub fn instruments(&self) -> impl ExactSizeIterator<Item = &Instrument> {
        self.desk.synth.instruments()
    }

    /// What was asked for and is not built.
    pub fn missing(&self) -> &std::sync::Arc<MissingSounds> {
        self.desk.synth.missing()
    }

    pub fn synth(&self) -> &MidiSynth {
        &self.desk.synth
    }
}

/// Ends the notes whose time is up in the coming block.
fn release_due(release_in: &mut [u32; 128], synth: &mut MidiSynth) {
    loop {
        // In the order they are due: a message cannot go back in the block.
        let due = release_in
            .iter()
            .enumerate()
            .filter(|(_, left)| (1..=BLOCK as u32).contains(left))
            .min_by_key(|(_, left)| **left);
        let Some((key, left)) = due.map(|(key, left)| (key, *left)) else {
            break;
        };
        release_in[key] = 0;
        let message = Message::NoteOff {
            channel: 0,
            key: key as u8,
            velocity: 64,
        };
        synth.message(left as usize - 1, message);
    }
    for left in release_in {
        *left = left.saturating_sub(BLOCK as u32);
    }
}

impl SongPlayer for MidiLivePlayer {
    fn channels(&self) -> usize {
        CHANNELS
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let release_in = &mut self.release_in;
        let beat = self.beat;
        self.desk
            .render(left, right, |synth: &mut MidiSynth, at, left, right| {
                if release_in.iter().any(|left| *left != 0) {
                    release_due(release_in, synth);
                }
                synth.render_on(beat.map(|b| b.after(at)), left, right);
            });
        self.beat = beat.map(|b| b.after(left.len()));
    }

    fn follow(&mut self, beat: &Beat) {
        self.beat = Some(*beat);
    }

    fn ended(&self) -> bool {
        false
    }

    fn control(&mut self, control: SongControl) {
        if self.desk.control(control) {
            return;
        }
        match control {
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
            _ => {}
        }
    }

    fn event(&mut self, event: SourceEvent) {
        let synth = &mut self.desk.synth;
        match event {
            SourceEvent::Midi([status, data1, data2]) => {
                if let Some(message) = Message::from_parts(status, data1, data2) {
                    // The key is the cable's now: a time given to an earlier note
                    // of it must not end this one.
                    if let Message::NoteOn {
                        channel: 0, key, ..
                    }
                    | Message::NoteOff {
                        channel: 0, key, ..
                    } = message
                    {
                        self.release_in[key as usize & 0x7F] = 0;
                    }
                    synth.message(0, message);
                }
            }
            SourceEvent::NoteOn {
                note,
                velocity,
                duration,
            } => {
                let key = note & 0x7F;
                // At 0 it would be a note-off.
                let velocity = ((velocity * 127.0).round() as u8).clamp(1, 127);
                self.release_in[key as usize] = duration;
                let message = Message::NoteOn {
                    channel: 0,
                    key,
                    velocity,
                };
                synth.message(0, message);
            }
            SourceEvent::NoteOff { note } => {
                let key = note & 0x7F;
                self.release_in[key as usize] = 0;
                let message = Message::NoteOff {
                    channel: 0,
                    key,
                    velocity: 64,
                };
                synth.message(0, message);
            }
            SourceEvent::AllNotesOff => {
                self.release_in = [0; 128];
                for channel in 0..CHANNELS as u8 {
                    for controller in [cc::SUSTAIN, cc::SOSTENUTO, cc::ALL_NOTES_OFF] {
                        let message = Message::ControlChange {
                            channel,
                            controller,
                            value: 0,
                        };
                        synth.message(0, message);
                    }
                }
            }
            SourceEvent::Param(_) | SourceEvent::Song(_) | SourceEvent::Monitor(_) => {}
        }
    }

    fn status(&self) -> SongStatus {
        SongStatus {
            playing: true,
            preview: self.desk.synth.preview().is_some(),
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
