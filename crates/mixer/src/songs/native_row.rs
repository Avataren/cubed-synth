//! The effects of a song by themselves, for work on a sound that is there already: how loud it
//! gets behind them.

use cubed_dsp::{Beat, BeatClock};
use cubed_tracker::native::{NativeSong, Place};

use super::native_chain::{ChainPlan, KeyOf, Row};
use crate::effects::EffectKind;
use crate::midi::master::Master;
use crate::midi::BLOCK;

/// The chain of a song as its player runs it behind the song's fader: lifted, through the
/// effects, down again, and through the soft limiter if the song has it on. Left out is any
/// effect `loudness`, which is what the measuring is for. Everything is as it is set from the
/// first frame on. An effect that listens to a track does nothing, for there is none.
pub struct SongRow {
    row: Row,
    limiter: Option<Master>,
    /// The song's tempo at its start, all the time.
    clock: BeatClock,
    keys: bool,
}

impl SongRow {
    /// **Allocates, and builds the effects.**
    pub fn new(song: &NativeSong, rate: f32) -> SongRow {
        let chain = song.chain(Place::Song);
        let mut plan = chain.map_or_else(ChainPlan::default, |chain| ChainPlan::from(&**chain));
        plan.effects.retain(|e| e.set.kind != EffectKind::Loudness);
        let keys = plan.played().iter().any(|e| e.key != KeyOf::Own);
        let limited = song.output().is_some_and(|output| output.limiter);
        let mut clock = BeatClock::new(rate);
        let bpm = song.bpm.as_f64().unwrap_or(0.0);
        clock.tell(Some(Beat::running(bpm, 0.0, rate)), 0);
        SongRow {
            row: Row::new(&plan, rate),
            limiter: limited.then(|| Master::new(1.0, rate)),
            clock,
            keys,
        }
    }

    /// Whether an effect listens to a track, or would, were it there: what it does here is not
    /// what it does in the song.
    pub fn has_keys(&self) -> bool {
        self.keys
    }

    /// Runs the sound through it: a multiple of 128 frames (what is over is left as it is).
    pub fn run(&mut self, left: &mut [f32], right: &mut [f32]) {
        let (left, _) = left.as_chunks_mut::<BLOCK>();
        let (right, _) = right.as_chunks_mut::<BLOCK>();
        for (left, right) in left.iter_mut().zip(right) {
            let beat = self.clock.tell(None, BLOCK);
            let mut limiter = self.limiter.as_mut();
            self.row.run(&beat, left, right, |(left, right)| {
                if let Some(limiter) = &mut limiter {
                    limiter.run(left, right);
                }
            });
        }
    }
}
