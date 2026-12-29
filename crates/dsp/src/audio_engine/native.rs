use crate::audio_engine::patch::LimiterState;
use crate::audio_engine::patch::{
    AudioAsset, BitcrusherState, ChorusState, CompressorState, DelayState, FilterState, GlideState,
    LfoState, NoiseState, PatchFile, PatchNode, ReverbState, SamplerState, SaturationState,
    SynthState, VelocityState, VoiceLayout as PatchVoiceLayout,
};
use crate::audio_engine::patch_loader::{
    check_size, effect_chain, for_each_node_in_creation_order, is_effect_id,
};
use crate::audio_engine::patch_loader::{
    filter_type_from_i32, find_node_id, parse_audio_asset_id, parse_node_id, source_port,
};
use crate::audio_engine::wav_decode::{decode_wav, impulse_from_wav};
use crate::automation::AutomationFrame;
use crate::beat::{Beat, BeatClock};
use crate::biquad::FilterType;
use crate::effect_stack::EffectStack;
use crate::graph::{Connection, ModulationTransformation, ModulationType};
use crate::impulse_generator::ImpulseResponseGenerator;
use crate::modules::ModuleNode;
use crate::nodes::morph_wavetable::WavetableSynthBank;
use crate::nodes::LimiterMode;
use crate::nodes::{
    AnalogOscillator, AnalogOscillatorStateUpdate, ArpeggiatorGenerator, Bitcrusher, Chorus,
    Compressor, Convolver, Delay, Envelope, EnvelopeConfig, FilterCollection, FilterResponse,
    FilterSlope, Freeverb, GateMixer, Glide, GlobalFrequencyNode, GlobalVelocityNode, Lfo,
    LfoLoopMode, LfoRetriggerMode, LfoWaveform, Limiter, Mixer, NoiseGenerator, NoiseType,
    NoiseUpdate, OscillatorTone, SampleData, Sampler, SamplerLoopMode, SamplerTriggerMode,
    Saturation, Waveform, WavetableBank, WavetableOscillator, WavetableOscillatorStateUpdate,
};
use crate::phrase::Phrases;
use crate::traits::{AudioNode, PortId};
use crate::voice::Voice;
use crate::NodeId;
use base64::engine::general_purpose::STANDARD as BASE64_ENGINE;
use base64::Engine as _;
use cubed_simd::fast;
use rustc_hash::FxHashMap;
use std::{cell::RefCell, rc::Rc, sync::Arc};
use uuid::Uuid;

use super::oversample::{self, Decimator, Oversampler, VoiceBlock};

mod between;
mod input;
mod live;
mod macro_effects;
pub use between::BetweenVoices;
pub use live::EditError;

const DEFAULT_NUM_VOICES: usize = 8;

/// A sampler's sound until a sample is loaded: half a second of a 220 Hz
/// sine, as in the wasm engine.
fn default_sampler_data(sample_rate: f32) -> Vec<f32> {
    let frames = (sample_rate * 0.5).max(1.0) as usize;
    (0..frames)
        .map(|n| (2.0 * std::f32::consts::PI * 220.0 * n as f32 / sample_rate).sin())
        .collect()
}
const DEFAULT_BLOCK_SIZE: usize = 128;
const MACRO_COUNT: usize = 4;
pub const EFFECT_NODE_ID_OFFSET: usize = 10_000;

pub struct AudioEngine {
    voices: Vec<Voice>,
    sample_rate: f32,
    /// The rate the voices run at: `sample_rate`, or a multiple of it.
    voice_rate: f32,
    /// The voices' way down from `voice_rate`, when it is a multiple.
    oversampler: Option<Oversampler>,
    num_voices: usize,
    wavetable_synthbank: Rc<RefCell<WavetableSynthBank>>,
    wavetable_banks: Arc<FxHashMap<Waveform, Arc<WavetableBank>>>,
    effect_stack: EffectStack,
    /// The patch id of each effect in the stack, in step with it (`10000 +
    /// index` for the DAW's fixed chain).
    effect_ids: Vec<usize>,
    ir_generator: ImpulseResponseGenerator,
    cpu_time_accum: f64,
    audio_time_accum: f64,
    last_cpu_usage: f32,
    block_size: usize,
    mix_left: Vec<f32>,
    mix_right: Vec<f32>,
    voice_left: Vec<f32>,
    voice_right: Vec<f32>,
    effect_left: Vec<f32>,
    effect_right: Vec<f32>,
    /// Each sampler's sample, shared by its node in every voice.
    sampler_data: FxHashMap<NodeId, Rc<RefCell<SampleData>>>,
    /// The patch's macro values (0 to 1); the host puts them in its frames
    /// (`fill_macro_values`).
    macro_values: [f32; MACRO_COUNT],
    /// The patch's output gain, which the host applies as the master gain.
    instrument_gain: f32,
    /// Edits in flight and the typed state they act on (see `live`).
    live: live::Live,
    /// The effect chain is skipped (a synth being warmed up has no use for it
    /// until its tails matter).
    effects_bypassed: bool,
    /// What each voice contributes to the mix, for a host that wants to show
    /// or meter it (`enable_voice_taps`); `None` costs the mix nothing.
    taps: Option<VoiceTaps>,
    /// Where the song's beat is, and what the host said of it for the next block.
    clock: BeatClock,
    told: Option<Beat>,
    /// Which of the voices' notes follow each other.
    phrases: Phrases,
    /// The sound from outside, in a patch that has a node for it.
    input: Option<input::Input>,
    /// The parameters of effects that macros move.
    macro_effects: macro_effects::MacroEffects,
}

/// Per-voice measurements of the last block, taken in the mix loop: after the
/// voice's gain and before the effects.
struct VoiceTaps {
    /// The largest `|left|` or `|right|` of each voice.
    peaks: Vec<f32>,
    /// Each voice's mono mix `(left + right) / 2`, `block_size` samples per
    /// voice, written only while `capturing`.
    capture: Vec<f32>,
    capturing: bool,
    /// Of an engine with oversampled voices: a block of one voice's mono mix at
    /// their rate, and each voice's way down, the same as the mix takes, so a
    /// capture stays in step with what is heard.
    above: Vec<f32>,
    down: Vec<Decimator>,
}

impl VoiceTaps {
    fn new(voices: usize, block_size: usize, factor: usize) -> Self {
        let mut taps = Self {
            peaks: Vec::new(),
            capture: Vec::new(),
            capturing: false,
            above: Vec::new(),
            down: Vec::new(),
        };
        taps.resize(voices, block_size, factor);
        taps
    }

    /// Room for these voices, all silent.
    fn resize(&mut self, voices: usize, block_size: usize, factor: usize) {
        self.peaks.clear();
        self.peaks.resize(voices, 0.0);
        self.capture.clear();
        self.capture.resize(voices * block_size, 0.0);
        self.above.clear();
        self.down.clear();
        if factor > 1 {
            self.above.resize(factor * block_size, 0.0);
            self.down
                .resize_with(voices, || Decimator::new(factor, block_size));
        }
    }

    /// A block in which voice `i` made no sound.
    fn rest(&mut self, i: usize, block_len: usize) {
        if let Some(peak) = self.peaks.get_mut(i) {
            *peak = 0.0;
        }
        if !self.capturing {
            return;
        }
        let Some(capture) = self.capture.get_mut(i * block_len..(i + 1) * block_len) else {
            return;
        };
        match self.down.get_mut(i) {
            Some(down) => {
                self.above.fill(0.0);
                down.process(&self.above, capture, false);
            }
            None => capture.fill(0.0),
        }
    }
}

/// Adds one voice's block to the mix with its gain, and takes the taps: the
/// slow path of the engine's mix loop, used only when the voice has a gain lane
/// or the engine has taps (otherwise the loop stays the DAW's own). A voice's
/// products `left * gain` are the very numbers the plain loop adds, so the mix
/// is bit for bit the same with the taps on.
fn mix_voice(
    mix: (&mut [f32], &mut [f32]),
    voice: (&[f32], &[f32]),
    gain: f32,
    lane: Option<&[f32]>,
    peak: Option<&mut f32>,
    mut capture: Option<&mut [f32]>,
) {
    let (mix_left, mix_right) = mix;
    let (voice_left, voice_right) = voice;
    if let (Some(lane), None) = (lane, &capture) {
        let left = add_side(mix_left, voice_left, lane);
        let right = add_side(mix_right, voice_right, lane);
        if let Some(peak) = peak {
            *peak = left.max(right);
        }
        return;
    }
    let mut loudest = 0.0_f32;
    for (sample, (&left, &right)) in voice_left.iter().zip(voice_right).enumerate() {
        let gain = lane.map_or(gain, |lane| lane[sample]);
        let (left, right) = (left * gain, right * gain);
        mix_left[sample] += left;
        mix_right[sample] += right;
        loudest = loudest.max(left.abs()).max(right.abs());
        if let Some(capture) = capture.as_deref_mut() {
            capture[sample] = (left + right) * 0.5;
        }
    }
    if let Some(peak) = peak {
        *peak = loudest;
    }
}

/// Adds one side of a voice's block to the mix, every sample with its own gain, and returns the
/// loudest it added. In eight lanes, as a fold over all samples is no vector loop.
fn add_side(mix: &mut [f32], voice: &[f32], lane: &[f32]) -> f32 {
    let add = |loudest: &mut f32, mix: &mut f32, x: f32| {
        *mix += x;
        *loudest = fast::max(x.abs(), *loudest);
    };
    let mut loudest = [0.0f32; 8];
    let (mixes, mix) = mix.as_chunks_mut::<8>();
    let (voices, voice) = voice.as_chunks::<8>();
    let (gains, lane) = lane.as_chunks::<8>();
    for ((mix, voice), gain) in mixes.iter_mut().zip(voices).zip(gains) {
        for i in 0..8 {
            add(&mut loudest[i], &mut mix[i], voice[i] * gain[i]);
        }
    }
    for ((mix, voice), gain) in mix.iter_mut().zip(voice).zip(lane) {
        add(&mut loudest[0], mix, voice * gain);
    }
    loudest.into_iter().fold(0.0, |a, b| fast::max(b, a))
}

/// The most a gate is at in a block. In four lanes, as a fold over all samples is no vector loop.
fn highest(gate: &[f32]) -> f32 {
    let mut most = [0.0f32; 4];
    let (fours, rest) = gate.as_chunks::<4>();
    for four in fours {
        for (most, x) in most.iter_mut().zip(four) {
            *most = fast::max(*x, *most);
        }
    }
    (most.iter().chain(rest)).fold(0.0, |most, x| fast::max(*x, most))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WasmNoiseType {
    White,
    Pink,
    Brownian,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WasmModulationType {
    VCA,
    Bipolar,
    Additive,
}

#[derive(Debug, Clone, Copy)]
pub struct NoiseUpdateParams {
    pub noise_type: WasmNoiseType,
    pub cutoff: f32,
    pub gain: f32,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct LfoUpdateParams {
    pub lfo_id: usize,
    pub frequency: f32,
    pub phase_offset: f32,
    pub waveform: u8,
    pub use_absolute: bool,
    pub use_normalized: bool,
    pub trigger_mode: u8,
    pub gain: f32,
    pub active: bool,
    pub loop_mode: usize,
    pub loop_start: f32,
    pub loop_end: f32,
}

impl AudioEngine {
    pub fn new(sample_rate: f32, num_voices: usize) -> Self {
        Self::new_with_block_size(sample_rate, num_voices, DEFAULT_BLOCK_SIZE)
    }

    pub fn new_with_block_size(sample_rate: f32, num_voices: usize, block_size: usize) -> Self {
        Self::build(sample_rate, num_voices, block_size, true)
    }

    /// An engine with `num_voices` empty voices and no effects at all, for a
    /// host that loads a patch next (`init_with_patch`, `init_with_patch_voices`):
    /// `new_with_block_size` builds the DAW's default effect stack, 1.1 MB (most of
    /// it a two second delay line; `examples/native_cost.rs`), only for that patch
    /// to replace it. Until a patch is loaded
    /// this engine is silent. The effects the patch loads are the ones
    /// `new_with_block_size` would end up with, but a random impulse response
    /// is drawn from [`seed`](crate::seed) once less, so the two constructors
    /// do not give the same bytes under the same `with_deterministic` seed.
    pub fn new_empty(sample_rate: f32, num_voices: usize, block_size: usize) -> Self {
        Self::build(sample_rate, num_voices, block_size, false)
    }

    /// [`new_empty`](Self::new_empty) for a host that used to build the effects
    /// for nothing with `new_with_block_size` and must keep its bytes under a
    /// `with_deterministic` seed: what comes next is seeded as if it still did.
    pub fn new_for_patch(sample_rate: f32, num_voices: usize, block_size: usize) -> Self {
        /// The seed of the one random thing in that stack, the convolver's plate
        /// (`tests/engine_build.rs` holds the two together).
        const PLATE_SEED_BYTES: usize = 32;
        let engine = Self::build(sample_rate, num_voices, block_size, false);
        crate::seed::skip_deterministic(PLATE_SEED_BYTES);
        engine
    }

    fn build(
        sample_rate: f32,
        num_voices: usize,
        block_size: usize,
        default_effects: bool,
    ) -> Self {
        let block_size = block_size.max(1);
        let initial_voice_count = if num_voices == 0 {
            DEFAULT_NUM_VOICES
        } else {
            num_voices
        };

        let mut engine = Self {
            voices: Vec::new(),
            sample_rate,
            voice_rate: sample_rate,
            oversampler: None,
            num_voices: initial_voice_count,
            wavetable_synthbank: Rc::new(RefCell::new(WavetableSynthBank::new(sample_rate))),
            wavetable_banks: crate::nodes::basic_banks(sample_rate),
            effect_stack: EffectStack::new(block_size),
            effect_ids: Vec::new(),
            ir_generator: ImpulseResponseGenerator::new(sample_rate),
            cpu_time_accum: 0.0,
            audio_time_accum: 0.0,
            last_cpu_usage: 0.0,
            block_size,
            mix_left: vec![0.0; block_size],
            mix_right: vec![0.0; block_size],
            voice_left: vec![0.0; block_size],
            voice_right: vec![0.0; block_size],
            effect_left: vec![0.0; block_size],
            effect_right: vec![0.0; block_size],
            sampler_data: FxHashMap::default(),
            macro_values: [0.0; MACRO_COUNT],
            instrument_gain: 1.0,
            live: live::Live::new(),
            effects_bypassed: false,
            taps: None,
            clock: BeatClock::new(sample_rate),
            told: None,
            phrases: Phrases::default(),
            input: None,
            macro_effects: macro_effects::MacroEffects::default(),
        };
        engine.init_inner(sample_rate, initial_voice_count, default_effects);
        engine
    }

    pub fn init(&mut self, sample_rate: f32, num_voices: usize) {
        self.init_inner(sample_rate, num_voices, true);
    }

    fn init_inner(&mut self, sample_rate: f32, num_voices: usize, default_effects: bool) {
        let voice_count = if num_voices == 0 {
            DEFAULT_NUM_VOICES
        } else {
            num_voices
        };

        self.sample_rate = sample_rate;
        self.set_oversampling(1);
        self.num_voices = voice_count;
        self.macro_values = [0.0; MACRO_COUNT];
        self.instrument_gain = 1.0;
        self.live = live::Live::new();
        self.voices = (0..voice_count)
            .map(|id| Voice::new(id, self.block_size))
            .collect();
        self.resize_voice_taps();
        self.phrases = Phrases::new(self.voices.len());
        self.find_input();

        self.effect_stack = EffectStack::new(self.block_size);
        self.ir_generator = ImpulseResponseGenerator::new(sample_rate);
        self.effect_ids.clear();
        if default_effects {
            for (slot, spec) in crate::catalog::DEFAULT_CHAIN.iter().enumerate() {
                self.add_default_effect(crate::catalog::EFFECT_ID_BASE + slot, spec.type_name);
            }
        }

        // Voice graphs own global frequency/velocity/gate nodes; effects remain
        // separate. `init` only needs to rebuild the shared effect chain.
    }

    /// Puts the voices, which must be built after this, at the rate a patch that
    /// asks for `requested` times gets on this device.
    fn set_oversampling(&mut self, requested: usize) {
        let factor = oversample::factor_at(requested, self.sample_rate);
        self.oversampler = Oversampler::new(factor, self.block_size);
        let voice_rate = self.sample_rate * factor as f32;
        if voice_rate != self.voice_rate {
            self.voice_rate = voice_rate;
            self.wavetable_banks = crate::nodes::basic_banks(voice_rate);
            self.wavetable_synthbank = Rc::new(RefCell::new(WavetableSynthBank::new(voice_rate)));
        }
    }

    /// How many times the device's rate the voices run at: the patch's
    /// `oversampling`, or less where the device's rate is high enough by itself
    /// (2 takes the voices to 88.2 kHz or more, 4 to 176.4 kHz).
    pub fn oversampling(&self) -> usize {
        self.oversampler.as_ref().map_or(1, Oversampler::factor)
    }

    /// How many frames after its gate an oversampled patch's note comes out, on
    /// top of what the patch itself takes: 23 at 2x, 26 at 4x (half a
    /// millisecond), 0 without. The effects and the taps are behind it too.
    pub fn voice_latency_frames(&self) -> usize {
        oversample::latency(self.oversampling())
    }

    pub fn init_with_patch(&mut self, patch_json: &str) -> Result<usize, String> {
        self.init_with_patch_inner(patch_json, None)
    }

    /// [`init_with_patch`](Self::init_with_patch) with `voices` voices instead
    /// of the patch's own count (its `voiceCount`, else its serialised voices,
    /// else 1): a host that plays the patch with more or fewer voices than the
    /// DAW would, or that keeps a spare one for previews. Every voice gets the
    /// patch's nodes, macro routes and live state, as in `init_with_patch`.
    /// Returns the number of voices built; 0 is an error.
    pub fn init_with_patch_voices(
        &mut self,
        patch_json: &str,
        voices: usize,
    ) -> Result<usize, String> {
        self.init_with_patch_inner(patch_json, Some(voices))
    }

    fn init_with_patch_inner(
        &mut self,
        patch_json: &str,
        voices: Option<usize>,
    ) -> Result<usize, String> {
        let mut patch: PatchFile = serde_json::from_str(patch_json)
            .map_err(|e| format!("Failed to parse patch JSON: {}", e))?;

        if let Some(canonical) = patch.synth_state.layout.canonical_voice.as_mut() {
            let has_glide = canonical
                .nodes
                .get("glide")
                .map(|v| !v.is_empty())
                .unwrap_or(false);
            if !has_glide {
                let new_id = NodeId::new().0.to_string();
                canonical
                    .nodes
                    .entry("glide".to_string())
                    .or_default()
                    .push(PatchNode {
                        id: new_id.clone(),
                        node_type: "glide".to_string(),
                        name: "Glide".to_string(),
                    });
                patch
                    .synth_state
                    .glides
                    .entry(new_id.clone())
                    .or_insert(GlideState {
                        glide_id: new_id,
                        time: 0.0,
                        rise_time: None,
                        fall_time: None,
                        active: false,
                        mode: crate::nodes::GLIDE_CLASSIC,
                        legato: true,
                    });
            }
        }

        let layout = &patch.synth_state.layout;
        // One voice plays what comes in from outside: several would each add all of it.
        let listens = (layout.canonical_voice())
            .and_then(|voice| voice.nodes.get(crate::modules::HEARS))
            .is_some_and(|nodes| !nodes.is_empty());
        let own = if listens { 1 } else { usize::MAX };
        let voice_count = voices.unwrap_or_else(|| layout.resolved_voice_count().min(own));
        if voice_count == 0 {
            return Err("Patch contains no voices".to_string());
        }
        check_size(&patch.synth_state, voice_count)?;

        self.num_voices = voice_count;
        self.set_oversampling(oversample::sanitize(patch.synth_state.oversampling));
        self.voices = (0..voice_count)
            .map(|id| Voice::new_empty(id, self.block_size))
            .collect();
        self.resize_voice_taps();
        self.phrases = Phrases::new(self.voices.len());

        self.effect_stack = EffectStack::new(self.block_size);
        self.ir_generator = ImpulseResponseGenerator::new(self.sample_rate);
        self.effect_ids.clear();
        for (id, type_name) in effect_chain(&patch.synth_state) {
            self.add_default_effect(id, type_name);
        }

        let canonical_voice = layout
            .canonical_voice()
            .ok_or_else(|| "Patch layout missing voice data".to_string())?;

        for voice in &mut self.voices {
            voice.graph.begin_edit();
        }
        let built = self.build_voices(&patch, canonical_voice);
        for voice in &mut self.voices {
            voice.graph.end_edit();
        }
        built?;
        self.build_live(patch);
        self.find_input();

        Ok(voice_count)
    }

    /// Fills the empty voices with the patch's nodes, connections and settings.
    fn build_voices(
        &mut self,
        patch: &PatchFile,
        canonical_voice: &PatchVoiceLayout,
    ) -> Result<(), String> {
        self.build_nodes_from_canonical_voice(canonical_voice)?;
        self.connect_from_canonical_voice(canonical_voice)?;
        self.apply_patch_states(patch, canonical_voice)?;
        self.import_audio_assets(&patch.audio_assets)?;
        // A sample comes with its own `SampleData`, which has not got the node's root note yet.
        for sampler in patch.synth_state.samplers.values() {
            self.apply_sampler_state(sampler)?;
        }
        self.apply_patch_macros(&patch.synth_state);
        Ok(())
    }

    /// The patch's macro values and routes, and its output gain, as the DAW
    /// applies them: each route is `connect_macro` on every voice.
    fn apply_patch_macros(&mut self, synth: &SynthState) {
        self.macro_values = [0.0; MACRO_COUNT];
        self.instrument_gain = synth
            .instrument_gain
            .filter(|gain| gain.is_finite())
            .map_or(1.0, |gain| gain.clamp(0.0, 2.0));
        let Some(macros) = &synth.macros else { return };
        for (slot, value) in self.macro_values.iter_mut().zip(&macros.values) {
            if value.is_finite() {
                *slot = value.clamp(0.0, 1.0);
            }
        }
        for route in &macros.routes {
            // A route the DAW would refuse (no such node, no such port, an
            // effect) is left out, as a broken one leaves the rest alone.
            let Ok(target) = parse_node_id(&route.target_id) else {
                continue;
            };
            let Some(port) = PortId::try_from_u32(route.target_port) else {
                continue;
            };
            for voice_index in 0..self.voices.len() {
                if self.voices[voice_index].graph.get_node(target).is_none() {
                    break;
                }
                let result = self.connect_macro(
                    voice_index,
                    route.macro_index,
                    target,
                    port,
                    route.amount,
                    ModulationType::from_i32(route.modulation_type),
                    ModulationTransformation::from_i32(route.modulation_transform),
                );
                if let Err(err) = result {
                    eprintln!("Skipped a macro route: {err}");
                    break;
                }
            }
        }
    }

    /// Routes macro `macro_index` of one voice into `target_port` of a node, as
    /// the DAW does: a route the macro already has to that input is replaced,
    /// and an `amount` of 0 or less only removes it.
    pub fn connect_macro(
        &mut self,
        voice_index: usize,
        macro_index: usize,
        target_node: NodeId,
        target_port: PortId,
        amount: f32,
        modulation_type: ModulationType,
        modulation_transform: ModulationTransformation,
    ) -> Result<(), String> {
        if macro_index >= MACRO_COUNT {
            return Err(format!("Invalid macro index: {macro_index}"));
        }
        let voice = self
            .voices
            .get_mut(voice_index)
            .ok_or_else(|| "Invalid voice index".to_string())?;
        let _ = voice.remove_macro_route(macro_index, target_node, target_port);
        if amount <= 0.0 {
            return Ok(());
        }
        voice.add_macro_modulation(
            macro_index,
            target_node,
            target_port,
            amount,
            modulation_type,
            modulation_transform,
        )
    }

    /// The patch's macro values (0 to 1).
    pub fn macro_values(&self) -> [f32; MACRO_COUNT] {
        self.macro_values
    }

    /// Sets a macro's value (0 to 1) for later `fill_macro_values`.
    pub fn set_macro_value(&mut self, index: usize, value: f32) {
        if let Some(slot) = self.macro_values.get_mut(index) {
            if value.is_finite() {
                *slot = value.clamp(0.0, 1.0);
            }
        }
    }

    /// The patch's output gain (`instrumentGain`; 1 when it has none): the host
    /// plays the engine through it as the master gain.
    pub fn instrument_gain(&self) -> f32 {
        self.instrument_gain
    }

    /// Starts measuring each voice's contribution to the mix, block by block:
    /// [`voice_peaks`](Self::voice_peaks) from then on, and
    /// [`voice_capture`](Self::voice_capture) once
    /// [`set_voice_capture`](Self::set_voice_capture) is on. Allocates (a float
    /// per voice, and `block_size` per voice for the capture): call it off the
    /// audio thread. The taps follow the engine through `init`,
    /// `init_with_patch` and `init_with_patch_voices` (their buffers are
    /// resized there), never change what the engine outputs, and cost the mix
    /// a few operations per voice sample.
    pub fn enable_voice_taps(&mut self) {
        let capturing = self.taps.as_ref().is_some_and(|taps| taps.capturing);
        let factor = self.oversampling();
        let mut taps = VoiceTaps::new(self.voices.len(), self.block_size, factor);
        taps.capturing = capturing;
        self.taps = Some(taps);
    }

    /// Switches the per-voice capture of [`voice_capture`](Self::voice_capture)
    /// on or off (it starts off). Allocation-free; a no-op until
    /// [`enable_voice_taps`](Self::enable_voice_taps). Off clears what was
    /// captured.
    pub fn set_voice_capture(&mut self, on: bool) {
        if let Some(taps) = self.taps.as_mut() {
            taps.capturing = on;
            if !on {
                taps.capture.fill(0.0);
                taps.down.iter_mut().for_each(Decimator::clear);
            }
        }
    }

    /// Whether any voice has something left to play, even if it is silent just now:
    /// the pause before the debris falls.
    pub fn is_sounding(&self) -> bool {
        self.voices.iter().any(|voice| voice.is_active())
    }

    /// The longest an echo of the patch's effects can still be on its way with
    /// nothing heard, in frames: for a host that gives the engine up in silence.
    pub fn longest_echo(&self) -> usize {
        let effects = self.effect_stack.effects.iter();
        effects
            .filter(|effect| effect.node.is_active())
            .filter_map(|effect| effect.node.as_any().downcast_ref::<Delay>())
            .map(Delay::delay_samples)
            .sum()
    }

    /// Whether the pitch slides from note to note: a glide that is on and takes time.
    pub fn glides(&self) -> bool {
        let graph = self.voices.first().map(|voice| &voice.graph);
        let glide = graph.and_then(|graph| graph.get_node(graph.global_glide_node?));
        let glide = glide.and_then(|node| node.as_any().downcast_ref::<Glide>());
        glide.is_some_and(Glide::slides)
    }

    /// Whether a voice had more to say when the last block ended: its gate was open,
    /// an envelope was in its release, or it rang on. A host hands a voice that has
    /// not to the next note.
    pub fn voice_active(&self, voice: usize) -> bool {
        self.voices
            .get(voice)
            .is_some_and(|voice| voice.is_active())
    }

    /// Whether a node of a voice has more to say though the voice may be silent just
    /// now, its gate open or not: debris that has yet to fall. A host that gives up
    /// voices it has not heard for a while asks this first.
    pub fn voice_has_more(&self, voice: usize) -> bool {
        self.voices
            .get(voice)
            .is_some_and(|voice| voice.has_active_envelopes())
    }

    /// Forgets what a voice is sounding, so that its next note starts from silence:
    /// for a host that takes a voice from a note after fading it out (its gain lane
    /// at 0). Allocation-free.
    pub fn reset_voice(&mut self, voice: usize) {
        if let Some(voice) = self.voices.get_mut(voice) {
            voice.silence();
        }
    }

    /// Ends a voice that runs on unheard (its release, with its gain lane at 0): it costs
    /// nothing until its next note. Its oscillators and LFOs stay where they are, which
    /// [`reset_voice`](Self::reset_voice) would start over. Allocation-free.
    pub fn end_unheard_voice(&mut self, voice: usize) {
        if let Some(voice) = self.voices.get_mut(voice) {
            voice.end_unheard();
        }
    }

    /// The largest `|left|` or `|right|` each voice added to the mix in the last
    /// block, after its gain and before the effects, one value per voice (empty
    /// before `enable_voice_taps`). A voice that made no sound reads 0.
    pub fn voice_peaks(&self) -> &[f32] {
        self.taps.as_ref().map_or(&[], |taps| &taps.peaks)
    }

    /// One voice's last block as mono, `(left + right) / 2` after its gain and
    /// before the effects (`block_size` samples); empty when the taps are off,
    /// capture is off or the voice does not exist. Not what the listener hears
    /// (no effects, no master gain) but what the voice plays.
    pub fn voice_capture(&self, voice: usize) -> &[f32] {
        let Some(taps) = self.taps.as_ref().filter(|taps| taps.capturing) else {
            return &[];
        };
        let start = voice.saturating_mul(self.block_size);
        taps.capture
            .get(start..start.saturating_add(self.block_size))
            .unwrap_or(&[])
    }

    /// Resizes the taps to the voices the engine has now (after a rebuild).
    fn resize_voice_taps(&mut self) {
        let factor = self.oversampling();
        if let Some(taps) = self.taps.as_mut() {
            taps.resize(self.voices.len(), self.block_size, factor);
        }
    }

    /// The patch's embedded samples and impulse responses (base64 WAVs keyed
    /// `sample_<node id>` / `impulse_response_<effect id>`).
    fn import_audio_assets(
        &mut self,
        assets: &std::collections::HashMap<String, AudioAsset>,
    ) -> Result<(), String> {
        for asset in assets.values() {
            let Some((kind, node_id)) = parse_audio_asset_id(&asset.id) else {
                eprintln!("Invalid audio asset id: {}", asset.id);
                continue;
            };
            let data = BASE64_ENGINE
                .decode(asset.base64_data.as_bytes())
                .map_err(|e| format!("Failed to decode asset {}: {e}", asset.id))?;
            match kind.as_str() {
                "sample" => self.import_sample(parse_node_id(&node_id)?, &data)?,
                "impulse_response" => {
                    let effect = node_id.parse::<usize>().map_err(|e| {
                        format!("Invalid impulse response effect id {node_id}: {e}")
                    })?;
                    self.import_wave_impulse(effect, &data)?;
                }
                "wavetable" => self.import_wavetable(
                    parse_node_id(&node_id)?,
                    &data,
                    crate::wavetable_edit::FRAME_SIZE,
                )?,
                other => eprintln!("Unknown audio asset type: {other}"),
            }
        }
        Ok(())
    }

    /// Loads a WAV as the sample of a sampler node (in every voice).
    pub fn import_sample(&mut self, sampler_id: NodeId, wav: &[u8]) -> Result<(), String> {
        let (samples, channels, rate) = decode_wav(wav)?;
        let data = Rc::new(RefCell::new(SampleData::new()));
        data.borrow_mut()
            .load_from_wav(samples, channels, rate as f32);
        for voice in &mut self.voices {
            let node = voice
                .graph
                .get_node_mut(sampler_id)
                .ok_or("Node not found")?;
            let sampler = node
                .as_any_mut()
                .downcast_mut::<Sampler>()
                .ok_or("Node is not a Sampler")?;
            sampler.set_sample_data(data.clone());
        }
        self.sampler_data.insert(sampler_id, data);
        Ok(())
    }

    /// Loads a WAV as the wavetable of an oscillator node (in every voice): the
    /// file is cut into frames of `base_size` samples (the DAW's is 2,048, up to
    /// 256 of them), each is mipmapped for the engine's rate, and the node's
    /// `wave_index` morphs along them. The mip levels of a frame that was built
    /// before (an earlier engine, an earlier edit of the same patch) are not
    /// built again, so putting a wavetable back after one frame changed costs
    /// the frame's FFTs and a decode, not 256 frames' worth.
    pub fn import_wavetable(
        &mut self,
        oscillator_id: NodeId,
        wav: &[u8],
        base_size: usize,
    ) -> Result<(), String> {
        let (table, _) = crate::wavetable_edit::Table::from_wav(wav, base_size)?;
        let frames: Vec<&[f32]> = (0..table.frames()).map(|i| table.frame(i)).collect();
        let collection =
            crate::nodes::morph_wavetable::collection_from_frames(&frames, self.voice_rate)?;
        let name = format!("wt_{oscillator_id}");
        for voice in &mut self.voices {
            let node = voice
                .graph
                .get_node_mut(oscillator_id)
                .ok_or("Node not found")?;
            let osc = node
                .as_any_mut()
                .downcast_mut::<WavetableOscillator>()
                .ok_or("Node is not a WavetableOscillator")?;
            osc.set_current_wavetable(&name);
        }
        self.wavetable_synthbank
            .borrow_mut()
            .add_collection(name, collection);
        Ok(())
    }

    /// Replaces the convolver at `effect_id` with one of this WAV's impulse
    /// response (mono, resampled to the engine's rate), keeping its wet level.
    pub fn import_wave_impulse(&mut self, effect_id: usize, wav: &[u8]) -> Result<(), String> {
        let index = self.effect_index(effect_id).ok_or("Invalid effect id")?;
        let effect = self
            .effect_stack
            .effects
            .get_mut(index)
            .ok_or("Effect id not found in effect stack")?;
        let convolver = effect
            .node
            .as_any_mut()
            .downcast_mut::<Convolver>()
            .ok_or("Effect is not a Convolver")?;
        let (partition_size, rate, wet) = (
            convolver.partition_size,
            convolver.sample_rate,
            convolver.wet_level,
        );
        let ir = impulse_from_wav(wav, rate)?;
        let mut new_convolver = Convolver::new(ir, partition_size, rate);
        new_convolver.set_wet_level(wet);
        effect.node = Box::new(new_convolver);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_sampler(
        &mut self,
        sampler_id: NodeId,
        frequency: f32,
        gain: f32,
        loop_mode: u8,
        loop_start: f32,
        loop_end: f32,
        root_note: f32,
        trigger_mode: u8,
        active: bool,
    ) -> Result<(), String> {
        let loop_mode = match loop_mode {
            1 => SamplerLoopMode::Loop,
            2 => SamplerLoopMode::PingPong,
            3 => SamplerLoopMode::AttackLoop,
            _ => SamplerLoopMode::Off,
        };
        let trigger_mode = match trigger_mode {
            0 => SamplerTriggerMode::FreeRunning,
            2 => SamplerTriggerMode::OneShot,
            _ => SamplerTriggerMode::Gate,
        };
        for voice in &mut self.voices {
            let node = voice
                .graph
                .get_node_mut(sampler_id)
                .ok_or("Node not found")?;
            let sampler = node
                .as_any_mut()
                .downcast_mut::<Sampler>()
                .ok_or("Node is not a Sampler")?;
            sampler.set_base_frequency(frequency);
            sampler.set_base_gain(gain);
            sampler.set_loop_mode(loop_mode);
            sampler.set_loop_start(loop_start);
            sampler.set_loop_end(loop_end);
            sampler.set_root_note(root_note);
            sampler.set_trigger_mode(trigger_mode);
            sampler.set_active(active);
        }
        Ok(())
    }

    /// Applies an LFO's patch settings in every voice.
    pub fn update_lfo(&mut self, lfo_id: NodeId, state: &LfoState) {
        let waveform = LfoWaveform::from_u8(state.waveform);
        let loop_mode = match state.loop_mode {
            1 => LfoLoopMode::Loop,
            2 => LfoLoopMode::PingPong,
            _ => LfoLoopMode::Off,
        };
        for voice in &mut self.voices {
            if let Some(lfo) = voice
                .graph
                .get_node_mut(lfo_id)
                .and_then(|node| node.as_any_mut().downcast_mut::<Lfo>())
            {
                lfo.set_gain(state.gain);
                lfo.set_phase_offset(state.phase_offset);
                lfo.set_frequency(state.frequency);
                lfo.set_waveform(waveform);
                lfo.set_use_absolute(state.use_absolute);
                lfo.set_use_normalized(state.use_normalized);
                lfo.set_retrigger_mode(LfoRetriggerMode::from_u8(state.trigger_mode));
                lfo.set_active(state.active);
                lfo.set_loop_mode(loop_mode);
                lfo.set_loop_start(state.loop_start);
                lfo.set_loop_end(state.loop_end);
                lfo.set_voice(voice.id, lfo_id.0.as_u128());
                lfo.set_onset(state.delay, state.fade);
                lfo.set_phase_spread(state.phase_spread);
                lfo.set_division(state.note_value());
            }
        }
    }

    /// `cutoff` is a fraction of the sample rate, as patches store it.
    pub fn update_noise(
        &mut self,
        noise_id: NodeId,
        noise_type: NoiseType,
        cutoff: f32,
        gain: f32,
        enabled: bool,
    ) -> Result<(), String> {
        let sample_rate = self.voice_rate;
        let (opening, makeup) = oversample::noise_settings(noise_type, cutoff, self.oversampling());
        for voice in &mut self.voices {
            let node = voice.graph.get_node_mut(noise_id).ok_or("Node not found")?;
            let noise = node
                .as_any_mut()
                .downcast_mut::<NoiseGenerator>()
                .ok_or("Node is not a NoiseGenerator")?;
            noise.set_makeup(makeup);
            noise.update(NoiseUpdate {
                noise_type,
                cutoff: opening * sample_rate,
                gain,
                enabled,
            });
            noise.set_cutoff_position(cutoff);
        }
        Ok(())
    }

    /// The quality of a noise node (see [`NoiseGenerator::set_quality`]). Every voice
    /// gets noise of its own.
    pub fn update_noise_quality(&mut self, noise_id: NodeId, quality: u8) {
        for (index, voice) in self.voices.iter_mut().enumerate() {
            if let Some(noise) = voice
                .graph
                .get_node_mut(noise_id)
                .and_then(|node| node.as_any_mut().downcast_mut::<NoiseGenerator>())
            {
                noise.set_quality(quality, index, noise_id.0.as_u128());
            }
        }
    }

    /// The quality of a sampler (see [`Sampler::set_quality`]).
    pub fn update_sampler_quality(&mut self, sampler_id: NodeId, quality: u8) {
        for voice in &mut self.voices {
            if let Some(sampler) = voice
                .graph
                .get_node_mut(sampler_id)
                .and_then(|node| node.as_any_mut().downcast_mut::<Sampler>())
            {
                sampler.set_quality(quality);
            }
        }
    }

    /// Velocity sensitivity and randomness, on the named node or each
    /// voice's global velocity node.
    pub fn update_velocity(
        &mut self,
        node_id: NodeId,
        sensitivity: f32,
        randomize: f32,
    ) -> Result<(), String> {
        let mut updated = false;
        for voice in &mut self.voices {
            let target = if voice.graph.get_node(node_id).is_some() {
                Some(node_id)
            } else {
                voice.graph.global_velocity_node
            };
            let Some(target) = target else { continue };
            if let Some(node) = voice.graph.get_node_mut(target) {
                let velocity = node
                    .as_any_mut()
                    .downcast_mut::<GlobalVelocityNode>()
                    .ok_or("Node is not a GlobalVelocityNode")?;
                velocity.set_sensitivity(sensitivity);
                velocity.set_randomize(randomize);
                updated = true;
            }
        }
        if updated {
            Ok(())
        } else {
            Err("Node not found".into())
        }
    }

    pub fn update_delay(
        &mut self,
        node_id: usize,
        delay_ms: f32,
        feedback: f32,
        wet_mix: f32,
        enabled: bool,
    ) {
        if let Some(delay) = self.effect_mut::<Delay>(node_id) {
            delay.set_delay_ms(delay_ms);
            delay.set_feedback(feedback);
            delay.set_mix(wet_mix);
            delay.set_active(enabled);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_reverb(
        &mut self,
        node_id: usize,
        active: bool,
        room_size: f32,
        damp: f32,
        wet: f32,
        dry: f32,
        width: f32,
    ) {
        if let Some(reverb) = self.effect_mut::<Freeverb>(node_id) {
            reverb.set_room_size(room_size);
            reverb.set_damp(damp);
            reverb.set_wet(wet);
            reverb.set_dry(dry);
            reverb.set_width(width);
            reverb.set_active(active);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_chorus(
        &mut self,
        node_id: usize,
        active: bool,
        base_delay_ms: f32,
        depth_ms: f32,
        lfo_rate_hz: f32,
        feedback: f32,
        feedback_filter: f32,
        mix: f32,
        stereo_phase_offset_deg: f32,
    ) {
        let sample_rate = self.sample_rate;
        if let Some(chorus) = self.effect_mut::<Chorus>(node_id) {
            chorus.set_base_delay_ms(base_delay_ms);
            chorus.set_depth_ms(depth_ms);
            chorus.set_rate_hz(lfo_rate_hz);
            chorus.set_feedback(feedback);
            chorus.set_mix(mix);
            chorus.set_stereo_phase_offset_deg(stereo_phase_offset_deg);
            chorus.set_feedback_filter_cutoff(feedback_filter * sample_rate);
            chorus.set_active(active);
        }
    }

    pub fn update_convolver(&mut self, node_id: usize, wet_mix: f32, enabled: bool) {
        if let Some(convolver) = self.effect_mut::<Convolver>(node_id) {
            convolver.set_wet_level(wet_mix);
            convolver.set_enabled(enabled);
        }
    }

    /// Appends an effect of `type_name` with the DAW's starting settings to the
    /// stack, under the patch id `id`.
    fn add_default_effect(&mut self, id: usize, type_name: &str) {
        let rate = self.sample_rate;
        let effect: Box<dyn AudioNode> = match type_name {
            "chorus" => {
                let mut chorus = Chorus::new(rate, 65.0, 15.0, 5.0, 0.5, 0.3, 0.5, 90.0);
                chorus.set_active(false);
                Box::new(chorus)
            }
            "delay" => {
                let mut delay = Delay::new(rate, 2000.0, 500.0, 0.5, 0.1);
                delay.set_active(false);
                Box::new(delay)
            }
            "freeverb" => {
                let mut reverb = Freeverb::new(rate, 0.95, 0.5, 0.3, 0.7, 1.0);
                reverb.set_active(false);
                Box::new(reverb)
            }
            "convolver" => {
                let plate_ir = self.ir_generator.plate_recipe(2.0, 0.6);
                let partition_size = self.block_size.next_power_of_two().max(32);
                let mut plate = Convolver::from_recipe(plate_ir, partition_size, rate);
                plate.set_wet_level(0.1);
                plate.set_enabled(false);
                Box::new(plate)
            }
            "limiter" => {
                let mut limiter = Limiter::new(rate, -0.5, 0.1, 50.0, 1.5, true);
                limiter.set_active(true);
                Box::new(limiter)
            }
            "compressor" => {
                let mut compressor = Compressor::new(rate, -12.0, 4.0, 10.0, 80.0, 3.0, 0.5);
                compressor.set_active(true);
                Box::new(compressor)
            }
            "saturation" => {
                let mut saturation = Saturation::new(2.0, 0.5);
                saturation.set_active(false);
                Box::new(saturation)
            }
            "bitcrusher" => {
                let mut bitcrusher = Bitcrusher::new(12, 4, 0.5);
                bitcrusher.set_active(false);
                Box::new(bitcrusher)
            }
            other => match crate::modules::build(other, rate, self.block_size) {
                Some(module) => module,
                None => {
                    eprintln!("Unknown effect type {other}");
                    return;
                }
            },
        };
        self.effect_stack.add_effect(effect);
        self.effect_ids.push(id);
    }

    /// Where the effect with patch id `node_id` is in the stack.
    fn effect_index(&self, node_id: usize) -> Option<usize> {
        self.effect_ids.iter().position(|&id| id == node_id)
    }

    /// The patch ids of the effects in the stack, in processing order.
    pub fn effect_ids(&self) -> &[usize] {
        &self.effect_ids
    }

    /// Tells the effects how far down the player's sustain pedal is, from 0 to 1. It
    /// changes no parameter: an effect with dampers goes by its own `pedal` or by this,
    /// whichever is further down. Call it between blocks. It never allocates.
    pub fn set_pedal(&mut self, down: f32) {
        self.effect_stack.set_pedal(down);
    }

    /// Skips the effect chain (`true`) or runs it again. For rendering that is
    /// thrown away, such as warming a synth up: the effects' state does not
    /// follow while they are skipped, so run them for the last seconds.
    pub fn set_effects_bypassed(&mut self, bypassed: bool) {
        self.effects_bypassed = bypassed;
    }

    /// The effects in the stack by type name (`chorus`, `delay`, ...), in the
    /// order they process.
    pub fn effect_kinds(&self) -> Vec<String> {
        self.effect_stack
            .effects
            .iter()
            .map(|effect| effect.node.node_type().to_string())
            .collect()
    }

    /// A node of this type, as the loader makes it (for tests).
    #[cfg(test)]
    pub(crate) fn build_node_for_test(&mut self, node_type: &str) -> Box<dyn AudioNode> {
        self.create_node_from_type(node_type, &NodeId::new())
            .unwrap_or_else(|e| panic!("{e}"))
    }

    /// The effect-stack node with this patch id (`EFFECT_NODE_ID_OFFSET` +
    /// its index), if it is a `T`; otherwise a warning.
    fn effect_mut<T: 'static>(&mut self, node_id: usize) -> Option<&mut T> {
        let index = self.effect_index(node_id)?;
        let found = self
            .effect_stack
            .effects
            .get_mut(index)
            .and_then(|effect| effect.node.as_any_mut().downcast_mut::<T>());
        if found.is_none() {
            eprintln!("No {} at effect index {index}", std::any::type_name::<T>());
        }
        found
    }

    /// Creates a node of `node_type` with this id in every voice, and, for the
    /// voice's own nodes (pitch, glide, velocity, gate mixer, mixer), makes it
    /// the voice's.
    fn add_node_to_voices(&mut self, node_type: &str, id: NodeId) -> Result<(), String> {
        // Call create_node_from_type *before* mutably borrowing self.voices
        // to avoid aliasing (&self for creation vs &mut self.voices for insertion).
        for voice_index in 0..self.voices.len() {
            let node = self.create_node_from_type(node_type, &id)?;
            let voice = &mut self.voices[voice_index];
            voice.graph.add_node_with_id(id, node);

            // If the node is a global node, store its ID for this voice
            match node_type {
                "global_frequency" => voice.graph.global_frequency_node = Some(id),
                "glide" => {
                    voice.graph.global_glide_node = Some(id);
                    if let Some(global_freq) = voice.graph.global_frequency_node {
                        voice.graph.add_connection(Connection {
                            from_node: global_freq,
                            from_port: PortId::GlobalFrequency,
                            to_node: id,
                            to_port: PortId::AudioInput0,
                            amount: 1.0,
                            modulation_type: ModulationType::Additive,
                            modulation_transform: ModulationTransformation::None,
                        });
                    }
                    if let Some(gate_mixer) = voice.graph.global_gatemixer_node {
                        voice.graph.add_connection(Connection {
                            from_node: gate_mixer,
                            from_port: PortId::CombinedGate,
                            to_node: id,
                            to_port: PortId::CombinedGate,
                            amount: 1.0,
                            modulation_type: ModulationType::Additive,
                            modulation_transform: ModulationTransformation::None,
                        });
                    }
                }
                "global_velocity" => voice.graph.global_velocity_node = Some(id),
                "gatemixer" => voice.graph.global_gatemixer_node = Some(id),
                "mixer" => voice.set_output_node(id),
                _ => {}
            }
        }
        Ok(())
    }

    /// Creates a node of any type the loader builds (`catalog::NODES`) in every
    /// voice and returns its id. Its settings are the type's defaults; set
    /// them with the `update_*` methods or by building the engine from a patch.
    pub fn create_node(&mut self, node_type: &str) -> Result<NodeId, String> {
        self.ensure_global_nodes()?;
        let id = NodeId::new();
        self.add_node_to_voices(node_type, id)?;
        self.find_input();
        Ok(id)
    }

    /// Deletes a node, with its connections, from every voice. The voice's own
    /// nodes (pitch, velocity, gate mixer, glide, mixer) cannot be deleted.
    pub fn delete_node(&mut self, node_id: NodeId) -> Result<(), String> {
        if let Some(voice) = self.voices.first() {
            let graph = &voice.graph;
            let own = [
                graph.global_frequency_node,
                graph.global_velocity_node,
                graph.global_gatemixer_node,
                graph.global_glide_node,
                graph.output_node,
            ];
            if own.contains(&Some(node_id)) {
                return Err("Cannot delete a node the voice needs".to_string());
            }
        }
        for voice in &mut self.voices {
            voice.graph.delete_node(node_id);
        }
        self.sampler_data.remove(&node_id);
        self.wavetable_synthbank
            .borrow_mut()
            .collections
            .remove(&format!("wt_{node_id}"));
        self.find_input();
        Ok(())
    }

    /// Removes the connections from one node to an input port of another, in
    /// every voice.
    pub fn remove_specific_connection(
        &mut self,
        from_node: NodeId,
        to_node: NodeId,
        to_port: PortId,
    ) {
        for voice in &mut self.voices {
            voice
                .graph
                .remove_specific_connection(from_node, to_node, to_port);
        }
    }

    fn build_nodes_from_canonical_voice(
        &mut self,
        canonical_voice: &PatchVoiceLayout,
    ) -> Result<(), String> {
        // Use the same creation order as wasm to ensure consistency
        self.sampler_data.clear();
        self.wavetable_synthbank
            .borrow_mut()
            .collections
            .retain(|name, _| name == "default");
        for_each_node_in_creation_order(canonical_voice, |node_type, patch_node| {
            let id = parse_node_id(&patch_node.id)?;

            self.add_node_to_voices(node_type, id)
        })?;
        // Ensure the glide hears the combined gate even though the gate mixer is created later.
        for voice in &mut self.voices {
            if let (Some(glide_id), Some(gate_mixer_id)) = (
                voice.graph.global_glide_node,
                voice.graph.global_gatemixer_node,
            ) {
                voice.graph.add_connection(Connection {
                    from_node: gate_mixer_id,
                    from_port: PortId::CombinedGate,
                    to_node: glide_id,
                    to_port: PortId::CombinedGate,
                    amount: 1.0,
                    modulation_type: ModulationType::Additive,
                    modulation_transform: ModulationTransformation::None,
                });
            }
        }

        Ok(())
    }

    fn create_node_from_type(
        &mut self,
        node_type: &str,
        id: &NodeId,
    ) -> Result<Box<dyn AudioNode>, String> {
        match node_type {
            "oscillator" => Ok(Box::new(AnalogOscillator::new(
                self.voice_rate,
                Waveform::Sine,
                self.wavetable_banks.clone(),
            ))),
            "wavetable_oscillator" => Ok(Box::new(WavetableOscillator::new(
                self.voice_rate,
                self.wavetable_synthbank.clone(),
            ))),
            "filter" => Ok(Box::new(FilterCollection::new(self.voice_rate))),
            "envelope" => Ok(Box::new(Envelope::new(self.voice_rate, Default::default()))),
            "mixer" => Ok(Box::new(Mixer::new())),
            "lfo" => Ok(Box::new(Lfo::new(self.voice_rate))),
            "global_frequency" => Ok(Box::new(GlobalFrequencyNode::new(440.0, self.block_size))),
            "global_velocity" => Ok(Box::new(GlobalVelocityNode::new(1.0, self.block_size))),
            "gatemixer" => Ok(Box::new(GateMixer::new())),
            "glide" => {
                let mut glide = Glide::new(self.voice_rate, 0.0);
                glide.set_active(false);
                Ok(Box::new(glide))
            }
            "noise" => Ok(Box::new(NoiseGenerator::new(self.voice_rate))),
            "sampler" => {
                // One sample for the node in every voice; a patch's audio
                // asset replaces this placeholder (as in the wasm engine).
                let sample_rate = self.sample_rate;
                let data = self
                    .sampler_data
                    .entry(*id)
                    .or_insert_with(|| {
                        let mut sample = SampleData::new();
                        sample.load_from_wav(default_sampler_data(sample_rate), 1, sample_rate);
                        sample.root_note = 69.0;
                        Rc::new(RefCell::new(sample))
                    })
                    .clone();
                let mut sampler = Sampler::new(self.voice_rate);
                sampler.set_sample_data(data);
                Ok(Box::new(sampler))
            }
            "arpeggiator_generator" => {
                let mut arp = ArpeggiatorGenerator::new();
                arp.create_test_pattern(self.voice_rate, 0.225);
                Ok(Box::new(arp))
            }
            _ => crate::modules::build(node_type, self.voice_rate, self.block_size)
                .ok_or_else(|| format!("Unknown node type: {}", node_type)),
        }
    }

    /// Runs `apply` on the module with this id: the effect of the chain, or the
    /// node in every voice.
    fn with_modules(&mut self, node: u128, mut apply: impl FnMut(&mut dyn ModuleNode)) {
        let effect = usize::try_from(node)
            .ok()
            .and_then(|id| self.effect_index(id))
            .and_then(|index| self.effect_stack.effects.get_mut(index));
        if let Some(effect) = effect {
            if let Some(module) = effect.node.as_module() {
                apply(module);
            }
            return;
        }
        let id = NodeId(Uuid::from_u128(node));
        for voice in &mut self.voices {
            if let Some(module) = voice.graph.get_node_mut(id).and_then(|n| n.as_module()) {
                apply(module);
            }
        }
    }

    /// Gives a module its settings, one per parameter of its spec.
    pub(crate) fn apply_module_state(&mut self, node: u128, values: &[f32]) {
        self.with_modules(node, |module| {
            for (index, value) in values.iter().enumerate() {
                module.set_param(index, *value);
            }
        });
    }

    /// Sets one parameter of a module.
    pub(crate) fn apply_module_param(&mut self, node: u128, index: usize, value: f32) {
        self.with_modules(node, |module| module.set_param(index, value));
    }

    fn connect_from_canonical_voice(
        &mut self,
        canonical_voice: &PatchVoiceLayout,
    ) -> Result<(), String> {
        for conn_data in &canonical_voice.connections {
            // Effects are the chain, not graph nodes: a connection that names
            // one (a stray in a few DAW patches) has nothing to connect.
            if is_effect_id(&conn_data.from_id) || is_effect_id(&conn_data.to_id) {
                continue;
            }
            let from_node = parse_node_id(&conn_data.from_id)?;
            let to_node = parse_node_id(&conn_data.to_id)?;

            for voice in &mut self.voices {
                let from_port = source_port(
                    conn_data.from_port,
                    voice
                        .graph
                        .nodes
                        .get(&from_node)
                        .map(|n| n.get_ports())
                        .as_ref(),
                )?;

                let mut effective_from_node = from_node;
                let mut effective_from_port = from_port;
                let to_port = PortId::from_u32(conn_data.target);

                if to_port == PortId::GlobalFrequency {
                    if let Some(glide_node) = voice.graph.global_glide_node {
                        effective_from_node = glide_node;
                        effective_from_port = PortId::AudioOutput0;
                    }
                }

                let connection = Connection {
                    from_node: effective_from_node,
                    from_port: effective_from_port,
                    to_node,
                    to_port,
                    amount: conn_data.amount,
                    modulation_type: ModulationType::from_i32(conn_data.modulation_type),
                    modulation_transform: ModulationTransformation::from_i32(
                        conn_data.modulation_transform,
                    ),
                };
                voice.graph.add_connection(connection);
            }
        }
        Ok(())
    }

    fn apply_patch_states(
        &mut self,
        patch: &PatchFile,
        canonical_voice: &PatchVoiceLayout,
    ) -> Result<(), String> {
        for (id, params) in &patch.synth_state.oscillators {
            let node_id = parse_node_id(id)?;
            self.update_oscillator(node_id, &params.params)?;
            self.update_oscillator_tone(node_id, params.tone);
        }
        for (id, params) in &patch.synth_state.wavetable_oscillators {
            let node_id = parse_node_id(id)?;
            self.update_wavetable_oscillator(node_id, &params.params)?;
            self.update_oscillator_tone(node_id, params.tone);
        }
        for (id, config) in &patch.synth_state.envelopes {
            let node_id = parse_node_id(id)?;
            self.apply_envelope_state(node_id, config)?;
        }
        for state in patch.synth_state.lfos.values() {
            self.update_lfo(parse_node_id(&state.lfo_id)?, state);
        }
        for filter in patch.synth_state.filters.values() {
            self.apply_filter_state(filter)?;
        }
        for sampler in patch.synth_state.samplers.values() {
            self.apply_sampler_state(sampler)?;
        }
        for chorus in patch.synth_state.choruses.values() {
            self.apply_chorus_state(chorus);
        }
        for delay in patch.synth_state.delays.values() {
            self.apply_delay_state(delay);
        }
        for reverb in patch.synth_state.reverbs.values() {
            self.apply_reverb_state(reverb);
        }
        for convolver in patch.synth_state.convolvers.values() {
            if let Ok(node_id) = convolver.id.parse::<usize>() {
                self.update_convolver(node_id, convolver.wet_mix, convolver.active);
            }
        }
        if let Some(noise) = &patch.synth_state.noise {
            if let Some(noise_id) = find_node_id(canonical_voice, "noise") {
                self.apply_noise_state(parse_node_id(&noise_id)?, noise)?;
            }
        }
        if let Some(velocity) = &patch.synth_state.velocity {
            if let Some(velocity_id) = find_node_id(canonical_voice, "global_velocity") {
                self.apply_velocity_state(parse_node_id(&velocity_id)?, velocity)?;
            }
        }

        for glide in patch.synth_state.glides.values() {
            self.apply_glide_state(glide)?;
        }

        for (id, state) in &patch.synth_state.modules {
            let Some(node) = crate::live::node_key(id) else {
                eprintln!("Invalid module id: {id}");
                continue;
            };
            let mut spec = None;
            self.with_modules(node, |module| spec = Some(module.spec()));
            if let Some(spec) = spec {
                let values = crate::modules::values_from_state(spec, Some(state));
                self.apply_module_state(node, &values);
            }
        }
        for voice in &mut self.voices {
            voice.graph.nodes.values_mut().for_each(|n| n.prepare());
        }
        for effect in &mut self.effect_stack.effects {
            effect.node.prepare();
        }

        for compressor in patch.synth_state.compressors.values() {
            if let Err(err) = self.apply_compressor_state(compressor) {
                eprintln!("Failed to apply compressor state: {}", err);
            }
        }

        for limiter in patch.synth_state.limiters.values() {
            self.apply_limiter_state(limiter);
        }

        for saturation in patch.synth_state.saturations.values() {
            if let Err(err) = self.apply_saturation_state(saturation) {
                eprintln!("Failed to apply saturation state: {}", err);
            }
        }

        for bitcrusher in patch.synth_state.bitcrushers.values() {
            if let Err(err) = self.apply_bitcrusher_state(bitcrusher) {
                eprintln!("Failed to apply bitcrusher state: {}", err);
            }
        }
        Ok(())
    }

    pub(crate) fn apply_envelope_state(
        &mut self,
        node_id: NodeId,
        config: &EnvelopeConfig,
    ) -> Result<(), String> {
        self.configure_envelope(node_id, |_| config.clone())
    }

    pub(crate) fn apply_filter_state(&mut self, filter: &FilterState) -> Result<(), String> {
        let id = parse_node_id(&filter.id)?;
        self.update_filter_mode(id, filter.active, filter.response, filter.drive)?;
        self.update_filters(
            id,
            filter.cutoff,
            filter.resonance,
            filter.gain,
            filter.key_tracking,
            filter.comb_frequency,
            filter.comb_dampening,
            filter.oversampling,
            filter_type_from_i32(filter.filter_type)?,
            filter.filter_slope,
        )
    }

    pub(crate) fn apply_sampler_state(&mut self, sampler: &SamplerState) -> Result<(), String> {
        self.update_sampler(
            parse_node_id(&sampler.id)?,
            sampler.frequency,
            sampler.gain,
            sampler.loop_mode,
            sampler.loop_start,
            sampler.loop_end,
            sampler.root_note,
            sampler.trigger_mode,
            sampler.active,
        )?;
        self.update_sampler_quality(parse_node_id(&sampler.id)?, sampler.quality);
        Ok(())
    }

    pub(crate) fn apply_chorus_state(&mut self, chorus: &ChorusState) {
        if let Ok(node_id) = chorus.id.parse::<usize>() {
            self.update_chorus(
                node_id,
                chorus.active,
                chorus.base_delay_ms,
                chorus.depth_ms,
                chorus.lfo_rate_hz,
                chorus.feedback,
                chorus.feedback_filter,
                chorus.mix,
                chorus.stereo_phase_offset_deg,
            );
            if let Some(node) = self.effect_mut::<Chorus>(node_id) {
                node.set_clean(chorus.mode == 1);
            }
        }
    }

    pub(crate) fn apply_delay_state(&mut self, delay: &DelayState) {
        if let Ok(node_id) = delay.id.parse::<usize>() {
            self.update_delay(
                node_id,
                delay.delay_ms,
                delay.feedback,
                delay.wet_mix,
                delay.active,
            );
            if let Some(node) = self.effect_mut::<Delay>(node_id) {
                node.set_tempo_sync(delay.tempo_sync);
                node.set_division(delay.division);
            }
        }
    }

    pub(crate) fn apply_reverb_state(&mut self, reverb: &ReverbState) {
        if let Ok(node_id) = reverb.id.parse::<usize>() {
            self.update_reverb(
                node_id,
                reverb.active,
                reverb.room_size,
                reverb.damp,
                reverb.wet,
                reverb.dry,
                reverb.width,
            );
            if let Some(node) = self.effect_mut::<Freeverb>(node_id) {
                node.set_rate_free(reverb.rate_free);
            }
        }
    }

    pub(crate) fn apply_noise_state(
        &mut self,
        noise_id: NodeId,
        noise: &NoiseState,
    ) -> Result<(), String> {
        let noise_type = match noise.noise_type {
            1 => NoiseType::Pink,
            2 => NoiseType::Brownian,
            _ => NoiseType::White,
        };
        self.update_noise(
            noise_id,
            noise_type,
            noise.cutoff,
            noise.gain,
            noise.is_enabled,
        )?;
        self.update_noise_quality(noise_id, noise.quality);
        Ok(())
    }

    pub(crate) fn apply_glide_state(&mut self, glide: &GlideState) -> Result<(), String> {
        let glide_id = parse_node_id(&glide.glide_id)?;
        for voice in &mut self.voices {
            if let Some(node) = voice.graph.get_node_mut(glide_id) {
                if let Some(glide_node) = node.as_any_mut().downcast_mut::<Glide>() {
                    glide_node.set_time(glide.resolved_time());
                    glide_node.set_mode(glide.mode, glide.legato);
                    glide_node.set_active(glide.active);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn apply_velocity_state(
        &mut self,
        node_id: NodeId,
        state: &VelocityState,
    ) -> Result<(), String> {
        for voice in &mut self.voices {
            let target = match voice.graph.get_node(node_id) {
                Some(_) => Some(node_id),
                None => voice.graph.global_velocity_node,
            };
            let node = target.and_then(|id| voice.graph.get_node_mut(id));
            if let Some(velocity) =
                node.and_then(|node| node.as_any_mut().downcast_mut::<GlobalVelocityNode>())
            {
                velocity.set_response(state.response);
            }
        }
        self.update_velocity(node_id, state.sensitivity, state.randomize)
    }

    pub(crate) fn apply_compressor_state(
        &mut self,
        compressor: &CompressorState,
    ) -> Result<(), String> {
        let node_id = compressor
            .id
            .parse::<usize>()
            .map_err(|_| "Invalid compressor node id".to_string())?;
        self.update_compressor(
            node_id,
            compressor.active,
            compressor.threshold_db,
            compressor.ratio,
            compressor.attack_ms,
            compressor.release_ms,
            compressor.makeup_gain_db,
            compressor.mix,
        )?;
        if let Some(node) = self.effect_mut::<Compressor>(node_id) {
            node.set_smooth(compressor.mode == 1);
        }
        Ok(())
    }

    pub(crate) fn apply_limiter_state(&mut self, limiter: &LimiterState) {
        let Ok(node_id) = limiter.id.parse::<usize>() else {
            return;
        };
        if let Some(node) = self.effect_mut::<Limiter>(node_id) {
            node.set_threshold_db(limiter.ceiling_db);
            node.set_release_ms(limiter.release_ms);
            node.set_mode(LimiterMode::from_index(limiter.mode as i32));
            node.set_active(limiter.active);
        }
    }

    pub(crate) fn apply_saturation_state(
        &mut self,
        saturation: &SaturationState,
    ) -> Result<(), String> {
        let node_id = saturation
            .id
            .parse::<usize>()
            .map_err(|_| "Invalid saturation node id".to_string())?;
        self.update_saturation(node_id, saturation.drive, saturation.mix, saturation.active)?;
        self.update_saturation_oversampling(node_id, saturation.oversampling)
    }

    pub(crate) fn apply_bitcrusher_state(
        &mut self,
        bitcrusher: &BitcrusherState,
    ) -> Result<(), String> {
        let node_id = bitcrusher
            .id
            .parse::<usize>()
            .map_err(|_| "Invalid bitcrusher node id".to_string())?;
        self.update_bitcrusher(
            node_id,
            bitcrusher.bits,
            bitcrusher.downsample_factor,
            bitcrusher.mix,
            bitcrusher.active,
        )?;
        self.update_bitcrusher_quantizer(node_id, bitcrusher.quantizer)
    }

    pub fn process_audio(
        &mut self,
        gates: &[f32],
        frequencies: &[f32],
        gains: &[f32],
        velocities: &[f32],
        macro_values: &[f32],
        master_gain: f32,
        output_left: &mut [f32],
        output_right: &mut [f32],
    ) {
        let voice_macro_span = self.voices.len().saturating_mul(MACRO_COUNT);
        let macro_buffer_len = macro_values
            .len()
            .checked_div(voice_macro_span)
            .unwrap_or(0);
        self.process_audio_internal(
            gates,
            frequencies,
            gains,
            &[],
            velocities,
            macro_values,
            macro_buffer_len,
            master_gain,
            false,
            None,
            output_left,
            output_right,
        );
    }

    /// `gain_lanes`: empty, or one block of per-sample gains per voice, one
    /// voice after the other; then a voice with its lane is mixed as
    /// `voice[i] * lane[i]` instead of `voice[i] * gains[voice]`.
    fn process_audio_internal(
        &mut self,
        gates: &[f32],
        frequencies: &[f32],
        gains: &[f32],
        gain_lanes: &[f32],
        velocities: &[f32],
        macro_values: &[f32],
        macro_buffer_len: usize,
        master_gain: f32,
        instrument: bool,
        mut between: Option<&mut dyn BetweenVoices>,
        output_left: &mut [f32],
        output_right: &mut [f32],
    ) {
        // wasm32-unknown-unknown has no clock (`Instant::now` panics there,
        // e.g. in the mixer's AudioWorklet): the CPU meter stays at 0.
        #[cfg(not(target_arch = "wasm32"))]
        let start = std::time::Instant::now();

        if self.has_macro_effects() {
            self.follow_macros();
        }

        // Edits in flight: step the glides, and apply what waited for the output
        // to duck. An engine with none skips this.
        let dip = if self.live.is_idle() {
            (1.0, 1.0)
        } else {
            self.begin_live_block()
        };
        let gain_ramp = if instrument {
            self.instrument_gain_ramp()
        } else {
            (1.0, 1.0)
        };

        // Reuse preallocated buffers sized to the engine's block size.
        let block_len = self.block_size.max(1);
        self.mix_left.resize(block_len, 0.0);
        self.mix_right.resize(block_len, 0.0);
        self.voice_left.resize(block_len, 0.0);
        self.voice_right.resize(block_len, 0.0);
        self.effect_left.resize(block_len, 0.0);
        self.effect_right.resize(block_len, 0.0);

        self.mix_left.fill(0.0);
        self.mix_right.fill(0.0);

        let param_voice_count = if block_len > 0 && !gates.is_empty() {
            (gates.len() / block_len).max(1)
        } else {
            self.voices.len().max(1)
        };
        let voice_macro_stride = MACRO_COUNT * macro_buffer_len;
        let gate_buffer_len = block_len;
        let frequency_buffer_len = if !frequencies.is_empty() && param_voice_count > 0 {
            frequencies
                .len()
                .checked_div(param_voice_count)
                .unwrap_or(block_len)
                .min(block_len)
                .max(1)
        } else {
            block_len
        };

        let beat = self.clock.tell(self.told.take(), block_len);
        let voice_beat = beat.at_factor(self.oversampling());
        let heard = self.input.as_mut().is_some_and(input::Input::begin);
        let heard = self.input.as_ref().filter(|_| heard);
        let mut taps = self.taps.as_mut();
        let mut oversampler = self.oversampler.as_mut();
        if let Some(oversampler) = oversampler.as_deref_mut() {
            oversampler.begin();
        }
        for (i, voice) in self.voices.iter_mut().enumerate() {
            let gate_slice = if gate_buffer_len > 0 && i < param_voice_count {
                let start = i.saturating_mul(gate_buffer_len);
                let end = (start + gate_buffer_len).min(gates.len());
                gates.get(start..end).unwrap_or(&[])
            } else {
                &[]
            };

            let gate = if gate_slice.is_empty() {
                gates.get(i).copied().unwrap_or(0.0)
            } else {
                highest(gate_slice)
            };
            let frequency_slice = if frequency_buffer_len > 0 && i < param_voice_count {
                let start = i.saturating_mul(frequency_buffer_len);
                let end = (start + frequency_buffer_len).min(frequencies.len());
                frequencies.get(start..end).unwrap_or(&[])
            } else {
                &[]
            };
            let frequency = if frequency_slice.is_empty() {
                frequencies.get(i).copied().unwrap_or(440.0)
            } else {
                *frequency_slice.first().unwrap_or(&440.0)
            };
            let gain = gains.get(i).copied().unwrap_or(1.0);
            let velocity = velocities.get(i).copied().unwrap_or(0.0);

            voice.current_gate = gate;
            voice.current_frequency = frequency;
            voice.current_velocity = velocity;
            voice.beat = voice_beat;

            // Closed and rung out: only a free-running LFO has anything to do.
            if gate <= 0.0 && !voice.is_active() {
                voice.rest(oversampler.as_deref().map_or(1, Oversampler::factor));
                if let Some(taps) = taps.as_deref_mut() {
                    taps.rest(i, block_len);
                }
                continue;
            }

            if let Some(input) = heard {
                input.tell(voice);
            }

            if macro_buffer_len > 0 && oversampler.is_none() {
                for macro_idx in 0..MACRO_COUNT {
                    let macro_start = i * voice_macro_stride + macro_idx * macro_buffer_len;
                    if macro_start + macro_buffer_len <= macro_values.len() {
                        let values = &macro_values[macro_start..macro_start + macro_buffer_len];
                        let _ = voice.update_macro(macro_idx, values);
                    }
                }
            }

            let lane = gain_lanes.get(i * block_len..(i + 1) * block_len);
            let zero_gate = [0.0_f32];
            let gate_buffer = if gate_slice.is_empty() {
                &zero_gate
            } else {
                gate_slice
            };
            let zero_frequency = [frequency];
            let frequency_buffer = if frequency_slice.is_empty() {
                &zero_frequency
            } else {
                frequency_slice
            };

            if let Some(oversampler) = oversampler.as_deref_mut() {
                let macros_end = ((i + 1) * voice_macro_stride).min(macro_values.len());
                let block = VoiceBlock {
                    gates: gate_buffer,
                    frequencies: frequency_buffer,
                    macros: macro_values
                        .get(i * voice_macro_stride..macros_end)
                        .unwrap_or(&[]),
                    macro_len: macro_buffer_len,
                    gain,
                    gain_lane: lane,
                };
                let capturing = taps.as_deref_mut().filter(|taps| taps.capturing);
                let mono = capturing.map(|taps| &mut taps.above[..]);
                let peak = oversampler.render_voice(voice, &block, mono);
                if let Some(taps) = taps.as_deref_mut() {
                    taps.peaks[i] = peak;
                    if taps.capturing {
                        let capture = &mut taps.capture[i * block_len..(i + 1) * block_len];
                        taps.down[i].process(&taps.above, capture, true);
                    }
                }
                continue;
            }

            // The voice writes both sides of the whole block.
            voice.process_audio(
                gate_buffer,
                frequency_buffer,
                &mut self.voice_left,
                &mut self.voice_right,
            );

            if let Some(host) = between.as_deref_mut() {
                host.heard(i, &self.voice_left, &self.voice_right);
            }

            // Mix voices together
            if lane.is_none() && taps.is_none() {
                for (mix, left) in self.mix_left.iter_mut().zip(&self.voice_left) {
                    *mix += left * gain;
                }
                for (mix, right) in self.mix_right.iter_mut().zip(&self.voice_right) {
                    *mix += right * gain;
                }
            } else {
                let (peak, capture) = match taps.as_deref_mut() {
                    Some(taps) => (
                        taps.peaks.get_mut(i),
                        if taps.capturing {
                            taps.capture.get_mut(i * block_len..(i + 1) * block_len)
                        } else {
                            None
                        },
                    ),
                    None => (None, None),
                };
                mix_voice(
                    (&mut self.mix_left, &mut self.mix_right),
                    (&self.voice_left, &self.voice_right),
                    gain,
                    lane,
                    peak,
                    capture,
                );
            }
        }

        if let Some(oversampler) = oversampler {
            oversampler.finish(&mut self.mix_left, &mut self.mix_right);
        }

        if let Some(host) = between {
            host.add(&mut self.mix_left, &mut self.mix_right);
        }

        // Process effects with full block_size buffers
        if self.effects_bypassed {
            self.effect_left.copy_from_slice(&self.mix_left);
            self.effect_right.copy_from_slice(&self.mix_right);
        } else {
            self.effect_stack.set_beat(&beat);
            self.effect_stack.process_audio(
                &self.mix_left,
                &self.mix_right,
                &mut self.effect_left,
                &mut self.effect_right,
            );
        }

        if self.has_macro_effects() {
            self.listen_for_silence();
        }

        // Apply master gain
        if master_gain != 1.0 {
            for sample in self.effect_left.iter_mut() {
                *sample *= master_gain;
            }
            for sample in self.effect_right.iter_mut() {
                *sample *= master_gain;
            }
        }

        // The instrument gain and the output's duck, per sample over the block.
        // A change of either follows a raised cosine, so it has no corner at
        // either end (a linear ramp's corners are a slope kink, a faint tick).
        let (dip_from, dip_to) = dip;
        let (inst_from, inst_to) = gain_ramp;
        if dip_from != 1.0 || dip_to != 1.0 || inst_from != 1.0 || inst_to != 1.0 {
            let n = self.effect_left.len().min(self.effect_right.len());
            let moving = dip_from != dip_to || inst_from != inst_to;
            for i in 0..n {
                let shape = if moving {
                    0.5 - 0.5 * (std::f32::consts::PI * (i + 1) as f32 / n as f32).cos()
                } else {
                    0.0
                };
                let gain = (dip_from + (dip_to - dip_from) * shape)
                    * (inst_from + (inst_to - inst_from) * shape);
                self.effect_left[i] *= gain;
                self.effect_right[i] *= gain;
            }
        }

        // CRITICAL: Only copy the requested number of samples to the output
        let copy_len = output_left.len().min(self.block_size);
        output_left[..copy_len].copy_from_slice(&self.effect_left[..copy_len]);
        output_right[..copy_len].copy_from_slice(&self.effect_right[..copy_len]);

        // Zero any remaining output if output buffers are longer than what we produced
        if copy_len < output_left.len() {
            output_left[copy_len..].fill(0.0);
        }
        if copy_len < output_right.len() {
            output_right[copy_len..].fill(0.0);
        }

        #[cfg(not(target_arch = "wasm32"))]
        let elapsed_sec = start.elapsed().as_secs_f64();
        #[cfg(target_arch = "wasm32")]
        let elapsed_sec = 0.0;
        let quantum_sec = self.block_size as f64 / self.sample_rate as f64;
        self.cpu_time_accum += elapsed_sec;
        self.audio_time_accum += quantum_sec;
        if self.audio_time_accum >= 0.1 {
            self.last_cpu_usage = ((self.cpu_time_accum / self.audio_time_accum) * 100.0) as f32;
            self.cpu_time_accum = 0.0;
            self.audio_time_accum = 0.0;
        }
    }

    pub fn block_size(&self) -> usize {
        self.block_size
    }

    /// The frame's gain lanes for [`process_audio_internal`](Self::process_audio_internal),
    /// which reads voice `i`'s lane as `lanes[i * block..(i + 1) * block]` in the
    /// engine's block: a frame laid out in another block length would be read
    /// misaligned, silently (its gates are too, but only the lanes are new), so a
    /// debug build says so. A release build pays nothing.
    fn frame_gain_lanes<'f>(&self, frame: &'f AutomationFrame) -> &'f [f32] {
        let lanes = frame.gain_lanes();
        debug_assert!(
            lanes.is_empty() || frame.gate_buffer_len() == self.block_size.max(1),
            "the frame's gain lanes are {} samples a voice and the engine's block is {}: \
             build the frame with the engine's block size",
            frame.gate_buffer_len(),
            self.block_size.max(1),
        );
        lanes
    }

    /// Tells the voices which keys their notes were struck with, after how many others and which of
    /// those was just before, what the hands do to them and how they are blown.
    fn take_keys(&mut self, frame: &AutomationFrame) {
        self.take_beat(frame);
        self.phrases.watch(frame, self.sample_rate);
        for (v, voice) in self.voices.iter_mut().enumerate() {
            voice.current_phrase = self.phrases.of(v);
        }
        for (voice, struck) in self.voices.iter_mut().zip(frame.struck()) {
            (voice.current_key, voice.current_count) = *struck;
        }
        for (voice, touch) in self.voices.iter_mut().zip(frame.touches()) {
            voice.current_touch = *touch;
        }
        for (voice, breath) in self.voices.iter_mut().zip(frame.breaths()) {
            voice.current_breath = *breath;
        }
    }

    fn take_beat(&mut self, frame: &AutomationFrame) {
        self.told = frame.beat();
    }

    pub fn process_with_frame(
        &mut self,
        frame: &AutomationFrame,
        master_gain: f32,
        output_left: &mut [f32],
        output_right: &mut [f32],
    ) {
        self.take_keys(frame);
        self.process_audio_internal(
            frame.gates(),
            frame.frequencies(),
            frame.gains(),
            self.frame_gain_lanes(frame),
            frame.velocities(),
            frame.macro_buffers(),
            frame.macro_buffer_len(),
            master_gain,
            false,
            None,
            output_left,
            output_right,
        );
    }

    /// Like `process_with_frame`, for a host that plays the patch as an
    /// instrument: the output goes through the patch's `instrumentGain`, which
    /// glides per sample when it is changed (`ParamEdit::gain`), and the macros
    /// glide if the host feeds them with `fill_macro_values`.
    pub fn process_with_frame_instrument(
        &mut self,
        frame: &AutomationFrame,
        output_left: &mut [f32],
        output_right: &mut [f32],
    ) {
        self.take_keys(frame);
        self.process_audio_internal(
            frame.gates(),
            frame.frequencies(),
            frame.gains(),
            self.frame_gain_lanes(frame),
            frame.velocities(),
            frame.macro_buffers(),
            frame.macro_buffer_len(),
            1.0,
            true,
            None,
            output_left,
            output_right,
        );
    }

    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    pub fn num_voices(&self) -> usize {
        self.num_voices
    }

    fn set_effect_active(&mut self, index: usize, active: bool) {
        if let Some(effect) = self.effect_stack.effects.get_mut(index) {
            effect.node.set_active(active);
        }
    }

    pub fn set_chorus_active(&mut self, active: bool) {
        self.set_effect_active(0, active);
    }

    pub fn set_delay_active(&mut self, active: bool) {
        self.set_effect_active(1, active);
    }

    pub fn set_reverb_active(&mut self, active: bool) {
        self.set_effect_active(2, active);
    }

    pub fn set_convolver_active(
        &mut self,
        node_id: usize,
        active: bool,
        wet_level: f32,
    ) -> Result<(), String> {
        let effect_id = self
            .effect_index(node_id)
            .ok_or_else(|| "Invalid convolver node id".to_string())?;

        let effect = self
            .effect_stack
            .effects
            .get_mut(effect_id)
            .ok_or_else(|| format!("No effect found at index {}", effect_id))?;

        if let Some(convolver) = effect.node.as_any_mut().downcast_mut::<Convolver>() {
            convolver.set_wet_level(wet_level.clamp(0.0, 1.0));
            convolver.set_enabled(active);
            Ok(())
        } else {
            Err(format!("Effect at index {} is not a Convolver", effect_id))
        }
    }

    pub fn generate_hall_impulse(&self, decay_time: f32, room_size: f32) -> Vec<f32> {
        self.ir_generator
            .hall(decay_time.clamp(0.1, 10.0), room_size.clamp(0.0, 1.0))
    }

    pub fn generate_plate_impulse(&self, decay_time: f32, diffusion: f32) -> Vec<f32> {
        self.ir_generator
            .plate(decay_time.clamp(0.1, 10.0), diffusion.clamp(0.0, 1.0))
    }

    pub fn update_effect_impulse(
        &mut self,
        effect_index: usize,
        impulse_response: Vec<f32>,
    ) -> Result<(), String> {
        if effect_index >= self.effect_stack.effects.len() {
            return Err("Effect index out of bounds".to_string());
        }
        if impulse_response.is_empty() {
            return Err("Impulse response cannot be empty".to_string());
        }

        let effect = self
            .effect_stack
            .effects
            .get_mut(effect_index)
            .ok_or_else(|| "Failed to get effect".to_string())?;

        if let Some(convolver) = effect.node.as_any_mut().downcast_mut::<Convolver>() {
            convolver.set_impulse_response(impulse_response);
            Ok(())
        } else {
            Err("Effect is not a Convolver".to_string())
        }
    }

    pub fn preview_envelope_from_js(
        &self,
        js_config: &[u8],
        preview_duration: f32,
    ) -> Result<Vec<f32>, String> {
        let config: crate::nodes::envelope::EnvelopeConfig = serde_json::from_slice(js_config)
            .map_err(|err| format!("Invalid envelope config: {err}"))?;

        Ok(Envelope::new(self.sample_rate, config).preview(preview_duration))
    }

    pub fn update_compressor(
        &mut self,
        node_id: usize,
        active: bool,
        threshold_db: f32,
        ratio: f32,
        attack_ms: f32,
        release_ms: f32,
        makeup_gain_db: f32,
        mix: f32,
    ) -> Result<(), String> {
        let effect_id = self
            .effect_index(node_id)
            .ok_or_else(|| "Invalid compressor node id".to_string())?;

        let effect = self
            .effect_stack
            .effects
            .get_mut(effect_id)
            .ok_or_else(|| format!("No effect found at index {}", effect_id))?;

        if let Some(comp) = effect.node.as_any_mut().downcast_mut::<Compressor>() {
            comp.set_threshold_db(threshold_db);
            comp.set_ratio(ratio);
            comp.set_attack_ms(attack_ms);
            comp.set_release_ms(release_ms);
            comp.set_makeup_gain_db(makeup_gain_db);
            comp.set_mix(mix);
            comp.set_active(active);
            Ok(())
        } else {
            Err(format!("Effect at index {} is not a compressor", effect_id))
        }
    }

    pub fn update_saturation(
        &mut self,
        node_id: usize,
        drive: f32,
        mix: f32,
        active: bool,
    ) -> Result<(), String> {
        let effect_id = self
            .effect_index(node_id)
            .ok_or_else(|| "Invalid saturation node id".to_string())?;

        let effect = self
            .effect_stack
            .effects
            .get_mut(effect_id)
            .ok_or_else(|| format!("No effect found at index {}", effect_id))?;

        if let Some(saturation) = effect.node.as_any_mut().downcast_mut::<Saturation>() {
            saturation.set_drive(drive);
            saturation.set_mix(mix);
            saturation.set_active(active);
            Ok(())
        } else {
            Err(format!(
                "Effect at index {} is not a saturation effect",
                effect_id
            ))
        }
    }

    /// Runs a saturation at `factor` times the sample rate: 2, or less for once.
    pub fn update_saturation_oversampling(
        &mut self,
        node_id: usize,
        factor: u32,
    ) -> Result<(), String> {
        self.effect_index(node_id)
            .and_then(|index| self.effect_stack.effects.get_mut(index))
            .and_then(|effect| effect.node.as_any_mut().downcast_mut::<Saturation>())
            .map(|saturation| saturation.set_oversampling(factor))
            .ok_or_else(|| "Invalid saturation node id".to_string())
    }

    /// A bitcrusher's quantiser: 1 has a step at zero, 0 has none.
    pub fn update_bitcrusher_quantizer(
        &mut self,
        node_id: usize,
        quantizer: u8,
    ) -> Result<(), String> {
        self.effect_index(node_id)
            .and_then(|index| self.effect_stack.effects.get_mut(index))
            .and_then(|effect| effect.node.as_any_mut().downcast_mut::<Bitcrusher>())
            .map(|bitcrusher| bitcrusher.set_centered(quantizer == 1))
            .ok_or_else(|| "Invalid bitcrusher node id".to_string())
    }

    pub fn update_bitcrusher(
        &mut self,
        node_id: usize,
        bits: u8,
        downsample_factor: usize,
        mix: f32,
        active: bool,
    ) -> Result<(), String> {
        let effect_id = self
            .effect_index(node_id)
            .ok_or_else(|| "Invalid bitcrusher node id".to_string())?;

        let effect = self
            .effect_stack
            .effects
            .get_mut(effect_id)
            .ok_or_else(|| format!("No effect found at index {}", effect_id))?;

        if let Some(bitcrusher) = effect.node.as_any_mut().downcast_mut::<Bitcrusher>() {
            bitcrusher.set_bits(bits);
            bitcrusher.set_downsample_factor(downsample_factor);
            bitcrusher.set_mix(mix);
            bitcrusher.set_active(active);
            Ok(())
        } else {
            Err(format!(
                "Effect at index {} is not a bitcrusher effect",
                effect_id
            ))
        }
    }

    fn ensure_global_nodes(&mut self) -> Result<(), String> {
        if !self.voices.is_empty() {
            return Ok(());
        }

        let voice_count = 1;
        self.voices = (0..voice_count)
            .map(|id| Voice::new(id, self.block_size))
            .collect();
        self.resize_voice_taps();
        self.phrases = Phrases::new(self.voices.len());
        Ok(())
    }

    // Node creation methods
    pub fn create_oscillator(&mut self) -> Result<usize, String> {
        self.ensure_global_nodes()?;
        let osc_id = NodeId::new();
        for voice in &mut self.voices {
            voice.graph.add_node_with_id(
                osc_id,
                Box::new(AnalogOscillator::new(
                    self.voice_rate,
                    Waveform::Sine,
                    self.wavetable_banks.clone(),
                )),
            );
        }
        Ok(osc_id.0.as_u128() as usize)
    }

    pub fn create_oscillator_node(&mut self) -> Result<NodeId, String> {
        self.ensure_global_nodes()?;
        let osc_id = NodeId::new();
        for voice in &mut self.voices {
            voice.graph.add_node_with_id(
                osc_id,
                Box::new(AnalogOscillator::new(
                    self.voice_rate,
                    Waveform::Sine,
                    self.wavetable_banks.clone(),
                )),
            );
        }
        Ok(osc_id)
    }

    pub fn create_wavetable_oscillator(&mut self) -> Result<usize, String> {
        let osc_id = NodeId::new();
        for voice in &mut self.voices {
            voice.graph.add_node_with_id(
                osc_id,
                Box::new(WavetableOscillator::new(
                    self.voice_rate,
                    self.wavetable_synthbank.clone(),
                )),
            );
        }
        Ok(osc_id.0.as_u128() as usize)
    }

    pub fn create_mixer(&mut self) -> Result<usize, String> {
        self.ensure_global_nodes()?;
        let mixer_id = NodeId::new();
        for voice in &mut self.voices {
            voice
                .graph
                .add_node_with_id(mixer_id, Box::new(Mixer::new()));
            voice.set_output_node(mixer_id);
        }
        Ok(mixer_id.0.as_u128() as usize)
    }

    pub fn create_mixer_node(&mut self) -> Result<NodeId, String> {
        self.ensure_global_nodes()?;
        let mixer_id = NodeId::new();
        for voice in &mut self.voices {
            voice
                .graph
                .add_node_with_id(mixer_id, Box::new(Mixer::new()));
            voice.set_output_node(mixer_id);
        }
        Ok(mixer_id)
    }

    pub fn create_envelope(&mut self) -> Result<usize, String> {
        self.ensure_global_nodes()?;
        let envelope_id = NodeId::new();
        for voice in &mut self.voices {
            voice.graph.add_node_with_id(
                envelope_id,
                Box::new(Envelope::new(self.voice_rate, EnvelopeConfig::default())),
            );
        }
        Ok(envelope_id.0.as_u128() as usize)
    }

    pub fn create_envelope_node(&mut self) -> Result<NodeId, String> {
        self.ensure_global_nodes()?;
        let envelope_id = NodeId::new();
        for voice in &mut self.voices {
            voice.graph.add_node_with_id(
                envelope_id,
                Box::new(Envelope::new(self.voice_rate, EnvelopeConfig::default())),
            );
        }
        Ok(envelope_id)
    }

    pub fn create_lfo(&mut self) -> Result<usize, String> {
        let lfo_id = NodeId::new();
        for voice in &mut self.voices {
            voice
                .graph
                .add_node_with_id(lfo_id, Box::new(Lfo::new(self.voice_rate)));
        }
        Ok(lfo_id.0.as_u128() as usize)
    }

    pub fn create_filter(&mut self) -> Result<usize, String> {
        self.ensure_global_nodes()?;
        let filter_id = NodeId::new();
        for voice in &mut self.voices {
            voice
                .graph
                .add_node_with_id(filter_id, Box::new(FilterCollection::new(self.voice_rate)));
        }
        Ok(filter_id.0.as_u128() as usize)
    }

    pub fn create_filter_node(&mut self) -> Result<NodeId, String> {
        self.ensure_global_nodes()?;
        let filter_id = NodeId::new();
        for voice in &mut self.voices {
            voice
                .graph
                .add_node_with_id(filter_id, Box::new(FilterCollection::new(self.voice_rate)));
        }
        Ok(filter_id)
    }

    pub fn create_glide(&mut self, glide_time: f32) -> Result<usize, String> {
        self.ensure_global_nodes()?;
        let glide_id = NodeId::new();
        for voice in &mut self.voices {
            voice
                .graph
                .add_node_with_id(glide_id, Box::new(Glide::new(self.voice_rate, glide_time)));
            voice.graph.global_glide_node = Some(glide_id);
            if let Some(global_freq) = voice.graph.global_frequency_node {
                voice.graph.add_connection(Connection {
                    from_node: global_freq,
                    from_port: PortId::GlobalFrequency,
                    to_node: glide_id,
                    to_port: PortId::AudioInput0,
                    amount: 1.0,
                    modulation_type: ModulationType::Additive,
                    modulation_transform: ModulationTransformation::None,
                });
            }
            if let Some(gate_mixer_id) = voice.graph.global_gatemixer_node {
                voice.graph.add_connection(Connection {
                    from_node: gate_mixer_id,
                    from_port: PortId::CombinedGate,
                    to_node: glide_id,
                    to_port: PortId::CombinedGate,
                    amount: 1.0,
                    modulation_type: ModulationType::Additive,
                    modulation_transform: ModulationTransformation::None,
                });
            }
        }
        Ok(glide_id.0.as_u128() as usize)
    }

    pub fn create_glide_node(&mut self, glide_time: f32) -> Result<NodeId, String> {
        self.ensure_global_nodes()?;
        let glide_id = NodeId::new();
        for voice in &mut self.voices {
            voice
                .graph
                .add_node_with_id(glide_id, Box::new(Glide::new(self.voice_rate, glide_time)));
            voice.graph.global_glide_node = Some(glide_id);
            if let Some(global_freq) = voice.graph.global_frequency_node {
                voice.graph.add_connection(Connection {
                    from_node: global_freq,
                    from_port: PortId::GlobalFrequency,
                    to_node: glide_id,
                    to_port: PortId::AudioInput0,
                    amount: 1.0,
                    modulation_type: ModulationType::Additive,
                    modulation_transform: ModulationTransformation::None,
                });
            }
            if let Some(gate_mixer_id) = voice.graph.global_gatemixer_node {
                voice.graph.add_connection(Connection {
                    from_node: gate_mixer_id,
                    from_port: PortId::CombinedGate,
                    to_node: glide_id,
                    to_port: PortId::CombinedGate,
                    amount: 1.0,
                    modulation_type: ModulationType::Additive,
                    modulation_transform: ModulationTransformation::None,
                });
            }
        }
        Ok(glide_id)
    }

    /// Insert a Glide node between the global frequency source and the target node's
    /// GlobalFrequency input, so that pitch changes are slewed.
    pub fn insert_glide_on_global_frequency_by_index(
        &mut self,
        glide_id: usize,
        target_node: usize,
    ) -> Result<(), String> {
        self.insert_glide_on_global_frequency(
            NodeId(Uuid::from_u128(glide_id as u128)),
            NodeId(Uuid::from_u128(target_node as u128)),
        )
    }

    pub fn insert_glide_on_global_frequency(
        &mut self,
        glide_id: NodeId,
        target_node: NodeId,
    ) -> Result<(), String> {
        let glide_node = glide_id;
        let target_node_id = target_node;

        for voice in &mut self.voices {
            let global_freq_id = voice
                .graph
                .global_frequency_node
                .ok_or_else(|| "GlobalFrequencyNode not found in voice graph".to_string())?;

            // Remove the direct GlobalFrequency -> target connection, if present.
            voice.graph.remove_specific_connection(
                global_freq_id,
                target_node_id,
                PortId::GlobalFrequency,
            );

            // Connect GlobalFrequency -> Glide input.
            voice.graph.add_connection(Connection {
                from_node: global_freq_id,
                from_port: PortId::GlobalFrequency,
                to_node: glide_node,
                to_port: PortId::AudioInput0,
                amount: 1.0,
                modulation_type: ModulationType::Additive,
                modulation_transform: ModulationTransformation::None,
            });

            // Connect Glide output -> target GlobalFrequency input.
            voice.graph.add_connection(Connection {
                from_node: glide_node,
                from_port: PortId::AudioOutput0,
                to_node: target_node_id,
                to_port: PortId::GlobalFrequency,
                amount: 1.0,
                modulation_type: ModulationType::Additive,
                modulation_transform: ModulationTransformation::None,
            });
        }

        Ok(())
    }

    // pub fn create_noise(&mut self) -> Result<usize, String> {
    //     let mut noise_id = NodeId(0);
    //     for voice in &mut self.voices {
    //         noise_id = voice
    //             .graph
    //             .add_node(Box::new(NoiseGenerator::new(self.sample_rate)));
    //     }
    //     Ok(noise_id.0)
    // }

    // Connection methods
    pub fn connect_nodes_by_index(
        &mut self,
        from_node: usize,
        from_port: PortId,
        to_node: usize,
        to_port: PortId,
        amount: f32,
        modulation_type: ModulationType,
        modulation_transform: ModulationTransformation,
    ) -> Result<(), String> {
        self.connect_nodes(
            NodeId(Uuid::from_u128(from_node as u128)),
            from_port,
            NodeId(Uuid::from_u128(to_node as u128)),
            to_port,
            amount,
            modulation_type,
            modulation_transform,
        )
    }

    pub fn connect_nodes(
        &mut self,
        from_node: NodeId,
        from_port: PortId,
        to_node: NodeId,
        to_port: PortId,
        amount: f32,
        modulation_type: ModulationType,
        modulation_transform: ModulationTransformation,
    ) -> Result<(), String> {
        let connection = Connection {
            from_node,
            from_port,
            to_node,
            to_port,
            amount,
            modulation_type,
            modulation_transform,
        };

        for voice in &mut self.voices {
            voice.graph.add_connection(connection.clone());
        }
        Ok(())
    }

    // Parameter update methods
    pub fn update_oscillator(
        &mut self,
        oscillator_id: NodeId,
        params: &AnalogOscillatorStateUpdate,
    ) -> Result<(), String> {
        for voice in &mut self.voices {
            let node = voice
                .graph
                .get_node_mut(oscillator_id)
                .ok_or_else(|| "Node not found in one of the voices".to_string())?;
            let osc = node
                .as_any_mut()
                .downcast_mut::<AnalogOscillator>()
                .ok_or_else(|| {
                    "Node is not an AnalogOscillator in one of the voices".to_string()
                })?;
            osc.update_params(params);
        }
        Ok(())
    }

    /// The quality and the unison width of an oscillator, analog or wavetable. The
    /// other updates of an oscillator leave them as they are.
    pub fn update_oscillator_tone(&mut self, oscillator_id: NodeId, tone: OscillatorTone) {
        for voice in &mut self.voices {
            let Some(node) = voice.graph.get_node_mut(oscillator_id) else {
                continue;
            };
            let node = node.as_any_mut();
            if let Some(osc) = node.downcast_mut::<AnalogOscillator>() {
                osc.set_tone(tone);
            } else if let Some(osc) = node.downcast_mut::<WavetableOscillator>() {
                osc.set_tone(tone);
            }
        }
    }

    pub fn update_wavetable_oscillator(
        &mut self,
        oscillator_id: NodeId,
        params: &WavetableOscillatorStateUpdate,
    ) -> Result<(), String> {
        for voice in &mut self.voices {
            let node = voice
                .graph
                .get_node_mut(oscillator_id)
                .ok_or_else(|| "Node not found in one of the voices".to_string())?;
            let osc = node
                .as_any_mut()
                .downcast_mut::<WavetableOscillator>()
                .ok_or_else(|| {
                    "Node is not a WavetableOscillator in one of the voices".to_string()
                })?;
            osc.update_params(params);
        }
        Ok(())
    }

    pub fn update_envelope(
        &mut self,
        node_id: NodeId,
        attack: f32,
        decay: f32,
        sustain: f32,
        release: f32,
        attack_curve: f32,
        decay_curve: f32,
        release_curve: f32,
        active: bool,
    ) -> Result<(), String> {
        self.update_envelope_node(
            node_id,
            attack,
            decay,
            sustain,
            release,
            attack_curve,
            decay_curve,
            release_curve,
            active,
        )
    }

    pub fn update_envelope_by_index(
        &mut self,
        node_id: usize,
        attack: f32,
        decay: f32,
        sustain: f32,
        release: f32,
        attack_curve: f32,
        decay_curve: f32,
        release_curve: f32,
        active: bool,
    ) -> Result<(), String> {
        self.update_envelope_node(
            NodeId(Uuid::from_u128(node_id as u128)),
            attack,
            decay,
            sustain,
            release,
            attack_curve,
            decay_curve,
            release_curve,
            active,
        )
    }

    pub fn update_envelope_node(
        &mut self,
        node_id: NodeId,
        attack: f32,
        decay: f32,
        sustain: f32,
        release: f32,
        attack_curve: f32,
        decay_curve: f32,
        release_curve: f32,
        active: bool,
    ) -> Result<(), String> {
        self.configure_envelope(node_id, |config| EnvelopeConfig {
            attack,
            decay,
            sustain,
            release,
            attack_curve,
            decay_curve,
            release_curve,
            active,
            ..config.clone()
        })
    }

    /// Gives an envelope the configuration `change` makes of its own, in every voice.
    fn configure_envelope(
        &mut self,
        node_id: NodeId,
        change: impl Fn(&EnvelopeConfig) -> EnvelopeConfig,
    ) -> Result<(), String> {
        let mut errors: Vec<String> = Vec::new();

        for i in 0..self.voices.len() {
            let (done, rest) = self.voices.split_at_mut(i);
            if let Some(node) = rest[0].graph.get_node_mut(node_id) {
                if let Some(env) = node.as_any_mut().downcast_mut::<Envelope>() {
                    let config = EnvelopeConfig {
                        attack_smoothing_samples: 16,
                        ..change(env.config())
                    };
                    let active = config.active;
                    // The first voice's has the new curves' tables.
                    let twin = (!env.has_curves_of(&config))
                        .then(|| done.first())
                        .flatten()
                        .and_then(|voice| voice.graph.get_node(node_id))
                        .and_then(|node| node.as_any().downcast_ref::<Envelope>());
                    env.update_config_with(config, twin);
                    env.set_active(active);
                } else {
                    errors.push(format!("Voice {}: Node is not an Envelope", i));
                }
            } else {
                errors.push(format!("Voice {}: Node not found", i));
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    pub fn update_filters_by_index(
        &mut self,
        filter_id: usize,
        cutoff: f32,
        resonance: f32,
        gain: f32,
        key_tracking: f32,
        comb_frequency: f32,
        comb_dampening: f32,
        _oversampling: u32,
        filter_type: FilterType,
        filter_slope: FilterSlope,
    ) -> Result<(), String> {
        self.update_filters(
            NodeId(Uuid::from_u128(filter_id as u128)),
            cutoff,
            resonance,
            gain,
            key_tracking,
            comb_frequency,
            comb_dampening,
            _oversampling,
            filter_type,
            filter_slope,
        )
    }

    pub fn update_filters(
        &mut self,
        filter_id: NodeId,
        cutoff: f32,
        resonance: f32,
        gain: f32,
        key_tracking: f32,
        comb_frequency: f32,
        comb_dampening: f32,
        oversampling: u32,
        filter_type: FilterType,
        filter_slope: FilterSlope,
    ) -> Result<(), String> {
        for voice in &mut self.voices {
            if let Some(node) = voice.graph.get_node_mut(filter_id) {
                if let Some(filter) = node.as_any_mut().downcast_mut::<FilterCollection>() {
                    filter.set_filter_type(filter_type);
                    filter.set_filter_slope(filter_slope);
                    filter.set_params(cutoff, resonance);
                    filter.set_comb_target_frequency(comb_frequency);
                    filter.set_comb_dampening(comb_dampening);
                    filter.set_gain_db(gain * 24.0 - 12.0);
                    filter.set_keyboard_tracking_sensitivity(key_tracking);
                    filter.set_oversampling(oversampling);
                } else {
                    return Err("Node is not a Filter".to_string());
                }
            } else {
                return Err("Node not found".to_string());
            }
        }
        Ok(())
    }

    /// Whether a filter filters, how it answers to its settings (0 classic, 1 exact)
    /// and how far its ladder is driven.
    pub fn update_filter_mode(
        &mut self,
        filter_id: NodeId,
        active: bool,
        response: u8,
        drive: f32,
    ) -> Result<(), String> {
        for voice in &mut self.voices {
            let filter = voice
                .graph
                .get_node_mut(filter_id)
                .ok_or_else(|| "Node not found".to_string())?
                .as_any_mut()
                .downcast_mut::<FilterCollection>()
                .ok_or_else(|| "Node is not a Filter".to_string())?;
            filter.set_bypassed(!active);
            filter.set_response(FilterResponse::from_code(response));
            filter.set_drive(drive);
        }
        Ok(())
    }

    // pub fn update_noise(
    //     &mut self,
    //     noise_id: usize,
    //     params: &NoiseUpdateParams,
    // ) -> Result<(), String> {
    //     for voice in &mut self.voices {
    //         if let Some(node) = voice.graph.get_node_mut(NodeId(noise_id)) {
    //             if let Some(noise) = node.as_any_mut().downcast_mut::<NoiseGenerator>() {
    //                 noise.update(NoiseUpdate {
    //                     noise_type: params.noise_type.into(),
    //                     cutoff: params.cutoff * self.sample_rate,
    //                     gain: params.gain,
    //                     enabled: params.enabled,
    //                 });
    //             } else {
    //                 return Err("Node is not a NoiseGenerator".to_string());
    //             }
    //         } else {
    //             return Err("Node not found".to_string());
    //         }
    //     }
    //     Ok(())
    // }
}

unsafe impl Send for AudioEngine {}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(feature = "wasm"))]
    #[test]
    fn process_with_frame_outputs_audio_when_gate_is_active() {
        let sample_rate = 48_000.0;
        let mut engine = AudioEngine::new(sample_rate, 1);
        engine.init(sample_rate, 1);

        let voice = engine.voices.get_mut(0).expect("voice should exist");
        let osc_id = voice.graph.add_node(Box::new(AnalogOscillator::new(
            sample_rate,
            Waveform::Sine,
            engine.wavetable_banks.clone(),
        )));
        let mixer_id = voice.graph.add_node(Box::new(Mixer::new()));
        voice.graph.set_output_node(mixer_id);

        voice.graph.add_connection(Connection {
            from_node: osc_id,
            from_port: PortId::AudioOutput0,
            to_node: mixer_id,
            to_port: PortId::AudioInput0,
            amount: 1.0,
            modulation_type: ModulationType::Additive,
            modulation_transform: ModulationTransformation::None,
        });

        let mut frame = AutomationFrame::with_dimensions(engine.num_voices(), MACRO_COUNT, 64);
        frame.set_voice_values(0, 1.0, 440.0, 1.0, 1.0);

        let mut left = [0.0f32; 128];
        let mut right = [0.0f32; 128];

        engine.process_with_frame(&frame, 1.0, &mut left, &mut right);
        engine.process_with_frame(&frame, 1.0, &mut left, &mut right);

        let has_signal = left
            .iter()
            .chain(right.iter())
            .any(|&sample| sample.abs() > 1e-6);

        assert!(has_signal, "expected audio output after gate activation");
    }

    /// With gains sample by sample a voice is added in lanes, but for one whose sound is captured.
    #[test]
    fn a_voice_is_added_the_same_in_lanes_and_one_sample_after_the_other() {
        for frames in [128, 13, 1] {
            let wave = |step: f32| -> Vec<f32> {
                (0..frames).map(|i| (1.0 + i as f32 * step).sin()).collect()
            };
            let (voice, lane) = ((wave(0.7), wave(1.9)), wave(0.05));
            let added = |capture: Option<&mut [f32]>| {
                let (mut left, mut right, mut peak) = (wave(0.3), wave(0.4), 9.0);
                mix_voice(
                    (&mut left, &mut right),
                    (&voice.0, &voice.1),
                    1.0,
                    Some(&lane),
                    Some(&mut peak),
                    capture,
                );
                (left, right, peak)
            };
            assert_eq!(added(None), added(Some(&mut vec![0.0; frames])));
            let most = |x: &[f32]| x.iter().copied().fold(0.0, f32::max);
            assert_eq!(highest(&voice.0), most(&voice.0));
        }
        assert_eq!(highest(&[-1.0; 9]), 0.0);
    }
}
