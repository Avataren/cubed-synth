use crate::{graph::ModulationTransformation, graph::ModulationType, NodeId, PortId};

#[derive(Debug, Clone)]
pub struct ModulationTarget {
    pub node_id: NodeId,
    pub port_id: PortId,
    pub amount: f32,
    pub modulation_type: ModulationType,
    pub modulation_transform: ModulationTransformation,
}

#[derive(Debug)]
pub struct ModulationMacro {
    value_buffer_idx: usize,
    targets: Vec<ModulationTarget>,
    /// The ports of the targets, as bits by [`PortId::index`].
    target_ports: u64,
    /// The bits of the number that the macro's buffer holds all through, if it is known.
    pub(super) held: Option<u32>,
}

impl ModulationMacro {
    pub fn new(buffer_idx: usize) -> Self {
        Self {
            value_buffer_idx: buffer_idx,
            targets: Vec::with_capacity(4), // Reasonable default capacity
            target_ports: 0,
            held: None,
        }
    }

    pub fn add_target(&mut self, target: ModulationTarget) {
        self.targets.push(target);
        self.note_ports();
    }

    pub fn remove_target(&mut self, node_id: NodeId, port_id: PortId) -> bool {
        let before = self.targets.len();
        self.targets
            .retain(|t| !(t.node_id == node_id && t.port_id == port_id));
        self.note_ports();
        before != self.targets.len()
    }

    pub fn clear_targets(&mut self) {
        self.targets.clear();
        self.note_ports();
    }

    fn note_ports(&mut self) {
        let bit = |target: &ModulationTarget| 1u64 << target.port_id.index();
        self.target_ports = self.targets.iter().map(bit).fold(0, |all, bit| all | bit);
    }

    pub fn target_ports(&self) -> u64 {
        self.target_ports
    }

    pub fn get_targets(&self) -> &[ModulationTarget] {
        &self.targets
    }

    pub fn get_value_buffer_idx(&self) -> usize {
        self.value_buffer_idx
    }
}
