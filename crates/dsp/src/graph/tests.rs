//! The order a graph's nodes run in, and what a loop in it sounds like.

use std::any::Any;

use rustc_hash::FxHashMap;
use uuid::Uuid;

use super::{AudioGraph, Connection, ModulationTransformation, ModulationType, NodeId};
use crate::{AudioNode, Inputs, Outputs, PortId};

const BLOCK: usize = 8;

/// Adds one to what reaches it.
struct PlusOne {
    on: bool,
    /// How often it ran.
    runs: usize,
}

impl AudioNode for PlusOne {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        [(PortId::AudioInput0, false), (PortId::AudioOutput0, true)]
            .into_iter()
            .collect()
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, _size: usize) {
        self.runs += 1;
        assert_eq!((inputs.len() <= 1, outputs.len()), (true, 1));
        let out = outputs.get_mut(&PortId::AudioOutput0).unwrap();
        // What another node wrote there would be heard here.
        assert!(out.iter().all(|x| *x == 0.0));
        for (i, out) in out.iter_mut().enumerate() {
            let sources = inputs.get(&PortId::AudioInput0).unwrap_or(&[]);
            *out = 1.0 + sources.iter().map(|s| s.buffer[i]).sum::<f32>();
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
        self.on
    }
    fn set_active(&mut self, active: bool) {
        self.on = active;
    }
    fn name(&self) -> &'static str {
        "Plus one"
    }
}

fn id(n: u128) -> NodeId {
    NodeId(Uuid::from_u128(n))
}

/// Nodes 1 to `nodes`, and these wires; the last node is what is heard.
fn graph(nodes: u128, wires: &[(u128, u128)]) -> AudioGraph {
    let mut graph = AudioGraph::new_empty(BLOCK);
    for n in 1..=nodes {
        graph.add_node_with_id(id(n), Box::new(PlusOne { on: true, runs: 0 }));
    }
    for &(from, to) in wires {
        graph.add_connection(Connection {
            from_port: PortId::AudioOutput0,
            from_node: id(from),
            to_port: PortId::AudioInput0,
            to_node: id(to),
            amount: 1.0,
            modulation_type: ModulationType::Additive,
            modulation_transform: ModulationTransformation::None,
        });
    }
    graph.set_output_node(id(nodes));
    graph
}

fn order(graph: &AudioGraph) -> Vec<u128> {
    (graph.processing_order.iter())
        .map(|id| id.0.as_u128())
        .collect()
}

fn play(graph: &mut AudioGraph) -> f32 {
    let (mut left, mut right) = ([9.0; BLOCK], [9.0; BLOCK]);
    graph.process_audio(&mut left, &mut right);
    assert!(left == right && left.iter().all(|x| *x == left[0]));
    left[0]
}

/// The nodes run in the order of the row they stand in, and that is the order worked out from
/// the wires.
fn follows_its_order(graph: &AudioGraph) {
    assert_eq!(graph.nodes.len(), graph.processing_order.len());
    for (at, id) in graph.processing_order.iter().enumerate() {
        assert_eq!(graph.nodes.place(id), Some(at));
    }
}

/// Which nodes run first where the wires leave it open, and where a loop is cut, is part of what a
/// stored patch sounds like. These were written down before the nodes stood in a row.
#[test]
fn a_graph_with_loops_runs_in_the_order_it_always_did() {
    type Case<'a> = (u128, &'a [(u128, u128)], &'a [u128], f32);
    let cases: [Case; 4] = [
        (
            5,
            &[(3, 5), (4, 1), (5, 3), (2, 3), (3, 4), (1, 2)],
            &[1, 2, 4, 3, 5],
            4.0,
        ),
        (
            5,
            &[(3, 1), (3, 5), (2, 4), (4, 3), (5, 2), (1, 3), (5, 1)],
            &[1, 2, 4, 3, 5],
            5.0,
        ),
        (
            7,
            &[
                (2, 7),
                (7, 4),
                (5, 2),
                (6, 4),
                (3, 7),
                (7, 2),
                (7, 4),
                (3, 5),
                (4, 1),
            ],
            &[3, 5, 6, 1, 2, 4, 7],
            5.0,
        ),
        (
            7,
            &[
                (2, 4),
                (6, 7),
                (3, 7),
                (7, 3),
                (1, 7),
                (1, 2),
                (2, 7),
                (3, 4),
                (6, 7),
            ],
            &[5, 6, 1, 2, 4, 7, 3],
            6.0,
        ),
    ];
    for (nodes, wires, wanted, heard) in cases {
        let mut graph = graph(nodes, wires);
        assert_eq!(order(&graph), wanted);
        follows_its_order(&graph);
        // What a node hears of one that runs after it is silence, never the block before.
        for _ in 0..3 {
            assert_eq!(play(&mut graph), heard);
        }
    }
}

#[test]
fn the_row_follows_what_is_added_and_taken_away() {
    let mut graph = graph(6, &[(1, 3), (3, 6), (2, 6), (5, 4)]);
    follows_its_order(&graph);
    assert_eq!(play(&mut graph), 4.0);
    graph.delete_node(id(2));
    follows_its_order(&graph);
    assert_eq!(play(&mut graph), 3.0);
    graph.add_node_with_id(id(9), Box::new(PlusOne { on: true, runs: 0 }));
    follows_its_order(&graph);
    // A node that is off is silent and does not run.
    let runs = |graph: &AudioGraph, n| {
        let node = graph.nodes.get(&id(n)).unwrap().as_any();
        node.downcast_ref::<PlusOne>().unwrap().runs
    };
    let before = runs(&graph, 3);
    graph.get_node_mut(id(3)).unwrap().set_active(false);
    assert_eq!(play(&mut graph), 1.0);
    assert_eq!(runs(&graph, 3), before);
    // So is the whole voice without its output node, and with it switched off.
    graph.get_node_mut(id(6)).unwrap().set_active(false);
    assert_eq!(play(&mut graph), 0.0);
    graph.delete_node(id(6));
    follows_its_order(&graph);
    assert_eq!(play(&mut graph), 0.0);
    graph.clear();
    assert_eq!(play(&mut graph), 0.0);
}

/// The gate's buffer is written only when the gate moves: it must be right all the same.
#[test]
fn a_gate_that_moves_between_still_blocks_is_read_right() {
    let mut graph = AudioGraph::new_empty(BLOCK);
    let gate = |graph: &AudioGraph| graph.buffer_pool.copy_out(graph.gate_buffer_idx).to_vec();
    let mut rising = [0.0; BLOCK];
    rising[3..].fill(1.0);
    for (given, wanted) in [
        (&[1.0][..], [1.0; BLOCK]),
        (&[1.0], [1.0; BLOCK]),
        (&rising, rising),
        (&[1.0], [1.0; BLOCK]),
        (&[], [0.0; BLOCK]),
        (
            &[0.0, 0.5],
            std::array::from_fn(|i| if i == 0 { 0.0 } else { 0.5 }),
        ),
        (&[0.0], [0.0; BLOCK]),
    ] {
        graph.set_gate(given);
        assert_eq!(gate(&graph), wanted);
    }
}

/// The order and the sound of 360 graphs with wires at random, most with loops, as one number. It
/// was worked out before the nodes stood in a row. (A map that grows gives its keys in another
/// order, and seven nodes fill one.)
#[test]
fn made_up_graphs_run_in_the_order_they_always_did() {
    let mut told = 0xcbf2_9ce4_8422_2325_u64;
    let mut tell = |x: u128| told = (told ^ x as u64).wrapping_mul(0x100_0000_01b3);
    for nodes in 3..12 {
        for seed in 0..40 {
            let mut x = seed * 77 + nodes;
            let mut next = || {
                x = (x * 6364136223846793005 + 1442695040888963407) & 0xffff_ffff_ffff_ffff;
                1 + (x >> 33) % nodes
            };
            let wires: Vec<_> = (0..nodes + 2)
                .map(|_| (next(), next()))
                .filter(|(a, b)| a != b)
                .collect();
            let mut graph = graph(nodes, &wires);
            follows_its_order(&graph);
            order(&graph).into_iter().for_each(&mut tell);
            tell(play(&mut graph) as u128);
        }
    }
    assert_eq!(told, 0x112a_b0bf_f090_0321);
}
