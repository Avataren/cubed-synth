//! A chain by itself, for a sound that is there already.

use cubed_dsp::Beat;

use super::plan::{ChainPlan, ChainsGiven, KeyOf};
use super::rack::{Around, ChainBox, Keys};
use super::unit::Sound;
use super::{cleaned, Place};
use crate::midi::BLOCK;

/// No track is there to be listened to.
struct Nobody;

impl Keys for Nobody {
    fn key(&self, _: u8) -> Option<(&Sound, f32)> {
        None
    }
}

/// The effects of a song, all there from the first sound on.
pub(in crate::songs) struct Row {
    chain: Box<ChainBox>,
    rate: f32,
}

impl Row {
    /// **Allocates.**
    pub fn new(plan: &ChainPlan, rate: f32) -> Row {
        let step = ChainsGiven::default().step(Place::Song, plan);
        let mut chain = step.build(rate);
        chain.rack.set_keys(|key| match key {
            KeyOf::Own => key,
            _ => KeyOf::Nothing,
        });
        chain.rack.settle();
        Row { chain, rate }
    }

    /// `behind` is the song's soft limiter.
    pub fn run(
        &mut self,
        beat: &Beat,
        left: &mut [f32; BLOCK],
        right: &mut [f32; BLOCK],
        behind: impl FnMut(&mut Sound),
    ) {
        let mut sound = (*left, *right);
        let input = cleaned(&mut sound);
        let around = Around {
            rate: self.rate,
            beat,
            lets_go: false,
        };
        self.chain
            .rack
            .run(&mut sound, input, &around, &Nobody, None, behind);
        (*left, *right) = sound;
    }
}
