//! What a page sees of the one chain it shows: what each effect does, and the sound behind one of
//! them.

use super::unit::Sound;
use super::{Place, MAX_CHAIN};
use crate::midi::BLOCK;
use crate::song_meters::{EffectMeter, MeterCells, SONG_CHAIN_EFFECTS};

const _: () = assert!(MAX_CHAIN == SONG_CHAIN_EFFECTS);

/// What was seen in a block.
pub(super) struct Watched {
    pub place: Place,
    /// The effect whose sound is kept.
    id: u32,
    /// Silence, unless the effect was run.
    sound: [f32; BLOCK],
    effects: [EffectMeter; MAX_CHAIN],
    count: usize,
}

impl Watched {
    pub fn new(place: Place, id: u32) -> Watched {
        Watched {
            place,
            id,
            sound: [0.0; BLOCK],
            effects: [EffectMeter::default(); MAX_CHAIN],
            count: 0,
        }
    }

    /// What an effect did in the block, and the sound behind it: in their order.
    pub fn see(&mut self, effect: EffectMeter, sound: &Sound) {
        if effect.id == self.id {
            for (mono, (left, right)) in self.sound.iter_mut().zip(sound.0.iter().zip(&sound.1)) {
                *mono = 0.5 * (left + right);
            }
        }
        if let Some(place) = self.effects.get_mut(self.count) {
            *place = effect;
            self.count += 1;
        }
    }

    /// The block is over: shows it.
    pub fn show(&mut self, cells: &MeterCells) {
        cells.put_effects(&self.effects[..self.count]);
        cells.write_watched(&self.sound);
        self.count = 0;
        self.sound = [0.0; BLOCK];
    }
}
