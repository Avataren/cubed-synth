//! What a page that shows a song's effects and its loudness reads while it plays: figures of
//! the whole song, what the effects of one chain do, how loud each track is, and the sound behind
//! one effect.
//!
//! [`MeterCells`] are shared (`Arc`) between the audio thread, which writes them, and whoever
//! reads: atomics, written and read without waiting. The worklet reads them on its own thread and
//! posts [`SongMeters::to_words`] (`'songmeters'`). Nothing of it is worked out before
//! `SongControl::Meters(true)`, but how loud the tracks are.

use std::sync::atomic::{fence, Ordering};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

use crate::loudness::MasterMeter;
use crate::song::SONG_MAX_CHANNELS;

/// The most effects in one chain.
pub const SONG_CHAIN_EFFECTS: usize = 8;
/// How many frames of the watched effect are kept.
pub const SONG_WATCHED_FRAMES: usize = 2048;
const MASTER_WORDS: usize = 8;
const EFFECT_WORDS: usize = 4;
/// `u32`s in a song's meters as the worklet posts them ([`SongMeters::to_words`]).
pub const SONG_METER_WORDS: usize =
    MASTER_WORDS + SONG_MAX_CHANNELS + 1 + SONG_CHAIN_EFFECTS * EFFECT_WORDS;

/// What an effect did: the most since it was read last.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EffectMeter {
    pub id: u32,
    /// The loudest sample of what it listens to (the track that is its key, else what comes in),
    /// 1 being full scale.
    pub input: f32,
    /// The loudest sample of what comes out.
    pub level: f32,
    /// How far it turned the sound down, in dB, 0 or more.
    pub reduction: f32,
}

/// Everything a song's meters show. See the module docs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SongMeters {
    /// The song behind all of its effects, without the metronome.
    pub master: MasterMeter,
    /// How loud each track is before its effects and its fader, in dBFS: the peak that 95% of
    /// its sound of the last minute or two stays below. NaN until it was heard for 5 seconds.
    pub loud: [f32; SONG_MAX_CHANNELS],
    effects: [EffectMeter; SONG_CHAIN_EFFECTS],
    count: usize,
}

impl Default for SongMeters {
    fn default() -> SongMeters {
        SongMeters {
            master: MasterMeter::default(),
            loud: [f32::NAN; SONG_MAX_CHANNELS],
            effects: [EffectMeter::default(); SONG_CHAIN_EFFECTS],
            count: 0,
        }
    }
}

impl SongMeters {
    /// The effects of the chain that is watched (`LiveControl::Watch`), in their order.
    pub fn effects(&self) -> &[EffectMeter] {
        &self.effects[..self.count]
    }

    /// For a message: numbers are the bits of an `f32`.
    pub fn to_words(&self) -> [u32; SONG_METER_WORDS] {
        let mut words = [0; SONG_METER_WORDS];
        let mut at = 0;
        let mut put = |word: u32| {
            words[at] = word;
            at += 1;
        };
        for x in master_numbers(&self.master).iter().chain(&self.loud) {
            put(x.to_bits());
        }
        put(self.count as u32);
        for effect in &self.effects {
            put(effect.id);
            for x in [effect.input, effect.level, effect.reduction] {
                put(x.to_bits());
            }
        }
        words
    }

    /// What [`to_words`](Self::to_words) made; `None` for another number of words.
    pub fn from_words(words: &[u32]) -> Option<SongMeters> {
        let words: &[u32; SONG_METER_WORDS] = words.try_into().ok()?;
        let number = |at: usize| f32::from_bits(words[at]);
        let effects = MASTER_WORDS + SONG_MAX_CHANNELS + 1;
        Some(SongMeters {
            master: master_of(std::array::from_fn(number)),
            loud: std::array::from_fn(|t| number(MASTER_WORDS + t)),
            effects: std::array::from_fn(|i| {
                let at = effects + i * EFFECT_WORDS;
                EffectMeter {
                    id: words[at],
                    input: number(at + 1),
                    level: number(at + 2),
                    reduction: number(at + 3),
                }
            }),
            count: (words[effects - 1] as usize).min(SONG_CHAIN_EFFECTS),
        })
    }
}

fn master_numbers(m: &MasterMeter) -> [f32; MASTER_WORDS] {
    [
        m.peak[0],
        m.peak[1],
        m.true_peak,
        m.momentary,
        m.short,
        m.integrated,
        m.range,
        m.correlation,
    ]
}

fn master_of(numbers: [f32; MASTER_WORDS]) -> MasterMeter {
    let [left, right, true_peak, momentary, short, integrated, range, correlation] = numbers;
    MasterMeter {
        peak: [left, right],
        true_peak,
        momentary,
        short,
        integrated,
        range,
        correlation,
    }
}

/// See the module docs. The parts are written one by one: a reader may see the peak of one
/// moment beside the loudness of the next.
pub struct MeterCells {
    on: AtomicBool,
    master: [AtomicU32; MASTER_WORDS],
    loud: [AtomicU32; SONG_MAX_CHANNELS],
    effects: [[AtomicU32; EFFECT_WORDS]; SONG_CHAIN_EFFECTS],
    count: AtomicU32,
    /// Something was put there since the last read, and what that read said.
    fresh: AtomicBool,
    shown: [[AtomicU32; EFFECT_WORDS - 1]; SONG_CHAIN_EFFECTS],
    /// The latest frames behind the watched effect, a ring.
    ring: Box<[AtomicU32]>,
    /// The frames written to it.
    written: AtomicU64,
    watching: AtomicBool,
}

impl Default for MeterCells {
    fn default() -> MeterCells {
        MeterCells::new()
    }
}

impl MeterCells {
    /// **Allocates.**
    pub fn new() -> MeterCells {
        let cells = MeterCells {
            on: AtomicBool::new(false),
            master: [const { AtomicU32::new(0) }; MASTER_WORDS],
            loud: [const { AtomicU32::new(0) }; SONG_MAX_CHANNELS],
            effects: [const { [const { AtomicU32::new(0) }; EFFECT_WORDS] }; SONG_CHAIN_EFFECTS],
            count: AtomicU32::new(0),
            fresh: AtomicBool::new(false),
            shown: [const { [const { AtomicU32::new(0) }; EFFECT_WORDS - 1] }; SONG_CHAIN_EFFECTS],
            ring: (0..SONG_WATCHED_FRAMES)
                .map(|_| AtomicU32::new(0))
                .collect(),
            written: AtomicU64::new(0),
            watching: AtomicBool::new(false),
        };
        cells.put_master(&MasterMeter::default());
        (0..SONG_MAX_CHANNELS).for_each(|track| cells.put_loud(track, f32::NAN));
        cells
    }

    // ----- the audio thread's side ------------------------------------------

    pub fn set_on(&self, on: bool) {
        self.on.store(on, Relaxed);
    }

    pub fn put_master(&self, master: &MasterMeter) {
        for (cell, x) in self.master.iter().zip(master_numbers(master)) {
            cell.store(x.to_bits(), Relaxed);
        }
    }

    pub fn put_loud(&self, track: usize, db: f32) {
        if let Some(cell) = self.loud.get(track) {
            cell.store(db.to_bits(), Relaxed);
        }
    }

    /// What the effects of the watched chain did in a block, in their order.
    pub fn put_effects(&self, effects: &[EffectMeter]) {
        for (cells, effect) in self.effects.iter().zip(effects) {
            let [id, numbers @ ..] = cells;
            let same = id.swap(effect.id, Relaxed) == effect.id;
            let now = [effect.input, effect.level, effect.reduction];
            for (cell, x) in numbers.iter().zip(now) {
                // (Numbers that are not negative are in the order of their bits.)
                let bits = x.max(0.0).to_bits();
                match same {
                    true => cell.fetch_max(bits, Relaxed),
                    false => cell.swap(bits, Relaxed),
                };
            }
        }
        let count = effects.len().min(SONG_CHAIN_EFFECTS);
        self.count.store(count as u32, Relaxed);
        self.fresh.store(true, Ordering::Release);
    }

    /// Whether an effect is watched. The sound that was kept is that of another.
    pub fn watch(&self, on: bool) {
        self.watching.store(on, Relaxed);
        self.ring.iter().for_each(|cell| cell.store(0, Relaxed));
        self.count.store(0, Relaxed);
    }

    /// The next frames behind the watched effect.
    pub fn write_watched(&self, sound: &[f32]) {
        let written = self.written.load(Relaxed);
        for (i, x) in sound.iter().enumerate() {
            let at = (written as usize + i) % SONG_WATCHED_FRAMES;
            self.ring[at].store(x.to_bits(), Relaxed);
        }
        let written = written + sound.len() as u64;
        self.written.store(written, Ordering::Release);
    }

    // ----- the reader's -----------------------------------------------------

    /// What the meters show now; false while they are off. What the effects did is the most
    /// since the last call, so only one reader may ask; between two blocks the same again.
    pub fn read(&self, out: &mut SongMeters) -> bool {
        if !self.on.load(Relaxed) {
            return false;
        }
        let number = |cell: &AtomicU32| f32::from_bits(cell.load(Relaxed));
        out.master = master_of(std::array::from_fn(|i| number(&self.master[i])));
        out.loud = std::array::from_fn(|t| number(&self.loud[t]));
        out.count = (self.count.load(Relaxed) as usize).min(SONG_CHAIN_EFFECTS);
        let fresh = self.fresh.swap(false, Ordering::Acquire);
        let cells = self.effects.iter().zip(&self.shown);
        for (out, ([id, numbers @ ..], shown)) in out.effects[..out.count].iter_mut().zip(cells) {
            let [input, level, reduction] = std::array::from_fn(|i| {
                if fresh {
                    shown[i].store(numbers[i].swap(0, Relaxed), Relaxed);
                }
                number(&shown[i])
            });
            *out = EffectMeter {
                id: id.load(Relaxed),
                input,
                level,
                reduction,
            };
        }
        true
    }

    /// The latest frames behind the watched effect, mono, oldest first, as many as fit
    /// ([`SONG_WATCHED_FRAMES`] at most): how many, and how many there have been in all. (0, 0)
    /// while none is watched.
    pub fn watched(&self, out: &mut [f32]) -> (usize, u64) {
        if !self.watching.load(Relaxed) {
            return (0, 0);
        }
        let written = self.written.load(Ordering::Acquire);
        let count = out.len().min(SONG_WATCHED_FRAMES);
        let start = written as usize + SONG_WATCHED_FRAMES - count;
        for (i, x) in out[..count].iter_mut().enumerate() {
            let cell = &self.ring[(start + i) % SONG_WATCHED_FRAMES];
            *x = f32::from_bits(cell.load(Relaxed));
        }
        fence(Ordering::Acquire);
        (count, written)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(id: u32, level: f32) -> EffectMeter {
        EffectMeter {
            id,
            input: 0.5,
            level,
            reduction: 3.0,
        }
    }

    #[test]
    fn an_effect_shows_the_most_since_it_was_read() {
        let cells = MeterCells::new();
        let mut meters = SongMeters::default();
        assert!(!cells.read(&mut meters), "they are off");
        cells.set_on(true);
        cells.put_effects(&[effect(7, 0.2), effect(9, 0.1)]);
        cells.put_effects(&[effect(7, 0.8), effect(9, 0.1)]);
        cells.put_effects(&[effect(7, 0.3), effect(9, 0.1)]);
        assert!(cells.read(&mut meters));
        assert_eq!(meters.effects(), [effect(7, 0.8), effect(9, 0.1)]);
        cells.read(&mut meters);
        assert_eq!(meters.effects()[0], effect(7, 0.8), "nothing new came");
        cells.put_effects(&[effect(7, 0.3), effect(9, 0.1)]);
        cells.read(&mut meters);
        assert_eq!(meters.effects()[0].level, 0.3);
        // Another in its place does not get what this one had.
        cells.put_effects(&[effect(7, 0.9)]);
        cells.put_effects(&[effect(9, 0.1)]);
        cells.read(&mut meters);
        assert_eq!(meters.effects(), [effect(9, 0.1)]);
        assert!(meters.loud.iter().all(|x| x.is_nan()));
    }

    #[test]
    fn meters_go_through_their_words() {
        let cells = MeterCells::new();
        cells.set_on(true);
        cells.put_loud(3, -17.5);
        cells.put_effects(&[effect(u32::MAX, 0.8)]);
        cells.put_master(&MasterMeter {
            integrated: -14.0,
            ..MasterMeter::default()
        });
        let mut meters = SongMeters::default();
        cells.read(&mut meters);
        let words = meters.to_words();
        let read = SongMeters::from_words(&words).unwrap();
        // (By their words: no figure is not equal to itself.)
        assert_eq!(read.to_words(), words);
        assert_eq!((read.loud[3], read.master.integrated), (-17.5, -14.0));
        assert_eq!(read.effects(), meters.effects());
        assert!(SongMeters::from_words(&words[1..]).is_none());
    }

    #[test]
    fn the_watched_sound_is_the_latest() {
        let cells = MeterCells::new();
        let mut out = [9.0; 4];
        assert_eq!(cells.watched(&mut out), (0, 0));
        cells.watch(true);
        for block in 0..40 {
            let sound: [f32; 128] = std::array::from_fn(|i| (block * 128 + i) as f32);
            cells.write_watched(&sound);
        }
        assert_eq!(cells.watched(&mut out), (4, 5_120));
        assert_eq!(out, [5_116.0, 5_117.0, 5_118.0, 5_119.0]);
        let mut all = vec![0.0; 5_000];
        assert_eq!(cells.watched(&mut all).0, SONG_WATCHED_FRAMES);
        assert_eq!(all[0], (5_120 - SONG_WATCHED_FRAMES) as f32);
    }
}
