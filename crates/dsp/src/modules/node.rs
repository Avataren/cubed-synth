//! What makes a graph's node of a module: the [`AudioNode`] around a [`VoiceModule`] and the one
//! around an [`EffectModule`].

use std::any::Any;

use rustc_hash::FxHashMap;

use super::*;

fn defaults(spec: &'static NodeSpec) -> impl Iterator<Item = (usize, f32)> {
    let param = |(i, p): (usize, &'static ParamSpec)| (i, p.sanitize(p.default as f32));
    spec.params.iter().enumerate().map(param)
}

fn ports_of(spec: &NodeSpec) -> FxHashMap<PortId, bool> {
    let inputs = spec.inputs.iter().map(|p| (p.port, false));
    inputs
        .chain(spec.outputs.iter().map(|p| (p.port, true)))
        .collect()
}

/// The [`AudioNode`] around a [`VoiceModule`].
pub struct VoiceNode<T: VoiceModule> {
    pub(super) module: T,
    active: bool,
}

impl<T: VoiceModule> VoiceNode<T> {
    const SPEC: &'static NodeSpec = &T::SPEC;

    pub fn new(ctx: &Context) -> Self {
        let mut node = VoiceNode {
            module: T::new(ctx),
            active: true,
        };
        for (index, value) in defaults(Self::SPEC) {
            ModuleNode::set_param(&mut node, index, value);
        }
        node
    }

    pub fn module(&mut self) -> &mut T {
        &mut self.module
    }
}

impl<T: VoiceModule> ModuleNode for VoiceNode<T> {
    fn spec(&self) -> &'static NodeSpec {
        Self::SPEC
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if index == 0 {
            AudioNode::set_active(self, value != 0.0);
        } else {
            self.module.set_param(index, value);
        }
    }
}

impl<T: VoiceModule> AudioNode for VoiceNode<T> {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        ports_of(Self::SPEC)
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        let frames = outputs
            .values()
            .map(|out| out.len())
            .fold(buffer_size, usize::min);
        if self.active {
            self.module.render(inputs, outputs, frames);
        } else {
            self.module.bypass(inputs, outputs, frames);
        }
    }

    fn reset(&mut self) {
        self.module.reset();
    }

    fn runs_on(&self) -> bool {
        self.module.runs_on()
    }

    fn rest(&mut self, samples: usize) {
        self.module.rest(samples);
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn is_active(&self) -> bool {
        self.active
    }
    fn set_active(&mut self, active: bool) {
        if self.active && !active {
            self.module.reset();
        }
        self.active = active;
    }
    /// Always: a module that is off still passes its input on.
    fn should_process(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        Self::SPEC.title
    }
    fn node_type(&self) -> &str {
        Self::SPEC.type_name
    }
    fn note(&mut self, note: &Note<'_>) {
        self.module.note(note);
    }
    fn breathe(&mut self, breath: &Breath) {
        self.module.breathe(breath);
    }
    fn hear(&mut self, left: &[f32], right: &[f32]) {
        self.module.hear(left, right);
    }
    fn keeps_sounding(&self) -> bool {
        self.active && self.module.keeps_sounding()
    }
    fn is_endless(&self) -> bool {
        self.module.is_endless()
    }
    fn prepare(&mut self) {
        self.module.prepare();
    }
    fn as_module(&mut self) -> Option<&mut dyn ModuleNode> {
        Some(self)
    }
}

/// The [`AudioNode`] around an [`EffectModule`].
pub struct EffectNode<T: EffectModule> {
    module: T,
    active: bool,
}

impl<T: EffectModule> EffectNode<T> {
    const SPEC: &'static NodeSpec = &T::SPEC;

    pub fn new(ctx: &Context) -> Self {
        let mut node = EffectNode {
            module: T::new(ctx),
            active: true,
        };
        for (index, value) in defaults(Self::SPEC) {
            ModuleNode::set_param(&mut node, index, value);
        }
        node
    }

    pub fn module(&mut self) -> &mut T {
        &mut self.module
    }
}

impl<T: EffectModule> ModuleNode for EffectNode<T> {
    fn spec(&self) -> &'static NodeSpec {
        Self::SPEC
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if index == 0 {
            AudioNode::set_active(self, value != 0.0);
        } else {
            self.module.set_param(index, value);
        }
    }

    fn response(&self, hz: f64) -> Option<f64> {
        let db = self.module.response(hz)?;
        Some(if self.active { db } else { 0.0 })
    }

    fn lift(&mut self) {
        self.module.lift();
    }
}

impl<T: EffectModule> StereoEffect for EffectNode<T> {
    fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len().min(right.len());
        self.module
            .render(&mut left[..frames], &mut right[..frames]);
    }

    fn process_keyed(&mut self, left: &mut [f32], right: &mut [f32], key: (&[f32], &[f32])) {
        let frames = left
            .len()
            .min(right.len())
            .min(key.0.len())
            .min(key.1.len());
        self.module.render_keyed(
            &mut left[..frames],
            &mut right[..frames],
            (&key.0[..frames], &key.1[..frames]),
        );
    }

    fn reduction_db(&self) -> f32 {
        self.module.reduction_db()
    }

    fn listen(&mut self, on: bool) {
        self.module.listen(on);
    }

    fn memory_samples(&self) -> Option<usize> {
        self.module.memory_samples()
    }

    fn beat(&mut self, beat: &Beat) {
        self.module.beat(beat);
    }

    fn pedal(&mut self, down: f32) {
        self.module.pedal(down);
    }

    fn skip(&mut self, samples: usize) {
        self.module.skip(samples);
    }
}

impl<T: EffectModule> AudioNode for EffectNode<T> {
    fn get_ports(&self) -> FxHashMap<PortId, bool> {
        [
            (PortId::AudioInput0, false),
            (PortId::AudioInput1, false),
            (PortId::AudioOutput0, true),
            (PortId::AudioOutput1, true),
        ]
        .into_iter()
        .collect()
    }

    fn process<'a>(&mut self, inputs: &Inputs<'a>, outputs: &mut Outputs<'_>, buffer_size: usize) {
        let [left, right] =
            outputs.get_disjoint_mut([&PortId::AudioOutput0, &PortId::AudioOutput1]);
        let (Some(left), Some(right)) = (left, right) else {
            return;
        };
        let frames = buffer_size.min(left.len()).min(right.len());
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        kit::mix_input(inputs, PortId::AudioInput0, left);
        kit::mix_input(inputs, PortId::AudioInput1, right);
        if self.active {
            self.module.render(left, right);
        }
    }

    fn reset(&mut self) {
        self.module.reset();
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn is_active(&self) -> bool {
        self.active
    }
    fn set_active(&mut self, active: bool) {
        // Not a reset: it still sounds while the stack fades it out, and is reset then.
        self.active = active;
    }
    fn name(&self) -> &'static str {
        Self::SPEC.title
    }
    fn node_type(&self) -> &str {
        Self::SPEC.type_name
    }
    fn as_stereo_effect(&mut self) -> Option<&mut dyn StereoEffect> {
        Some(self)
    }
    fn as_module(&mut self) -> Option<&mut dyn ModuleNode> {
        Some(self)
    }
}
