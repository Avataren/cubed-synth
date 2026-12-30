//! What a playing song measures of itself: the figures of its master, and how loud each track is
//! before its effects.

use std::sync::Arc;

use cubed_tracker::native::MAX_TRACKS;

use super::native_moves::TrackMoves;
use crate::loudness::{HopSums, LoudnessMeter};
use crate::midi::BLOCK;
use crate::song_meters::MeterCells;

/// The master's figures are read every so many hops of 10 ms.
const READ_HOPS: u32 = 3;

/// The song's meters, on the audio thread.
pub(super) struct Meters {
    pub cells: Arc<MeterCells>,
    on: bool,
    sums: HopSums,
    meter: LoudnessMeter,
    hops: u32,
    loud: Loud,
}

impl Meters {
    /// **Allocates.** Nothing after it does.
    pub fn new(rate: f32) -> Meters {
        Meters {
            cells: Arc::new(MeterCells::new()),
            on: false,
            sums: HopSums::new(rate),
            meter: LoudnessMeter::new(),
            hops: 0,
            loud: Loud::new(rate),
        }
    }

    /// Switches the master's figures on or off. They begin anew.
    pub fn switch(&mut self, on: bool) {
        if on && !self.on {
            self.reset();
        }
        self.on = on;
        self.cells.set_on(on);
    }

    /// The master's figures begin anew: a song starts, or somebody asked for it.
    pub fn reset(&mut self) {
        // (With the highest peak so far: between samples that stay far below it nobody looks.)
        self.sums.reset();
        self.meter.reset();
        self.cells.put_master(&self.meter.read());
        self.hops = 0;
    }

    /// Other sounds are on these tracks (a bit each) from now on.
    pub fn forget(&mut self, tracks: u32) {
        for track in (0..MAX_TRACKS).filter(|t| tracks >> t & 1 == 1) {
            self.loud.tracks[track] = Peaks::EMPTY;
            self.cells.put_loud(track, f32::NAN);
        }
    }

    /// The tracks are at other places, and what is known of how loud they are goes with them.
    pub fn move_tracks(&mut self, moves: &TrackMoves) {
        moves.sort(&mut self.loud.tracks[..]);
        moves.sort(&mut self.loud.now);
        for (t, track) in self.loud.tracks.iter().enumerate() {
            self.cells.put_loud(t, track.level(self.loud.least));
        }
        self.forget(moves.left_over());
    }

    /// A block of the song as it is heard, and the loudest sample of each track before its
    /// effects and its fader.
    pub fn hear(&mut self, left: &[f32; BLOCK], right: &[f32; BLOCK], tracks: &[f32; MAX_TRACKS]) {
        self.loud.take(tracks, &self.cells);
        if !self.on {
            return;
        }
        let (meter, hops) = (&mut self.meter, &mut self.hops);
        self.sums.run(left, right, |hop| {
            meter.take(&hop);
            *hops += 1;
        });
        if self.hops >= READ_HOPS {
            self.hops = 0;
            self.cells.put_master(&self.meter.read());
        }
    }
}

/// The levels that are counted, in dBFS.
const LOWEST: f32 = -60.0;
const BINS: usize = 84;
/// Peaks are taken over so many blocks, about 10 ms.
const PEAK_BLOCKS: u32 = 4;
/// So long a track has to be heard, and after so long what was counted before weighs half.
const FIRST_SECONDS: f32 = 5.0;
const HALF_SECONDS: f32 = 60.0;
/// The part of the peaks that stay below the level.
const PART: f32 = 0.95;

/// The peaks of a track by their level, 1 dB each.
#[derive(Clone, Copy)]
struct Peaks {
    bins: [u16; BINS],
    count: u32,
}

impl Peaks {
    const EMPTY: Peaks = Peaks {
        bins: [0; BINS],
        count: 0,
    };

    fn add(&mut self, peak: f32, most: u32) {
        let at = 20.0 * peak.log10() - LOWEST;
        // (Silence is minus infinity.)
        if at.is_nan() || at < 0.0 {
            return;
        }
        if self.count >= most {
            self.bins.iter_mut().for_each(|n| *n /= 2);
            self.count = self.bins.iter().map(|n| *n as u32).sum();
        }
        self.bins[(at as usize).min(BINS - 1)] += 1;
        self.count += 1;
    }

    fn level(&self, least: u32) -> f32 {
        if self.count < least.max(1) {
            return f32::NAN;
        }
        let mut left = PART * self.count as f32;
        for (i, n) in self.bins.iter().enumerate() {
            let n = *n as f32;
            if n > 0.0 && n >= left {
                return LOWEST + i as f32 + left / n;
            }
            left -= n;
        }
        LOWEST + BINS as f32
    }
}

struct Loud {
    tracks: Box<[Peaks; MAX_TRACKS]>,
    now: [f32; MAX_TRACKS],
    blocks: u32,
    /// The track whose level is worked out next.
    next: usize,
    least: u32,
    most: u32,
}

impl Loud {
    fn new(rate: f32) -> Loud {
        let peaks = |seconds: f32| (seconds * rate / (PEAK_BLOCKS as usize * BLOCK) as f32) as u32;
        Loud {
            tracks: Box::new([Peaks::EMPTY; MAX_TRACKS]),
            now: [0.0; MAX_TRACKS],
            blocks: 0,
            next: 0,
            least: peaks(FIRST_SECONDS),
            // (Each bin has room for all of them.)
            most: peaks(2.0 * HALF_SECONDS).min(u16::MAX as u32),
        }
    }

    fn take(&mut self, peaks: &[f32; MAX_TRACKS], cells: &MeterCells) {
        for (now, peak) in self.now.iter_mut().zip(peaks) {
            *now = now.max(*peak);
        }
        self.blocks += 1;
        if self.blocks < PEAK_BLOCKS {
            return;
        }
        self.blocks = 0;
        for (track, now) in self.tracks.iter_mut().zip(&mut self.now) {
            if *now > 0.0 {
                track.add(*now, self.most);
                *now = 0.0;
            }
        }
        cells.put_loud(self.next, self.tracks[self.next].level(self.least));
        self.next = (self.next + 1) % MAX_TRACKS;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn hear(meters: &mut Meters, seconds: f32, peak: impl Fn(usize) -> f32) {
        let silence = [0.0; BLOCK];
        for block in 0..(seconds * RATE) as usize / BLOCK {
            let mut peaks = [0.0; MAX_TRACKS];
            peaks[2] = peak(block);
            meters.hear(&silence, &silence, &peaks);
        }
    }

    fn loud(meters: &Meters) -> f32 {
        let mut read = crate::SongMeters::default();
        meters.cells.read(&mut read);
        read.loud[2]
    }

    #[test]
    fn a_peak_between_the_samples_is_found_after_a_louder_song() {
        // A quarter of the rate, an eighth of a turn off: the samples are 3 dB below the top.
        let tone = |level: f32| {
            let turn = |i: usize| (i as f32 / 4.0 + 0.125) * std::f32::consts::TAU;
            std::array::from_fn::<f32, BLOCK, _>(|i| level * turn(i).sin())
        };
        let mut meters = Meters::new(RATE);
        meters.switch(true);
        let mut peak_of = |level: f32| {
            meters.reset();
            let sound = tone(level);
            (0..400).for_each(|_| meters.hear(&sound, &sound, &[0.0; MAX_TRACKS]));
            let mut read = crate::SongMeters::default();
            meters.cells.read(&mut read);
            read.master.true_peak
        };
        assert!(peak_of(1.0).abs() < 0.3);
        let quiet = peak_of(0.1);
        assert!((quiet + 20.0).abs() < 0.3, "{quiet} dB");
    }

    #[test]
    fn a_track_is_as_loud_as_its_louder_peaks() {
        let db = |db: f32| 10f32.powf(db / 20.0);
        let mut meters = Meters::new(RATE);
        meters.switch(true);
        hear(&mut meters, 4.0, |_| db(-20.0));
        assert!(loud(&meters).is_nan(), "not heard for long enough");
        // Silence does not count, nor how long it lasts.
        hear(&mut meters, 60.0, |_| 0.0);
        assert!(loud(&meters).is_nan());
        hear(&mut meters, 2.0, |_| db(-20.0));
        assert!((loud(&meters) + 20.0).abs() < 1.0, "{}", loud(&meters));
        // A tenth of the time at -6 dB, the rest at -20: 95% is among the loud ones.
        hear(&mut meters, 60.0, |b| {
            db(if b % 400 < 40 { -6.0 } else { -20.0 })
        });
        assert!((loud(&meters) + 6.0).abs() < 1.0, "{}", loud(&meters));
        // Two in a hundred do not matter.
        meters.forget(1 << 2);
        hear(&mut meters, 60.0, |b| {
            db(if b % 400 < 8 { -6.0 } else { -20.0 })
        });
        assert!((loud(&meters) + 20.0).abs() < 1.0, "{}", loud(&meters));
        // What was long ago is forgotten.
        hear(&mut meters, 400.0, |_| db(-40.0));
        assert!((loud(&meters) + 40.0).abs() < 1.0, "{}", loud(&meters));
        hear(&mut meters, 1.0, |_| f32::NAN);
        assert!((loud(&meters) + 40.0).abs() < 1.0);
    }
}
