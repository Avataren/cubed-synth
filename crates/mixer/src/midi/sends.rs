//! The reverb and the chorus every channel shares.
//!
//! A channel sends a part of its sound to each (controllers 91 and 93), and what
//! comes back is the effect alone. Which effect that is the bank says, by name:
//! one of the mixer's [`effects`](crate::effects) or a `cubed-dsp` effect module
//! ([`cubed_dsp::modules`]), with its parameters by their names. So a better
//! reverb is an edit of the bank.

use cubed_dsp::{modules, Beat};
use serde_json::Value;

use super::bank::Entry;
use super::BLOCK;
use crate::effects::{Effect, EffectKind, ModuleInsert};
use crate::insert::Insert;

/// Input below this is silence to an effect.
const SILENT_IN: f32 = 1e-7;
/// So is output below this (-100 dB).
const SILENT_OUT: f32 = 1e-5;
/// How much of the way to another level a block goes.
const GLIDE: f32 = 0.3;
/// How long an effect may be silent and still have an echo to come.
const LONGEST_GAP_SECONDS: f32 = 2.5;

/// An effect and its settings.
#[derive(Clone, Debug, PartialEq)]
pub struct SendSpec {
    /// The name of an [`EffectKind`] or of an effect module.
    pub effect: String,
    /// The parameters that are not at their defaults. The effect has to give its
    /// own sound only: a module's `mix` is 1 unless it is named here, but one of
    /// the mixer's older effects with a dry level or a mix needs that set.
    pub params: Vec<(String, f32)>,
    /// What comes back is multiplied by this.
    pub level: f32,
}

impl SendSpec {
    /// A medium hall.
    pub(crate) fn default_reverb() -> SendSpec {
        SendSpec::of(
            "reverb",
            &[
                ("room_size", 0.78),
                ("damping", 0.35),
                ("wet", 1.0),
                ("dry", 0.0),
                ("width", 1.0),
            ],
            1.0,
        )
    }

    /// A slow, wide chorus.
    pub(crate) fn default_chorus() -> SendSpec {
        SendSpec::of(
            "chorus",
            &[
                ("delay_ms", 12.0),
                ("depth_ms", 3.0),
                ("rate_hz", 0.4),
                ("feedback", 0.05),
                ("mix", 1.0),
            ],
            1.0,
        )
    }

    fn of(effect: &str, params: &[(&str, f32)], level: f32) -> SendSpec {
        SendSpec {
            effect: effect.to_string(),
            params: params.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            level,
        }
    }

    /// Reads a bank's `reverb` or `chorus`.
    pub(crate) fn read(
        value: Option<&Value>,
        at: &str,
        default: fn() -> SendSpec,
    ) -> Result<SendSpec, String> {
        let Some(value) = value else {
            return Ok(default());
        };
        let entry = Entry::new(value, at, &["effect", "params", "level"])?;
        let mut spec = SendSpec {
            level: entry.number("level", 1.0, 0.0, 16.0)?,
            ..default()
        };
        if let Some(effect) = entry.text("effect")? {
            spec.effect = effect.to_string();
            spec.params.clear();
        }
        if let Some(params) = entry.get("params") {
            let params = params
                .as_object()
                .ok_or_else(|| format!("{at}: 'params' is not an object"))?;
            for (key, value) in params {
                let number = match value {
                    Value::Bool(on) => Some(*on as u8 as f64),
                    other => other.as_f64(),
                };
                let number =
                    number.ok_or_else(|| format!("{at}: '{key}' is not a number: {value}"))?;
                spec.params.retain(|(k, _)| k != key);
                spec.params.push((key.clone(), number as f32));
            }
        }
        spec.build(48_000.0).map_err(|e| format!("{at}: {e}"))?;
        Ok(spec)
    }

    fn build(&self, rate: f32) -> Result<Box<dyn Insert>, String> {
        if let Some(kind) = EffectKind::from_name(&self.effect) {
            let mut effect = Effect::new(kind);
            if modules::spec_of(kind.name()).is_some() {
                effect.set("mix", 1.0);
            }
            for (key, value) in &self.params {
                if !effect.set(key, *value) {
                    return Err(format!("{} has no parameter '{key}'", self.effect));
                }
            }
            return Ok(effect.build(rate, BLOCK));
        }
        let unknown = || format!("there is no effect '{}'", self.effect);
        let spec = modules::spec_of(&self.effect).ok_or_else(unknown)?;
        let mut module = ModuleInsert::new(&self.effect, rate, BLOCK).ok_or_else(unknown)?;
        if let Some(mix) = spec.param_index("mix") {
            module.set_param(mix - 1, 1.0);
        }
        for (key, value) in &self.params {
            // (The first parameter switches the module on, which it is.)
            match spec.param_index(key) {
                Some(index) if index > 0 => module.set_param(index - 1, *value),
                _ => return Err(format!("{} has no parameter '{key}'", self.effect)),
            }
        }
        Ok(Box::new(module))
    }
}

/// A shared effect with its input. It sleeps while there is nothing in it.
pub(crate) struct Send {
    effect: Box<dyn Insert>,
    /// Its name, to find its parameters by.
    name: String,
    /// The level the bank gives it, the one it has now and the one it goes to.
    base: f32,
    level: f32,
    to: f32,
    /// What the channels sent this block; the effect works in place.
    pub(crate) left: [f32; BLOCK],
    pub(crate) right: [f32; BLOCK],
    quiet: u32,
    quiet_limit: u32,
}

impl Send {
    pub(crate) fn new(spec: &SendSpec, rate: f32) -> Result<Send, String> {
        let mut effect = spec.build(rate)?;
        // Whatever grows on first use grows here.
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        effect.process(&mut left, &mut right);
        let quiet_limit = (LONGEST_GAP_SECONDS * rate / BLOCK as f32) as u32;
        Ok(Send {
            effect,
            name: spec.effect.clone(),
            base: spec.level,
            level: spec.level,
            to: spec.level,
            left: [0.0; BLOCK],
            right: [0.0; BLOCK],
            quiet: quiet_limit,
            quiet_limit,
        })
    }

    /// How loud it comes back, 1 being as the bank has it. It goes there within some 20 ms.
    /// Allocates nothing.
    pub(crate) fn set_level(&mut self, by: f32) {
        self.to = self.base * by;
        if self.is_silent() {
            self.level = self.to;
        }
    }

    /// Sets a parameter by its key; an effect without one of that name ignores it. Allocates
    /// nothing.
    pub(crate) fn set_param(&mut self, key: &str, value: f32) {
        // (The first parameter switches the module on.)
        let index = modules::spec_of(&self.name).and_then(|spec| spec.param_index(key));
        if let Some(index) = index.filter(|i| *i > 0) {
            self.effect.set_param(index - 1, value);
        }
    }

    /// Whether anything is still in the effect.
    pub(crate) fn is_silent(&self) -> bool {
        self.quiet >= self.quiet_limit
    }

    /// Where the song's beat is in the next block, for an echo that follows it.
    pub(crate) fn beat(&mut self, beat: &Beat) {
        self.effect.beat(beat);
    }

    /// Runs the effect on what was sent, adds what comes back to the mix and
    /// clears the input for the next block.
    pub(crate) fn run(&mut self, left: &mut [f32; BLOCK], right: &mut [f32; BLOCK]) {
        let sent = peak(&self.left, &self.right) > SILENT_IN;
        if !sent && self.is_silent() {
            return;
        }
        self.effect.process(&mut self.left, &mut self.right);
        let back = peak(&self.left, &self.right);
        // A comparison that is false for a NaN as well.
        let sane = back <= 1e6;
        if sane && self.level != self.to {
            let next = self.level + (self.to - self.level) * GLIDE;
            let next = if (next - self.to).abs() < 1e-4 {
                self.to
            } else {
                next
            };
            let step = (next - self.level) / BLOCK as f32;
            for i in 0..BLOCK {
                let level = self.level + step * (i + 1) as f32;
                left[i] += self.left[i] * level;
                right[i] += self.right[i] * level;
            }
            self.level = next;
        } else if sane {
            for i in 0..BLOCK {
                left[i] += self.left[i] * self.level;
                right[i] += self.right[i] * self.level;
            }
        } else {
            self.effect.reset();
        }
        self.quiet = if sent || (sane && back > SILENT_OUT) {
            0
        } else {
            self.quiet + 1
        };
        self.left.fill(0.0);
        self.right.fill(0.0);
    }
}

/// The largest sample of a stereo block; infinite if one is not a number.
///
/// In eight lanes: a fold over the samples one after another is no vector loop.
pub(crate) fn peak(left: &[f32; BLOCK], right: &[f32; BLOCK]) -> f32 {
    // Lifts the bits of what is infinite or no number, and of nothing else, to the sign bit.
    const LIFT: u32 = (1 << 31) - f32::INFINITY.to_bits();
    let larger = |a: f32, b: f32| if b > a { b } else { a };
    let mut tops = [0.0f32; 8];
    let mut lifted = [0u32; 8];
    for side in [left, right] {
        for eight in side.as_chunks::<8>().0 {
            for ((top, lifted), x) in tops.iter_mut().zip(&mut lifted).zip(eight) {
                let size = x.abs();
                *top = larger(*top, size);
                *lifted |= size.to_bits() + LIFT;
            }
        }
    }
    if lifted.iter().fold(0, |all, x| all | x) >> 31 == 0 {
        tops.into_iter().fold(0.0, larger)
    } else {
        f32::INFINITY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_peak_is_the_largest_sample_and_infinite_if_one_is_no_number() {
        let wave = |step: f32| std::array::from_fn(|i| (i as f32 * step).sin() * 0.3);
        let (left, right): ([f32; BLOCK], [f32; BLOCK]) = (wave(0.7), wave(1.3));
        let largest =
            |a: &[f32], b: &[f32]| (a.iter().chain(b)).fold(0.0f32, |m, x| m.max(x.abs()));
        assert_eq!(peak(&left, &right), largest(&left, &right));
        assert_eq!(peak(&[0.0; BLOCK], &[-0.0; BLOCK]), 0.0);
        for at in [0, 1, 7, 8, 70, BLOCK - 1] {
            for (x, wanted) in [
                (-2.0, 2.0),
                (f32::MAX, f32::MAX),
                (f32::MIN, f32::MAX),
                (f32::INFINITY, f32::INFINITY),
                (f32::NEG_INFINITY, f32::INFINITY),
                (f32::NAN, f32::INFINITY),
                (-f32::NAN, f32::INFINITY),
            ] {
                let (mut l, mut r) = (left, right);
                l[at] = x;
                assert_eq!(peak(&l, &right), wanted, "{x} at {at} on the left");
                r[at] = x;
                assert_eq!(peak(&left, &r), wanted, "{x} at {at} on the right");
            }
        }
    }
}
