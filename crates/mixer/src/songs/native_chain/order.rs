//! Another order of effects in the place of one that sounds.

use super::plan::EffectPlan;
use super::rack::{Entry, Rack, PLACES};
use super::MAX_CHAIN;

/// Entries that are being laid down one after the other.
struct Laid {
    entries: [Option<Entry>; PLACES],
    len: usize,
}

impl Laid {
    fn push(&mut self, entry: Entry) {
        if let Some(place) = self.entries.get_mut(self.len) {
            *place = Some(entry);
            self.len += 1;
        }
    }
}

impl Rack {
    /// Where a running effect is, if need be one on its way out.
    fn position(&self, plan: &EffectPlan) -> Option<usize> {
        let find = |leaving: bool| {
            self.entries.iter().position(|entry| {
                let unit = entry.as_ref().and_then(|e| e.unit.as_deref());
                unit.is_some_and(|unit| {
                    (unit.id, unit.set.kind) == (plan.id, plan.set.kind) && unit.leaving == leaving
                })
            })
        };
        find(false).or_else(|| find(true))
    }

    /// Takes the effects that are in `old` too as they are. Those that keep their order among
    /// each other go on without a break; one that changes its place fades out where it was and
    /// in where it is to be; one that is not in here fades out. What is left in `old` can be
    /// freed. Neither allocates nor frees.
    pub fn take_over(&mut self, old: &mut Rack) {
        self.unfed = old.unfed;
        self.held = old.held;
        let gain = self.gain.target();
        self.gain = old.gain;
        self.gain.set(gain);

        let mut mine = [const { None }; MAX_CHAIN];
        let mut from = [None; MAX_CHAIN];
        let mut count = 0;
        for entry in self.entries.iter_mut().filter_map(Option::take) {
            from[count] = old.position(&entry.plan);
            mine[count] = Some(entry);
            count += 1;
        }
        // (Another track may have come to this place.)
        self.over = old.over && count == 0;
        if !self.over {
            old.units_mut().for_each(|unit| unit.over = false);
        }
        let stays = longest_rising(&from);
        // A bit for each place in the old order.
        let bits = |which: &dyn Fn(usize) -> bool| {
            let places = (0..PLACES).filter(|p| which(*p));
            places.fold(0u32, |mask, p| mask | 1 << p)
        };
        let of_old = |p: usize| old.entries[p].as_ref();
        let running = bits(&|p| of_old(p).is_some_and(|e| e.unit.is_some()));
        let leaving = bits(&|p| of_old(p).is_some_and(Entry::is_leaving));
        let wanted = bits(&|p| from.contains(&Some(p)));
        let staying = bits(&|p| (0..count).any(|i| stays[i] && from[i] == Some(p)));
        // With too many on their way out some are cut off, first those that began before.
        let mut going = running & !staying;
        for cut in [going & leaving & !wanted, going & !wanted] {
            for p in (0..PLACES).filter(|p| cut >> p & 1 == 1) {
                if going.count_ones() as usize > PLACES - count {
                    going &= !(1 << p);
                }
            }
        }

        let mut laid = Laid {
            entries: [const { None }; PLACES],
            len: 0,
        };
        let mut next = 0;
        let mut leave = |laid: &mut Laid, old: &mut Rack, to: usize| {
            for p in (next..to).filter(|p| going >> p & 1 == 1) {
                if let Some(mut entry) = old.entries[p].take() {
                    if let Some(unit) = &mut entry.unit {
                        unit.leaving = true;
                    }
                    laid.push(entry);
                }
            }
            next = to;
        };
        for (i, entry) in mine.into_iter().enumerate() {
            let Some(mut entry) = entry else {
                continue;
            };
            if let Some(p) = from[i].filter(|_| stays[i]) {
                leave(&mut laid, old, p);
                if let Some(was) = &mut old.entries[p] {
                    // (One that was built in vain stays there.)
                    std::mem::swap(&mut entry.unit, &mut was.unit);
                }
                if let Some(unit) = &mut entry.unit {
                    unit.leaving = false;
                    unit.set_to(&entry.plan);
                }
            }
            laid.push(entry);
        }
        leave(&mut laid, old, PLACES);
        self.entries = laid.entries;
        let off = self.off;
        self.units_mut().for_each(|unit| unit.switch(off));
    }

    /// Takes out the effects that have faded out: one that has another place goes there, the
    /// others go to `bin`. Whether there was one. Neither allocates nor frees.
    pub fn tidy(&mut self, mut bin: Option<&mut Rack>) -> bool {
        let off = self.off;
        let mut any = false;
        for p in 0..PLACES {
            let gone = |e: &Entry| e.unit.as_ref().is_some_and(|u| u.leaving && u.is_out());
            if !self.entries[p].as_ref().is_some_and(gone) {
                continue;
            }
            let Some(mut unit) = self.entries[p].as_mut().and_then(|e| e.unit.take()) else {
                continue;
            };
            let mut waiting = self.entries.iter_mut().enumerate().filter(|(i, _)| *i != p);
            let place = waiting.find_map(|(_, entry)| {
                let entry = entry.as_mut()?;
                let ours = (entry.plan.id, entry.plan.set.kind) == (unit.id, unit.set.kind);
                (ours && entry.unit.is_none()).then_some(entry)
            });
            if let Some(entry) = place {
                unit.leaving = false;
                unit.set_to(&entry.plan);
                unit.switch(off);
                entry.unit = Some(unit);
            } else {
                let empty = |e: &&mut Option<Entry>| e.as_ref().is_none_or(|e| e.unit.is_none());
                let room = bin
                    .as_mut()
                    .and_then(|bin| bin.entries.iter_mut().find(empty));
                let entry = self.entries[p].as_mut();
                let plan = entry.as_ref().map(|e| e.plan);
                match (room, plan) {
                    (Some(room), Some(plan)) => {
                        *room = Some(Entry {
                            plan,
                            unit: Some(unit),
                        });
                    }
                    // (There is always room, for it came from there. If not, it stays, and is
                    // not heard.)
                    (_, _) => {
                        if let Some(entry) = entry {
                            entry.unit = Some(unit);
                        }
                        continue;
                    }
                }
            }
            self.entries[p] = None;
            any = true;
        }
        // No gaps.
        let mut len = 0;
        for p in 0..PLACES {
            if self.entries[p].is_some() {
                self.entries.swap(len, p);
                len += 1;
            }
        }
        any
    }
}

/// Which of these numbers belong to the longest run of them that only rises, others between them
/// left out.
fn longest_rising(from: &[Option<usize>; MAX_CHAIN]) -> [bool; MAX_CHAIN] {
    // By the last of a run: how long it is, and what comes before.
    let mut runs = [(0usize, None::<usize>); MAX_CHAIN];
    for i in 0..MAX_CHAIN {
        if from[i].is_none() {
            continue;
        }
        runs[i] = (1, None);
        for before in 0..i {
            if from[before].is_some() && from[before] < from[i] && runs[before].0 >= runs[i].0 {
                runs[i] = (runs[before].0 + 1, Some(before));
            }
        }
    }
    let mut stays = [false; MAX_CHAIN];
    let mut at = (0..MAX_CHAIN).filter(|i| runs[*i].0 > 0);
    let mut last = at.next();
    for i in at {
        if last.is_some_and(|last| runs[i].0 > runs[last].0) {
            last = Some(i);
        }
    }
    while let Some(i) = last {
        stays[i] = true;
        last = runs[i].1;
    }
    stays
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_longest_run_stays() {
        let of = |list: &[i32]| {
            let mut from = [None; MAX_CHAIN];
            for (from, x) in from.iter_mut().zip(list) {
                *from = usize::try_from(*x).ok();
            }
            let stays = longest_rising(&from);
            list.iter()
                .zip(stays)
                .map(|(_, s)| s as u8)
                .collect::<Vec<_>>()
        };
        assert_eq!(of(&[0, 1, 2]), [1, 1, 1]);
        assert_eq!(of(&[1, 2, 0]), [1, 1, 0]);
        assert_eq!(of(&[2, 0, 1]), [0, 1, 1]);
        assert_eq!(of(&[-1, 3, -1, 1, 2, 9]), [0, 0, 0, 1, 1, 1]);
        assert_eq!(of(&[-1, -1]), [0, 0]);
        assert_eq!(of(&[]), [0u8; 0]);
    }
}
