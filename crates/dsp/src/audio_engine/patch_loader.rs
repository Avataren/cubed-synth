// Several helpers are only called from the wasm bindings (`wasm.rs`).
#![cfg_attr(not(all(feature = "wasm", target_arch = "wasm32")), allow(dead_code))]

// Shared patch loading logic for both native and wasm builds

use crate::audio_engine::patch::{PatchNode, VoiceLayout as PatchVoiceLayout};
use crate::biquad::FilterType;
use crate::graph::{ModulationTransformation, ModulationType, NodeId};
use crate::traits::PortId;
use uuid::Uuid;

/// Result type that can be adapted for different error types
pub type PatchLoaderResult<T> = Result<T, String>;

/// The most nodes and wires the voices of a patch may have, all together, and the
/// most effects: hundreds of times what a patch of this world has, and what still
/// loads in a second. A file that asks for more is damaged or means harm.
const MAX_NODES: usize = 16_384;
const MAX_WIRES: usize = 131_072;
const MAX_EFFECTS: usize = 64;

/// Whether a patch of this size may be built with `voices` voices.
pub fn check_size(
    synth: &crate::audio_engine::patch::SynthState,
    voices: usize,
) -> PatchLoaderResult<()> {
    let Some(voice) = synth.layout.canonical_voice() else {
        return Ok(());
    };
    let nodes: usize = voice.nodes.values().map(Vec::len).sum();
    let routes = synth.macros.as_ref().map_or(0, |m| m.routes.len());
    let wires = voice.connections.len() + routes;
    let effects = synth.effect_chain.as_ref().map_or(0, Vec::len);
    let too_many = |what: &str, count: usize, most: usize| {
        Err(format!(
            "Patch too large: {count} {what}, at most {most} are allowed"
        ))
    };
    if effects > MAX_EFFECTS {
        too_many("effects", effects, MAX_EFFECTS)
    } else if nodes.saturating_mul(voices) > MAX_NODES {
        too_many("nodes in a voice", nodes, MAX_NODES / voices.max(1))
    } else if wires.saturating_mul(voices) > MAX_WIRES {
        too_many("connections in a voice", wires, MAX_WIRES / voices.max(1))
    } else {
        Ok(())
    }
}

/// Parse a node ID string as a UUID
pub fn parse_node_id(id_str: &str) -> PatchLoaderResult<NodeId> {
    Uuid::parse_str(id_str)
        .map(NodeId)
        .map_err(|e| format!("Invalid node UUID '{}': {}", id_str, e))
}

/// Parse a port ID from u32
pub fn port_id_from_u32(value: u32) -> PatchLoaderResult<PortId> {
    PortId::try_from_u32(value).ok_or_else(|| format!("Unknown port id value {}", value))
}

/// Parse modulation type from i32
pub fn modulation_type_from_i32(value: i32) -> PatchLoaderResult<ModulationType> {
    match value {
        0 => Ok(ModulationType::VCA),
        1 => Ok(ModulationType::Bipolar),
        2 => Ok(ModulationType::Additive),
        _ => Err(format!("Unknown modulation type {}", value)),
    }
}

/// Parse modulation transformation from i32
pub fn modulation_transform_from_i32(value: i32) -> PatchLoaderResult<ModulationTransformation> {
    match value {
        0 => Ok(ModulationTransformation::None),
        1 => Ok(ModulationTransformation::Invert),
        2 => Ok(ModulationTransformation::Square),
        3 => Ok(ModulationTransformation::Cube),
        _ => Err(format!("Unknown modulation transform {}", value)),
    }
}

/// Parse filter type from i32
pub fn filter_type_from_i32(value: i32) -> PatchLoaderResult<FilterType> {
    match value {
        0 => Ok(FilterType::LowPass),
        1 => Ok(FilterType::LowShelf),
        2 => Ok(FilterType::Peaking),
        3 => Ok(FilterType::HighShelf),
        4 => Ok(FilterType::Notch),
        5 => Ok(FilterType::HighPass),
        6 => Ok(FilterType::Ladder),
        7 => Ok(FilterType::Comb),
        8 => Ok(FilterType::BandPass),
        _ => Err(format!("Unknown filter type {}", value)),
    }
}

/// The output port a patch connection leaves its source node by: the one the
/// connection names (`fromPort`), which the node must have, else, for patches
/// that name none, the first output in the node's port-map order (the
/// loader's choice before `fromPort` existed, which the oscillator, mixer,
/// sampler and noise nodes make ambiguous). `ports` is `None` when the node is
/// not in the graph.
pub fn source_port(
    requested: Option<u32>,
    ports: Option<&rustc_hash::FxHashMap<PortId, bool>>,
) -> PatchLoaderResult<PortId> {
    match requested {
        None => Ok(ports
            .and_then(|ports| {
                ports
                    .iter()
                    .find(|(_, &is_output)| is_output)
                    .map(|(port, _)| *port)
            })
            .unwrap_or(PortId::AudioOutput0)),
        Some(value) => {
            let port = PortId::try_from_u32(value)
                .ok_or_else(|| format!("Unknown source port id {value}"))?;
            match ports {
                Some(ports) if ports.get(&port) != Some(&true) => Err(format!(
                    "The source node has no output port {}",
                    port.name()
                )),
                _ => Ok(port),
            }
        }
    }
}

/// An effect's id: a decimal number (`10000` and up), not a UUID. Effects are
/// not graph nodes; a connection that names one cannot be built.
#[allow(dead_code)] // the native engine's; the wasm engine keeps the DAW's fixed chain
pub fn is_effect_id(id: &str) -> bool {
    id.parse::<usize>().is_ok()
}

/// The effects of a patch in processing order, as (id, type name). A patch with
/// an `effectChain` has that; any other has the DAW's fixed chain of eight at
/// `10000` and up. An id in the chain takes its type from the voice's `nodes`,
/// else from its place in the fixed chain; one with neither is left out.
#[allow(dead_code)] // the native engine's; the wasm engine keeps the DAW's fixed chain
pub fn effect_chain(synth: &crate::audio_engine::patch::SynthState) -> Vec<(usize, &'static str)> {
    use crate::catalog::{effect_spec, DEFAULT_CHAIN, EFFECT_ID_BASE};
    let by_slot = |id: usize| {
        id.checked_sub(EFFECT_ID_BASE)
            .and_then(|slot| DEFAULT_CHAIN.get(slot))
            .map(|spec| spec.type_name)
    };
    let Some(chain) = synth.effect_chain.as_ref() else {
        return DEFAULT_CHAIN
            .iter()
            .enumerate()
            .map(|(slot, spec)| (EFFECT_ID_BASE + slot, spec.type_name))
            .collect();
    };
    let listed = |id: usize| -> Option<&'static str> {
        let nodes = &synth.layout.canonical_voice()?.nodes;
        nodes.iter().find_map(|(type_name, list)| {
            let spec = effect_spec(type_name)?;
            list.iter()
                .any(|n| n.id.parse::<usize>() == Ok(id))
                .then_some(spec.type_name)
        })
    };
    chain
        .iter()
        .filter_map(|id| {
            let id = id.parse::<usize>().ok()?;
            Some((id, listed(id).or_else(|| by_slot(id))?))
        })
        .collect()
}

/// Find the first node ID of a specific type in the voice layout
pub fn find_node_id(voice_layout: &PatchVoiceLayout, node_type: &str) -> Option<String> {
    voice_layout
        .nodes
        .get(node_type)
        .and_then(|nodes| nodes.first())
        .map(|node| node.id.clone())
}

/// Parse audio asset ID to extract node type and node ID
pub fn parse_audio_asset_id(asset_id: &str) -> Option<(String, String)> {
    // Expected formats:
    // - "sample_<node_id>" for sampler samples
    // - "impulse_response_<effect_id>" for convolver impulse responses
    // - "wavetable_<node_id>" for wavetable data

    if let Some(node_id) = asset_id.strip_prefix("sample_") {
        return Some(("sample".to_string(), node_id.to_string()));
    }

    if let Some(effect_id) = asset_id.strip_prefix("impulse_response_") {
        return Some(("impulse_response".to_string(), effect_id.to_string()));
    }

    if let Some(node_id) = asset_id.strip_prefix("wavetable_") {
        return Some(("wavetable".to_string(), node_id.to_string()));
    }

    None
}

/// Node creation order - ensures dependencies are created first: the catalogue's.
pub const NODE_CREATION_ORDER: [&str; NODE_TYPES] = {
    let mut order = [""; NODE_TYPES];
    let mut i = 0;
    while i < NODE_TYPES {
        order[i] = crate::catalog::node_type_name(i);
        i += 1;
    }
    order
};
const NODE_TYPES: usize = crate::catalog::NODE_TYPES;

/// Iterate nodes in creation order, invoking the callback for each node.
/// Shared by native and wasm loaders to keep ordering in sync.
pub fn for_each_node_in_creation_order<F, E>(
    voice_layout: &PatchVoiceLayout,
    mut callback: F,
) -> Result<(), E>
where
    F: FnMut(&str, &PatchNode) -> Result<(), E>,
{
    for node_type in NODE_CREATION_ORDER {
        if let Some(nodes) = voice_layout.nodes.get(node_type) {
            for patch_node in nodes {
                callback(node_type, patch_node)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_audio_asset_id() {
        assert_eq!(
            parse_audio_asset_id("sample_abc123"),
            Some(("sample".to_string(), "abc123".to_string()))
        );

        assert_eq!(
            parse_audio_asset_id("impulse_response_10003"),
            Some(("impulse_response".to_string(), "10003".to_string()))
        );

        assert_eq!(
            parse_audio_asset_id("wavetable_xyz789"),
            Some(("wavetable".to_string(), "xyz789".to_string()))
        );

        assert_eq!(parse_audio_asset_id("invalid"), None);
    }

    #[test]
    fn test_parse_node_id() {
        let valid_uuid = "e3957b9b-9e2d-5999-bc84-93c4cd9d31b5";
        assert!(parse_node_id(valid_uuid).is_ok());

        let invalid_uuid = "not-a-uuid";
        assert!(parse_node_id(invalid_uuid).is_err());
    }
}
