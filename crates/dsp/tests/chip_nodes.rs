//! The nodes of the sound chips, `sid` and `opl`, under whatever a song, a hand and a host can do to
//! them at once: any settings, keys that come and go within a few frames, pitches and wires that are
//! no numbers, every rate and block, tempos that turn, knobs that move while a note sounds. They
//! must not panic (the tests run with overflow checks), touch the heap, or put out anything but
//! sound, and when the key is up they must end.
//!
//! `CHIP_ROUNDS=20000` plays more of it than the few seconds of a test run.
#![cfg(feature = "native-host")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use cubed_dsp::beat::Beat;
use cubed_dsp::catalog::{NodeSpec, ParamKind, ParamSpec};
use cubed_dsp::graph::{ModulationSource, ModulationTransformation, ModulationType};
use cubed_dsp::modules;
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::traits::Note;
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

/// The most frames of a block.
const MOST: usize = 512;

struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = (self.0)
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }
    fn unit(&mut self) -> f32 {
        self.below(1 << 20) as f32 / (1 << 20) as f32
    }
    fn of<T: Copy>(&mut self, list: &[T]) -> T {
        list[self.below(list.len())]
    }
    /// A value of a setting: one of its ends as often as one between them.
    fn value(&mut self, p: &ParamSpec) -> f32 {
        let value = match (p.kind, self.below(4)) {
            (ParamKind::Bool, n) => (n % 2) as f32,
            (ParamKind::Enum, _) => self.below(p.options.len()) as f32,
            (_, 0) => p.min as f32,
            (_, 1) => p.max as f32,
            _ => p.value_at(self.unit()),
        };
        p.sanitize(value)
    }
    /// What a broken host or wire brings.
    fn garbage(&mut self) -> f32 {
        self.of(&[
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
            -1e30,
            1e-42,
            0.0,
            -1.0,
        ])
    }
}

/// What reaches a port: its frames, and how it is meant.
struct Wire {
    port: PortId,
    amount: f32,
    kind: ModulationType,
    now: Vec<f32>,
}

struct Rig {
    spec: &'static NodeSpec,
    node: Box<dyn AudioNode>,
    beat: Beat,
    /// Pitch, gate and velocity, then what else is connected.
    wires: Vec<Wire>,
    out: [Vec<f32>; 2],
}

impl Rig {
    fn new(name: &str, rate: f32, seed: u64) -> Rig {
        let mut node = with_deterministic(seed, || modules::build(name, rate, MOST)).unwrap();
        node.prepare();
        let wire = |port| Wire {
            port,
            amount: 1.0,
            kind: ModulationType::Additive,
            now: vec![0.0; MOST],
        };
        let own = [
            PortId::GlobalFrequency,
            PortId::CombinedGate,
            PortId::GlobalVelocity,
        ];
        Rig {
            spec: modules::spec_of(name).unwrap(),
            node,
            beat: Beat::standing(120.0, rate),
            wires: own.map(wire).into(),
            out: [vec![0.0; MOST], vec![0.0; MOST]],
        }
    }

    fn set(&mut self, index: usize, value: f32) {
        self.node.as_module().unwrap().set_param(index, value);
    }

    /// Renders a block of what the wires hold; the heap must stay as it is.
    fn block(&mut self, frames: usize, what: &str) {
        let sources: Vec<(PortId, [ModulationSource; 1])> = (self.wires.iter())
            .map(|wire| {
                let source = ModulationSource {
                    buffer: &wire.now[..frames],
                    amount: wire.amount,
                    mod_type: wire.kind,
                    transformation: ModulationTransformation::None,
                };
                (wire.port, [source])
            })
            .collect();
        let mut inputs = Inputs::new();
        for (port, source) in &sources {
            inputs.insert(*port, source);
        }
        let [left, right] = &mut self.out;
        let mut outputs = Outputs::new();
        outputs.insert(PortId::AudioOutput0, &mut left[..frames]);
        outputs.insert(PortId::AudioOutput1, &mut right[..frames]);
        let note = Note {
            frequency: &[],
            key: None,
            count: 0,
            beat: self.beat,
            touch: Default::default(),
            phrase: Default::default(),
        };
        CALLS.with(|n| n.set(0));
        ARMED.with(|a| a.set(true));
        self.node.note(&note);
        self.node.process(&inputs, &mut outputs, frames);
        ARMED.with(|a| a.set(false));
        assert_eq!(CALLS.with(Cell::get), 0, "the heap was used: {what}");
        for x in self.out.iter().flat_map(|side| &side[..frames]) {
            // (A cable may bring in 24 times too much.)
            assert!(x.is_finite() && x.abs() < 1000.0, "{x}: {what}");
        }
    }

    fn is_silent(&self, frames: usize) -> bool {
        self.out
            .iter()
            .all(|x| x[..frames].iter().all(|x| *x == 0.0))
    }
}

/// One patch and what happens to it.
fn round(name: &str, seed: u64) {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 77);
    let rate = dice.of(&[
        8_000.0, 11_025.0, 22_050.0, 44_100.0, 48_000.0, 48_000.0, 96_000.0, 192_000.0, 768_000.0,
    ]);
    let mut rig = Rig::new(name, rate, seed);
    let mut what = format!("{name}, round {seed}, {rate} Hz");
    // Some of the settings, or all of them.
    let part = dice.of(&[0.1, 0.4, 1.0]);
    for (index, param) in rig.spec.params.iter().enumerate().skip(1) {
        if dice.unit() < part {
            let value = dice.value(param);
            rig.set(index, value);
            what += &format!(" {}={value}", param.key);
        }
    }
    for port in rig.spec.inputs.iter().skip(3) {
        if dice.below(3) == 0 {
            let kinds = [
                ModulationType::Additive,
                ModulationType::VCA,
                ModulationType::Bipolar,
            ];
            let (amount, kind) = (dice.of(&[0.1, 1.0, -1.0, 24.0]), dice.of(&kinds));
            rig.wires.push(Wire {
                port: port.port,
                amount,
                kind,
                now: vec![0.0; MOST],
            });
            what += &format!(" {:?}*{amount}", port.port);
        }
    }

    // Keys: how long each is down and up, a few frames or many.
    let lengths = [1, 1, 2, 3, 10, 60, 500, 3_000];
    let (mut down, mut left) = (false, 0);
    let (mut hz, mut velocity) = (220.0, 1.0);
    let (broken, turns_knobs) = (dice.below(4) == 0, dice.below(2) == 0);
    let sizes = dice.of(&[[1, 1, 2], [128, 128, 128], [MOST, 7, 64]]);
    let mut played = 0;
    let most = if rate > 100_000.0 { 4_000 } else { 9_000 };
    while played < most {
        let frames = dice.of(&sizes);
        for i in 0..frames {
            if left == 0 {
                (down, left) = (!down, dice.of(&lengths));
                if down || dice.below(9) == 0 {
                    hz = 440.0 * (dice.unit() * 12.0 - 7.0).exp2();
                    velocity = dice.unit();
                    if broken {
                        (hz, velocity) = (dice.garbage(), dice.garbage());
                    }
                }
            }
            left -= 1;
            let lanes = [hz, f32::from(down), velocity];
            for (wire, x) in rig.wires.iter_mut().zip(lanes) {
                wire.now[i] = x;
            }
        }
        let shape = dice.below(4);
        for wire in &mut rig.wires[3..] {
            let still = dice.unit() * 2.0 - 1.0;
            for x in &mut wire.now[..frames] {
                *x = match shape {
                    0 | 1 => still,
                    2 => dice.unit() * 2.0 - 1.0,
                    _ if broken => dice.garbage(),
                    _ => 0.0,
                };
            }
        }
        if dice.below(6) == 0 {
            let bpm = dice.of(&[0.0, 1e-9, 1.0, 60.0, 125.0, 2_000.0, 1e9, f64::NAN]);
            rig.beat =
                Beat::running(bpm, 7.0, rate).then(dice.below(frames), Beat::standing(133.0, rate));
            what += &format!(" at {bpm}");
        }
        if turns_knobs && dice.below(3) == 0 {
            for _ in 0..1 + dice.below(8) {
                let index = 1 + dice.below(rig.spec.params.len() - 1);
                let param = &rig.spec.params[index];
                let value = dice.value(param);
                rig.set(index, value);
                what += &format!(" then {}={value}", param.key);
            }
        }
        rig.block(frames, &what);
        played += frames;
        if dice.below(400) == 0 {
            rig.node.reset();
            // No key, and nothing from outside.
            for wire in &mut rig.wires {
                if [PortId::CombinedGate, PortId::AudioInput0].contains(&wire.port) {
                    wire.now.fill(0.0);
                }
            }
            rig.block(1, &what);
            assert!(rig.is_silent(1), "after a reset: {what}");
        }
    }

    // The key comes up, with a release that is over within a second: then it ends, and there is
    // nothing at all.
    if rate > 100_000.0 {
        return;
    }
    for (index, param) in rig.spec.params.iter().enumerate() {
        if param.key == "release" || param.key.ends_with("_release") {
            rig.set(index, 9.0);
        }
    }
    let listened = rig
        .wires
        .iter()
        .any(|wire| wire.port == PortId::AudioInput0);
    rig.wires.truncate(3);
    rig.wires[0].now.fill(220.0);
    rig.wires[1].now.fill(0.0);
    rig.beat = Beat::standing(120.0, rate);
    let mut frames = 0;
    while rig.node.keeps_sounding() {
        rig.block(MOST, &what);
        frames += MOST;
        assert!((frames as f32) < 2.5 * rate, "it hangs: {what}");
    }
    // (What came in from outside may still ring in the filter: that is no note.)
    let rings = if listened { 2.0 * rate } else { 0.0 };
    for _ in 0..rings as usize / MOST + 1 {
        rig.block(MOST, &what);
    }
    assert!(rig.is_silent(MOST), "something is left: {what}");
}

fn rounds(name: &str) {
    let rounds = std::env::var("CHIP_ROUNDS").ok();
    let rounds = rounds.and_then(|n| n.parse().ok()).unwrap_or(150);
    let from: u64 = std::env::var("CHIP_FROM")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    for seed in from..from + rounds {
        round(name, seed);
    }
}

#[test]
fn a_sid_stands_everything() {
    rounds("sid");
}

#[test]
fn an_opl_stands_everything() {
    rounds("opl");
}
