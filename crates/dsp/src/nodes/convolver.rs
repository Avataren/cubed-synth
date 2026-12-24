// convolver.rs

use crate::traits::{Inputs, Outputs};
use rustc_hash::FxHashMap;
use std::any::Any;
use std::borrow::Cow;

// Removed: use web_sys::console; // No longer needed

// Import ModulationProcessor and ModulationSource from the graph module.
use super::copy_input;
use super::effect_kit::{ramp_frames, Ramp};
use super::partitioned::Partitioned;
use crate::graph::ModulationProcessor;
use crate::impulse_generator::ImpulseRecipe;
use crate::traits::{AudioNode, PortId, StereoEffect}; // Ensure these paths are correct

/// Where a convolver's impulse response comes from.
enum Source {
    Samples(Vec<Vec<f32>>),
    /// Worked out when it is needed: two seconds of plate take longer to make than the
    /// rest of a synth, and hardly a patch turns its convolver on.
    Recipe(ImpulseRecipe),
}

impl Source {
    fn channels(&self) -> Cow<'_, [Vec<f32>]> {
        match self {
            Source::Samples(channels) => Cow::Borrowed(channels),
            Source::Recipe(recipe) => Cow::Owned(vec![recipe.render()]),
        }
    }
}

/// A convolution reverb. Assumes only audio inputs are connected, uses
/// self.wet_level for mix.
pub struct Convolver {
    enabled: bool,
    source: Source,
    /// The convolution, once it is built. Until then the sound passes as it is.
    built: Option<Partitioned>,
    #[cfg(not(target_arch = "wasm32"))]
    order: Option<std::sync::Arc<builder::Order>>,
    pub wet_level: f32,
    /// `wet_level` as it is heard.
    mix: Ramp,
    pub partition_size: usize,
    pub sample_rate: f32,
    temp_wet_l: Vec<f32>,
    temp_wet_r: Vec<f32>,
    /// It has sounded since it was reset: a new setting may not jump.
    running: bool,
}

/// What a response is multiplied by, so that a quiet one and a loud one, a short one
/// and a long one reverberate about as loud.
fn calibration(channels: &[Vec<f32>]) -> f32 {
    let total_samples = channels.iter().map(|ch| ch.len()).sum::<usize>();
    let mut power: f32 = channels
        .iter()
        .flat_map(|ch| ch.iter())
        .map(|&s| s * s)
        .sum();
    if total_samples > 0 && power > 0.0 {
        power = (power / (total_samples as f32)).sqrt();
    } else {
        power = 0.0;
    }
    let min_power = 0.000125;
    if !power.is_finite() || power < min_power {
        power = min_power;
    }
    let gain_calibration = 0.00125;
    let mut scale = 1.0 / power;
    scale *= gain_calibration;
    scale
}

fn build(source: &Source, partition_size: usize) -> Partitioned {
    let mut channels = source.channels().into_owned();
    let scale = calibration(&channels);
    for sample in channels.iter_mut().flatten() {
        *sample *= scale;
    }
    Partitioned::new(&channels, partition_size.max(1).next_power_of_two())
}

/// Builds convolvers that are switched on while they play, on a thread of its own: the
/// audio thread asks, plays on without, and takes the result when it is there.
#[cfg(not(target_arch = "wasm32"))]
mod builder {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
    use std::thread::Thread;

    use super::{build, Partitioned, Source};
    use crate::impulse_generator::ImpulseRecipe;

    pub struct Order {
        recipe: ImpulseRecipe,
        partition_size: usize,
        asked: AtomicBool,
        wanted: AtomicBool,
        ready: AtomicBool,
        result: Mutex<Option<Partitioned>>,
    }

    struct Builder {
        thread: Thread,
        orders: Arc<Mutex<Vec<Weak<Order>>>>,
    }

    /// The thread sleeps unless something is asked for. It is there from the first
    /// convolver on, because starting one is nothing for an audio thread.
    fn builder() -> Option<&'static Builder> {
        static BUILDER: OnceLock<Option<Builder>> = OnceLock::new();
        BUILDER
            .get_or_init(|| {
                let orders = Arc::new(Mutex::new(Vec::new()));
                let theirs = orders.clone();
                let thread = std::thread::Builder::new()
                    .name("convolver builder".into())
                    .spawn(move || work(&theirs))
                    .ok()?;
                Some(Builder {
                    thread: thread.thread().clone(),
                    orders,
                })
            })
            .as_ref()
    }

    fn work(orders: &Mutex<Vec<Weak<Order>>>) {
        loop {
            let wanted = {
                let orders = orders.lock().unwrap_or_else(PoisonError::into_inner);
                orders
                    .iter()
                    .filter_map(Weak::upgrade)
                    .find(|order| order.wanted.swap(false, Ordering::Acquire))
            };
            let Some(order) = wanted else {
                std::thread::park();
                continue;
            };
            let built = build(&Source::Recipe(order.recipe), order.partition_size);
            *order.result.lock().unwrap_or_else(PoisonError::into_inner) = Some(built);
            order.ready.store(true, Ordering::Release);
        }
    }

    impl Order {
        /// Not on the audio thread. None if the machine gives no thread.
        pub fn new(recipe: ImpulseRecipe, partition_size: usize) -> Option<Arc<Order>> {
            let builder = builder()?;
            let order = Arc::new(Order {
                recipe,
                partition_size,
                asked: AtomicBool::new(false),
                wanted: AtomicBool::new(false),
                ready: AtomicBool::new(false),
                result: Mutex::new(None),
            });
            let mut orders = builder
                .orders
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            orders.retain(|order| order.strong_count() > 0);
            orders.push(Arc::downgrade(&order));
            Some(order)
        }

        /// Asks for it, once. Any thread; neither allocates nor waits.
        pub fn ask(&self) {
            if self.asked.swap(true, Ordering::Relaxed) {
                return;
            }
            self.wanted.store(true, Ordering::Release);
            if let Some(builder) = builder() {
                builder.thread.unpark();
            }
        }

        /// It, once it is there. Any thread; neither allocates nor waits.
        pub fn take(&self) -> Option<Partitioned> {
            if !self.ready.load(Ordering::Acquire) {
                return None;
            }
            self.result.try_lock().ok()?.take()
        }
    }
}

impl Convolver {
    pub fn new(impulse_response: Vec<f32>, partition_size: usize, sample_rate: f32) -> Self {
        Self::new_multi_channel(vec![impulse_response], partition_size, sample_rate)
    }

    /// Changes the mix; one that sounds glides there.
    pub fn set_wet_level(&mut self, wet_level: f32) {
        if wet_level.is_finite() {
            self.wet_level = wet_level.clamp(0.0, 1.0);
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.set_active(enabled);
    }

    /// Get the original impulse response data and metadata for serialization
    pub fn get_impulse_response_data(&self) -> (Vec<Vec<f32>>, f32, usize) {
        let channels = self.source.channels().into_owned();
        let count = channels.len();
        (channels, self.sample_rate, count)
    }

    pub fn new_multi_channel(
        impulse_response: Vec<Vec<f32>>,
        partition_size: usize,
        sample_rate: f32,
    ) -> Self {
        // --- Initialization Logic ---
        let num_ir_channels = impulse_response.len();
        assert!(
            !impulse_response.is_empty(),
            "Impulse response cannot be empty"
        );
        assert!(
            [1, 2, 4].contains(&num_ir_channels),
            "Impulse response must have 1, 2, or 4 channels (provided {})",
            num_ir_channels
        );
        let length = impulse_response.first().map_or(0, |ch| ch.len());
        assert!(length > 0, "Impulse response channels cannot be empty");

        let mut convolver = Self::unbuilt(
            Source::Samples(impulse_response),
            partition_size,
            sample_rate,
        );
        convolver.build();
        convolver
    }

    /// A convolver whose response is only worked out when it is first needed: by
    /// [`prepare`](AudioNode::prepare) if it is enabled then. One that is enabled later,
    /// while it plays, is dry until another thread has built it, a few hundredths of a
    /// second; in wasm, where there is none, it is built on the spot.
    pub fn from_recipe(recipe: ImpulseRecipe, partition_size: usize, sample_rate: f32) -> Self {
        let mut convolver = Self::unbuilt(Source::Recipe(recipe), partition_size, sample_rate);
        convolver.enabled = false;
        #[cfg(not(target_arch = "wasm32"))]
        {
            convolver.order = builder::Order::new(recipe, partition_size);
        }
        convolver
    }

    fn unbuilt(source: Source, partition_size: usize, sample_rate: f32) -> Self {
        // Blocks up to this long are convolved in one go.
        let longest = partition_size.max(128);
        Self {
            enabled: true,
            source,
            built: None,
            #[cfg(not(target_arch = "wasm32"))]
            order: None,
            wet_level: 0.2,
            mix: Ramp::new(0.2),
            partition_size,
            sample_rate,
            temp_wet_l: vec![0.0; longest],
            temp_wet_r: vec![0.0; longest],
            running: false,
        }
    }

    /// Builds the convolution here and now, if it is not built.
    fn build(&mut self) {
        if self.built.is_none() {
            self.built = Some(build(&self.source, self.partition_size));
        }
    }

    /// Takes the convolution from the builder, or asks for it.
    fn collect(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(order) = &self.order {
            if let Some(built) = order.take() {
                self.built = Some(built);
                // It fades in: so far everything was dry.
                self.mix.set(0.0, 0);
            } else if !self.running {
                order.ask();
            }
        }
    }

    // --- reset_state (Cleaned) ---
    pub fn reset_state(&mut self) {
        if let Some(built) = &mut self.built {
            built.reset();
        }
        self.mix.set(self.wet_level, 0);
        self.running = false;
    }

    /// Update the convolver's impulse response
    pub fn set_impulse_response(&mut self, impulse_response: Vec<f32>) {
        // Rebuild the convolver with the new impulse response
        let new_convolver = Self::new(impulse_response, self.partition_size, self.sample_rate);

        // Update all fields
        self.built = new_convolver.built;
        self.source = new_convolver.source;
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.order = None;
        }
    }
}

impl StereoEffect for Convolver {
    fn memory_samples(&self) -> Option<usize> {
        // Until it is built it stays awake, to ask for that.
        let memory = self.built.as_ref().map_or(usize::MAX, Partitioned::memory);
        let moving = self.mix.moving() || self.mix.target() != self.wet_level;
        Some(if moving { usize::MAX } else { memory })
    }

    fn skip(&mut self, samples: usize) {
        if let Some(built) = &mut self.built {
            built.skip(samples);
        }
    }

    fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.built.is_none() {
            self.collect();
        }
        let sounded = std::mem::replace(&mut self.running, true);
        let Some(built) = &mut self.built else {
            return; // no IR: pass the dry signal through
        };
        let frames = if sounded {
            ramp_frames(self.sample_rate)
        } else {
            0
        };
        self.mix.set(self.wet_level, frames);

        let longest = self.temp_wet_l.len();
        for (left, right) in left.chunks_mut(longest).zip(right.chunks_mut(longest)) {
            let len = left.len().min(right.len());
            let (left, right) = (&mut left[..len], &mut right[..len]);
            let wet_l = &mut self.temp_wet_l[..len];
            let wet_r = &mut self.temp_wet_r[..len];
            built.process([left, right], [wet_l, wet_r]);

            if self.mix.moving() {
                for i in 0..len {
                    let mix_factor = self.mix.next();
                    left[i] = wet_l[i] * mix_factor + left[i] * (1.0 - mix_factor);
                    right[i] = wet_r[i] * mix_factor + right[i] * (1.0 - mix_factor);
                }
            } else {
                let mix_factor = self.mix.value();
                for i in 0..len {
                    left[i] = wet_l[i] * mix_factor + left[i] * (1.0 - mix_factor);
                    right[i] = wet_r[i] * mix_factor + right[i] * (1.0 - mix_factor);
                }
            }
        }
    }
}

// ============================================================
// Implement the AudioNode trait for graph integration
// ============================================================
impl AudioNode for Convolver {
    // --- get_ports (Cleaned) ---
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        [
            (PortId::AudioInput0, false),
            (PortId::AudioInput1, false),
            (PortId::AudioOutput0, true),
            (PortId::AudioOutput1, true),
        ]
        .iter()
        .cloned()
        .collect()
    }

    // --- process (Cleaned) ---
    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        // Removed size check log

        if !self.enabled {
            // --- Disabled State (Pass-through dry signal) ---
            let maybe_in_l_buf = inputs
                .get(&PortId::AudioInput0)
                .and_then(|v| v.first())
                .map(|s| &s.buffer);
            let maybe_in_r_buf = inputs
                .get(&PortId::AudioInput1)
                .and_then(|v| v.first())
                .map(|s| &s.buffer);
            let fill_or_copy = |out_opt: Option<&mut &mut [f32]>, in_opt: Option<&&[f32]>| {
                if let Some(out_slice) = out_opt {
                    if let Some(in_buf_ref) = in_opt {
                        let in_buf = *in_buf_ref;
                        let copy_len = buffer_size.min(in_buf.len());
                        if copy_len > 0 {
                            out_slice[..copy_len].copy_from_slice(&in_buf[..copy_len]);
                        }
                        if copy_len < buffer_size {
                            out_slice[copy_len..buffer_size].fill(0.0);
                        }
                    } else {
                        out_slice[..buffer_size].fill(0.0);
                    }
                }
            };
            fill_or_copy(outputs.get_mut(&PortId::AudioOutput0), maybe_in_l_buf);
            let fallback_r_in = maybe_in_r_buf.or(maybe_in_l_buf);
            fill_or_copy(outputs.get_mut(&PortId::AudioOutput1), fallback_r_in);
            return;
        }

        // --- Get Audio Input Sources (a missing right input reuses the left) ---
        let input_l: Option<&[f32]> = inputs
            .get(&PortId::AudioInput0)
            .and_then(|s| s.first())
            .map(|s| s.buffer.get(..buffer_size).unwrap_or(s.buffer));
        let input_r: Option<&[f32]> = inputs
            .get(&PortId::AudioInput1)
            .and_then(|s| s.first())
            .map(|s| s.buffer.get(..buffer_size).unwrap_or(s.buffer))
            .or(input_l);

        let outs = outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let [Some(out_left), Some(out_right)] = outs else {
            return;
        };
        let out_left = &mut out_left[..buffer_size];
        let out_right = &mut out_right[..buffer_size];
        copy_input(out_left, input_l.unwrap_or(&[]));
        copy_input(out_right, input_r.unwrap_or(&[]));
        self.process_stereo(out_left, out_right);
    }

    fn as_stereo_effect(&mut self) -> Option<&mut dyn StereoEffect> {
        Some(self)
    }

    // --- Other trait methods ---
    fn reset(&mut self) {
        self.reset_state();
    }
    fn prepare(&mut self) {
        if self.enabled {
            self.build();
        }
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn is_active(&self) -> bool {
        self.enabled
    }
    fn set_active(&mut self, active: bool) {
        #[cfg(target_arch = "wasm32")]
        if active {
            self.build();
        }
        self.enabled = active;
    }
    fn name(&self) -> &'static str {
        "Convolver"
    }
    fn node_type(&self) -> &str {
        "convolver"
    }
}

impl ModulationProcessor for Convolver {}
