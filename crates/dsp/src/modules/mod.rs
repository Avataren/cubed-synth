//! Node types that are one file each.
//!
//! A module describes itself with a [`NodeSpec`] and takes its settings as plain
//! numbers in that spec's order, so everything around it follows from the spec:
//! the catalogue an editor reads, the patch document (`synthState.modules`), the
//! loader of both engines, live edits, undo. Adding a node type is a file with a
//! [`VoiceModule`] or an [`EffectModule`] and a line in [`VOICE_MODULES`] or
//! [`EFFECT_MODULES`]. An effect in [`CHAIN_MODULES`] is no node of a patch: it is for the chains
//! of a song's tracks and of the song.
//!
//! Rules every module keeps:
//!
//! - Parameter 0 is `active` (a bool). The wrapper here handles it: a module that
//!   is off is [`VoiceModule::bypass`]ed and costs next to nothing.
//! - Everything is allocated in `new`. `render`, `set_param` and `reset` never
//!   allocate, lock, print or panic, whatever the inputs hold.
//! - A setting whose change means building tables is marked `rebuild()` in the
//!   spec: it never changes while the module plays, and
//!   [`VoiceModule::prepare`] builds from it, where allocating is fine.
//! - `set_param` gets values already checked against the spec. It may be called
//!   between any two blocks, so what would click is smoothed inside
//!   ([`kit::Lane`] does it for a parameter).
//! - Randomness comes from [`Context::seed`] only, so a deterministic build
//!   (`seed::with_deterministic`) is the same sound twice.
//! - What it sounds like does not depend on the block size or, within reason, the
//!   sample rate.
//!
//! [`kit`] has the parts modules share: modulated parameters, pitch and gate
//! inputs, fast maths, delay lines, oversampling.

// `x.max(low).min(high)`, not `clamp`: it turns a NaN into `low`, which keeps
// garbage from a source out of a filter's state.
#![allow(clippy::manual_clamp)]

mod amp;
mod audio_input;
mod bands;
mod blast;
#[cfg(test)]
mod blow_rig;
mod blown_bowed;
#[cfg(test)]
mod blown_line_tests;
mod bowed;
mod brass;
mod combine;
mod coupled;
mod de_esser;
mod drive;
mod drum;
mod engine;
mod ensemble;
mod equalizer;
mod filter;
mod flute;
mod fm6;
mod formant;
mod fretted;
mod gate;
mod hand_drum;
mod harmonic;
pub mod kit;
mod lines;
mod loudness;
mod metal;
mod modal;
mod motion;
mod nature;
mod node;
mod particles;
mod percussion;
mod performance;
mod piano;
mod pipes;
mod plucked;
mod reed;
mod ring_mod;
mod rotary;
mod rotor;
mod section;
mod shaker;
mod shaper;
mod singers;
mod space;
mod spectral_pad;
mod stages;
pub(crate) mod steps;
mod stereo_width;
mod string;
mod svf;
mod sympathetic;
mod tape_delay;
mod throat;
mod tines;
mod transients;
mod tremolo;
mod va_oscillator;
mod wood;
mod zdf_filter;

// The nodes of the classic synths, each under its synth.

// cz101
mod cz101;

// juno106
mod juno106_chorus;
mod juno106_voice;

// prophet5
mod prophet5;

// tb303
mod tb303;

// tr808
mod tr808;

// tx81z
mod fm4;

// The sound chips of old computers.
mod opl;
mod sid;
pub use sid::registers as sid_registers;

mod arpeggiator;

use serde_json::{Map, Value};

use crate::beat::Beat;
use crate::breath::Breath;
use crate::catalog::{NodeSpec, ParamSpec};
use crate::traits::{AudioNode, Inputs, Note, Outputs, PortId, StereoEffect};
pub use node::{EffectNode, VoiceNode};

/// The voice nodes that are modules, in the catalogue's order (after the
/// built-in types; append, so parameter and node order stay put).
pub const VOICE_MODULES: &[Module] = &[
    Module::voice::<ring_mod::RingMod>(),
    Module::voice::<engine::Engine>(),
    Module::voice::<blast::Blast>(),
    Module::voice::<particles::Particles>(),
    Module::voice::<nature::Nature>(),
    Module::voice::<rotor::Rotor>(),
    Module::voice::<performance::Performance>(),
    Module::voice::<combine::Combine>(),
    Module::voice::<zdf_filter::ZdfFilter>(),
    Module::voice::<shaper::Shaper>(),
    Module::voice::<va_oscillator::VaOscillator>(),
    Module::voice::<spectral_pad::SpectralPad>(),
    Module::voice::<string::Strings>(),
    Module::voice::<modal::Modal>(),
    Module::voice::<formant::Formant>(),
    Module::voice::<singers::Singers>(),
    Module::voice::<blown_bowed::BlownBowed>(),
    Module::voice::<fm6::Fm6>(),
    Module::voice::<harmonic::Harmonic>(),
    Module::voice::<percussion::Percussion>(),
    Module::voice::<stages::Stages>(),
    Module::voice::<drum::Drum>(),
    Module::voice::<metal::Metal>(),
    Module::voice::<hand_drum::HandDrum>(),
    Module::voice::<shaker::Shaker>(),
    Module::voice::<section::Section>(),
    Module::voice::<piano::Piano>(),
    Module::voice::<tines::Tines>(),
    Module::voice::<coupled::Coupled>(),
    Module::voice::<throat::Throat>(),
    Module::voice::<brass::Brass>(),
    Module::voice::<reed::Reed>(),
    Module::voice::<fretted::Fretted>(),
    Module::voice::<plucked::Plucked>(),
    Module::voice::<ensemble::Ensemble>(),
    Module::voice::<bowed::Bowed>(),
    Module::voice::<flute::Flute>(),
    // The nodes of the classic synths, each under its synth.
    // cz101
    Module::voice::<cz101::PhaseDistortion>(),
    // juno106
    Module::voice::<juno106_voice::DcoVoice>(),
    // prophet5
    Module::voice::<prophet5::Polymod>(),
    // tb303
    Module::voice::<tb303::Acid>(),
    // tr808
    Module::voice::<tr808::Tr808>(),
    // tx81z
    Module::voice::<fm4::Fm4>(),
    // What plays by itself.
    Module::voice::<arpeggiator::Arpeggiator>(),
    // What comes in from outside.
    Module::voice::<audio_input::AudioInput>(),
    // The sound chips of old computers.
    Module::voice::<sid::SidVoice>(),
    Module::voice::<opl::OplVoice>(),
];

/// The effects that are modules, in the catalogue's order. None is in the
/// default chain: a patch lists them in its `effectChain`.
pub const EFFECT_MODULES: &[Module] = &[
    Module::effect::<stereo_width::StereoWidth>(),
    Module::effect::<equalizer::Equalizer>(),
    Module::effect::<rotary::Rotary>(),
    Module::effect::<amp::Amp>(),
    Module::effect::<space::Space>(),
    Module::effect::<motion::Motion>(),
    Module::effect::<tape_delay::TapeDelay>(),
    Module::effect::<sympathetic::Sympathetic>(),
    // The effects of the classic synths.
    // juno106
    Module::effect::<juno106_chorus::BbdChorus>(),
];

/// The effects of a track's or a song's chain that are no nodes of a patch, each in the file of
/// its name. What they are called and what they can be set to is for good, as for all of
/// [`chain_effects`](crate::chain_effects).
pub const CHAIN_MODULES: &[Module] = &[
    Module::effect::<filter::Filter>(),
    Module::effect::<gate::Gate>(),
    Module::effect::<de_esser::DeEsser>(),
    Module::effect::<transients::Transients>(),
    Module::effect::<drive::Drive>(),
    Module::effect::<tremolo::Tremolo>(),
    Module::effect::<bands::Bands>(),
    Module::effect::<loudness::Loudness>(),
];

/// How many frames late the amplifier and the saturation are, dry sound and all.
pub const AMP_LATENCY: usize = amp::LATENCY;
pub const DRIVE_LATENCY: usize = shaper::Halfband::DELAY;

/// The node type that plays what comes in from outside.
pub const HEARS: &str = "audio_input";

/// The key of the modules' states in `synthState`.
pub const STATE_MAP: &str = "modules";

/// What a module is built for.
#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub sample_rate: f32,
    /// The most frames a block has.
    pub block_size: usize,
    /// Different for every node of every voice.
    pub seed: u64,
}

impl Context {
    /// A context with a seed of its own (from the deterministic stream inside
    /// [`crate::seed::with_deterministic`]).
    pub fn new(sample_rate: f32, block_size: usize) -> Context {
        let mut bytes = [0u8; 8];
        // On failure the seed is what was filled so far: still a valid seed.
        let _ = crate::impulse_generator::fill_seed(&mut bytes);
        Context {
            sample_rate,
            block_size: block_size.max(1),
            seed: u64::from_le_bytes(bytes),
        }
    }
}

/// A node of a voice's graph.
pub trait VoiceModule: Send + 'static {
    const SPEC: NodeSpec;

    fn new(ctx: &Context) -> Self;

    /// Parameter `index` of the spec (1 and up; `active` is the wrapper's) is now
    /// `value`: a bool is 0 or 1, an enum its index.
    fn set_param(&mut self, index: usize, value: f32);

    /// Renders `frames` frames: reads the inputs, writes every output it has
    /// (`outputs` holds the ports of the spec; the buffers hold garbage or
    /// zeros).
    fn render(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize);

    /// Back to silence, as after `new` (settings stay). What is random goes on from
    /// where it is: a synth that resets a voice between two notes would play them
    /// alike to the last grain of noise.
    fn reset(&mut self);

    /// As [`AudioNode::runs_on`]: an LFO in it runs on while the voice is silent.
    fn runs_on(&self) -> bool {
        false
    }

    /// Time that passed without a call of `render`.
    fn rest(&mut self, _samples: usize) {}

    /// Builds what the settings need built, off the audio thread, once they are
    /// all in place. `render` may come first (it plays silence or something
    /// simpler). Voices of a synth each prepare the same thing: keep it in a
    /// [`kit::Shared`].
    fn prepare(&mut self) {}

    /// The note the voice plays, before each block, for a control module that
    /// needs the pitch and must not take it from a port (its output may move the
    /// pitch: that would be a cycle).
    fn note(&mut self, _note: &Note<'_>) {}

    /// As [`AudioNode::breathe`], for a module that is blown.
    fn breathe(&mut self, _breath: &Breath) {}

    /// The sound that came in from outside for the block of the engine that comes next, at the
    /// voice's rate: with oversampled voices it is what several calls of `render` play, one
    /// part after the other. Only the module [`HEARS`] is asked.
    fn hear(&mut self, _left: &[f32], _right: &[f32]) {}

    /// Whether the module has more to say after the gate has closed even if it is
    /// silent just now (a release stage at zero, a gap between two drops). While
    /// it sounds the voice runs anyway.
    fn keeps_sounding(&self) -> bool {
        false
    }

    /// Whether the module sounds for as long as it runs, key or no key (an
    /// oscillator): only an envelope behind it ends its sound.
    fn is_endless(&self) -> bool {
        false
    }

    /// What the outputs carry while the module is off: silence. A processor
    /// passes its input on instead ([`pass_through`]).
    fn bypass(&mut self, inputs: &Inputs<'_>, outputs: &mut Outputs<'_>, frames: usize) {
        let _ = inputs;
        silence(outputs, frames);
    }
}

/// An effect of the chain: a stereo block, in place.
pub trait EffectModule: Send + 'static {
    const SPEC: NodeSpec;

    fn new(ctx: &Context) -> Self;

    /// It stands in a chain, whose input lifts a soft track by up to 36 dB: a limit that is there to
    /// catch garbage goes up by [`kit::LIFT`]. Said once, before any sound. (Everywhere else the
    /// limits stay where they always were, and with them the sound of every patch.)
    fn lift(&mut self) {}

    /// As [`VoiceModule::set_param`].
    fn set_param(&mut self, index: usize, value: f32);

    /// Processes one block in place; both sides have the same length.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]);

    /// As [`StereoEffect::process_keyed`].
    fn render_keyed(&mut self, left: &mut [f32], right: &mut [f32], key: (&[f32], &[f32])) {
        let _ = key;
        self.render(left, right);
    }

    /// As [`StereoEffect::reduction_db`].
    fn reduction_db(&self) -> f32 {
        0.0
    }

    /// As [`StereoEffect::listen`].
    fn listen(&mut self, _on: bool) {}

    fn reset(&mut self);

    /// How long the effect can hold a sound back, in samples: after that much
    /// silence in and out it is not run until there is input again, and costs
    /// nothing. 1 for one whose output shows what it holds, such as a filter; `None`
    /// for one that always runs because it makes a sound of its own.
    fn memory_samples(&self) -> Option<usize>;

    /// Where the song's beat is in the next block, for an effect that follows it.
    fn beat(&mut self, _beat: &Beat) {}

    /// How far down the player's sustain pedal is, 0 to 1, for an effect with dampers.
    fn pedal(&mut self, _down: f32) {}

    /// Time that passed while it was not run, for an LFO to stay in step.
    fn skip(&mut self, _samples: usize) {}

    /// The gain in dB of a sine of `hz` where the settings are now, for an effect that
    /// is a filter and nothing else: from the numbers the sound goes through, not from a
    /// second copy of the maths. `None` for all the others.
    fn response(&self, _hz: f64) -> Option<f64> {
        None
    }
}

/// A node whose parameters are set by number.
pub trait ModuleNode: AudioNode {
    fn spec(&self) -> &'static NodeSpec;

    /// Sets parameter `index` of the spec. `value` must be one the spec allows.
    fn set_param(&mut self, index: usize, value: f32);

    /// As [`EffectModule::response`].
    fn response(&self, _hz: f64) -> Option<f64> {
        None
    }

    /// As [`EffectModule::lift`].
    fn lift(&mut self) {}
}

/// Zeros in every output.
pub fn silence(outputs: &mut Outputs<'_>, frames: usize) {
    for out in outputs.values_mut() {
        let n = frames.min(out.len());
        out[..n].fill(0.0);
    }
}

/// The audio input `from`, mixed, in every output.
pub fn pass_through(inputs: &Inputs<'_>, from: PortId, outputs: &mut Outputs<'_>, frames: usize) {
    for out in outputs.values_mut() {
        let n = frames.min(out.len());
        kit::mix_input(inputs, from, &mut out[..n]);
    }
}

/// A module type: its spec and how to build one.
#[derive(Clone, Copy)]
pub struct Module {
    pub spec: NodeSpec,
    build: fn(&Context) -> Box<dyn AudioNode>,
}

fn build_voice<T: VoiceModule>(ctx: &Context) -> Box<dyn AudioNode> {
    Box::new(VoiceNode::<T>::new(ctx))
}

fn build_effect<T: EffectModule>(ctx: &Context) -> Box<dyn AudioNode> {
    Box::new(EffectNode::<T>::new(ctx))
}

impl Module {
    pub const fn voice<T: VoiceModule>() -> Module {
        Module {
            spec: T::SPEC,
            build: build_voice::<T>,
        }
    }

    pub const fn effect<T: EffectModule>() -> Module {
        Module {
            spec: T::SPEC,
            build: build_effect::<T>,
        }
    }
}

fn find(type_name: &str) -> Option<&'static Module> {
    VOICE_MODULES
        .iter()
        .chain(EFFECT_MODULES)
        .find(|m| m.spec.type_name == type_name)
}

/// A node of the module type `type_name` at its default settings, or `None` if no
/// module has that name.
pub fn build(type_name: &str, sample_rate: f32, block_size: usize) -> Option<Box<dyn AudioNode>> {
    let module = find(type_name)?;
    Some((module.build)(&Context::new(sample_rate, block_size)))
}

/// What an effect of a chain that is a filter does to a sine of each of the frequencies `hz`, in dB,
/// at the settings `values` (one per parameter of its spec, as [`values_from_state`] gives
/// them; what is missing is at its default). `None` for any other type. It builds the
/// effect: not for the audio thread.
pub fn response(type_name: &str, values: &[f32], sample_rate: f32, hz: &[f32]) -> Option<Vec<f32>> {
    let mut node = build_insert(type_name, sample_rate.max(1.0), 1)?;
    let module = node.as_module()?;
    let params = module.spec().params.iter().zip(values);
    for (index, (param, value)) in params.enumerate() {
        module.set_param(index, param.sanitize(*value));
    }
    let at = |hz: &f32| module.response(*hz as f64).map(|db| db as f32);
    hz.iter().map(at).collect()
}

/// The spec of a module type.
pub fn spec_of(type_name: &str) -> Option<&'static NodeSpec> {
    find(type_name).map(|m| &m.spec)
}

fn find_insert(type_name: &str) -> Option<&'static Module> {
    CHAIN_MODULES
        .iter()
        .chain(EFFECT_MODULES)
        .find(|m| m.spec.type_name == type_name)
}

/// An effect module to run by itself, in a chain or on a bus: one of [`CHAIN_MODULES`] or of
/// [`EFFECT_MODULES`].
pub fn build_insert(
    type_name: &str,
    sample_rate: f32,
    block_size: usize,
) -> Option<Box<dyn AudioNode>> {
    let module = find_insert(type_name)?;
    Some((module.build)(&Context::new(sample_rate, block_size)))
}

/// The spec of a module that [`build_insert`] knows.
pub fn insert_spec_of(type_name: &str) -> Option<&'static NodeSpec> {
    find_insert(type_name).map(|m| &m.spec)
}

/// A module's settings, one number per parameter of its spec, as a patch's state
/// object has them: a key that is missing or no number is the default.
pub fn values_from_state(spec: &NodeSpec, state: Option<&Map<String, Value>>) -> Vec<f32> {
    spec.params
        .iter()
        .map(|param| {
            let value = match state.and_then(|s| s.get(param.key)) {
                Some(Value::Bool(b)) => Some(*b as u8 as f64),
                Some(Value::Number(n)) => n.as_f64(),
                _ => None,
            };
            param.sanitize(value.unwrap_or(param.default) as f32)
        })
        .collect()
}
