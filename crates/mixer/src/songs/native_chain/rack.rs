//! The effects of one place in their order, and how another order takes the place of this one
//! while it sounds.

use cubed_dsp::Beat;

use cubed_tracker::native::chain::{MAX_INPUT_DB, MIN_INPUT_DB};

use super::plan::{ChainPlan, EffectPlan, KeyOf};
use super::unit::{Sound, Unit};
use super::watch::Watched;
use super::{Place, MAX_CHAIN, SILENT_IN, SILENT_OUT};
use crate::effects::EffectKind;
use crate::midi::sends::peak;
use crate::midi::BLOCK;
use crate::smooth::{block_coeff, Smoothed};
use crate::song_meters::EffectMeter;
use crate::songs::native_moves::TrackMoves;

/// The effects a chain has room for: those it is to have, and those that are on their way out.
pub(super) const PLACES: usize = 2 * MAX_CHAIN;
/// What goes round in a chain without end (a hall that is held, an echo that feeds itself) is let
/// go of when this long nothing came in and the track is muted or the song is stopped; and how
/// long that takes. Else a mute and a stop would do nothing to it.
const HELD_SECONDS: f32 = 4.0;
const LET_GO_SECONDS: f32 = 1.0;
/// How long what is left in the chain of a track that is gone takes to fade out.
const OVER_SECONDS: f32 = 0.01;
/// How many frames it takes to be back when something comes in after all.
const BACK_FRAMES: f32 = 512.0;
/// How long the share of a send takes most of the way to another one.
const SHARE_SECONDS: f32 = 0.05;

/// What a chain is told of the block it processes.
pub(super) struct Around<'a> {
    pub rate: f32,
    pub beat: &'a Beat,
    /// Nothing that goes round without end is wanted: the track is muted, or the song stopped.
    pub lets_go: bool,
}

/// The sounds that effects can listen to.
pub(super) trait Keys {
    /// The block of a track and its loudest sample; `None`: silence.
    fn key(&self, track: u8) -> Option<(&Sound, f32)>;
}

/// Without `unit` it is the place of an effect that still fades out in another.
pub(super) struct Entry {
    pub plan: EffectPlan,
    pub unit: Option<Box<Unit>>,
}

impl Entry {
    pub fn is_leaving(&self) -> bool {
        self.unit.as_ref().is_some_and(|unit| unit.leaving)
    }
}

/// See the module docs.
pub(super) struct Rack {
    /// The first of them are in use.
    pub entries: [Option<Entry>; PLACES],
    pub gain: Smoothed,
    pub off: bool,
    /// Frames since something came in.
    pub unfed: f32,
    /// How much of the sound is left while it is let go of.
    pub held: f32,
    /// Its track is gone, and what is left of it fades out.
    pub over: bool,
}

/// The chain of one place, built off the audio thread, for `SongData::Chain`.
///
/// It is built with the effects the player has not got; delivered, it takes those the player has
/// from the chain that is there, with all that sounds in them.
pub struct ChainBox {
    pub(super) place: Place,
    pub(super) rack: Rack,
    pub(super) bus: Bus,
    /// The box that was here before, with what has faded out since.
    bin: Option<Box<ChainBox>>,
}

impl ChainBox {
    pub(super) fn build(place: Place, plan: &ChainPlan, rate: f32, new: &[u32]) -> Box<ChainBox> {
        let mut entries = [const { None }; PLACES];
        for (entry, plan) in entries.iter_mut().zip(plan.played()) {
            *entry = Some(Entry {
                plan: *plan,
                unit: new
                    .contains(&plan.id)
                    .then(|| Box::new(Unit::build(plan, rate))),
            });
        }
        let mut rack = Rack {
            entries,
            gain: Smoothed::new(1.0),
            off: plan.off,
            unfed: 0.0,
            held: 1.0,
            over: false,
        };
        rack.set_head(plan.input_db, plan.off);
        rack.gain.snap(rack.gain.target());
        // What is off is so from the start.
        let off = rack.units_mut().filter(|unit| unit.is_off());
        off.for_each(Unit::settle);
        Box::new(ChainBox {
            place,
            rack,
            bus: Bus::new(),
            bin: None,
        })
    }

    pub fn place(&self) -> Place {
        self.place
    }

    /// Takes the place of `old`, which is over silence or in the middle of a sound; what is to
    /// be freed comes back. Neither allocates nor frees.
    pub(super) fn take_over(&mut self, mut old: Box<ChainBox>) -> Option<Box<ChainBox>> {
        self.rack.take_over(&mut old.rack);
        self.bus.shares = old.bus.shares;
        if self.rack.is_moving() {
            // (What the box before that one had is out of use since.)
            let done = old.bin.take();
            self.bin = Some(old);
            done
        } else {
            Some(old)
        }
    }

    /// What has faded out and can be freed. Neither allocates nor frees.
    pub(super) fn spent(&mut self) -> Option<Box<ChainBox>> {
        if self.rack.is_moving() {
            return None;
        }
        self.bin.take()
    }

    #[cfg(test)]
    pub(super) fn bin(&self) -> Option<&ChainBox> {
        self.bin.as_deref()
    }

    /// Whether it has no effect any more, not even one that fades out.
    pub(super) fn is_done(&self) -> bool {
        self.rack.entries[0].is_none()
    }

    /// Puts away what has faded out in the block. Whether there was anything.
    pub(super) fn tidy(&mut self) -> bool {
        self.rack.is_moving()
            && self
                .rack
                .tidy(self.bin.as_deref_mut().map(|bin| &mut bin.rack))
    }
}

impl Rack {
    pub fn units(&self) -> impl Iterator<Item = &Unit> {
        self.entries
            .iter()
            .flatten()
            .filter_map(|e| e.unit.as_deref())
    }

    pub fn units_mut(&mut self) -> impl Iterator<Item = &mut Unit> {
        let entries = self.entries.iter_mut().flatten();
        entries.filter_map(|e| e.unit.as_deref_mut())
    }

    /// The effect of a number that is not on its way out.
    pub fn unit(&mut self, id: u32) -> Option<&mut Unit> {
        self.units_mut().find(|unit| unit.id == id && !unit.leaving)
    }

    fn plan(&mut self, id: u32) -> Option<&mut EffectPlan> {
        let mut entries = self.entries.iter_mut().flatten();
        let entry = entries.find(|e| e.plan.id == id && !e.is_leaving())?;
        Some(&mut entry.plan)
    }

    pub fn set_param(&mut self, id: u32, param: u8, value: f32) {
        // (Its plan as well: it may be on its way to its place.)
        if let Some(plan) = self.plan(id) {
            if let Some(place) = plan.set.params.get_mut(param as usize) {
                *place = value;
            }
        }
        if let Some(unit) = self.unit(id) {
            unit.set_param(param as usize, value);
        }
    }

    pub fn set_off(&mut self, id: u32, off: bool) {
        let all_off = self.off;
        if let Some(plan) = self.plan(id) {
            plan.off = off;
        }
        if let Some(unit) = self.unit(id) {
            unit.set_off(off);
            unit.switch(all_off);
        }
    }

    pub fn listen(&mut self, id: Option<u32>) {
        self.units_mut()
            .for_each(|unit| unit.listen(id == Some(unit.id)));
    }

    pub fn set_head(&mut self, input_db: f32, off: bool) {
        // (What comes over a wire may be no number.)
        let db = if input_db.is_finite() { input_db } else { 0.0 };
        let gain = 10f32.powf(db.clamp(MIN_INPUT_DB, MAX_INPUT_DB) / 20.0);
        self.gain.set(gain);
        self.off = off;
        self.units_mut().for_each(|unit| unit.switch(off));
    }

    /// Says what each effect listens to, in their order, given what it is asked to.
    pub fn set_keys(&mut self, mut to: impl FnMut(KeyOf) -> KeyOf) {
        let all_off = self.off;
        for entry in self.entries.iter_mut().flatten() {
            if let Some(unit) = &mut entry.unit {
                unit.set_key(to(entry.plan.key), all_off);
            }
        }
    }

    /// The tracks that its effects listen to are at other places, or gone.
    pub fn move_keys(&mut self, moves: &TrackMoves) {
        for entry in self.entries.iter_mut().flatten() {
            entry.plan.key.move_track(moves);
        }
    }

    /// Its track is gone: all that is left fades out, with the effects it has.
    pub fn end(&mut self) {
        self.over = true;
        self.units_mut().for_each(|unit| unit.over = true);
    }

    /// All is as it is to be at once: nothing sounds yet.
    pub fn settle(&mut self) {
        self.units_mut().for_each(Unit::settle);
        self.gain.snap(self.gain.target());
    }

    /// Whether anything is heard of it without anything coming in.
    pub fn is_awake(&self) -> bool {
        self.units().any(Unit::is_awake)
    }

    fn is_moving(&self) -> bool {
        self.units().any(|unit| unit.leaving)
    }

    // ----- a block ----------------------------------------------------------

    /// Processes a block. `input` is its loudest sample; returns that of what comes out.
    /// `behind` is run behind all effects and before a loudness that stands last: the soft
    /// limiter of a song.
    pub fn run(
        &mut self,
        sound: &mut Sound,
        input: f32,
        around: &Around,
        keys: &impl Keys,
        mut watched: Option<&mut Watched>,
        mut behind: impl FnMut(&mut Sound),
    ) -> f32 {
        let gains = self.gain.advance(block_coeff(BLOCK, around.rate));
        // (Without an effect that is heard there is nothing to lift the sound for.)
        let lifts = gains != (1.0, 1.0) && self.units().any(|unit| !unit.is_out());
        let mut level = input;
        if lifts {
            ramp(sound, |t| gains.0 + (gains.1 - gains.0) * t);
            level *= gains.0.max(gains.1);
        }
        let lower = |sound: &mut Sound, level: &mut f32| {
            if lifts {
                ramp(sound, |t| 1.0 / (gains.0 + (gains.1 - gains.0) * t));
                *level /= gains.0.min(gains.1);
            }
        };
        let count = self.entries.iter().take_while(|e| e.is_some()).count();
        let last = self.entries[..count].last().and_then(Option::as_ref);
        let ends = last.is_some_and(|e| e.plan.set.kind == EffectKind::Loudness);
        for (i, entry) in self.entries[..count].iter_mut().flatten().enumerate() {
            if ends && i + 1 == count {
                lower(sound, &mut level);
                behind(sound);
                level = peak(&sound.0, &sound.1);
            }
            let Some(unit) = &mut entry.unit else {
                continue;
            };
            let silence = &([0.0; BLOCK], [0.0; BLOCK]);
            let key = match unit.key {
                KeyOf::Own => None,
                KeyOf::Track(track) => Some(keys.key(track).unwrap_or((silence, 0.0))),
                KeyOf::Nothing => Some((silence, 0.0)),
            };
            let came = level;
            level = unit.run(sound, came, key, around.beat);
            // (One that moves is seen where it is to be.)
            if let Some(watched) = watched.as_mut().filter(|_| !unit.leaving) {
                let effect = EffectMeter {
                    id: unit.id,
                    input: key.map_or(came, |(_, level)| level),
                    level,
                    reduction: unit.reduction_db(),
                };
                watched.see(effect, sound);
            }
        }
        if !(ends && count > 0) {
            lower(sound, &mut level);
            behind(sound);
        }
        self.let_go(sound, input > SILENT_IN, level, around)
    }

    /// See [`HELD_SECONDS`]. Returns the loudest sample.
    fn let_go(&mut self, sound: &mut Sound, fed: bool, level: f32, around: &Around) -> f32 {
        self.unfed = if fed { 0.0 } else { self.unfed + BLOCK as f32 };
        let ends = around.lets_go && self.unfed > HELD_SECONDS * around.rate && level > SILENT_OUT;
        let step = match ends {
            _ if self.over => -(BLOCK as f32) / (OVER_SECONDS * around.rate),
            true => -(BLOCK as f32) / (LET_GO_SECONDS * around.rate),
            false => BLOCK as f32 / BACK_FRAMES,
        };
        let (from, to) = (self.held, (self.held + step).clamp(0.0, 1.0));
        if (from, to) == (1.0, 1.0) {
            return level;
        }
        // (Squared: it falls evenly to the ear for most of the way.)
        ramp(sound, |t| (from + (to - from) * t).powi(2));
        self.held = to;
        if to == 0.0 {
            self.units_mut().for_each(Unit::reset);
            // (That of a track that is gone is silent until its effects are taken away.)
            if !self.over || self.units().all(|unit| unit.leaving) {
                self.held = 1.0;
                self.over = false;
                let off = self.off;
                for unit in self.units_mut().filter(|unit| unit.over) {
                    unit.over = false;
                    unit.switch(off);
                    unit.settle();
                }
            }
            return 0.0;
        }
        level * from.max(to).powi(2)
    }
}

/// Multiplies a block with a gain, a function of how far into the block it is, 0 to 1.
fn ramp(sound: &mut Sound, gain: impl Fn(f32) -> f32) {
    for (i, (left, right)) in sound.0.iter_mut().zip(&mut sound.1).enumerate() {
        let gain = gain((i + 1) as f32 / BLOCK as f32);
        *left *= gain;
        *right *= gain;
    }
}

// ------------------------------------------------------------ a track's sum

/// What the engines of a track made in a block, on its way through the chain.
pub(super) struct Bus {
    pub sound: Sound,
    /// Something was added in this block.
    pub fed: bool,
    pub shares: Shares,
}

/// How much of what a track sends its patches take: they may differ from each other, and behind
/// the chain there is one sound. It is the mean, by how loud each of them is.
#[derive(Clone, Copy)]
pub(super) struct Shares {
    now: [Smoothed; 2],
    sum: [f32; 2],
    weight: f32,
    /// What the first of the block takes, while the others take the same.
    alike: Option<(f32, f32)>,
    began: bool,
}

impl Bus {
    fn new() -> Bus {
        Bus {
            sound: ([0.0; BLOCK], [0.0; BLOCK]),
            fed: false,
            shares: Shares {
                now: [Smoothed::new(0.0); 2],
                sum: [0.0; 2],
                weight: 0.0,
                alike: None,
                began: false,
            },
        }
    }

    /// Adds an engine's block, `level` its loudest sample. `sends`: how much its patch takes of
    /// the reverb and the chorus.
    pub fn add(
        &mut self,
        sends: (f32, f32),
        left: &[f32; BLOCK],
        right: &[f32; BLOCK],
        level: f32,
    ) {
        let shares = &mut self.shares;
        if self.fed {
            for i in 0..BLOCK {
                self.sound.0[i] += left[i];
                self.sound.1[i] += right[i];
            }
            shares.alike = shares.alike.filter(|alike| *alike == sends);
        } else {
            self.sound = (*left, *right);
            self.fed = true;
            shares.alike = Some(sends);
            (shares.sum, shares.weight) = ([0.0; 2], 0.0);
        }
        // (Garbage weighs nothing.)
        if level > SILENT_IN && level <= super::ABSURD {
            shares.sum[0] += sends.0 * level;
            shares.sum[1] += sends.1 * level;
            shares.weight += level;
        }
    }

    /// The shares at the start of the block and at its end. In silence they stay: what rings on
    /// was played with them.
    pub fn shares(&mut self, rate: f32) -> [(f32, f32); 2] {
        let fed = self.fed;
        let shares = &mut self.shares;
        if fed && shares.weight > 0.0 {
            let mean = shares.sum.map(|sum| sum / shares.weight);
            let to = shares.alike.unwrap_or((mean[0], mean[1]));
            for (now, to) in shares.now.iter_mut().zip([to.0, to.1]) {
                match shares.began {
                    true => now.set(to),
                    false => now.snap(to),
                }
            }
            shares.began = true;
        }
        let keep = (-(BLOCK as f32) / (SHARE_SECONDS * rate)).exp();
        shares.now.each_mut().map(|now| now.advance(keep))
    }
}
