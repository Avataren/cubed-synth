//! The throat's sockets and settings, in the order of the numbers in the module above.

use super::calls::NAMES;
use crate::catalog::{audio_in, audio_out, modulated, system, Category, NodeSpec, ParamSpec};
use crate::traits::PortId;

pub const THROAT: NodeSpec = NodeSpec::module(
    "throat",
    "Throat",
    Category::Generator,
    &[
        system(PortId::GlobalFrequency, "Pitch"),
        system(PortId::CombinedGate, "Gate"),
        system(PortId::GlobalVelocity, "Velocity"),
        audio_in(PortId::AudioInput0, "A sound in place of the folds"),
        modulated(PortId::FrequencyMod, "Frequency"),
        modulated(PortId::DetuneMod, "Detune"),
        modulated(PortId::ParamMod1, "Mouth"),
        modulated(PortId::ParamMod2, "Tongue"),
        modulated(PortId::ParamMod3, "Rasp"),
        modulated(PortId::ParamMod4, "Push"),
        modulated(PortId::CutoffMod, "Size"),
        modulated(PortId::ResonanceMod, "Breath"),
        modulated(PortId::EnvelopeMod, "Falsetto"),
        modulated(PortId::ModIndex, "Mood"),
        modulated(PortId::GainMod, "Gain"),
    ],
    &[audio_out(PortId::AudioOutput0, "Out")],
    &[
        ParamSpec::boolean("active", "Active", true),
        ParamSpec::enumeration("kind", "Kind", &["Folds", "Syrinx"], 0),
        ParamSpec::enumeration("call", "Call", NAMES, 0),
        ParamSpec::float("size", "Size of the throat", 1.5, 1_000.0, 17.0)
            .unit("cm")
            .log()
            .modulated_by(PortId::CutoffMod),
        ParamSpec::float("track", "Smaller for higher notes", 0.0, 1.0, 0.0),
        ParamSpec::float("push", "Push", 0.0, 1.0, 0.5).modulated_by(PortId::ParamMod4),
        ParamSpec::float("close", "Folds (apart to pressed)", 0.0, 1.0, 0.5),
        ParamSpec::float("falsetto", "Chest to falsetto", 0.0, 1.0, 0.0)
            .modulated_by(PortId::EnvelopeMod),
        ParamSpec::float("rasp", "Rasp (steady to breaking up)", 0.0, 1.0, 0.0)
            .modulated_by(PortId::ParamMod3),
        ParamSpec::float("growl", "Growl an octave below", 0.0, 1.0, 0.0),
        ParamSpec::float("flutter", "Flutter (purr, rolled r, snore)", 0.0, 1.0, 0.0),
        ParamSpec::float("flutter_rate", "Flutter rate", 3.0, 80.0, 25.0)
            .unit("Hz")
            .log(),
        ParamSpec::float("breath", "Breath", 0.0, 1.0, 0.2).modulated_by(PortId::ResonanceMod),
        ParamSpec::float("mouth", "Mouth (shut to wide)", 0.0, 1.0, 0.5)
            .modulated_by(PortId::ParamMod1),
        ParamSpec::float("tongue", "Tongue (back to front)", 0.0, 1.0, 0.5)
            .modulated_by(PortId::ParamMod2),
        ParamSpec::float("arch", "Tongue raised", 0.0, 1.0, 0.3),
        ParamSpec::float("lips", "Lips (pursed to spread)", 0.0, 1.0, 0.6),
        ParamSpec::float("nose", "Through the nose", 0.0, 1.0, 0.0),
        ParamSpec::float("ring", "Narrow above the folds", 0.0, 1.0, 0.3),
        ParamSpec::float("walls", "Walls (soft to hard)", 0.0, 1.0, 0.5),
        ParamSpec::float("second", "Second voice", 0.0, 1.0, 0.0),
        ParamSpec::float("interval", "Its interval", -24.0, 24.0, 7.0).unit("st"),
        ParamSpec::float("reach", "How far the call goes", 0.0, 2.0, 1.0).unit("x"),
        ParamSpec::float("pace", "Pace", 0.25, 4.0, 1.0)
            .unit("x")
            .log(),
        ParamSpec::int("repeats", "Calls (0 while held)", 0.0, 16.0, 1.0),
        ParamSpec::float("chance", "No two alike", 0.0, 1.0, 0.3),
        ParamSpec::float("mood", "Mood (sad to glad)", 0.0, 1.0, 0.5)
            .modulated_by(PortId::ModIndex),
        ParamSpec::boolean("whole", "Always the whole call", false),
        ParamSpec::float("clicks", "Smacks and clicks", 0.0, 1.0, 0.3),
        ParamSpec::float("tune", "Tune", -48.0, 48.0, 0.0).unit("st"),
        ParamSpec::float("gain", "Gain", 0.0, 2.0, 0.5).modulated_by(PortId::GainMod),
        ParamSpec::float("order", "Rasp (by chance to in step)", 0.0, 1.0, 0.0).fresh(1.0),
        ParamSpec::float("chest", "Chest under the voice", 0.0, 1.0, 0.0),
        ParamSpec::float("edge", "Edge of the folds (soft to hard)", 0.0, 1.0, 0.0),
        ParamSpec::boolean("squeeze", "Every loud stroke squeezed", true).fresh(0.0),
    ],
);
