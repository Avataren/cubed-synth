use crate::beat::Beat;
use crate::breath::Breath;
use crate::phrase::Phrase;
use crate::touch::Touch;
use rustc_hash::FxHashMap;
use std::any::Any;
// src/traits/mod.rs

#[cfg(feature = "wasm")]
use wasm_bindgen::prelude::*;

mod ports;

pub use ports::{Inputs, Outputs, PortMap, PORT_COUNT};

#[cfg_attr(feature = "wasm", wasm_bindgen)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PortId {
    #[default]
    AudioInput0,
    AudioInput1,
    AudioInput2,
    AudioInput3,
    AudioOutput0,
    AudioOutput1,
    AudioOutput2,
    AudioOutput3,
    GlobalGate,
    GlobalFrequency,
    GlobalVelocity,
    Frequency,
    FrequencyMod,
    PhaseMod,
    ModIndex,
    CutoffMod,
    ResonanceMod,
    GainMod,
    EnvelopeMod,
    StereoPan,
    FeedbackMod,
    DetuneMod,
    WavetableIndex,
    WetDryMix,
    AttackMod,
    ArpGate,
    CombinedGate,
    SampleOffset,
    /// Control inputs whose meaning is the node's own: its catalogue entry
    /// labels them and says which parameter each moves.
    ParamMod1,
    ParamMod2,
    ParamMod3,
    ParamMod4,
}

impl PortId {
    pub fn is_audio_input(&self) -> bool {
        matches!(
            self,
            PortId::AudioInput0 | PortId::AudioInput1 | PortId::AudioInput2 | PortId::AudioInput3
        )
    }

    pub fn is_audio_output(&self) -> bool {
        matches!(
            self,
            PortId::AudioOutput0
                | PortId::AudioOutput1
                | PortId::AudioOutput2
                | PortId::AudioOutput3
        )
    }

    pub fn is_modulation_input(&self) -> bool {
        matches!(
            self,
            PortId::FrequencyMod
                | PortId::PhaseMod
                | PortId::GainMod
                | PortId::ModIndex
                | PortId::StereoPan
                | PortId::CutoffMod
                | PortId::ResonanceMod
                | PortId::EnvelopeMod
                | PortId::ParamMod1
                | PortId::ParamMod2
                | PortId::ParamMod3
                | PortId::ParamMod4
        )
    }

    pub fn to_input_index(&self) -> Option<usize> {
        match self {
            PortId::AudioInput0 => Some(0),
            PortId::AudioInput1 => Some(1),
            PortId::AudioInput2 => Some(2),
            PortId::AudioInput3 => Some(3),
            _ => None,
        }
    }

    pub fn to_output_index(&self) -> Option<usize> {
        match self {
            PortId::AudioOutput0 => Some(0),
            PortId::AudioOutput1 => Some(1),
            PortId::AudioOutput2 => Some(2),
            PortId::AudioOutput3 => Some(3),
            _ => None,
        }
    }

    pub fn from_input_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(PortId::AudioInput0),
            1 => Some(PortId::AudioInput1),
            2 => Some(PortId::AudioInput2),
            3 => Some(PortId::AudioInput3),
            _ => None,
        }
    }

    pub fn from_output_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(PortId::AudioOutput0),
            1 => Some(PortId::AudioOutput1),
            2 => Some(PortId::AudioOutput2),
            3 => Some(PortId::AudioOutput3),
            _ => None,
        }
    }

    pub fn from_u32(value: u32) -> Self {
        match value {
            0 => PortId::AudioInput0,
            1 => PortId::AudioInput1,
            2 => PortId::AudioInput2,
            3 => PortId::AudioInput3,
            4 => PortId::AudioOutput0,
            5 => PortId::AudioOutput1,
            6 => PortId::AudioOutput2,
            7 => PortId::AudioOutput3,
            8 => PortId::GlobalGate,
            9 => PortId::GlobalFrequency,
            10 => PortId::GlobalVelocity,
            11 => PortId::Frequency,
            12 => PortId::FrequencyMod,
            13 => PortId::PhaseMod,
            14 => PortId::ModIndex,
            15 => PortId::CutoffMod,
            16 => PortId::ResonanceMod,
            17 => PortId::GainMod,
            18 => PortId::EnvelopeMod,
            19 => PortId::StereoPan,
            20 => PortId::FeedbackMod,
            21 => PortId::DetuneMod,
            22 => PortId::WavetableIndex,
            23 => PortId::WetDryMix,
            24 => PortId::AttackMod,
            25 => PortId::ArpGate,
            26 => PortId::CombinedGate,
            27 => PortId::SampleOffset,
            28 => PortId::ParamMod1,
            29 => PortId::ParamMod2,
            30 => PortId::ParamMod3,
            31 => PortId::ParamMod4,
            _ => PortId::AudioInput0, // Default or error case
        }
    }
}

/// What a node is told about the note its voice plays, before each block. For
/// nodes that need it and cannot take it from a port: one that both follows the
/// pitch and moves it would be a cycle in the graph.
#[derive(Clone, Copy, Debug)]
pub struct Note<'a> {
    /// The host's pitch in Hz, per frame or one value for the block: before
    /// glide, detune and vibrato.
    pub frequency: &'a [f32],
    /// The key the note was struck with (a MIDI note number), if the host says so. A glide or
    /// a bend leaves it alone.
    pub key: Option<f32>,
    /// How many notes the instrument began before it, if the host says so.
    pub count: u32,
    /// Where the song's beat is, at the voice's own rate (a patch that is oversampled has
    /// more frames in the same time).
    pub beat: Beat,
    /// What the hands do to it, if the host says so.
    pub touch: Touch,
    /// Which note its instrument played just before it.
    pub phrase: Phrase,
}

pub trait AudioNode: Any {
    fn get_ports(&self) -> FxHashMap<PortId, bool>;

    /// Renders one block: reads what reaches each input port and writes
    /// each output port it has. Runs on the audio thread: no allocation.
    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize);

    fn reset(&mut self);

    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn as_any(&self) -> &dyn Any;

    // Active state management
    fn is_active(&self) -> bool;
    fn set_active(&mut self, active: bool);

    // Optional method to handle state changes
    fn on_active_changed(&mut self) {}

    // Helper to determine if node should be processed
    fn should_process(&self) -> bool {
        self.is_active()
    }

    fn name(&self) -> &'static str;

    fn node_type(&self) -> &str {
        "unknown" // Default implementation returns "unknown"
    }

    /// The note of the block that is about to be processed.
    fn note(&mut self, _note: &Note<'_>) {}

    /// How far the breath is down in the block that is about to be processed, for a node that is
    /// blown. Told only when it is not what it was.
    fn breathe(&mut self, _breath: &Breath) {}

    /// The sound that came in from outside, for a node that plays it: what the next call of
    /// [`process`](Self::process) plays, or the next few, where the voice is oversampled.
    fn hear(&mut self, _left: &[f32], _right: &[f32]) {}

    /// Whether the node has more to say after the gate has closed even if the
    /// voice is silent just now (an envelope in its release, an echo on its way):
    /// it keeps the voice running. A sound that is still heard does so anyway.
    fn keeps_sounding(&self) -> bool {
        false
    }

    /// Whether the node's time goes on while its voice is silent and not
    /// rendered (a free-running LFO): then [`rest`](Self::rest) tells it. Asked
    /// when the graph changes, so it is a property of the type.
    fn runs_on(&self) -> bool {
        false
    }

    /// Time that passed without the node being rendered.
    fn rest(&mut self, _samples: usize) {}

    /// Whether the node sounds for as long as it runs, key or no key (an
    /// oscillator): only an envelope behind it ends its sound.
    fn is_endless(&self) -> bool {
        false
    }

    /// Builds what the node's settings need built (tables). Called where a patch
    /// is loaded, never on the audio thread, after the settings are in place.
    fn prepare(&mut self) {}

    /// The node's in-place stereo path, when it is an effect that can run as an
    /// insert (an `EffectStack` slot or a mixer bus insert).
    fn as_stereo_effect(&mut self) -> Option<&mut dyn StereoEffect> {
        None
    }

    /// The node as a [`ModuleNode`](crate::modules::ModuleNode), when it is one:
    /// how the engine sets its parameters by number.
    fn as_module(&mut self) -> Option<&mut dyn crate::modules::ModuleNode> {
        None
    }
}

/// An effect that processes a stereo block in place, with no port maps, so it
/// can run as an insert without allocating on the audio thread.
pub trait StereoEffect {
    /// Processes one block in place; `left` and `right` have the same length.
    /// It always processes: the host skips effects that are bypassed. The
    /// `EffectStack` goes on for a while after `set_active(false)`, fading the
    /// effect out, and then calls `reset`.
    fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]);

    /// As `process_stereo`, for an effect that follows the level of a sound: it listens to `key`
    /// (as long as the block) and not to what it processes.
    fn process_keyed(&mut self, left: &mut [f32], right: &mut [f32], key: (&[f32], &[f32])) {
        let _ = key;
        self.process_stereo(left, right);
    }

    /// How far the effect turned the last block down, in dB: the most of it, 0 or more.
    fn reduction_db(&self) -> f32 {
        0.0
    }

    /// Lets what an effect listens to be heard instead of what it makes, for one that follows a
    /// level: to find out what sets it off. It fades over and back.
    fn listen(&mut self, _on: bool) {}

    /// How many samples the effect can hold a sound back for: after this much
    /// silence in and near silence out there is nothing left in it, and the
    /// host may stop running it. `None` for one that must always run, and for one
    /// mixed down so far ([`MIXED_OUT`]) that its output does not tell what goes
    /// round in it: stopped, it would keep that and play it when it runs again.
    fn memory_samples(&self) -> Option<usize> {
        None
    }

    /// Where the song's beat is in the block that comes next, whether the effect is run for it or
    /// not.
    fn beat(&mut self, _beat: &Beat) {}

    /// How far down the player's sustain pedal is, 0 to 1, whether the effect is run or not.
    fn pedal(&mut self, _down: f32) {}

    /// Time that passed while the host was not running the effect.
    fn skip(&mut self, _samples: usize) {}
}
