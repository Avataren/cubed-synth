#![cfg_attr(
    not(any(feature = "native-host", all(feature = "wasm", target_arch = "wasm32"))),
    allow(dead_code)
)]

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::nodes::{
    AnalogOscillatorStateUpdate, EnvelopeConfig, FilterSlope, OscillatorState,
    WavetableOscillatorStateUpdate,
};

#[derive(Debug, Serialize, Deserialize)]
pub struct PatchFile {
    pub metadata: PatchMetadata,
    #[serde(rename = "synthState")]
    pub synth_state: SynthState,
    #[serde(rename = "audioAssets", default)]
    pub audio_assets: HashMap<String, AudioAsset>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PatchMetadata {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: i32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SynthState {
    pub layout: Layout,
    #[serde(default)]
    pub oscillators: HashMap<String, OscillatorState<AnalogOscillatorStateUpdate>>,
    #[serde(default, rename = "wavetableOscillators")]
    pub wavetable_oscillators: HashMap<String, OscillatorState<WavetableOscillatorStateUpdate>>,
    #[serde(default)]
    pub envelopes: HashMap<String, EnvelopeConfig>,
    #[serde(default)]
    pub lfos: HashMap<String, LfoState>,
    #[serde(default)]
    pub filters: HashMap<String, FilterState>,
    #[serde(default)]
    pub samplers: HashMap<String, SamplerState>,
    #[serde(default)]
    pub glides: HashMap<String, GlideState>,
    #[serde(default)]
    pub convolvers: HashMap<String, ConvolverState>,
    #[serde(default)]
    pub delays: HashMap<String, DelayState>,
    #[serde(default)]
    pub choruses: HashMap<String, ChorusState>,
    #[serde(default)]
    pub reverbs: HashMap<String, ReverbState>,
    #[serde(default)]
    pub compressors: HashMap<String, CompressorState>,
    #[serde(default)]
    pub saturations: HashMap<String, SaturationState>,
    #[serde(default)]
    pub bitcrushers: HashMap<String, BitcrusherState>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub limiters: HashMap<String, LimiterState>,
    #[serde(default)]
    pub noise: Option<NoiseState>,
    #[serde(default)]
    pub velocity: Option<VelocityState>,
    /// The settings of the nodes and effects that are
    /// [`modules`](crate::modules), by node id: the keys of the type's
    /// parameters in the catalogue.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub modules: HashMap<String, serde_json::Map<String, serde_json::Value>>,
    /// The macros' values and what they drive.
    #[serde(default)]
    pub macros: Option<MacroState>,
    /// The instrument's output gain (1 when absent).
    #[serde(default, rename = "instrumentGain")]
    pub instrument_gain: Option<f32>,
    /// How many times the device's rate the voices run at: 1 (also when absent),
    /// 2 or 4 (see [`oversample`](super::oversample)).
    #[serde(
        default,
        deserialize_with = "number_or_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub oversampling: Option<f64>,
    /// The effects in processing order, as ids (`"10003"`); absent, the fixed
    /// chain of ten thousand and up that the DAW has.
    #[serde(default, rename = "effectChain")]
    pub effect_chain: Option<Vec<String>>,
}

/// The four macros of a patch: their values (0 to 1) and their routes.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct MacroState {
    #[serde(default, deserialize_with = "null_is_empty")]
    pub values: Vec<f32>,
    #[serde(default, deserialize_with = "null_is_empty")]
    pub routes: Vec<MacroRoute>,
    /// The parameters of effects the macros move ([`macro_effects_of`] reads them).
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub effects: serde_json::Value,
}

/// A macro moving a parameter of an effect: `param` is at `ends[0]` with the macro at 0 and at
/// `ends[1]` with it at 1, along the parameter's own curve between them.
#[derive(Debug, Clone, PartialEq)]
pub struct MacroEffect {
    pub macro_index: usize,
    /// The effect's id, `"10002"`.
    pub target_id: String,
    pub param: String,
    pub ends: [f32; 2],
}

/// The routes of a patch's `macros.effects`: `[{"macroIndex", "targetId", "param", "from", "to"}]`.
/// What is none is left out, and a parameter belongs to the last macro that names it.
pub fn macro_effects_of(list: &serde_json::Value) -> Vec<MacroEffect> {
    let mut routes: Vec<MacroEffect> = Vec::new();
    for entry in list.as_array().into_iter().flatten() {
        let end = |key: &str| {
            let value = entry[key].as_f64()? as f32;
            value.is_finite().then_some(value)
        };
        let read = || {
            Some(MacroEffect {
                macro_index: entry["macroIndex"].as_u64().filter(|m| *m < 4)? as usize,
                target_id: entry["targetId"].as_str()?.to_string(),
                param: entry["param"].as_str()?.to_string(),
                ends: [end("from")?, end("to")?],
            })
        };
        let Some(route) = read() else { continue };
        routes.retain(|r| (&r.target_id, &r.param) != (&route.target_id, &route.param));
        routes.push(route);
    }
    routes
}

/// A macro driving one input of a node, as the DAW's `connect_macro` does.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MacroRoute {
    #[serde(rename = "macroIndex")]
    pub macro_index: usize,
    #[serde(rename = "targetId")]
    pub target_id: String,
    #[serde(rename = "targetPort", default)]
    pub target_port: u32,
    #[serde(default)]
    pub amount: f32,
    /// Additive (2) when absent, as the DAW has it.
    #[serde(rename = "modulationType", default = "additive_modulation")]
    pub modulation_type: i32,
    #[serde(rename = "modulationTransformation", default)]
    pub modulation_transform: i32,
}

/// A number, or nothing for anything else: a setting no patch should fail over.
fn number_or_none<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<f64>, D::Error> {
    Ok(serde_json::Value::deserialize(deserializer)?.as_f64())
}

fn additive_modulation() -> i32 {
    2
}

fn null_is_empty<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default, rename = "voiceCount")]
    pub voice_count: Option<usize>,
    #[serde(default, rename = "canonicalVoice")]
    pub canonical_voice: Option<VoiceLayout>,
    #[serde(default)]
    pub voices: Vec<VoiceLayout>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct VoiceLayout {
    pub id: usize,
    #[serde(default)]
    pub nodes: HashMap<String, Vec<PatchNode>>,
    #[serde(default)]
    pub connections: Vec<PatchConnection>,
}

/// The most voices a patch gets by its own word, four times what an editor
/// allows: a file that asks for a million must not take the memory for them.
pub const MAX_PATCH_VOICES: usize = 64;

impl Layout {
    /// Returns the declared voice count, falling back to legacy serialized voices
    /// or to 1 if we have a canonical voice but no explicit count; at most
    /// [`MAX_PATCH_VOICES`].
    pub fn resolved_voice_count(&self) -> usize {
        self.declared_voice_count().min(MAX_PATCH_VOICES)
    }

    fn declared_voice_count(&self) -> usize {
        if let Some(count) = self.voice_count {
            if count > 0 {
                return count;
            }
        }

        if !self.voices.is_empty() {
            return self.voices.len();
        }

        if self.canonical_voice.is_some() {
            return 1;
        }

        0
    }

    /// Returns the canonical voice layout, falling back to the first legacy voice.
    pub fn canonical_voice(&self) -> Option<&VoiceLayout> {
        if let Some(ref canonical) = self.canonical_voice {
            return Some(canonical);
        }
        self.voices.first()
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PatchNode {
    pub id: String,
    #[serde(rename = "type")]
    pub node_type: String,
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PatchConnection {
    #[serde(rename = "fromId")]
    pub from_id: String,
    #[serde(rename = "toId")]
    pub to_id: String,
    /// The output port of the source node, a `PortId` number. Patches from
    /// before it existed have none, and take the node's first output.
    #[serde(rename = "fromPort", default, skip_serializing_if = "Option::is_none")]
    pub from_port: Option<u32>,
    pub target: u32,
    pub amount: f32,
    #[serde(rename = "modulationType")]
    pub modulation_type: i32,
    #[serde(rename = "modulationTransformation")]
    pub modulation_transform: i32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct LfoState {
    #[serde(rename = "id")]
    pub lfo_id: String,
    pub frequency: f32,
    #[serde(rename = "phaseOffset")]
    pub phase_offset: f32,
    pub waveform: u8,
    #[serde(rename = "useAbsolute")]
    pub use_absolute: bool,
    #[serde(rename = "useNormalized")]
    pub use_normalized: bool,
    #[serde(rename = "triggerMode")]
    pub trigger_mode: u8,
    pub gain: f32,
    pub active: bool,
    #[serde(rename = "loopMode")]
    pub loop_mode: usize,
    #[serde(rename = "loopStart")]
    pub loop_start: f32,
    #[serde(rename = "loopEnd")]
    pub loop_end: f32,
    /// Seconds from the gate until the LFO begins, and until it is all there.
    #[serde(default)]
    pub delay: f32,
    #[serde(default)]
    pub fade: f32,
    /// How far apart the voices' phases are, 0 to 1 of a cycle.
    #[serde(default, rename = "phaseSpread")]
    pub phase_spread: f32,
    /// A cycle lasts a note value ([`NOTE_VALUES`](crate::beat::NOTE_VALUES)) of the song, in the
    /// place of the frequency.
    #[serde(default)]
    pub tempo_sync: bool,
    #[serde(default = "a_whole_note")]
    pub division: usize,
}

fn a_whole_note() -> usize {
    crate::beat::WHOLE
}

impl LfoState {
    /// The note value of a cycle, if it has one.
    pub fn note_value(&self) -> Option<usize> {
        self.tempo_sync.then_some(self.division)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct FilterState {
    pub id: String,
    pub cutoff: f32,
    pub resonance: f32,
    #[serde(rename = "keytracking")]
    pub key_tracking: f32,
    #[serde(rename = "comb_frequency")]
    pub comb_frequency: f32,
    #[serde(rename = "comb_dampening")]
    pub comb_dampening: f32,
    pub oversampling: u32,
    pub gain: f32,
    #[serde(rename = "filter_type")]
    pub filter_type: i32,
    #[serde(rename = "filter_slope")]
    pub filter_slope: FilterSlope,
    /// Off, the sound passes as it is.
    #[serde(default = "switched_on")]
    pub active: bool,
    /// How far the ladder is overdriven, 0 to 1.
    #[serde(default)]
    pub drive: f32,
    /// 1 is [`FilterResponse::Exact`](crate::nodes::FilterResponse::Exact).
    #[serde(default)]
    pub response: u8,
}

fn switched_on() -> bool {
    true
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SamplerState {
    pub id: String,
    pub frequency: f32,
    pub gain: f32,
    #[serde(rename = "loopMode")]
    pub loop_mode: u8,
    #[serde(rename = "loopStart")]
    pub loop_start: f32,
    #[serde(rename = "loopEnd")]
    pub loop_end: f32,
    #[serde(rename = "sampleLength", default)]
    pub sample_length: f32,
    #[serde(rename = "rootNote")]
    pub root_note: f32,
    #[serde(rename = "triggerMode")]
    pub trigger_mode: u8,
    #[serde(default)]
    pub active: bool,
    #[serde(rename = "sampleRate", default)]
    pub sample_rate: f32,
    #[serde(default)]
    pub channels: u32,
    #[serde(rename = "fileName", default)]
    pub file_name: Option<String>,
    /// The tuning as the DAW keeps it: octaves, semitones and cents, and their
    /// sum in cents. The engine plays `frequency`, which follows from them.
    #[serde(default)]
    pub detune_oct: f32,
    #[serde(default)]
    pub detune_semi: f32,
    #[serde(default)]
    pub detune_cents: f32,
    #[serde(default)]
    pub detune: f32,
    /// 0 the classic sound, 1 the sinc one (see [`Sampler::set_quality`](crate::nodes::Sampler::set_quality)).
    #[serde(default)]
    pub quality: u8,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ConvolverState {
    pub id: String,
    #[serde(rename = "wetMix")]
    pub wet_mix: f32,
    pub active: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DelayState {
    pub id: String,
    #[serde(rename = "delayMs")]
    pub delay_ms: f32,
    pub feedback: f32,
    #[serde(rename = "wetMix")]
    pub wet_mix: f32,
    pub active: bool,
    /// The time is a note value ([`NOTE_VALUES`](crate::beat::NOTE_VALUES)) of the song.
    #[serde(default)]
    pub tempo_sync: bool,
    #[serde(default = "a_dotted_eighth")]
    pub division: usize,
}

fn a_dotted_eighth() -> usize {
    crate::beat::DOTTED_EIGHTH
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ChorusState {
    pub id: String,
    pub active: bool,
    #[serde(rename = "baseDelayMs")]
    pub base_delay_ms: f32,
    #[serde(rename = "depthMs")]
    pub depth_ms: f32,
    #[serde(rename = "lfoRateHz")]
    pub lfo_rate_hz: f32,
    pub feedback: f32,
    #[serde(rename = "feedback_filter")]
    pub feedback_filter: f32,
    pub mix: f32,
    #[serde(rename = "stereoPhaseOffsetDeg")]
    pub stereo_phase_offset_deg: f32,
    /// 0: classic, 1: clean.
    #[serde(default)]
    pub mode: u8,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CompressorState {
    pub id: String,
    pub active: bool,
    #[serde(rename = "thresholdDb")]
    pub threshold_db: f32,
    pub ratio: f32,
    #[serde(rename = "attackMs")]
    pub attack_ms: f32,
    #[serde(rename = "releaseMs")]
    pub release_ms: f32,
    #[serde(rename = "makeupGainDb")]
    pub makeup_gain_db: f32,
    pub mix: f32,
    /// 0: classic, 1: smooth.
    #[serde(default)]
    pub mode: u8,
}

/// The limiter's settings. A patch from before it had any plays the classic one, always
/// on, at -0.5 dB and 50 ms.
#[derive(Debug, Serialize, Deserialize)]
pub struct LimiterState {
    pub id: String,
    pub active: bool,
    #[serde(rename = "ceilingDb")]
    pub ceiling_db: f32,
    #[serde(rename = "releaseMs")]
    pub release_ms: f32,
    /// 0: classic, 1: brickwall, 2: true peak.
    #[serde(default)]
    pub mode: u8,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SaturationState {
    pub id: String,
    pub active: bool,
    pub drive: f32,
    pub mix: f32,
    /// How many times the sample rate it runs at: 2 is twice, less is once.
    #[serde(default)]
    pub oversampling: u32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BitcrusherState {
    pub id: String,
    pub active: bool,
    pub bits: u8,
    #[serde(rename = "downsampleFactor")]
    pub downsample_factor: usize,
    pub mix: f32,
    /// 1 has a step at zero, 0 has none.
    #[serde(default)]
    pub quantizer: u8,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ReverbState {
    pub id: String,
    pub active: bool,
    #[serde(rename = "room_size")]
    pub room_size: f32,
    pub damp: f32,
    pub wet: f32,
    pub dry: f32,
    pub width: f32,
    /// Whether the damping sounds the same at every sample rate.
    #[serde(default)]
    pub rate_free: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct NoiseState {
    #[serde(rename = "noiseType")]
    pub noise_type: u8,
    pub cutoff: f32,
    pub gain: f32,
    #[serde(rename = "is_enabled")]
    pub is_enabled: bool,
    /// 0 the classic sound, 1 the clean one, where `cutoff` runs from 20 Hz to open
    /// (see [`NoiseGenerator`](crate::nodes::NoiseGenerator)).
    #[serde(default)]
    pub quality: u8,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct VelocityState {
    pub sensitivity: f32,
    pub randomize: f32,
    pub active: bool,
    /// What the sensitivity does: `RESPONSE_CLASSIC` or `RESPONSE_NATURAL`.
    #[serde(default)]
    pub response: u8,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct GlideState {
    #[serde(rename = "id")]
    pub glide_id: String,
    #[serde(rename = "time", default)]
    pub time: f32,
    #[serde(rename = "riseTime", default, skip_serializing_if = "Option::is_none")]
    pub rise_time: Option<f32>,
    #[serde(rename = "fallTime", default, skip_serializing_if = "Option::is_none")]
    pub fall_time: Option<f32>,
    #[serde(default)]
    pub active: bool,
    /// How it glides: `GLIDE_CLASSIC`, `GLIDE_FIXED_TIME` or `GLIDE_FIXED_RATE`.
    #[serde(default)]
    pub mode: u8,
    /// Only a note played while the last one is held glides.
    #[serde(default = "yes")]
    pub legato: bool,
}

fn yes() -> bool {
    true
}

impl GlideState {
    /// Returns the single glide time, falling back to legacy rise/fall fields if necessary.
    pub fn resolved_time(&self) -> f32 {
        // If a modern time value is present (including 0.0), prefer it.
        if self.rise_time.is_none() && self.fall_time.is_none() {
            return self.time;
        }

        // Legacy patches may contain rise/fall without the unified time field.
        if self.time == 0.0 {
            return self
                .rise_time
                .unwrap_or(0.0)
                .max(self.fall_time.unwrap_or(0.0));
        }

        self.time
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AudioAsset {
    pub id: String,
    #[serde(rename = "type")]
    pub asset_type: AudioAssetType,
    #[serde(rename = "base64Data")]
    pub base64_data: String,
    #[serde(rename = "sampleRate")]
    pub sample_rate: f32,
    pub channels: u32,
    #[serde(rename = "rootNote", default)]
    pub root_note: Option<f32>,
    #[serde(rename = "fileName", default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub duration: Option<f32>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AudioAssetType {
    Sample,
    ImpulseResponse,
    Wavetable,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connection_keeps_its_from_port_and_skips_a_missing_one() {
        let named: PatchConnection = serde_json::from_str(
            r#"{"fromId":"a","toId":"b","fromPort":5,"target":0,"amount":1,
                "modulationType":2,"modulationTransformation":0}"#,
        )
        .unwrap();
        assert_eq!(named.from_port, Some(5));
        assert!(serde_json::to_string(&named)
            .unwrap()
            .contains("\"fromPort\":5"));

        let old: PatchConnection = serde_json::from_str(
            r#"{"fromId":"a","toId":"b","target":0,"amount":1,
                "modulationType":2,"modulationTransformation":0}"#,
        )
        .unwrap();
        assert_eq!(old.from_port, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("fromPort"));
    }
}
