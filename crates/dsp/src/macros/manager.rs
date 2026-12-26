use crate::traits::Outputs;

use super::types::{ModulationMacro, ModulationTarget};
use crate::graph::{AudioBufferPool, ModulationType};
use crate::{NodeId, PortId};

#[derive(Debug)]
pub struct MacroManager {
    macros: Vec<ModulationMacro>,
    buffer_size: usize,
}

impl MacroManager {
    pub fn new(num_macros: usize, buffer_pool: &mut AudioBufferPool, buffer_size: usize) -> Self {
        let mut macros = Vec::with_capacity(num_macros);
        for _ in 0..num_macros {
            let buffer_idx = buffer_pool.acquire(buffer_size);
            buffer_pool.fill(buffer_idx, 0.0);
            macros.push(ModulationMacro::new(buffer_idx));
        }
        Self {
            macros,
            buffer_size,
        }
    }

    pub fn add_modulation(
        &mut self,
        macro_index: usize,
        target: ModulationTarget,
    ) -> Result<(), String> {
        self.macros
            .get_mut(macro_index)
            .ok_or_else(|| format!("Invalid macro index: {}", macro_index))?
            .add_target(target);
        Ok(())
    }

    pub fn remove_target(
        &mut self,
        macro_index: usize,
        node_id: NodeId,
        port_id: PortId,
    ) -> Result<bool, String> {
        let macro_mod = self
            .macros
            .get_mut(macro_index)
            .ok_or_else(|| format!("Invalid macro index: {}", macro_index))?;
        Ok(macro_mod.remove_target(node_id, port_id))
    }

    pub fn clear_macro(&mut self, macro_index: usize) -> Result<(), String> {
        let macro_mod = self
            .macros
            .get_mut(macro_index)
            .ok_or_else(|| format!("Invalid macro index: {}", macro_index))?;
        macro_mod.clear_targets();
        Ok(())
    }

    pub fn has_active_macros(&self) -> bool {
        self.macros.iter().any(|m| !m.get_targets().is_empty())
    }

    /// Whether macro `macro_index` drives anything.
    pub(crate) fn has_targets(&self, macro_index: usize) -> bool {
        self.macros
            .get(macro_index)
            .is_some_and(|m| !m.get_targets().is_empty())
    }

    /// The ports the macros target, as bits by [`PortId::index`].
    pub fn target_ports(&self) -> u64 {
        self.macros
            .iter()
            .fold(0, |bits, m| bits | m.target_ports())
    }

    /// Update a macro’s buffer without per‐call allocation.
    pub fn update_macro(
        &mut self,
        macro_index: usize,
        values: &[f32],
        buffer_pool: &mut AudioBufferPool,
    ) -> Result<(), String> {
        if values.is_empty() {
            return Ok(());
        }

        let macro_mod = self
            .macros
            .get(macro_index)
            .ok_or_else(|| format!("Invalid macro index: {}", macro_index))?;
        // Nobody reads the values of a macro that goes nowhere.
        if macro_mod.get_targets().is_empty() {
            return Ok(());
        }
        let buffer_idx = macro_mod.get_value_buffer_idx();

        if buffer_idx >= buffer_pool.buffers.len() {
            return Err(format!("Buffer index {} out of range", buffer_idx));
        }

        let dest_buffer = &mut buffer_pool.buffers[buffer_idx];
        let dest_buffer_size = dest_buffer.len();
        if values.len() > dest_buffer_size {
            return Err(format!(
                "Source values too large: {} vs buffer size: {}",
                values.len(),
                dest_buffer_size
            ));
        }

        self.macros[macro_index].held = None;
        let (given, rest) = dest_buffer.split_at_mut(values.len());
        given.copy_from_slice(values);
        rest.fill(0.0);
        Ok(())
    }

    /// A macro is at `value` for the whole block, as it mostly was in the block before.
    pub(crate) fn hold_macro(
        &mut self,
        macro_index: usize,
        value: f32,
        buffer_pool: &mut AudioBufferPool,
    ) -> Result<(), String> {
        let macro_mod = (self.macros.get_mut(macro_index))
            .ok_or_else(|| format!("Invalid macro index: {}", macro_index))?;
        if macro_mod.held != Some(value.to_bits()) {
            macro_mod.held = Some(value.to_bits());
            buffer_pool.fill(macro_mod.get_value_buffer_idx(), value);
        }
        Ok(())
    }

    pub fn clear(&mut self, buffer_pool: &mut AudioBufferPool) {
        for macro_mod in &mut self.macros {
            macro_mod.held = None;
            buffer_pool.clear(macro_mod.get_value_buffer_idx());
        }
    }

    pub fn get_macro_buffer_idx(&self, macro_index: usize) -> Option<usize> {
        self.macros
            .get(macro_index)
            .map(|m| m.get_value_buffer_idx())
    }

    /// Prepare all macro data for this block by copying it once from the buffer_pool.
    /// Copies every macro's values for this block into `values`, recording
    /// each macro's span, reusing the storage of the last block.
    pub fn copy_values(
        &self,
        buffer_pool: &AudioBufferPool,
        values: &mut Vec<f32>,
        spans: &mut Vec<std::ops::Range<usize>>,
    ) {
        values.clear();
        spans.clear();
        for m in &self.macros {
            let start = values.len();
            values.extend_from_slice(buffer_pool.copy_out(m.get_value_buffer_idx()));
            spans.push(start..values.len());
        }
    }

    /// Apply modulation for the entire block starting at `offset`.
    pub fn apply_modulation(
        &self,
        offset: usize,
        values: &[f32],
        spans: &[std::ops::Range<usize>],
        outputs: &mut Outputs<'_>,
    ) {
        for (m, span) in self.macros.iter().zip(spans) {
            let end = span.len().min(self.buffer_size);
            if offset >= end {
                continue;
            }
            let lane = &values[span.clone()][offset..end];
            for target in m.get_targets() {
                let Some(output) = outputs.get_mut(&target.port_id) else {
                    continue;
                };
                let output = output.get_mut(offset..).unwrap_or_default();
                let (amount, transform) = (target.amount, target.modulation_transform);
                let pairs = output.iter_mut().zip(lane);
                match target.modulation_type {
                    ModulationType::Additive => {
                        pairs.for_each(|(o, x)| *o += transform.apply(*x) * amount)
                    }
                    ModulationType::VCA => {
                        pairs.for_each(|(o, x)| *o *= transform.apply(*x) * amount)
                    }
                    ModulationType::Bipolar => {
                        pairs.for_each(|(o, x)| *o *= 1.0 + transform.apply(*x) * amount)
                    }
                }
            }
        }
    }
}
