//! Building a [`MidiSynth`] an engine at a time: for a host that has something else to do
//! between them, as a browser's worker has that plays a song meanwhile.

use std::borrow::Cow;
use std::sync::Arc;

use cubed_dsp::BeatClock;
use cubed_midi::sequence::PatchUse;
use cubed_midi::{Receiver, CHANNELS};

use super::{
    lines::Players, MidiSynth, Plan, PlannedPart, Route, SynthOptions, CHANNEL_ENGINES,
    METER_FALL_DB, MOST_ENGINES, MOST_KEY_EVENTS,
};
use crate::midi::bank::MidiBank;
use crate::midi::ending::Mix;
use crate::midi::master::Master;
use crate::midi::part::{Part, PartBuild};
use crate::midi::recordings::PartSound;
use crate::midi::sends::Send;
use crate::midi::strip::Strip;
use crate::midi::voice::Pace;
use crate::midi::BLOCK;

/// A [`MidiSynth`] that is being built, for any thread but the audio thread.
pub struct SynthBuild<'a> {
    rate: f32,
    pace: Pace,
    options: SynthOptions,
    bank: Cow<'a, MidiBank>,
    plan: Plan,
    channel_parts: [(usize, usize); CHANNELS],
    parts: Vec<Part>,
    sounds: Vec<PartSound>,
}

impl<'a> SynthBuild<'a> {
    /// Finds out which engines `sounds` need, and builds none yet: see [`MidiSynth::new`].
    pub fn new(
        bank: Cow<'a, MidiBank>,
        sounds: &[PatchUse],
        rate: f32,
        options: &SynthOptions,
    ) -> Result<SynthBuild<'a>, String> {
        if !(rate.is_finite() && rate >= 1000.0) {
            return Err(format!("a synth cannot run at a sample rate of {rate}"));
        }
        let mut plan = Plan::default();
        let mut channel_parts = [(0, 0); CHANNELS];
        for channel in 0..CHANNELS as u8 {
            let from = plan.parts.len();
            plan.room = MOST_ENGINES - CHANNEL_ENGINES * (CHANNELS - 1 - channel as usize);
            for sound in sounds.iter().filter(|s| s.channels >> channel & 1 == 1) {
                plan.add(&bank, channel, sound);
            }
            channel_parts[channel as usize] = (from, plan.parts.len());
        }
        Ok(SynthBuild {
            rate,
            pace: Pace::new(rate),
            options: *options,
            parts: Vec::with_capacity(plan.parts.len()),
            sounds: Vec::with_capacity(plan.parts.len()),
            bank,
            plan,
            channel_parts,
        })
    }

    /// Builds the next engine, if one is left. Returns how many are after it.
    pub fn step(&mut self) -> Result<usize, String> {
        let i = self.parts.len();
        let Some(planned) = self.plan.parts.get(i) else {
            return Ok(0);
        };
        let part = Part::build(
            &PartBuild {
                channel: planned.channel,
                patch: &self.bank.patch_json(&planned.sound),
                name: self.bank.patch_name(&planned.sound),
                playing: planned.playing,
                polyphony: planned.polyphony,
                strings: 0,
                vibrato: planned.vibrato,
                wheel: &planned.wheel,
                pan: planned.pan,
                patch_gain: true,
                seed: self.options.seed.wrapping_add(i as u64),
            },
            &self.pace,
        )?;
        let same = |p: &PlannedPart| p.sound == planned.sound && p.vibrato == planned.vibrato;
        let first = self.plan.parts[..i].iter().position(same);
        let mut patch = *part.recorded();
        if planned.mono || planned.line {
            patch.takes = 0;
        }
        self.sounds.push(PartSound {
            sound: first.map_or(i as u16, |first| self.sounds[first].sound),
            patch,
        });
        self.parts.push(part);
        Ok(self.plan.parts.len() - self.parts.len())
    }

    /// The synth. What [`step`](Self::step) has not built yet is built now.
    pub fn finish(mut self) -> Result<MidiSynth, String> {
        while self.step()? > 0 {}
        let SynthBuild {
            rate, plan, bank, ..
        } = self;
        let settings = bank.settings();
        let mut synth = MidiSynth {
            rate,
            pace: self.pace,
            clock: BeatClock::new(rate),
            receiver: Receiver::new(),
            strips: vec![Strip::new(rate); CHANNELS],
            routes: [Route::NONE; CHANNELS],
            built: plan.built,
            parts: self.parts,
            channel_parts: self.channel_parts,
            max_voices: self.options.max_voices.max(1),
            notes_started: 0,
            key_events: Vec::with_capacity(MOST_KEY_EVENTS),
            reverb: Send::new(&settings.reverb, rate)?,
            chorus: Send::new(&settings.chorus, rate)?,
            effects: true,
            sending: 1.0,
            mix: Mix::new(self.options.unheard_db),
            master: Master::new(settings.level, rate),
            levels: [0.0; CHANNELS],
            meter_keep: 10f32.powf(-METER_FALL_DB / 20.0 * BLOCK as f32 / rate),
            scopes: vec![[0.0; BLOCK]; CHANNELS],
            scopes_on: false,
            missing: Arc::default(),
            sounds: self.sounds,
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
}
