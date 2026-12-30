//! What each module costs: nanoseconds a frame at its default settings, playing
//! a held note (or processing a saw), unmodulated and with every control input
//! moving, and what that is of one core at 48 kHz.
//!
//! cargo run --release -p cubed-dsp --example module_cost [-- name ...]
//!
//! A name may have settings: `sid:w1_wave=33,osc2=1`.

use std::hint::black_box;
use std::time::Instant;

use cubed_dsp::catalog::{NodeSpec, PortKind};
use cubed_dsp::graph::{ModulationSource, ModulationTransformation, ModulationType};
use cubed_dsp::modules::{self, CHAIN_MODULES, EFFECT_MODULES, VOICE_MODULES};
use cubed_dsp::seed::with_deterministic;
use cubed_dsp::{Inputs, Outputs, PortId};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

fn cost(spec: &'static NodeSpec, settings: &str, amount: f32) -> f64 {
    let build = || {
        modules::build(spec.type_name, RATE, BLOCK)
            .or_else(|| modules::build_insert(spec.type_name, RATE, BLOCK))
    };
    let mut node = with_deterministic(1, build).expect("a module");
    for setting in settings.split(',').filter(|s| !s.is_empty()) {
        let (key, value) = setting.split_once('=').expect("a setting is key=value");
        let index = spec.param_index(key).expect("a setting of the node");
        let node = node.as_module().expect("a module");
        node.set_param(index, value.parse().expect("a number"));
    }
    node.prepare();
    let wave = |hz: f32| -> Vec<f32> {
        let at = |i| ((i as f32 * hz / RATE).fract() * 2.0 - 1.0) * 0.3;
        (0..BLOCK * 64).map(at).collect()
    };
    let (audio, control) = (wave(220.0), wave(3.0));
    let (pitch, gate) = (vec![220.0; BLOCK], vec![1.0; BLOCK]);
    let blocks = 4_000;
    let mut best = f64::INFINITY;
    for _ in 0..5 {
        let start = Instant::now();
        for block in 0..blocks {
            let at = (block % 64) * BLOCK;
            let (audio, control) = (&audio[at..at + BLOCK], &control[at..at + BLOCK]);
            let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
            if let Some(effect) = node.as_stereo_effect() {
                l.copy_from_slice(audio);
                r.copy_from_slice(audio);
                effect.process_stereo(&mut l, &mut r);
                black_box((&l, &r));
                continue;
            }
            let sources: Vec<(PortId, [ModulationSource; 1])> = spec
                .inputs
                .iter()
                .map(|p| {
                    let (buffer, amount) = match (p.port, p.kind) {
                        (PortId::GlobalFrequency | PortId::Frequency, _) => (&pitch[..], 1.0),
                        (PortId::GlobalGate | PortId::CombinedGate, _) => (&gate[..], 1.0),
                        (_, PortKind::Audio) => (audio, 1.0),
                        _ => (control, amount),
                    };
                    let source = ModulationSource {
                        buffer,
                        amount,
                        mod_type: ModulationType::Additive,
                        transformation: ModulationTransformation::None,
                    };
                    (p.port, [source])
                })
                .collect();
            let mut inputs = Inputs::new();
            for (port, source) in sources.iter().filter(|(_, s)| s[0].amount != 0.0) {
                inputs.insert(*port, source);
            }
            let mut outputs = Outputs::new();
            // At most two outputs.
            for (p, buffer) in spec.outputs.iter().zip([&mut l, &mut r]) {
                outputs.insert(p.port, buffer);
            }
            node.process(&inputs, &mut outputs, BLOCK);
            black_box((&l, &r));
        }
        best = best.min(start.elapsed().as_secs_f64());
    }
    best / (blocks * BLOCK) as f64 * 1e9
}

fn main() {
    let names: Vec<String> = std::env::args().skip(1).collect();
    println!("| module | ns/frame | modulated | % of a core |\n|---|---|---|---|");
    for module in (VOICE_MODULES.iter())
        .chain(EFFECT_MODULES)
        .chain(CHAIN_MODULES)
    {
        let spec = &module.spec;
        let asked = names.iter().map(|n| n.split_once(':').unwrap_or((n, "")));
        let mut settings: Vec<&str> = (asked.filter(|(name, _)| *name == spec.type_name))
            .map(|(_, settings)| settings)
            .collect();
        if names.is_empty() {
            settings.push("");
        }
        for settings in settings {
            let (plain, moving) = (cost(spec, settings, 0.0), cost(spec, settings, 0.3));
            println!(
                "| {} {settings} | {plain:.1} | {moving:.1} | {:.2} |",
                spec.type_name,
                plain.max(moving) * RATE as f64 * 1e-7
            );
        }
    }
}
