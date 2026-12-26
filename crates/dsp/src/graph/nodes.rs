//! The nodes of a voice: found by their id while a patch is built or changed, and in a row in the
//! order they run in, so that a block goes from one to the next and looks none up.

use rustc_hash::FxHashMap;

use super::NodeId;
use crate::AudioNode;

#[derive(Default)]
pub(crate) struct Nodes {
    row: Vec<(NodeId, Box<dyn AudioNode>)>,
    /// Where each node is in the row. The order this map gives its keys in decides which of two
    /// nodes that do not depend on each other runs first, and where a loop is cut open.
    places: FxHashMap<NodeId, usize>,
}

impl Nodes {
    pub(crate) fn len(&self) -> usize {
        self.row.len()
    }

    pub(crate) fn place(&self, id: &NodeId) -> Option<usize> {
        self.places.get(id).copied()
    }

    pub(crate) fn get(&self, id: &NodeId) -> Option<&dyn AudioNode> {
        self.place(id).map(|at| self.row[at].1.as_ref())
    }

    pub(crate) fn get_mut(&mut self, id: &NodeId) -> Option<&mut Box<dyn AudioNode>> {
        self.place(id).map(|at| &mut self.row[at].1)
    }

    /// Every id, in an order that depends on nothing but the ids and how they came in.
    pub(crate) fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.places.keys().copied()
    }

    /// Every node with its id, in the order of [`ids`](Self::ids).
    #[cfg(any(test, feature = "wasm"))]
    pub(crate) fn iter(&self) -> impl Iterator<Item = (NodeId, &dyn AudioNode)> {
        (self.places.iter()).map(|(id, at)| (*id, self.row[*at].1.as_ref()))
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &dyn AudioNode> {
        self.row.iter().map(|(_, node)| node.as_ref())
    }

    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut Box<dyn AudioNode>> {
        self.row.iter_mut().map(|(_, node)| node)
    }

    /// The node at a place of the row.
    pub(crate) fn at(&mut self, place: usize) -> Option<&mut Box<dyn AudioNode>> {
        self.row.get_mut(place).map(|(_, node)| node)
    }

    /// Adds a node at the end of the row, or puts it in the place of the one with its id.
    pub(crate) fn insert(&mut self, id: NodeId, node: Box<dyn AudioNode>) {
        match self.place(&id) {
            Some(at) => self.row[at].1 = node,
            None => {
                self.places.insert(id, self.row.len());
                self.row.push((id, node));
            }
        }
    }

    pub(crate) fn remove(&mut self, id: &NodeId) {
        if let Some(at) = self.places.remove(id) {
            self.row.remove(at);
            for place in at..self.row.len() {
                self.note(place);
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.row.clear();
        self.places.clear();
    }

    /// Writes down who stands at `place`. Not with `insert`: a full map makes room before it finds
    /// that the key is there already, and a larger map gives its keys in another order.
    fn note(&mut self, place: usize) {
        if let Some(noted) = self.places.get_mut(&self.row[place].0) {
            *noted = place;
        }
    }

    /// Puts these nodes at the front of the row, in this order. An id that has no node is passed
    /// over.
    pub(crate) fn line_up(&mut self, order: &[NodeId]) {
        let mut front = 0;
        for id in order {
            let Some(at) = self.place(id).filter(|at| *at >= front) else {
                continue;
            };
            self.row.swap(front, at);
            self.note(front);
            self.note(at);
            front += 1;
        }
    }
}
