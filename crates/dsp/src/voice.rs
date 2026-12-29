use crate::{
    beat::Beat,
    breath::Breath,
    graph::{ModulationTransformation, ModulationType},
    modules::kit::flat,
    nodes::{GlobalVelocityNode, Lfo},
    phrase::Phrase,
    touch::Touch,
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
    /// The key the note was struck with, if the host says so.
    pub current_key: Option<f32>,
    /// How many notes its instrument began before it.
    pub current_count: u32,
    /// What the hands do to it.
    pub current_touch: Touch,
    pub current_breath: Breath,
    /// The breath the nodes know of.
    told_breath: Breath,
    /// Which note its instrument played just before it.
    pub current_phrase: Phrase,
    /// Where the song's beat is in the next block, at the voice's own rate.
    pub beat: Beat,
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
    const TOP: u32 = 1 << 31;
    // Without its sign a sample's bits order as its size does, with the infinities
    // and what is no number above all others. This added, they reach the top bit from
    // the absurd on.
    const LIFT: u32 = TOP - ABSURD.to_bits();
    let lifted = |x: &f32| (x.to_bits() & !TOP) + LIFT;
    samples.iter().fold(0, |all, x| all | lifted(x)) < TOP
}

/// One of a voice's controls over a block, looked at once.
enum Control<'a> {
    /// One sane number all through, as it nearly always is.
    Flat(f32),
    Moving(&'a [f32]),
}

impl<'a> Control<'a> {
    /// `None` if there is anything in it that is not sane.
    fn of(lane: &'a [f32]) -> Option<Control<'a>> {
        match flat(lane) {
            Some(value) => sounds_sane(&[value]).then_some(Control::Flat(value)),
            None => sounds_sane(lane).then_some(Control::Moving(lane)),
        }
    }

    /// The lane, or the one number that stands for it.
    fn values(&self) -> &[f32] {
        match self {
            Control::Flat(value) => std::slice::from_ref(value),
            Control::Moving(lane) => lane,
        }
    }

    fn rises_above_zero(&self) -> bool {
        self.values().iter().fold(false, |any, x| any | (*x > 0.0))
    }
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
            current_key: None,
            current_count: 0,
            current_touch: Touch::default(),
            current_breath: Breath::default(),
            told_breath: Breath::default(),
            current_phrase: Phrase::default(),
            beat: Beat::default(),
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
        self.told_breath = Breath::default();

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

    /// After a block. True for a voice that only its sound keeps running and that has stopped
    /// falling: it would go on for ever.
    pub fn update_active_state(&mut self) -> bool {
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
        let held = gate_active || has_active_envelopes;
        // What it sounds like is asked only where nothing else keeps it running.
        let mut level = None;
        let rings = !held
            && !endless
            && if released {
                self.end_sounds(1)
            } else if gated {
                self.end_sounds(4)
            } else {
                // -80 dB
                const SILENCE_THRESHOLD: f32 = 0.0001;
                *level.insert(self.output_level()) > SILENCE_THRESHOLD
            };
        self.active = held || rings;
        if !rings {
            self.ring = Ring::NEW;
            return false;
        }
        let level = level.unwrap_or_else(|| self.output_level());
        self.ring.goes_on(level, self.buffer_size)
    }

    /// Ends a voice that only its sound keeps running and that no longer dies
    /// away (a filter that oscillates by itself): its host would never get it back.
    fn end_endless_ring(&mut self, left: &mut [f32], right: &mut [f32]) {
        for side in [left, right] {
            let step = 1.0 / side.len().max(1) as f32;
            for (i, x) in side.iter_mut().enumerate() {
                *x *= 1.0 - (i + 1) as f32 * step;
            }
        }
        self.active = false;
        self.ring = Ring::NEW;
    }

    /// Whether a node has more to say after the gate: an envelope in its release.
    pub(crate) fn has_active_envelopes(&self) -> bool {
        self.graph.nodes.values().any(|node| node.keeps_sounding())
    }

    /// The left and right buffers the output node last wrote.
    fn output_buffers(&self) -> impl Iterator<Item = &[f32]> {
        let ours = self.graph.output_node == Some(self.output_node);
        (self.graph.sides().into_iter())
            .flatten()
            .filter(move |_| ours)
    }

    /// Whether one of the block's last `count` samples is anything but zero.
    fn end_sounds(&self, count: usize) -> bool {
        self.output_buffers()
            .any(|buffer| buffer.iter().rev().take(count).any(|x| *x != 0.0))
    }

    /// The RMS of the block the output node last wrote, of the louder side. The squares are summed
    /// in eight lanes.
    fn output_level(&self) -> f32 {
        self.output_buffers().fold(0.0, |level: f32, buffer| {
            let mut sums = [0.0f32; 8];
            let (eights, rest) = buffer.as_chunks::<8>();
            for eight in eights {
                for (sum, x) in sums.iter_mut().zip(eight) {
                    *sum += x * x;
                }
            }
            let sum_squared = sums.iter().sum::<f32>() + rest.iter().map(|x| x * x).sum::<f32>();
            level.max((sum_squared / buffer.len() as f32).sqrt())
        })
    }

    //this doesn't quite work yet, dont use
    pub fn has_active_lfos(&self) -> bool {
        self.graph.nodes.values().any(|node| {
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
        let pool = &mut self.graph.buffer_pool;
        if !self.macro_manager.has_targets(macro_index) {
            // Nobody reads it, sane or not. (An index there is none of is an error.)
            return self.macro_manager.update_macro(macro_index, values, pool);
        }
        match Control::of(values) {
            Some(Control::Flat(value)) if values.len() == self.buffer_size => {
                self.macro_manager.hold_macro(macro_index, value, pool)
            }
            Some(_) => self.macro_manager.update_macro(macro_index, values, pool),
            None => Ok(()),
        }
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
        // A pitch that is no number would stay in what follows the pitch: it is no
        // note at all.
        let played = [
            self.current_gate,
            self.current_frequency,
            self.current_velocity,
        ];
        let controls = (Control::of(gate_buffer)).zip(Control::of(frequency_buffer));
        let Some((gate, pitch)) = controls.filter(|_| sounds_sane(&played)) else {
            self.break_off(output_left, output_right);
            return;
        };

        if !self.is_active() && !gate.rises_above_zero() {
            self.rest(1);
            output_left.fill(0.0);
            output_right.fill(0.0);
            return;
        }

        // The whole lanes, so that envelopes see what changes from sample to sample. A host
        // without lanes has one number for each.
        let single = [self.current_gate];
        self.graph.set_gate(match gate.values() {
            [] => &single,
            gate => gate,
        });
        let single = [self.current_frequency];
        self.graph.set_frequency(match pitch.values() {
            [] => &single,
            pitch => pitch,
        });
        self.graph.set_velocity(&[self.current_velocity]);
        let note = Note {
            frequency: match frequency_buffer {
                [] => &single,
                lane => lane,
            },
            key: self.current_key,
            count: self.current_count,
            beat: self.beat,
            touch: self.current_touch,
            phrase: self.current_phrase,
        };
        for node in self.graph.nodes.values_mut() {
            node.note(&note);
        }
        // (Most voices are not in a line, and most nodes are not blown.)
        if self.current_breath != self.told_breath {
            self.told_breath = self.current_breath;
            for node in self.graph.nodes.values_mut() {
                node.breathe(&self.current_breath);
            }
        }
        self.graph
            .process_audio_with_macros(Some(&self.macro_manager), output_left, output_right);
        // (One side of a mono sound is a copy of the other.)
        let stereo = self.graph.sides()[1].is_some();
        if !sounds_sane(output_left) || (stereo && !sounds_sane(output_right)) {
            // It would go round in a filter or a feedback loop for good.
            self.break_off(output_left, output_right);
            return;
        }

        // What the voice is in the next block.
        if self.update_active_state() {
            self.end_endless_ring(output_left, output_right);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sane_is_every_number_below_a_million() {
        for (x, sane) in [
            (0.0, true),
            (-0.0, true),
            (1e-42, true),
            (999_999.9, true),
            (-999_999.9, true),
            (1e6, false),
            (-1e6, false),
            (f32::MAX, false),
            (f32::INFINITY, false),
            (f32::NEG_INFINITY, false),
            (f32::NAN, false),
            (-f32::NAN, false),
        ] {
            assert_eq!(sounds_sane(&[x]), sane, "{x}");
            for at in [0, 1, 6, 10] {
                let mut block = [0.25; 11];
                block[at] = x;
                assert_eq!(sounds_sane(&block), sane, "{x} at {at}");
                assert_eq!(Control::of(&block).is_some(), sane);
            }
            let flat = matches!(Control::of(&[x; 11]), Some(Control::Flat(y)) if y == x);
            assert_eq!(flat, sane, "{x}");
        }
        assert!(sounds_sane(&[]));
        assert!(!Control::of(&[]).unwrap().rises_above_zero());
        assert!(!Control::of(&[0.0; 4]).unwrap().rises_above_zero());
        assert!(Control::of(&[0.0, 0.0, 0.1]).unwrap().rises_above_zero());
    }

    /// The buffer of a macro is written only when the macro moves: it must be right all the same.
    #[test]
    fn a_macro_that_moves_between_still_blocks_is_read_right() {
        let mut voice = Voice::new(0, 4);
        let to = voice.graph.global_frequency_node.unwrap();
        let ramp = [0.1, 0.2, 0.3, 0.4];
        // Nothing listens yet: nothing is written.
        voice.update_macro(1, &[0.7; 4]).unwrap();
        voice
            .add_macro_modulation(
                1,
                to,
                PortId::DetuneMod,
                1.0,
                ModulationType::Additive,
                ModulationTransformation::None,
            )
            .unwrap();
        let index = voice.macro_manager.get_macro_buffer_idx(1).unwrap();
        let now = |voice: &Voice| voice.graph.buffer_pool.copy_out(index).to_vec();
        assert_eq!(now(&voice), [0.0; 4]);
        for (given, wanted) in [
            ([0.7; 4], [0.7; 4]),
            ([0.7; 4], [0.7; 4]),
            (ramp, ramp),
            ([0.7; 4], [0.7; 4]),
            // What is no number is not taken.
            ([f32::NAN; 4], [0.7; 4]),
            ([0.0, 0.0, 1e9, 0.0], [0.7; 4]),
            ([0.0; 4], [0.0; 4]),
        ] {
            voice.update_macro(1, &given).unwrap();
            assert_eq!(now(&voice), wanted);
        }
        voice.update_macro(1, &[0.5; 4]).unwrap();
        voice.clear_macros();
        voice.update_macro(1, &[0.5; 4]).unwrap();
        assert_eq!(now(&voice), [0.5; 4]);
        assert!(voice.update_macro(4, &ramp).is_err());
    }
}
