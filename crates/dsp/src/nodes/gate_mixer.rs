use crate::traits::{Inputs, Outputs};
use rustc_hash::FxHashMap;

use crate::graph::{ModulationProcessor, ModulationSource, ModulationTransformation};
use crate::{AudioNode, PortId};
use std::any::Any;

/// The gate at a node's [`PortId::CombinedGate`]: the sum of what is connected, which
/// nearly always is the gate mixer alone.
pub(super) fn read_gate<N: ModulationProcessor>(inputs: &Inputs<'_>, gate: &mut [f32]) {
    let sources = inputs.get(&PortId::CombinedGate).unwrap_or(&[]);
    if let [only] = sources {
        let plain = only.amount == 1.0 && only.transformation == ModulationTransformation::None;
        if plain && only.buffer.len() >= gate.len() {
            gate.copy_from_slice(&only.buffer[..gate.len()]);
            return;
        }
    }
    gate.fill(0.0);
    for source in sources {
        N::apply_add(source.buffer, gate, source.amount, source.transformation);
    }
}

pub struct GateMixer {}

impl Default for GateMixer {
    fn default() -> Self {
        Self::new()
    }
}

impl GateMixer {
    pub fn new() -> Self {
        Self {}
    }

    /// The first source's buffer, when it covers the block.
    fn gate<'a>(
        maybe_sources: Option<&'a [ModulationSource]>,
        buffer_size: usize,
    ) -> Option<&'a [f32]> {
        let buffer = maybe_sources?.first()?.buffer;
        (buffer.len() >= buffer_size).then(|| &buffer[..buffer_size])
    }
}

impl AudioNode for GateMixer {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        let mut ports = FxHashMap::default();
        // Define two inputs and one output.
        ports.insert(PortId::GlobalGate, false);
        ports.insert(PortId::ArpGate, false);
        ports.insert(PortId::CombinedGate, true);
        ports
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        // If an input is missing, default to 1.0 (neutral for multiplication).
        // A missing gate counts as open (1.0, neutral for the product).
        let global_gate = Self::gate(inputs.get(&PortId::GlobalGate), buffer_size);
        let arp_gate = Self::gate(inputs.get(&PortId::ArpGate), buffer_size);

        if let Some(out_buffer) = outputs.get_mut(&PortId::CombinedGate) {
            let out = &mut out_buffer[..buffer_size];
            match (global_gate, arp_gate) {
                (Some(global), Some(arp)) => {
                    for ((out, g), a) in out.iter_mut().zip(global).zip(arp) {
                        *out = g * a;
                    }
                }
                (Some(gate), None) | (None, Some(gate)) => out.copy_from_slice(gate),
                (None, None) => out.fill(1.0),
            }
        }
    }

    fn reset(&mut self) {}
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn is_active(&self) -> bool {
        true
    }
    fn set_active(&mut self, _active: bool) {}
    fn name(&self) -> &'static str {
        "Gate Mixer"
    }
    fn node_type(&self) -> &str {
        "gatemixer"
    }
}
