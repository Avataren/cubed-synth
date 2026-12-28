//! The order the bars of a score are played in: repeats, their endings, and the signs that send
//! the player back or on.
//!
//! What a sheet leaves open is decided as Guitar Pro plays it: with endings it is they that say
//! how often a repeat is played, a sign to go back is followed once and when the repeats it is in
//! are done, and what is played again after it has no repeats, only their last endings.

use crate::score::{Score, Sign, Target, Until};

/// The most bars that are played: a short file can ask for repeats in repeats without end.
pub const MOST_PLAYED: usize = 1 << 16;
/// Endings are numbered to 8.
const ENDINGS: u32 = 0xff;

/// Bars that are played more than once.
#[derive(Debug, Default)]
struct Repeat {
    open: usize,
    /// The bars it goes back from.
    closings: Vec<usize>,
    /// Where its endings begin and where the last one does.
    endings: Option<(usize, usize)>,
    /// The endings it has.
    numbers: u32,
}

/// A repeat that is being played.
struct Round {
    of: usize,
    /// How often it was played with another ending.
    pass: u32,
    /// How often each closing before the endings has gone back in this pass.
    done: Vec<u8>,
    /// The ending that goes on over the bars that name none; 0: none.
    ending: u32,
}

/// What a closing does.
enum Then {
    On,
    Back,
    /// On, and the repeat is over.
    Done,
}

fn repeats(score: &Score) -> Vec<Repeat> {
    let mut all: Vec<Repeat> = Vec::new();
    // Those that are open, one in another.
    let mut open: Vec<usize> = Vec::new();
    let mut ending = 0;
    for (i, bar) in score.bars.iter().enumerate() {
        let closes = bar.repeat_times > 1;
        if bar.repeat_open {
            while open.pop_if(|r| !all[*r].closings.is_empty()).is_some() {}
        }
        // (Without a sign it is from the start.)
        if bar.repeat_open || open.is_empty() && closes {
            let from = if bar.repeat_open { i } else { 0 };
            all.push(Repeat {
                open: from,
                ..Repeat::default()
            });
            open.push(all.len() - 1);
            ending = 0;
            if !bar.repeat_open {
                // The endings before its first closing are its own.
                for (i, bar) in score.bars[..i].iter().enumerate() {
                    let numbers = bar.endings & ENDINGS;
                    ends(&mut all[open[0]], i, numbers, &mut ending);
                }
            }
        }
        let numbers = bar.endings & ENDINGS;
        if let Some(top) = open.last() {
            ends(&mut all[*top], i, numbers, &mut ending);
        }
        if closes {
            // One that has ended closes again if nothing is open around it.
            let ended = |r: &usize| !all[*r].closings.is_empty();
            if numbers == 0 && open.len() > 1 && open.last().is_some_and(ended) {
                open.pop();
            }
            if let Some(top) = open.last() {
                all[*top].closings.push(i);
            }
            ending = 0;
        }
    }
    all.retain(|r| !r.closings.is_empty());
    all
}

/// A bar's endings, for the repeat it is in. `now`: the one before it.
fn ends(repeat: &mut Repeat, bar: usize, numbers: u32, now: &mut u32) {
    if numbers != 0 {
        if numbers != *now || repeat.endings.is_none() {
            let first = repeat.endings.map_or(bar, |e| e.0);
            repeat.endings = Some((first, bar));
        }
        repeat.numbers |= numbers;
        *now = numbers;
    }
}

struct Player<'a> {
    score: &'a Score,
    repeats: Vec<Repeat>,
    rounds: Vec<Round>,
    /// It has gone back, and plays until there.
    back: Option<Until>,
}

impl Repeat {
    fn last(&self) -> usize {
        self.closings.last().copied().unwrap_or(self.open)
    }

    fn times(&self, score: &Score, closing: usize) -> u8 {
        score.bars[self.closings[closing]].repeat_times
    }

    /// How often it is played for its endings; 0 without.
    fn passes(&self, score: &Score) -> u32 {
        let Some((_, last)) = self.endings else {
            return 0;
        };
        let named = u32::BITS - self.numbers.leading_zeros();
        // If the last ending goes back more often than there are endings, one more time without.
        let times = score.bars[self.last()].repeat_times as u32;
        named + u32::from(self.last() >= last && times > named)
    }

    fn in_endings(&self, bar: usize) -> bool {
        self.endings.is_some_and(|e| bar >= e.0)
    }
}

impl Player<'_> {
    fn begin(&mut self, bar: usize) {
        let again = self.back.is_some();
        for (of, repeat) in self.repeats.iter().enumerate() {
            let here = repeat.open == bar || again && (repeat.open..=repeat.last()).contains(&bar);
            if !here || self.rounds.iter().any(|r| r.of == of) {
                continue;
            }
            let closings = 0..repeat.closings.len();
            self.rounds.push(Round {
                of,
                pass: match again {
                    true => repeat.passes(self.score).saturating_sub(1),
                    false => 0,
                },
                done: closings
                    .map(|c| {
                        if again {
                            repeat.times(self.score, c)
                        } else {
                            0
                        }
                    })
                    .collect(),
                ending: 0,
            });
        }
    }

    /// Whether the bar is one of this time.
    fn is_played(&mut self, bar: usize) -> bool {
        let Some(round) = self.rounds.last_mut() else {
            return true;
        };
        let numbers = self.score.bars[bar].endings & ENDINGS;
        // (Not the last ending of a repeat in this one, which is over.)
        if numbers != 0 && self.repeats[round.of].in_endings(bar) {
            round.ending = numbers;
        }
        round.ending == 0 || round.ending >> round.pass & 1 == 1
    }

    fn close(&mut self, bar: usize, played: bool) -> Then {
        let Some(round) = self.rounds.last_mut() else {
            return Then::On;
        };
        let repeat = &self.repeats[round.of];
        let Some(closing) = repeat.closings.iter().position(|c| *c == bar) else {
            return Then::On;
        };
        let last = closing + 1 == repeat.closings.len();
        if repeat.in_endings(bar) {
            // (Some have the sign only at the last of the endings: it is for all of them.)
            let mut after = self.score.bars[bar + 1..].iter();
            let mut later = || after.any(|b| (b.endings & ENDINGS) >> round.pass & 1 == 1);
            let ends = played || last && !later();
            if ends && round.pass + 1 < repeat.passes(self.score) {
                round.pass += 1;
                round.done.fill(0);
                round.ending = 0;
                return Then::Back;
            }
        } else if round.done[closing].saturating_add(1) < repeat.times(self.score, closing) {
            round.done[closing] += 1;
            // Those before it are played again too.
            round.done[..closing].fill(0);
            round.ending = 0;
            return Then::Back;
        }
        if last {
            Then::Done
        } else {
            Then::On
        }
    }

    /// Whether a repeat will come over a bar once more.
    fn comes_again(&self, bar: usize) -> bool {
        self.rounds.iter().any(|round| {
            let repeat = &self.repeats[round.of];
            let mut closings = repeat.closings.iter().enumerate().filter(|c| *c.1 >= bar);
            closings.any(|(i, closing)| match repeat.in_endings(*closing) {
                true => round.pass + 1 < repeat.passes(self.score),
                false => round.done[i].saturating_add(1) < repeat.times(self.score, i),
            })
        })
    }

    /// The bar with a sign: the nearest before (or at) a bar, else after it; or the other way.
    fn find(&self, sign: Sign, bar: usize, before: bool) -> Option<usize> {
        let has = |i: &usize| self.score.bars[*i].signs.contains(&sign);
        let back = || (0..=bar).rev().find(has);
        let on = || (bar..self.score.bars.len()).find(has);
        match before {
            true => back().or_else(on),
            false => on().or_else(back),
        }
    }

    /// Where the signs of a bar that was played send the player, if anywhere.
    fn follow(&mut self, bar: usize, taken: &mut [bool]) -> Option<usize> {
        let signs = &self.score.bars[bar].signs;
        let end = self.score.bars.len();
        let to = match self.back {
            None if taken[bar] || self.comes_again(bar) => None,
            None => {
                let (to, until) = signs.iter().find_map(|sign| {
                    let Sign::Back { to, until } = sign else {
                        return None;
                    };
                    let to = match to {
                        Target::Start => Some(0),
                        Target::Segno => self.find(Sign::Segno, bar, true),
                        Target::SegnoSegno => self.find(Sign::SegnoSegno, bar, true),
                    };
                    Some((to?, *until))
                })?;
                taken[bar] = true;
                self.back = Some(until);
                Some(to)
            }
            Some(until) => {
                let (leave, coda) = match until {
                    Until::End => return None,
                    Until::Fine => return signs.contains(&Sign::Fine).then_some(end),
                    Until::Coda => (Sign::DaCoda, Sign::Coda),
                    Until::DoubleCoda => (Sign::DaDoubleCoda, Sign::DoubleCoda),
                };
                if !signs.contains(&leave) {
                    return None;
                }
                let to = self.find(coda, bar, false)?;
                // From there on it is as on the first way.
                self.back = None;
                Some(to)
            }
        };
        if to.is_some() {
            self.rounds.clear();
        }
        to
    }
}

impl Score {
    /// The bars by index as they are played, at most [`MOST_PLAYED`].
    pub fn order(&self) -> Vec<usize> {
        let mut player = Player {
            score: self,
            repeats: repeats(self),
            rounds: Vec::new(),
            back: None,
        };
        let mut out = Vec::new();
        let mut taken = vec![false; self.bars.len()];
        let mut bar = 0;
        // (Bars that are passed over count too, so that it ends.)
        for _ in 0..4 * MOST_PLAYED {
            if bar >= self.bars.len() || out.len() >= MOST_PLAYED {
                break;
            }
            player.begin(bar);
            let played = player.is_played(bar);
            if played {
                out.push(bar);
                if let Some(to) = player.follow(bar, &mut taken) {
                    bar = to;
                    continue;
                }
            }
            match player.close(bar, played) {
                Then::Back => {
                    let of = player.rounds.last().map_or(0, |r| r.of);
                    bar = player.repeats[of].open;
                }
                Then::Done => {
                    player.rounds.pop();
                    bar += 1;
                }
                Then::On => bar += 1,
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::score::MasterBar;

    /// Bars as `[ 1. x2`: opens, the first ending, closes after two times; and signs by name.
    fn order(bars: &str) -> String {
        let bar = |text: &str| {
            let mut bar = MasterBar {
                beats: 4,
                unit: 4,
                ..MasterBar::default()
            };
            for word in text.split_whitespace() {
                let back = |to, until| Sign::Back { to, until };
                match word {
                    "[" => bar.repeat_open = true,
                    "-" => {}
                    "coda" => bar.signs.push(Sign::Coda),
                    "segno" => bar.signs.push(Sign::Segno),
                    "fine" => bar.signs.push(Sign::Fine),
                    "to-coda" => bar.signs.push(Sign::DaCoda),
                    "dc" => bar.signs.push(back(Target::Start, Until::End)),
                    "dc-fine" => bar.signs.push(back(Target::Start, Until::Fine)),
                    "dc-coda" => bar.signs.push(back(Target::Start, Until::Coda)),
                    "ds" => bar.signs.push(back(Target::Segno, Until::End)),
                    "ds-coda" => bar.signs.push(back(Target::Segno, Until::Coda)),
                    _ => match word.strip_prefix('x') {
                        Some(times) => bar.repeat_times = times.parse().unwrap(),
                        None => {
                            let numbers = word.split('.').filter(|n| !n.is_empty());
                            let numbers = numbers.map(|n| 1 << (n.parse::<u32>().unwrap() - 1));
                            bar.endings = numbers.sum();
                        }
                    },
                }
            }
            bar
        };
        let score = Score {
            bars: bars.split('|').map(bar).collect(),
            ..Score::default()
        };
        let order: Vec<String> = score.order().iter().map(|b| b.to_string()).collect();
        order.join(" ")
    }

    #[test]
    fn repeats_are_played_so_often() {
        assert_eq!(order("- | - | -"), "0 1 2");
        assert_eq!(order("- | [ | x3 | -"), "0 1 2 1 2 1 2 3");
        assert_eq!(order("- | x2 | -"), "0 1 0 1 2");
        assert_eq!(order("[ | - | -"), "0 1 2");
        assert_eq!(order("[ x2 | [ x2 | -"), "0 0 1 1 2");
        // The second sign goes back to the same place, and the first is new then.
        assert_eq!(order("[ | x2 | x2 | -"), "0 1 0 1 2 0 1 0 1 2 3");
        assert_eq!(order("[ | [ | x2 | x2 | -"), "0 1 2 1 2 3 0 1 2 1 2 3 4");
        // One that is never closed is none.
        assert_eq!(order("[ | - | [ | x2 | -"), "0 1 2 3 2 3 4");
    }

    #[test]
    fn endings_say_how_often() {
        assert_eq!(order("[ | 1. x2 | 2. | -"), "0 1 0 2 3");
        assert_eq!(order("- | 1. x2 | 2. | -"), "0 1 0 2 3");
        assert_eq!(order("[ | 1.2. x3 | 3. | -"), "0 1 0 1 0 2 3");
        assert_eq!(order("[ | 1. x2 | 2. x2 | 3. | -"), "0 1 0 2 0 3 4");
        assert_eq!(order("[ | 1. x2 | -"), "0 1 0 2");
        assert_eq!(order("[ | 1. | 2. | 3. x3 | -"), "0 1 0 2 0 3 4");
        // Over several bars, and with a repeat before them.
        assert_eq!(order("[ | 1. | x2 | 2. | - | -"), "0 1 2 0 3 4 5");
        assert_eq!(
            order("[ | x2 | - | 1. x2 | 2. | -"),
            "0 1 0 1 2 3 0 1 0 1 2 4 5"
        );
        // A repeat in a repeat keeps its own endings.
        assert_eq!(
            order("[ | [ | 1. x2 | 2. | x2 | -"),
            "0 1 2 1 3 4 0 1 2 1 3 4 5"
        );
        assert_eq!(order("[ | 1. | 2. | -"), "0 1 2 3");
    }

    #[test]
    fn signs_send_back_once() {
        assert_eq!(order("- | dc | -"), "0 1 0 1 2");
        assert_eq!(order("[ | x2 | fine | dc-fine | -"), "0 1 0 1 2 3 0 1 2");
        assert_eq!(
            order("- | to-coda | dc-coda | - | coda | -"),
            "0 1 2 0 1 4 5"
        );
        assert_eq!(order("- | segno | - | ds | -"), "0 1 2 3 1 2 3 4");
        // After the coda there are repeats again.
        assert_eq!(
            order("segno | [ x2 | to-coda | ds-coda | coda | [ x2"),
            "0 1 1 2 3 0 1 2 4 5 5"
        );
        // What is played again has its last ending only.
        assert_eq!(order("[ | 1. x2 | 2. | dc | -"), "0 1 0 2 3 0 2 3 4");
        assert_eq!(order("- | [ segno | 1. x2 | 2. ds | -"), "0 1 2 1 3 1 3 4");
        // The repeat comes before the sign in it.
        assert_eq!(order("[ | dc x2 | -"), "0 1 0 1 0 1 2");
        // Without the place there is nothing to follow.
        assert_eq!(order("- | ds | -"), "0 1 2");
        assert_eq!(order("- | to-coda | dc-coda | -"), "0 1 2 0 1 2 3");
    }

    #[test]
    fn it_ends() {
        let bars = vec![
            MasterBar {
                repeat_open: true,
                ..MasterBar::default()
            };
            2000
        ];
        let mut score = Score {
            bars,
            ..Score::default()
        };
        for bar in score.bars.iter_mut().skip(1000) {
            (bar.repeat_open, bar.repeat_times) = (false, 255);
        }
        assert_eq!(score.order().len(), MOST_PLAYED);
        for bar in &mut score.bars {
            (bar.repeat_open, bar.repeat_times, bar.endings) = (true, 255, 0x80);
        }
        assert!(score.order().len() <= MOST_PLAYED);
    }
}
