//! What every node type of `cubed_dsp::modules` promises, checked on all of them:
//! a new module is covered by being in the list.
#![cfg(feature = "native-host")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use cubed_dsp::catalog::{NodeSpec, ParamKind, ParamSpec, PortKind};
use cubed_dsp::graph::{ModulationSource, ModulationTransformation, ModulationType};
use cubed_dsp::modules::{self, CHAIN_MODULES, EFFECT_MODULES, VOICE_MODULES};
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::{AudioNode, Inputs, Outputs, PortId};

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static CALLS: Cell<u64> = const { Cell::new(0) };
}

/// Counts what the armed thread asks of the heap.
struct Counting;

fn count() {
    if ARMED.with(Cell::get) {
        CALLS.with(|n| n.set(n.get() + 1));
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count();
        System.dealloc(ptr, layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        System.realloc(ptr, layout, size)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

/// Plays a module: a saw into its audio inputs, 220 Hz, a gate that is on for a
/// while and off, a slow wave into every control input (`mod_amount`).
struct Rig {
    spec: &'static NodeSpec,
    node: Box<dyn AudioNode>,
    rate: f32,
    clock: usize,
    gate_off: usize,
    mod_amount: f32,
    input_gain: f32,
    /// Puts this into every audio and control input instead.
    poison: Option<f32>,
}

impl Rig {
    fn new(spec: &'static NodeSpec, rate: f32) -> Rig {
        let mut node = with_deterministic(11, || build(spec.type_name, rate));
        node.prepare();
        Rig {
            spec,
            node,
            rate,
            clock: 0,
            gate_off: (rate * 0.5) as usize,
            mod_amount: 0.0,
            input_gain: 0.5,
            poison: None,
        }
    }

    fn set(&mut self, index: usize, value: f32) {
        self.node
            .as_module()
            .expect("a module")
            .set_param(index, value);
        if self.spec.params[index].rebuild {
            self.node.prepare();
        }
    }

    /// The next block of `frames`, left then right (a mono module twice).
    fn block(&mut self, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let (rate, start) = (self.rate, self.clock);
        self.clock += frames;
        let at = |i: usize| (start + i) as f32 / rate;
        let fill = |f: &dyn Fn(usize) -> f32| (0..frames).map(f).collect::<Vec<f32>>();
        let gain = self.input_gain;
        let audio = fill(&|i| {
            self.poison
                .unwrap_or(gain * ((at(i) * 220.0).fract() * 2.0 - 1.0))
        });
        let audio2 = fill(&|i| {
            self.poison
                .unwrap_or(gain * ((at(i) * 331.0).fract() * 2.0 - 1.0))
        });
        let control = fill(&|i| {
            self.poison
                .unwrap_or((at(i) * 3.0 * std::f32::consts::TAU).sin())
        });
        let gate = fill(&|i| if start + i < self.gate_off { 1.0 } else { 0.0 });
        let pitch = vec![220.0; frames];
        let velocity = vec![0.8; frames];
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);

        if self.spec.is_effect() {
            left.copy_from_slice(&audio);
            right.copy_from_slice(&audio2);
            let node = &mut self.node;
            guard(self.spec, || {
                node.as_stereo_effect()
                    .expect("an effect is a stereo effect")
                    .process_stereo(&mut left, &mut right);
            });
            return (left, right);
        }
        let mod_amount = self.mod_amount;
        let sources: Vec<(PortId, [ModulationSource; 1])> = self
            .spec
            .inputs
            .iter()
            .map(|p| {
                let (buffer, amount) = match (p.port, p.kind) {
                    (PortId::GlobalFrequency | PortId::Frequency, _) => (&pitch, 1.0),
                    (PortId::GlobalGate | PortId::CombinedGate, _) => (&gate, 1.0),
                    (PortId::GlobalVelocity, _) => (&velocity, 1.0),
                    (PortId::AudioInput0, PortKind::Audio) => (&audio, 1.0),
                    (_, PortKind::Audio) => (&audio2, 1.0),
                    _ => (&control, mod_amount),
                };
                let source = ModulationSource {
                    buffer: buffer.as_slice(),
                    amount,
                    mod_type: ModulationType::Additive,
                    transformation: ModulationTransformation::None,
                };
                (p.port, [source])
            })
            .collect();
        let mut inputs = Inputs::new();
        for (port, source) in &sources {
            // A control input with nothing to say is not connected.
            if source[0].amount != 0.0 {
                inputs.insert(*port, source);
            }
        }
        let mut rest: Vec<Vec<f32>> = vec![vec![0.0; frames]; self.spec.outputs.len()];
        let mut outputs = Outputs::new();
        let mut buffers = rest.iter_mut();
        for p in self.spec.outputs {
            outputs.insert(p.port, buffers.next().unwrap());
        }
        let node = &mut self.node;
        guard(self.spec, || {
            node.hear(&audio, &audio2);
            node.process(&inputs, &mut outputs, frames);
        });
        drop(outputs);
        left.copy_from_slice(&rest[0]);
        right.copy_from_slice(rest.get(1).unwrap_or(&rest[0]));
        (left, right)
    }

    fn seconds(&mut self, seconds: f32) -> Vec<f32> {
        let blocks = (seconds * self.rate / BLOCK as f32).ceil() as usize;
        let mut out = Vec::new();
        for _ in 0..blocks {
            let (l, r) = self.block(BLOCK);
            out.extend(l);
            out.extend(r);
        }
        out
    }
}

/// Runs `f` and fails if it touches the heap.
fn guard(spec: &NodeSpec, f: impl FnOnce()) {
    CALLS.with(|n| n.set(0));
    ARMED.with(|a| a.set(true));
    f();
    ARMED.with(|a| a.set(false));
    let calls = CALLS.with(Cell::get);
    assert_eq!(calls, 0, "{} used the heap in a block", spec.type_name);
}

/// A node of a patch or an effect of a chain.
fn build(type_name: &str, rate: f32) -> Box<dyn AudioNode> {
    modules::build(type_name, rate, BLOCK)
        .or_else(|| modules::build_insert(type_name, rate, BLOCK))
        .expect("a module of that name")
}

fn specs() -> impl Iterator<Item = &'static NodeSpec> {
    VOICE_MODULES
        .iter()
        .chain(EFFECT_MODULES)
        .chain(CHAIN_MODULES)
        .map(|m| &m.spec)
}

fn values(p: &ParamSpec) -> Vec<f32> {
    match p.kind {
        ParamKind::Bool => vec![0.0, 1.0],
        ParamKind::Enum => (0..p.options.len()).map(|i| i as f32).collect(),
        ParamKind::Int => vec![p.min as f32, p.max as f32],
        ParamKind::Float => vec![p.min as f32, p.value_at(0.5), p.max as f32],
    }
}

/// A small random stream for picking settings.
struct Pick(u64);

impl Pick {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }
}

fn check(name: &str, what: &str, out: &[f32]) {
    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(
        out.iter().all(|s| s.is_finite()),
        "{name}: not finite with {what}"
    );
    // (A pitch in semitones: two octaves, and three more above them.)
    let most = if name == "arpeggiator" { 60.0 } else { 32.0 };
    assert!(peak <= most, "{name}: a peak of {peak} with {what}");
}

#[test]
fn every_setting_alone_and_in_mixtures_is_finite_and_bounded() {
    for spec in specs() {
        let name = spec.type_name;
        for (index, param) in spec.params.iter().enumerate() {
            for value in values(param) {
                let mut rig = Rig::new(spec, RATE);
                rig.set(index, value);
                rig.gate_off = 4_000;
                check(name, &format!("{} = {value}", param.key), &rig.seconds(0.3));
            }
        }
        let mut pick = Pick(spec.params.len() as u64 + 99);
        for round in 0..40 {
            let mut rig = Rig::new(spec, [44_100.0, 48_000.0, 96_000.0][round % 3]);
            rig.gate_off = 6_000;
            rig.mod_amount = [0.0, 0.3, 1.0][pick.below(3)];
            let mut what = format!("modulation {}", rig.mod_amount);
            for (index, param) in spec.params.iter().enumerate().skip(1) {
                let choices = values(param);
                let value = choices[pick.below(choices.len())];
                rig.set(index, value);
                what += &format!(", {} {value}", param.key);
            }
            check(name, &what, &rig.seconds(0.25));
            // Everything changed at once while it plays, and a rest.
            for (index, param) in spec.params.iter().enumerate().skip(1) {
                let choices = values(param);
                rig.set(index, choices[pick.below(choices.len())]);
            }
            check(name, &format!("a change from {what}"), &rig.seconds(0.25));
        }
    }
}

#[test]
fn the_same_seed_is_the_same_sound_and_a_reset_is_a_fresh_start() {
    for spec in specs() {
        let mut a = Rig::new(spec, RATE);
        let mut b = Rig::new(spec, RATE);
        assert_eq!(a.seconds(0.2), b.seconds(0.2), "{}", spec.type_name);
        a.node.reset();
        a.input_gain = 0.0;
        a.clock = a.gate_off;
        let tail = a.seconds(0.1);
        let controls = spec.outputs.iter().any(|o| o.kind == PortKind::Control);
        let peak = tail.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        // (A control source may well rest at a value.)
        assert!(
            controls || peak < 1e-2,
            "{}: {peak} after a reset, with nothing coming in",
            spec.type_name
        );
    }
}

/// Nothing that is struck, blown or bowed sounds the same twice, also where the
/// synth resets the voice after each note.
#[test]
fn no_two_notes_are_alike_on_a_voice_that_is_reset() {
    for name in [
        "string",
        "modal",
        "percussion",
        "drum",
        "metal",
        "blown_bowed",
        "singers",
        "va_oscillator",
        "spectral_pad",
        "blast",
        "particles",
        "nature",
        "hand_drum",
        "shaker",
        "section",
        "ensemble",
        "piano",
        "coupled",
        "fretted",
        "plucked",
        "engine",
        "rotor",
        "tines",
        "throat",
        "brass",
        "reed",
        "bowed",
        "flute",
        "polymod",
    ] {
        let mut rig = Rig::new(modules::spec_of(name).unwrap(), RATE);
        let first = rig.seconds(0.2);
        rig.node.reset();
        rig.clock = 0;
        assert!(first != rig.seconds(0.2), "{name}");
    }
}

/// A voice taken from a note right after a knob was turned plays the next with the
/// knob where it is.
#[test]
fn a_reset_leaves_no_setting_on_its_way() {
    for name in [
        "ring_mod",
        "combine",
        "zdf_filter",
        "shaper",
        "formant",
        "equalizer",
        "amp",
        "rotary",
        "stereo_width",
        "sympathetic",
    ] {
        let spec = modules::spec_of(name).unwrap();
        for low in [true, false] {
            let turn = |rig: &mut Rig| {
                for (index, param) in spec.params.iter().enumerate().skip(1) {
                    let at = if low { 0.2 } else { 0.7 };
                    match param.kind {
                        // (Its noise goes on after a reset.)
                        _ if param.key == "breath" => rig.set(index, 0.0),
                        ParamKind::Float => rig.set(index, param.value_at(at)),
                        _ => {}
                    }
                }
            };
            let mut used = Rig::new(spec, RATE);
            used.seconds(0.1);
            turn(&mut used);
            used.node.reset();
            used.clock = 0;
            let mut new = Rig::new(spec, RATE);
            turn(&mut new);
            let (a, b) = (used.seconds(0.1), new.seconds(0.1));
            let far = a.iter().zip(&b).map(|(a, b)| (a - b).abs());
            let far = far.fold(0.0f32, f32::max);
            assert!(far < 1e-6, "{name}: off by {far} after a reset");
        }
    }
}

#[test]
fn the_block_size_is_not_in_the_sound() {
    for spec in specs() {
        let render = |sizes: &[usize]| {
            let mut rig = Rig::new(spec, RATE);
            rig.gate_off = 5_000;
            let (mut l, mut i) = (Vec::new(), 0);
            while l.len() < 9_600 {
                l.extend(rig.block(sizes[i % sizes.len()]).0);
                i += 1;
            }
            l.truncate(9_600);
            l
        };
        let whole = render(&[128]);
        for sizes in [&[64][..], &[37, 91], &[1, 16, 111]] {
            let parts = render(sizes);
            let level = whole.iter().fold(0.05f32, |m, s| m.max(s.abs()));
            let worst = whole
                .iter()
                .zip(&parts)
                .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
            assert!(
                worst < 0.02 * level,
                "{}: blocks of {sizes:?} differ by {worst} (level {level})",
                spec.type_name
            );
        }
    }
}

#[test]
fn garbage_at_the_inputs_does_not_stay() {
    for spec in specs() {
        for bad in [f32::NAN, f32::INFINITY, -f32::MAX, 1e30] {
            let mut rig = Rig::new(spec, RATE);
            rig.mod_amount = 0.5;
            rig.seconds(0.05);
            rig.poison = Some(bad);
            for _ in 0..3 {
                rig.block(BLOCK);
            }
            rig.poison = None;
            rig.seconds(0.05);
            let after = rig.seconds(0.2);
            check(spec.type_name, &format!("{bad} a while ago"), &after);
        }
    }
}

/// A NaN or an infinity from a broken source is a gap in the sound, not a bang.
#[test]
fn garbage_at_a_processor_is_silence() {
    for name in [
        "zdf_filter",
        "shaper",
        "formant",
        "amp",
        "rotary",
        "combine",
    ] {
        let spec = modules::spec_of(name).unwrap();
        for bad in [f32::NAN, f32::INFINITY, -f32::MAX] {
            let mut rig = Rig::new(spec, RATE);
            rig.seconds(0.05);
            rig.poison = Some(bad);
            let mut out = rig.seconds(0.02);
            rig.poison = None;
            out.extend(rig.seconds(0.02));
            let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            let finite = out.iter().all(|s| s.is_finite());
            assert!(finite && peak <= 2.0, "{name}: {peak} from {bad}");
        }
    }
}

/// A tail that fades into denormal numbers costs many times a loud one.
#[test]
fn a_tail_ends_in_silence_not_in_denormals() {
    for spec in specs() {
        let mut rig = Rig::new(spec, RATE);
        rig.gate_off = 9_600;
        rig.seconds(0.3);
        rig.input_gain = 0.0;
        let tail = rig.seconds(12.0);
        assert!(
            !tail.iter().any(|s| s.is_subnormal()),
            "{}: denormals in the tail",
            spec.type_name
        );
    }
}

#[test]
fn a_module_that_is_off_is_silent_or_passes_its_input() {
    for spec in specs() {
        let mut rig = Rig::new(spec, RATE);
        rig.set(0, 0.0);
        rig.input_gain = 0.0;
        let controls = spec.outputs.iter().any(|o| o.kind == PortKind::Control);
        let out = rig.seconds(0.05);
        assert!(
            controls || spec.is_effect() || out.iter().all(|s| *s == 0.0),
            "{}",
            spec.type_name
        );
        rig.set(0, 1.0);
        check(spec.type_name, "off and on again", &rig.seconds(0.1));
    }
}

#[test]
fn the_level_does_not_depend_on_the_sample_rate() {
    for spec in specs() {
        let level = |rate: f32| {
            let mut rig = Rig::new(spec, rate);
            let out = rig.seconds(0.4);
            (out.iter().map(|s| s * s).sum::<f32>() / out.len() as f32).sqrt()
        };
        let (base, other) = (level(48_000.0), level(96_000.0));
        let db = 20.0 * (other.max(1e-6) / base.max(1e-6)).log10();
        assert!(db.abs() < 3.0, "{}: {db} dB at 96 kHz", spec.type_name);
    }
}

/// The engine stops running an effect that has gone silent. The next sound must
/// come out as if it had been running all along.
#[test]
fn an_effect_that_slept_wakes_as_if_it_had_not() {
    for spec in EFFECT_MODULES.iter().chain(CHAIN_MODULES).map(|m| &m.spec) {
        let mut rig = Rig::new(spec, RATE);
        let node = with_deterministic(11, || build(spec.type_name, RATE));
        let mut stack = cubed_dsp::effect_stack::EffectStack::new(BLOCK);
        stack.add_effect(node);
        let mut largest = 0.0f32;
        let (mut left, mut right) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
        for second in 0..14 {
            // Half a second of sound, 12 s of silence, sound again.
            for block in 0..375 {
                let sounds = (second == 0 && block < 187) || second > 12;
                let gain = if sounds { 0.5 } else { 0.0 };
                let start = rig.clock;
                let saw = |hz: f32| -> Vec<f32> {
                    (start..start + BLOCK)
                        .map(|i| gain * ((i as f32 / RATE * hz).fract() * 2.0 - 1.0))
                        .collect()
                };
                rig.input_gain = gain;
                let awake = rig.block(BLOCK);
                stack.process_audio(&saw(220.0), &saw(331.0), &mut left, &mut right);
                for (a, b) in awake.0.iter().zip(&left).chain(awake.1.iter().zip(&right)) {
                    largest = largest.max((a - b).abs());
                }
            }
        }
        assert!(largest < 1e-4, "{}: off by {largest}", spec.type_name);
    }
}
