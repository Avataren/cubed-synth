use crate::{
    graph::{ModulationTransformation, ModulationType},
    nodes::{GlobalVelocityNode, Lfo},
    traits::Note,
    AudioGraph, AudioNode, MacroManager, ModulationTarget, NodeId, PortId,
};

#[derive(Debug)]
pub struct Voice {
    pub id: usize,
    pub graph: AudioGraph,
    pub output_node: NodeId,

    // Voice state
    buffer_size: usize,
    pub current_gate: f32,
    pub current_frequency: f32,
    pub current_velocity: f32,
    pub active: bool,
    macro_manager: MacroManager,
    /// An envelope was in its release when the last block ended.
    was_releasing: bool,
    /// The gate was up when the last block ended.
    was_gated: bool,
    ring: Ring,
}

/// How loud a voice rings that only its sound keeps running, to tell one that
/// dies away from one that never will.
#[derive(Debug)]
struct Ring {
    frames: usize,
    loudest: f32,
    /// The loudest of the stretch before.
    before: f32,
}

impl Ring {
    /// About 4 s: longer than a slow beating takes to come round.
    const STRETCH: usize = 192_000;
    const NEW: Ring = Ring {
        frames: 0,
        loudest: 0.0,
        before: f32::INFINITY,
    };

    /// Takes a block's level; whether the sound has stopped falling.
    fn goes_on(&mut self, level: f32, frames: usize) -> bool {
        self.loudest = self.loudest.max(level);
        self.frames += frames;
        if self.frames < Self::STRETCH {
            return false;
        }
        // Under half a decibel in a whole stretch.
        let steady = self.loudest > 0.95 * self.before;
        *self = Ring {
            before: self.loudest,
            ..Self::NEW
        };
        steady
    }
}

/// Whether every sample is a number and below +120 dBFS (a pitch: below 1 MHz):
/// anything else comes from a broken host or settings no filter stands.
fn sounds_sane(samples: &[f32]) -> bool {
    const ABSURD: f32 = 1e6;
    // Without its sign a sample's bits order as its size does, with the infinities
    // and what is no number above all others.
    let size = |x: &f32| (x.to_bits() & 0x7fff_ffff) as i32;
    samples.iter().map(size).fold(0, i32::max) < ABSURD.to_bits() as i32
}

impl Voice {
    pub fn new(id: usize, buffer_size: usize) -> Self {
        let buffer_size = buffer_size.max(1);
        Self::with_graph(id, buffer_size, AudioGraph::new(buffer_size))
    }

    /// A voice with nothing in it, for a patch to fill: [`new`](Self::new) and
    /// [`clear`](Self::clear), without building the nodes that are thrown away.
    pub(crate) fn new_empty(id: usize, buffer_size: usize) -> Self {
        let buffer_size = buffer_size.max(1);
        // The velocity node of `new` would have drawn its table here, and what is
        // built after it is seeded by what comes next.
        crate::seed::skip_deterministic(GlobalVelocityNode::SEED_BYTES);
        let mut voice = Self::with_graph(id, buffer_size, AudioGraph::new_empty(buffer_size));
        voice.graph.output_node = None;
        voice
    }

    fn with_graph(id: usize, buffer_size: usize, mut graph: AudioGraph) -> Self {
        let macro_manager = MacroManager::new(4, &mut graph.buffer_pool, buffer_size);
        let output_node = NodeId::default();
        graph.set_output_node(output_node);

        Self {
            id,
            graph,
            output_node,
            buffer_size,
            current_gate: 0.0,
            current_frequency: 440.0,
            current_velocity: 1.0,
            active: false,
            macro_manager,
            was_releasing: false,
            was_gated: false,
            ring: Ring::NEW,
        }
    }

    pub fn clear(&mut self) {
        // Clear the graph
        self.graph.clear();

        // Clear stored node references
        self.output_node = NodeId::default();

        // Reset state
        self.current_gate = 0.0;
        self.current_frequency = 440.0;
        self.active = false;
        self.was_releasing = false;
        self.was_gated = false;

        // Clear macro manager
        self.macro_manager.clear(&mut self.graph.buffer_pool);
    }

    /// Forgets the note: envelopes closed, filters and strings still, oscillators at
    /// the start of their cycle. Settings stay.
    pub fn silence(&mut self) {
        for node in self.graph.nodes.values_mut() {
            node.reset();
        }
        self.active = false;
        self.was_releasing = false;
        self.was_gated = false;
    }

    /// Ends a voice nobody hears: what keeps it running after its gate (an envelope's
    /// release) is over, the rest stays as it is, so its oscillators and LFOs go on from
    /// where they are. [`silence`](Self::silence) starts everything over.
    pub fn end_unheard(&mut self) {
        for node in self.graph.nodes.values_mut() {
            if node.keeps_sounding() {
                node.reset();
            }
        }
        self.active = false;
        self.was_releasing = false;
        self.was_gated = false;
        self.ring = Ring::NEW;
    }

    pub fn set_output_node(&mut self, node: NodeId) {
        self.output_node = node;
        self.graph.set_output_node(node);
    }

    // pub fn add_oscillator(&mut self, sample_rate: f32) -> NodeId {
    //     let osc = ModulatableOscillator::new(sample_rate);
    //     let osc_id = self.graph.add_node(Box::new(osc));
    //     self.oscillators.push(osc_id);
    //     osc_id
    // }

    pub fn update_active_state(&mut self) {
        // For physical modeling synths like Karplus-Strong:
        // We need to keep processing even after envelopes finish
        // as the resonant structures (comb filters, etc.) need to decay naturally

        // A voice is active if:
        // 1. Gate is currently on (note is being held), OR
        // 2. There are active envelopes connected to the output path, OR
        // 3. There is significant audio output from the voice (for decay tails)

        let gate_active = self.current_gate > 0.0;
        let has_active_envelopes = self.has_active_envelopes();
        // The block in which the last release ends: a voice its envelope has closed
        // is exactly zero by now and stops here, one that rings on (a string, a
        // comb behind the envelope) does not. So does one whose envelopes have no
        // release, where the gate ends; a sample that plays on may be zero for a
        // moment there.
        let released = std::mem::replace(&mut self.was_releasing, has_active_envelopes);
        let gated = std::mem::replace(&mut self.was_gated, gate_active);
        let endless = self.graph.drones || self.graph.macro_drones;
        let has_audio_output = !endless
            && if released {
                self.end_sounds(1)
            } else if gated {
                self.end_sounds(4)
            } else {
                self.has_significant_audio_output()
            };

        let held = gate_active || has_active_envelopes;
        self.active = held || has_audio_output;
        if held || !has_audio_output {
            self.ring = Ring::NEW;
        }
    }

    /// Ends a voice that only its sound keeps running once that no longer dies
    /// away (a filter that oscillates by itself): its host would never get it back.
    fn end_endless_ring(&mut self, left: &mut [f32], right: &mut [f32]) {
        if !self.active || self.was_gated || self.was_releasing {
            return;
        }
        if self.ring.goes_on(self.output_level(), self.buffer_size) {
            for side in [left, right] {
                let step = 1.0 / side.len().max(1) as f32;
                for (i, x) in side.iter_mut().enumerate() {
                    *x *= 1.0 - (i + 1) as f32 * step;
                }
            }
            self.active = false;
            self.ring = Ring::NEW;
        }
    }

    /// Whether a node has more to say after the gate: an envelope in its release.
    pub(crate) fn has_active_envelopes(&self) -> bool {
        self.graph.nodes.values().any(|node| node.keeps_sounding())
    }

    /// The left and right buffers the output node last wrote.
    fn output_buffers(&self) -> impl Iterator<Item = &[f32]> {
        [PortId::AudioOutput0, PortId::AudioOutput1]
            .into_iter()
            .filter_map(|port| self.graph.node_buffers.get(&(self.output_node, port)))
            .map(|&index| self.graph.buffer_pool.copy_out(index))
    }

    /// Whether one of the block's last `count` samples is anything but zero.
    fn end_sounds(&self, count: usize) -> bool {
        self.output_buffers()
            .any(|buffer| buffer.iter().rev().take(count).any(|x| *x != 0.0))
    }

    /// Whether the voice is still heard, envelopes or not (a string, a comb).
    fn has_significant_audio_output(&self) -> bool {
        // -80 dB
        const SILENCE_THRESHOLD: f32 = 0.0001;
        self.output_level() > SILENCE_THRESHOLD
    }

    /// The RMS of the block the output node last wrote, of the louder side.
    fn output_level(&self) -> f32 {
        self.output_buffers().fold(0.0, |level: f32, buffer| {
            let sum_squared: f32 = buffer.iter().map(|x| x * x).sum();
            level.max((sum_squared / buffer.len() as f32).sqrt())
        })
    }

    //this doesn't quite work yet, dont use
    pub fn has_active_lfos(&self) -> bool {
        self.graph.nodes.iter().any(|(_id, node)| {
            if let Some(lfo) = node.as_any().downcast_ref::<Lfo>() {
                lfo.is_active()
            } else {
                false
            }
        })
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn get_current_gate(&self) -> f32 {
        self.current_gate
    }

    pub fn get_current_frequency(&self) -> f32 {
        self.current_frequency
    }

    pub fn add_macro_modulation(
        &mut self,
        macro_index: usize,
        target_node: NodeId,
        target_port: PortId,
        amount: f32,
        modulation_type: ModulationType,
        modulation_transform: ModulationTransformation,
    ) -> Result<(), String> {
        // First add the modulation target to the macro manager to get the buffer
        self.macro_manager.add_modulation(
            macro_index,
            ModulationTarget {
                node_id: target_node,
                port_id: target_port,
                amount,
                modulation_type,
                modulation_transform,
            },
        )?;

        // Get the buffer index that the macro manager is using
        let buffer_idx = self
            .macro_manager
            .get_macro_buffer_idx(macro_index)
            .ok_or_else(|| "Failed to get macro buffer index".to_string())?;

        // Since the macro modulation isn't coming from a regular node,
        // we supply a reserved NodeId (for example, NodeId(usize::MAX)) as the source.
        self.graph.add_macro_connection(
            buffer_idx,
            target_node,
            target_port,
            amount,
            modulation_type,
            modulation_transform,
        );
        self.graph.make_room_for_macros(&self.macro_manager);

        Ok(())
    }

    pub fn remove_macro_route(
        &mut self,
        macro_index: usize,
        target_node: NodeId,
        target_port: PortId,
    ) -> Result<bool, String> {
        self.macro_manager
            .remove_target(macro_index, target_node, target_port)?;

        if let Some(buffer_idx) = self.macro_manager.get_macro_buffer_idx(macro_index) {
            self.graph
                .remove_macro_connection(buffer_idx, target_node, target_port);
        }

        Ok(true)
    }

    pub fn clear_macros(&mut self) {
        self.macro_manager.clear(&mut self.graph.buffer_pool);
    }

    pub fn update_macro(&mut self, macro_index: usize, values: &[f32]) -> Result<(), String> {
        if self.follows_macro(macro_index) && !sounds_sane(values) {
            return Ok(());
        }
        self.macro_manager
            .update_macro(macro_index, values, &mut self.graph.buffer_pool)
    }

    /// Whether macro `index` drives anything.
    pub(crate) fn follows_macro(&self, index: usize) -> bool {
        self.macro_manager.has_targets(index)
    }

    pub fn process_audio(
        &mut self,
        gate_buffer: &[f32],
        frequency_buffer: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
    ) {
        // First, let's process the audio - we need to do this before checking
        // has_significant_audio_output to have valid output buffers to analyze

        let gate_present = gate_buffer.iter().any(|&g| g > 0.0);

        // A pitch that is no number would stay in what follows the pitch: it is no
        // note at all.
        let played = [
            self.current_gate,
            self.current_frequency,
            self.current_velocity,
        ];
        let lanes = [gate_buffer, frequency_buffer, &played];
        if !lanes.into_iter().all(sounds_sane) {
            self.break_off(output_left, output_right);
            return;
        }

        if self.is_active() || gate_present {
            // Normal processing path for active voices
            let single_gate = [self.current_gate];
            let gate_slice = if gate_buffer.is_empty() {
                &single_gate
            } else {
                gate_buffer
            };

            // Use full gate buffer so envelopes see per-sample changes.
            self.graph.set_gate(gate_slice);
            let single_frequency = [self.current_frequency];
            let frequency_slice = if frequency_buffer.is_empty() {
                &single_frequency
            } else {
                frequency_buffer
            };

            self.graph.set_frequency(frequency_slice);
            self.graph.set_velocity(&[self.current_velocity]);
            let note = Note {
                frequency: frequency_slice,
            };
            for node in self.graph.nodes.values_mut() {
                node.note(&note);
            }
            self.graph.process_audio_with_macros(
                Some(&self.macro_manager),
                output_left,
                output_right,
            );
            if !sounds_sane(output_left) || !sounds_sane(output_right) {
                // It would go round in a filter or a feedback loop for good.
                self.break_off(output_left, output_right);
                return;
            }
        } else {
            self.rest(1);
            // Clear the output
            output_left.fill(0.0);
            output_right.fill(0.0);
            return;
        }

        // Update the active state for the next cycle
        self.update_active_state();
        self.end_endless_ring(output_left, output_right);

        // Debug info can be helpful during development
        // if self.is_active() {
        //     web_sys::console::log_1(&format!(
        //         "Voice {} active: gate={}, has_env={}, has_output={}",
        //         self.id,
        //         self.current_gate > 0.0,
        //         self.has_active_envelopes(),
        //         self.has_significant_audio_output()
        //     ).into());
        // }
    }

    /// A block that went wrong: silence, and nothing of it stays.
    fn break_off(&mut self, output_left: &mut [f32], output_right: &mut [f32]) {
        output_left.fill(0.0);
        output_right.fill(0.0);
        self.silence();
        self.graph.clear_sound();
    }

    /// Blocks of the voice's in which it has nothing to play (it is not active and
    /// its gate is closed): only what runs on regardless moves, a free-running LFO.
    pub(crate) fn rest(&mut self, blocks: usize) {
        for _ in 0..blocks {
            self.graph.rest(self.buffer_size);
        }
        // Not rendered: the nodes' buffers hold an older block.
        self.active = false;
        self.was_releasing = false;
        self.was_gated = false;
    }

    pub fn buffer_size(&self) -> usize {
        self.buffer_size
    }
}
