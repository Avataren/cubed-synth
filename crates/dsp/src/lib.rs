//! The synth engine of another_synth: the audio graph, its nodes (oscillators,
//! envelopes, LFOs, filters, effects), voices, automation and patch loading.

#![cfg_attr(feature = "nightly-simd", feature(portable_simd))]

pub mod audio;
pub mod audio_engine;
pub mod automation;
pub mod beat;
pub mod biquad;
pub mod breath;
pub mod catalog;
pub mod chain_effects;
pub mod effect_stack;
pub mod flac;
pub mod game_sounds;
pub mod graph;
pub mod impulse_generator;
pub mod live;
pub mod macros;
pub mod modules;
pub mod nodes;
pub mod patch_edit;
pub mod phrase;
pub mod processing;
pub mod resample;
pub mod seed;
pub mod touch;
pub mod traits;
pub mod utils;
pub mod voice;
pub mod wav;
pub mod wavetable_edit;

pub use automation::{AutomationFrame, ConnectionUpdate};
pub use beat::{Beat, BeatClock};
pub use breath::Breath;
pub use graph::AudioGraph;
pub use graph::{Connection, ConnectionId, NodeId};
pub use macros::{MacroManager, ModulationTarget};
pub use nodes::{Envelope, EnvelopeConfig};
pub use phrase::Phrase;
pub use touch::Touch;
pub use traits::{AudioNode, Inputs, Outputs, PortId, PortMap, StereoEffect};
pub use utils::*;
pub use voice::Voice;

#[cfg(all(feature = "wasm", target_arch = "wasm32"))]
pub use audio_engine::{AudioEngine, NoiseUpdateParams, WasmLfoUpdateParams};

#[cfg(all(feature = "wasm", target_arch = "wasm32"))]
pub use automation::{apply_connection_update as apply_modulation_update, AutomationAdapter};

#[cfg(all(feature = "wasm", target_arch = "wasm32"))]
pub use audio_engine::{WasmModulationType, WasmNoiseType};
