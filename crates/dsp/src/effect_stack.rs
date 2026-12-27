use crate::nodes::effect_kit::{garbage, loudest, scrub, Ramp, CHUNK};
use crate::{
    beat::Beat,
    graph::{ModulationSource, ModulationTransformation, ModulationType},
    AudioNode, Inputs, Outputs, PortId, StereoEffect,
};

pub struct Effect {
    pub node: Box<dyn AudioNode>,
    /// Samples since the effect last took or gave a sound.
    quiet: usize,
    /// What it needs of them to sleep, last time it was asked.
    memory: usize,
    /// Whether it was switched on in the last block; unknown before the first.
    on: Option<bool>,
    /// Whether anything of it is to be heard: one that is switched off fades out.
    present: bool,
    /// How much of the sound it is given, and how much of what it makes is heard. Both
    /// are 1 but while it is switched on or off. What is missing goes past it.
    given: Ramp,
    heard: Ramp,
}

/// An output below this (-180 dBFS) is silence.
const QUIET: f32 = 1e-9;
/// How many frames switching an effect on or off takes: a crossfade between the sound
/// with it and the sound without.
const FADE: u32 = 512;

impl Effect {
    /// Runs the effect on a block whose loudest sample is `loudest`, and returns the
    /// loudest of what came out.
    fn run(&mut self, left: &mut [f32], right: &mut [f32], loudest_in: u32) -> u32 {
        let active = self.node.is_active();
        match self.on.replace(active) {
            // What a patch has on is on from its first note.
            None => self.present = active,
            Some(on) if on == active => {}
            Some(true) => self.heard.set(0.0, FADE),
            Some(false) => {
                if !self.present {
                    self.given.set(0.0, 0);
                    self.heard.set(1.0, 0);
                }
                self.present = true;
                self.given.set(1.0, FADE);
                self.heard.set(1.0, FADE);
            }
        }
        if !self.present {
            return loudest_in;
        }
        let fading = self.given.moving() || self.heard.moving();
        let Some(stereo) = self.node.as_stereo_effect() else {
            return loudest_in;
        };
        let fed = loudest_in != 0;
        if let Some(memory) = stereo.memory_samples() {
            if fed || memory < self.memory {
                // New settings that need less may still be in the middle of something.
                self.quiet = 0;
            }
            self.memory = memory;
            if !fed && self.quiet >= memory && !fading {
                stereo.skip(left.len());
                return loudest_in;
            }
        }
        if !fading {
            stereo.process_stereo(left, right);
        } else {
            Self::cross(&mut self.given, &mut self.heard, stereo, left, right);
            if !active && !self.heard.moving() {
                // Off and gone. When it is switched on again it starts afresh.
                self.present = false;
                self.node.reset();
            }
        }
        let mut loudest_out = loudest(left, right);
        if garbage(loudest_out) {
            // The input was sound, so the garbage is in the effect: it would stay.
            self.node.reset();
            scrub(left, right);
            loudest_out = loudest(left, right);
        }
        self.quiet = if fed || loudest_out >= QUIET.to_bits() {
            0
        } else {
            self.quiet + left.len()
        };
        loudest_out
    }

    /// The effect while it is switched on or off. One that comes on is given the sound
    /// little by little, not only heard so: its echoes would start with a click long
    /// after the fade.
    fn cross(
        given: &mut Ramp,
        heard: &mut Ramp,
        stereo: &mut dyn StereoEffect,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        for (left, right) in left.chunks_mut(CHUNK).zip(right.chunks_mut(CHUNK)) {
            let n = left.len();
            let mut past = [[0.0; CHUNK]; 2];
            let mut gain = [0.0; CHUNK];
            for i in 0..n {
                let given = given.next();
                gain[i] = heard.next();
                let missing = 1.0 - given * gain[i];
                (past[0][i], past[1][i]) = (left[i] * missing, right[i] * missing);
                left[i] *= given;
                right[i] *= given;
            }
            stereo.process_stereo(left, right);
            for i in 0..n {
                left[i] = left[i] * gain[i] + past[0][i];
                right[i] = right[i] * gain[i] + past[1][i];
            }
        }
    }
}

pub struct EffectStack {
    pub effects: Vec<Effect>,
    work_left: Vec<f32>,
    work_right: Vec<f32>,
}

impl EffectStack {
    pub fn new(_buffer_size: usize) -> Self {
        Self {
            effects: Vec::new(),
            work_left: Vec::new(),
            work_right: Vec::new(),
        }
    }

    pub fn add_effect(&mut self, effect: Box<dyn AudioNode>) -> usize {
        let index = self.effects.len();
        self.effects.push(Effect {
            node: effect,
            quiet: 0,
            memory: 0,
            on: None,
            present: true,
            given: Ramp::new(1.0),
            heard: Ramp::new(1.0),
        });
        index
    }

    pub fn remove_effect(&mut self, index: usize) {
        if index < self.effects.len() {
            self.effects.remove(index);
        }
    }

    pub fn reorder_effects(&mut self, from: usize, to: usize) {
        if from < self.effects.len() && to < self.effects.len() {
            let effect = self.effects.remove(from);
            self.effects.insert(to, effect);
        }
    }

    pub fn set_effect_enabled(&mut self, index: usize, enabled: bool) {
        if let Some(effect) = self.effects.get_mut(index) {
            effect.node.set_active(enabled);
        }
    }

    pub fn get_effect_count(&self) -> usize {
        self.effects.len()
    }

    /// Tells the effects where the song's beat is in the block that comes next.
    pub fn set_beat(&mut self, beat: &Beat) {
        for effect in &mut self.effects {
            if let Some(stereo) = effect.node.as_stereo_effect() {
                stereo.beat(beat);
            }
        }
    }

    /// Tells the effects how far down the player's sustain pedal is, from 0 to 1.
    pub fn set_pedal(&mut self, down: f32) {
        for effect in &mut self.effects {
            if let Some(stereo) = effect.node.as_stereo_effect() {
                stereo.pedal(down);
            }
        }
    }

    /// Runs the input through every active effect in order. Stereo effects
    /// process the output buffers in place; any other node goes through its
    /// port-map `process`, which allocates.
    pub fn process_audio(
        &mut self,
        input_left: &[f32],
        input_right: &[f32],
        output_left: &mut [f32],
        output_right: &mut [f32],
    ) {
        let actual_buffer_size = input_left
            .len()
            .min(input_right.len())
            .min(output_left.len())
            .min(output_right.len());

        if actual_buffer_size == 0 {
            return;
        }

        let (out_left, left_tail) = output_left.split_at_mut(actual_buffer_size);
        let (out_right, right_tail) = output_right.split_at_mut(actual_buffer_size);
        out_left.copy_from_slice(&input_left[..actual_buffer_size]);
        out_right.copy_from_slice(&input_right[..actual_buffer_size]);

        let mut level = loudest(out_left, out_right);
        if garbage(level) {
            scrub(out_left, out_right);
            level = loudest(out_left, out_right);
        }
        for effect in &mut self.effects {
            if effect.node.as_stereo_effect().is_some() {
                level = effect.run(out_left, out_right, level);
            } else if effect.node.is_active() {
                Self::process_ports(
                    effect.node.as_mut(),
                    &mut self.work_left,
                    &mut self.work_right,
                    out_left,
                    out_right,
                );
                level = loudest(out_left, out_right);
            }
        }

        // CRITICAL: Zero out any remaining samples to prevent garbage data
        left_tail.fill(0.0);
        right_tail.fill(0.0);
    }

    /// Runs a node that is not a `StereoEffect` through its port maps, using
    /// the work buffers as its input.
    fn process_ports(
        node: &mut dyn AudioNode,
        work_left: &mut Vec<f32>,
        work_right: &mut Vec<f32>,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        let len = left.len();
        work_left.clear();
        work_left.extend_from_slice(left);
        work_right.clear();
        work_right.extend_from_slice(right);
        left.fill(0.0);
        right.fill(0.0);

        let source = |buffer| ModulationSource {
            buffer,
            amount: 1.0,
            mod_type: ModulationType::Additive,
            transformation: ModulationTransformation::None,
        };
        let sources = [source(&work_left[..]), source(&work_right[..])];
        let mut inputs = Inputs::new();
        inputs.insert(PortId::AudioInput0, &sources[..1]);
        inputs.insert(PortId::AudioInput1, &sources[1..]);

        let mut outputs = Outputs::new();
        outputs.insert(PortId::AudioOutput0, left);
        outputs.insert(PortId::AudioOutput1, right);

        node.process(&inputs, &mut outputs, len);
    }
}
