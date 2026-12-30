//! Where the tracks of a playing song are after an edit that took one out, put one in or moved
//! them.
//!
//! What a player has of a track it has by the track's number: engines, effects, levels. If only
//! the notes went to other numbers, a track would sound through the effects of the one that was
//! there before it, until its own came, and what rings of it would do so for good. So the block
//! that brings the notes ([`SongData::Program`](super::SongData::Program)) says where each track
//! went, and the player takes everything there at once.
//!
//! That is for songs with effects on a track. Any other is played as if this were not here.

use cubed_tracker::native::{NativeSong, Place, MAX_TRACKS};

use super::native_chain::chain_plans;

/// A place for each of the player's tracks, every one another, those it has no use for as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrackMoves {
    to: [u8; MAX_TRACKS],
    /// The tracks that are gone, a bit each, by their old places.
    gone: u32,
}

impl TrackMoves {
    /// From the ids of the tracks before and after; `None`: each is where it was.
    pub fn between(old: &[String], new: &[String]) -> Option<TrackMoves> {
        let count = |ids: &[String]| ids.len().min(MAX_TRACKS);
        let (old, new) = (&old[..count(old)], &new[..count(new)]);
        let mut to = [None::<u8>; MAX_TRACKS];
        let mut taken = 0u32;
        for (t, id) in old.iter().enumerate() {
            let same = |p: &usize| taken >> p & 1 == 0 && *new[*p] == *id;
            // (Where it was, if there are two of a name.)
            let place = Some(t).filter(|t| *t < new.len()).filter(same);
            let place = place.or_else(|| (0..new.len()).find(same));
            // A track without a name is known by its place alone.
            let place = place.filter(|p| *p == t || !id.is_empty());
            if let Some(p) = place {
                to[t] = Some(p as u8);
                taken |= 1 << p;
            }
        }
        // Names that have nothing in common say nothing.
        if taken == 0 {
            return None;
        }
        let gone = (0..old.len()).filter(|t| to[*t].is_none());
        let gone = gone.fold(0u32, |mask, t| mask | 1 << t);
        // The rest goes where nobody is: what is left of a track that is gone behind the last
        // track, if there is room.
        let rest = (0..MAX_TRACKS).filter(|t| gone >> t & 1 == 1);
        let rest = rest.chain(old.len()..MAX_TRACKS);
        for t in rest {
            let free = |p: &usize| taken >> p & 1 == 0;
            let same = Some(t).filter(|t| *t >= new.len()).filter(free);
            let place = same
                .or_else(|| (new.len()..MAX_TRACKS).find(free))
                .or_else(|| (0..MAX_TRACKS).find(free))
                .expect("there are as many places as tracks");
            to[t] = Some(place as u8);
            taken |= 1 << place;
        }
        let to = to.map(|p| p.expect("each has got one"));
        let stays = (0..old.len()).all(|t| t == to[t] as usize);
        (!stays || gone != 0).then_some(TrackMoves { to, gone })
    }

    /// The place of a track, given its old one. What is no track stays what it is.
    pub fn to(&self, track: u8) -> u8 {
        self.to.get(track as usize).copied().unwrap_or(track)
    }

    /// The other way round: where the track of a new place was.
    pub fn from(&self, track: u8) -> u8 {
        let from = self.to.iter().position(|to| *to == track);
        from.map_or(track, |t| t as u8)
    }

    /// What undoes it, but that nobody is gone.
    pub(super) fn back(&self) -> TrackMoves {
        TrackMoves {
            to: std::array::from_fn(|t| self.from(t as u8)),
            gone: 0,
        }
    }

    /// Whether the track of an old place is not in the song any more.
    pub fn is_gone(&self, track: u8) -> bool {
        (track as usize) < MAX_TRACKS && self.gone >> track & 1 == 1
    }

    /// The places what is left of those tracks went to, a bit each.
    pub fn left_over(&self) -> u32 {
        self.mask(self.gone)
    }

    /// Tracks with a bit each, by their new places.
    pub fn mask(&self, tracks: u32) -> u32 {
        let there = (0..MAX_TRACKS).filter(|t| tracks >> t & 1 == 1);
        there.fold(0, |mask, t| mask | 1 << self.to[t])
    }

    /// Puts what there is one of for each track in the new order. Allocates nothing.
    pub fn sort<T>(&self, items: &mut [T]) {
        self.swaps(|a, b| items.swap(a, b));
    }

    /// The same as swaps of two places, one after the other.
    pub fn swaps(&self, mut swap: impl FnMut(usize, usize)) {
        let mut to = self.to;
        for t in 0..MAX_TRACKS {
            while to[t] as usize != t {
                let place = to[t] as usize;
                swap(t, place);
                to.swap(t, place);
            }
        }
    }
}

/// The names of the tracks a player has, kept by whoever follows the edits of its song.
#[derive(Clone, Debug, Default)]
pub(super) struct TrackNames {
    ids: Vec<String>,
    /// The player has effects on a track, or had some once.
    effects: bool,
    /// The tracks that the last edit put in, a bit each.
    new: u32,
    /// Those that have effects, and those that had some before the last edit.
    chained: u32,
    had: u32,
}

impl TrackNames {
    pub fn of(song: &NativeSong) -> TrackNames {
        let chained = chain_plans(song).iter().fold(0, |mask, (place, _)| {
            let Place::Track(track) = place else {
                return mask;
            };
            mask | 1u32.unbounded_shl(*track as u32)
        });
        TrackNames {
            ids: song.track_ids().into_iter().map(str::to_owned).collect(),
            effects: chained != 0,
            new: 0,
            chained,
            had: 0,
        }
    }

    /// It gets effects in this place.
    pub fn note_effects(&mut self, place: Place) {
        if let Place::Track(track) = place {
            self.effects = true;
            self.chained |= 1u32.unbounded_shl(track as u32);
        }
    }

    /// The song was edited: where its tracks went, if the player is to take all that is theirs
    /// there.
    pub fn follow(&mut self, song: &NativeSong) -> Option<TrackMoves> {
        let now = TrackNames::of(song);
        let effects = self.effects || now.effects;
        let was = std::mem::replace(self, TrackNames { effects, ..now });
        let moves = TrackMoves::between(&was.ids, &self.ids).filter(|_| effects);
        self.had = moves.map_or(was.chained, |moves| moves.mask(was.chained & !moves.gone));
        self.new = (0..self.ids.len().min(MAX_TRACKS))
            .filter(|t| {
                let from = moves.map_or(*t as u8, |moves| moves.from(*t as u8));
                from as usize >= was.ids.len()
            })
            .fold(0, |mask, t| mask | 1 << t);
        moves
    }

    /// The tracks that have effects or had some before the last edit, a bit each.
    pub fn chained(&self) -> u32 {
        self.chained | self.had
    }

    /// Whether the last edit put this track in, and what the player has at the place it comes
    /// from belongs to nobody. (With as many tracks as there can be, one that comes for one
    /// that goes is not such a track.)
    pub fn is_new(&self, track: u8) -> bool {
        (track as usize) < MAX_TRACKS && self.new >> track & 1 == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(names: &str) -> Vec<String> {
        let name = |c: char| String::from(c).trim().to_owned();
        names.chars().map(name).collect()
    }

    /// Where the tracks are that were `old`, in the order of the places.
    fn order(old: &str, new: &str) -> Option<String> {
        let moves = TrackMoves::between(&ids(old), &ids(new))?;
        let mut items: Vec<_> = old.chars().collect();
        items.resize(MAX_TRACKS, '-');
        let was = items.clone();
        moves.sort(&mut items);
        for (t, item) in was.iter().enumerate() {
            let place = moves.to(t as u8);
            assert_eq!(items[place as usize], *item);
            assert_eq!(moves.from(place), t as u8);
            let gone = *item != '-' && !new.contains(*item);
            assert_eq!(moves.is_gone(t as u8), gone);
            assert_eq!(moves.mask(1 << t), 1 << place);
            assert_eq!(moves.left_over() >> place & 1 == 1, gone);
        }
        Some(
            items
                .iter()
                .collect::<String>()
                .trim_end_matches('-')
                .into(),
        )
    }

    #[test]
    fn everything_of_a_track_goes_with_it() {
        assert_eq!(order("abc", "abc"), None);
        assert_eq!(order("abc", "abcd"), None, "one more behind them");
        assert_eq!(order("abcd", "acd"), Some("acdb".into()));
        assert_eq!(order("abc", "ab"), Some("abc".into()), "it is gone");
        assert_eq!(order("acd", "abcd"), Some("a-cd".into()));
        assert_eq!(order("abcd", "bcda"), Some("bcda".into()));
        assert_eq!(order("abcd", "axcd"), Some("a-cdb".into()));
        // As many as there can be, and one of them is another.
        let all: String = ('A'..='`').collect();
        let other = all.replace('C', "x");
        assert_eq!(all.len(), MAX_TRACKS);
        assert_eq!(order(&all, &other), Some(all.clone()));
    }

    #[test]
    fn names_that_say_nothing_move_nothing() {
        assert_eq!(order("abc", "xyz"), None);
        assert_eq!(order("   ", "   "), None);
        assert_eq!(order("", "abc"), None);
        assert_eq!(order("aab", "aab"), None);
    }
}
