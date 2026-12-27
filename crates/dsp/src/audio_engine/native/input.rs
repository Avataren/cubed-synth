//! What a host hands an engine from outside, block by block: a microphone, a recording. The
//! patch's `audio_input` nodes play it.

use super::*;
use crate::modules::kit::Oversample2;
use crate::modules::HEARS;

/// The input of an engine whose patch listens.
pub(super) struct Input {
    /// The nodes that play it, the same in every voice.
    nodes: Vec<NodeId>,
    /// A block of it at the voices' rate, left and right.
    sides: [Vec<f32>; 2],
    /// Its way up to that rate, for each side: once for each doubling.
    up: [Vec<Oversample2>; 2],
    /// The host has handed something on for the block that comes next.
    told: bool,
    /// The way up still holds some of the last block.
    ringing: bool,
}

impl Input {
    /// `None` if no voice has a node that listens.
    fn new(voices: &[Voice], block: usize, factor: usize) -> Option<Input> {
        let graph = &voices.first()?.graph;
        let listens =
            |id: &NodeId| (graph.nodes.get(id)).is_some_and(|node| node.node_type() == HEARS);
        let mut nodes: Vec<NodeId> = graph.nodes.ids().filter(listens).collect();
        nodes.sort_by_key(|id| id.0);
        let stages = factor.trailing_zeros() as usize;
        (!nodes.is_empty()).then(|| Input {
            nodes,
            sides: std::array::from_fn(|_| vec![0.0; factor * block]),
            up: std::array::from_fn(|_| vec![Oversample2::new(); stages]),
            told: false,
            ringing: false,
        })
    }

    fn set(&mut self, left: &[f32], right: &[f32]) {
        for ((side, up), input) in self.sides.iter_mut().zip(&mut self.up).zip([left, right]) {
            let block = side.len() >> up.len();
            let frames = input.len().min(block);
            side[..frames].copy_from_slice(&input[..frames]);
            side[frames..block].fill(0.0);
            raise(up, side, block);
        }
        self.told = true;
        self.ringing = !self.up[0].is_empty();
    }

    /// Before the voices of a block: false if there is nothing to hear.
    pub(super) fn begin(&mut self) -> bool {
        if std::mem::take(&mut self.told) {
            return true;
        }
        if !std::mem::take(&mut self.ringing) {
            return false;
        }
        for (side, up) in self.sides.iter_mut().zip(&mut self.up) {
            let block = side.len() >> up.len();
            side[..block].fill(0.0);
            raise(up, side, block);
            up.iter_mut().for_each(Oversample2::reset);
        }
        true
    }

    /// Hands the block to a voice that is about to be rendered.
    pub(super) fn tell(&self, voice: &mut Voice) {
        for node in &self.nodes {
            if let Some(node) = voice.graph.get_node_mut(*node) {
                node.hear(&self.sides[0], &self.sides[1]);
            }
        }
    }
}

/// Takes the first `block` samples of `side` to the rate that fills it, in place.
fn raise(up: &mut [Oversample2], side: &mut [f32], block: usize) {
    let mut frames = block;
    for stage in up {
        for i in (0..frames).rev() {
            side[2 * i] = side[i];
        }
        for pair in side[..2 * frames].as_chunks_mut::<2>().0 {
            *pair = stage.up(pair[0]);
        }
        stage.flush();
        frames *= 2;
    }
}

impl AudioEngine {
    /// Whether the patch has a node that plays what [`set_input`](Self::set_input) gives. Such a
    /// patch is meant for one voice: each of several that sound would add the whole input.
    pub fn has_audio_input(&self) -> bool {
        self.input.is_some()
    }

    /// The sound from outside for the next block that is rendered, and only for that one: left
    /// and right, as many frames as the engine's block (what is missing is silence). Without a
    /// call before it a block hears silence. Costs nothing in a patch that has no use for it.
    /// Allocation-free.
    pub fn set_input(&mut self, left: &[f32], right: &[f32]) {
        if let Some(input) = &mut self.input {
            input.set(left, right);
        }
    }

    /// Looks for the nodes that listen; after the voices' nodes have changed.
    pub(super) fn find_input(&mut self) {
        self.input = Input::new(&self.voices, self.block_size, self.oversampling());
    }
}
