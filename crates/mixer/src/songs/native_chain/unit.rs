//! One effect of a chain while it plays: its switch, its sleep, and what it does with garbage.

use cubed_dsp::Beat;

use super::plan::{EffectPlan, KeyOf};
use super::{SILENT_IN, SILENT_OUT};
use crate::effects::{Effect, EffectKind};
use crate::insert::InsertSlot;
use crate::midi::sends::peak;
use crate::midi::BLOCK;

/// How long an effect that does not say how long it holds a sound may be silent and still have
/// an echo to come. Longer than any echo there is.
const LONGEST_GAP_SECONDS: f32 = 2.5;

/// The stereo block of a track, or of the song.
pub(super) type Sound = ([f32; BLOCK], [f32; BLOCK]);

pub(super) struct Unit {
    pub id: u32,
    /// Its kind, and what it is set to.
    pub set: Effect,
    pub key: KeyOf,
    slot: InsertSlot,
    /// Switched off by its own switch.
    off: bool,
    /// What it listens to is heard in its place.
    listens: bool,
    /// It is on its way out of the chain, or to another place in it.
    pub leaving: bool,
    /// Its track is gone: it is not to go past it while what the track had fades out, or that
    /// would be heard without it.
    pub over: bool,
    /// Frames of silence in and out, and how many of them mean that nothing is left in an effect
    /// that does not say.
    quiet: usize,
    gap: usize,
}

impl Unit {
    /// Builds it. **Allocates; off the audio thread, or in a message.**
    pub fn build(plan: &EffectPlan, rate: f32) -> Unit {
        let set = as_in_a_chain(plan.set);
        let gap = (LONGEST_GAP_SECONDS * rate) as usize;
        let mut unit = Unit {
            id: plan.id,
            set,
            key: plan.key,
            slot: InsertSlot::new(set.build_for_chain(rate, BLOCK)),
            off: plan.off,
            listens: false,
            leaving: false,
            over: false,
            quiet: usize::MAX,
            gap,
        };
        unit.switch(false);
        unit
    }

    /// Sets it to what the plan says. Allocates nothing.
    pub fn set_to(&mut self, plan: &EffectPlan) {
        for i in 0..self.set.kind.params().len() {
            self.set_param(i, plan.set.params[i]);
        }
        self.key = plan.key;
        self.off = plan.off;
    }

    pub fn set_param(&mut self, index: usize, value: f32) {
        let mut set = self.set;
        let Some(place) = set.params.get_mut(index) else {
            return;
        };
        *place = value;
        let set = as_in_a_chain(set);
        // (Compared by their bits: what is no number is another one each time.)
        if set.params[index].to_bits() != self.set.params[index].to_bits() {
            self.slot.insert.set_param(index, set.params[index]);
            self.set = set;
        }
    }

    /// Says what it listens to. `all_off` as for [`switch`](Self::switch).
    pub fn set_key(&mut self, key: KeyOf, all_off: bool) {
        self.key = key;
        self.switch(all_off);
    }

    pub fn set_off(&mut self, off: bool) {
        self.off = off;
    }

    pub fn listen(&mut self, on: bool) {
        if on != self.listens {
            self.listens = on;
            self.slot.insert.listen(on);
        }
    }

    /// Fades it in or out, as the switches are. `all_off`: that of the chain.
    pub fn switch(&mut self, all_off: bool) {
        let deaf = self.key == KeyOf::Nothing;
        let leaves = self.leaving && !self.over;
        self.slot.set_bypass(self.off || all_off || leaves || deaf);
    }

    /// Finishes what nobody hears.
    pub fn settle(&mut self) {
        self.slot.settle();
    }

    /// Whether it is switched off, though it may still fade out.
    pub fn is_off(&self) -> bool {
        self.slot.is_off()
    }

    /// Whether the sound goes past it.
    pub fn is_out(&self) -> bool {
        self.slot.is_out()
    }

    fn holds_nothing(&self) -> bool {
        self.quiet >= self.slot.insert.memory().unwrap_or(self.gap)
    }

    /// Whether it is heard, or something is still in it.
    pub fn is_awake(&self) -> bool {
        // (Some hold nothing at all, and are heard all the same.)
        !self.is_out() && (self.quiet == 0 || !self.holds_nothing())
    }

    /// Forgets all sound.
    pub fn reset(&mut self) {
        self.slot.insert.reset();
        self.quiet = usize::MAX;
    }

    /// Processes a block. `input` is the loudest sample that comes in; returns that of what goes
    /// out, which is no garbage. `key`: what it listens to and how loud that is.
    pub fn run(
        &mut self,
        (left, right): &mut Sound,
        input: f32,
        key: Option<(&Sound, f32)>,
        beat: &Beat,
    ) -> f32 {
        self.slot.insert.beat(beat);
        if self.is_out() {
            return input;
        }
        // An effect with a key hears it while its own track is silent: what comes next is to
        // find it where it would be.
        let fed = input > SILENT_IN || key.is_some_and(|(_, level)| level > SILENT_IN);
        if !fed && self.holds_nothing() {
            self.slot.settle();
            self.slot.insert.skip(BLOCK);
            return input;
        }
        let key = key.map(|((l, r), _)| (&l[..], &r[..]));
        self.slot.process(left, right, key, true);
        let mut level = peak(left, right);
        // (False for what is no number as well.)
        let sane = level <= super::ABSURD;
        if !sane {
            self.reset();
            left.fill(0.0);
            right.fill(0.0);
            level = 0.0;
        }
        self.quiet = if fed || level > SILENT_OUT {
            0
        } else {
            self.quiet.saturating_add(BLOCK)
        };
        level
    }

    /// How far it turns the sound down, in dB.
    pub fn reduction_db(&self) -> f32 {
        match self.is_awake() {
            true => self.slot.insert.reduction_db(),
            false => 0.0,
        }
    }
}

/// How a chain plays an effect: the old chorus only in its clean and cheap mode.
pub(super) fn as_in_a_chain(mut set: Effect) -> Effect {
    if set.kind == EffectKind::Chorus {
        set.set("mode", 1.0);
    }
    for i in 0..set.kind.params().len() {
        set.params[i] = crate::effects::clamp_param(set.kind, i, set.params[i]);
    }
    set
}
