// morph_wavetable.rs

use rustc_hash::{FxHashMap, FxHasher};
use std::collections::VecDeque;
use std::hash::Hasher;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
#[cfg(all(feature = "wasm", target_arch = "wasm32"))]
use web_sys::console;

#[cfg(all(feature = "wasm", target_arch = "wasm32"))]
fn log_console(message: &str) {
    console::log_1(&message.into());
}

#[cfg(not(all(feature = "wasm", target_arch = "wasm32")))]
fn log_console(_message: &str) {}

use super::bandlimited::{cubic, cycle_fraction};
use super::unison::Waves;
use super::{generate_mipmapped_bank_dynamic, Waveform, Wavetable, WavetableBank};
// Import the FFT-based mipmapping types (adjust the module path as needed)

/// Cubic interpolation helper. Assumes the samples slice is cyclic.
#[inline]
pub fn cubic_interp(samples: &[f32], pos: f32) -> f32 {
    let n = samples.len();
    // `as` truncates, which is the floor of a position in the table.
    let near = pos as i32;
    let (p0, p1, p2, p3, frac) = if pos >= 1.0 && (near as usize) + 2 < n {
        let w = &samples[near as usize - 1..near as usize + 3];
        (w[0], w[1], w[2], w[3], pos - near as f32)
    } else {
        let i = pos.floor() as isize;
        let idx = |j: isize| -> f32 {
            let index = ((i + j).rem_euclid(n as isize)) as usize;
            samples[index]
        };
        (idx(-1), idx(0), idx(1), idx(2), pos - i as f32)
    };
    let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
    let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
    let c = -0.5 * p0 + 0.5 * p2;
    let d = p1;
    a * frac * frac * frac + b * frac * frac + c * frac + d
}

/// The four samples around `phase` (0 to 1) of a cycle as [`cubic_interp`] has them,
/// and where between the middle two it is.
#[inline(always)]
fn neighbours(table: &Wavetable, phase: f32) -> ([f32; 4], f32) {
    let samples = &table.samples[..];
    let n = samples.len();
    let pos = phase * table.table_size as f32;
    let i = pos as usize;
    let frac = pos - i as f32;
    let p = if i >= 1 && i + 2 < n {
        let w = &samples[i - 1..i + 3];
        [w[0], w[1], w[2], w[3]]
    } else {
        let w = |j: usize| samples[j % n];
        [w(i + n - 1), w(i), w(i + 1), w(i + 2)]
    };
    (p, frac)
}

/// [`cubic_interp`] at the phases of `N` lanes, a table each.
#[inline(always)]
fn read_lanes<const N: usize>(tables: [&Wavetable; N], phase: [f32; N]) -> [f32; N] {
    let mut p = [[0f32; N]; 4];
    let mut frac = [0f32; N];
    for k in 0..N {
        let (w, f) = neighbours(tables[k], phase[k]);
        frac[k] = f;
        for j in 0..4 {
            p[j][k] = w[j];
        }
    }
    let mut out = [0f32; N];
    for k in 0..N {
        let (p0, p1, p2, p3, frac) = (p[0][k], p[1][k], p[2][k], p[3][k], frac[k]);
        let a = -0.5 * p0 + 1.5 * p1 - 1.5 * p2 + 0.5 * p3;
        let b = p0 - 2.5 * p1 + 2.0 * p2 - 0.5 * p3;
        let c = -0.5 * p0 + 0.5 * p2;
        let d = p1;
        out[k] = a * frac * frac * frac + b * frac * frac + c * frac + d;
    }
    out
}

/// Where a wavetable is read over a block: for each sample the lower of the two
/// frames it is between, and how far it is on the way to the upper one.
#[derive(Default)]
pub struct Morph {
    lower: Vec<u32>,
    mix: Vec<f32>,
    /// The frames read, the lowest and the highest (of the lower ones).
    range: (usize, usize),
}

impl Morph {
    pub fn with_capacity(size: usize) -> Morph {
        Morph {
            lower: vec![0; size],
            mix: vec![0.0; size],
            range: (0, 0),
        }
    }

    /// Follows `position` (0 the first of `frames`, 1 the last) over a block.
    pub fn fill(&mut self, position: impl ExactSizeIterator<Item = f32>, frames: usize) {
        let n = position.len();
        if self.lower.len() < n {
            self.lower.resize(n, 0);
            self.mix.resize(n, 0.0);
        }
        let (mut low, mut high) = (u32::MAX, 0);
        for ((lower, mix), position) in self.lower.iter_mut().zip(&mut self.mix).zip(position) {
            // `max` first: a NaN is the first frame.
            #[allow(clippy::manual_clamp)]
            let at = position.max(0.0).min(1.0) * (frames as f32 - 1.0);
            *lower = at as u32;
            *mix = at - *lower as f32;
            low = low.min(*lower);
            high = high.max(*lower);
        }
        self.range = (low.min(high) as usize, high as usize);
    }
}

/// One voice's block in the classic sound: what [`WavetableMorphCollection::lookup_sample`]
/// gives for each sample at its phase (0 to 1), frame and frequency. Every sample
/// is known before the first is read, so four are read at a time.
pub(crate) fn lookup_block(
    collection: &WavetableMorphCollection,
    morph: &Morph,
    frequency: &[f32],
    phase: &[f32],
    out: &mut [f32],
) {
    let mut reader = PairReader::new(collection);
    let n = out.len();
    let whole = n - n % 4;
    for i in (0..whole).step_by(4) {
        let at: [usize; 4] = std::array::from_fn(|k| i + k);
        let y = reader.read(morph, at.map(|i| frequency[i]), at, at.map(|i| phase[i]));
        out[i..i + 4].copy_from_slice(&y);
    }
    for i in whole..n {
        out[i] = reader.read(morph, [frequency[i]], [i], [phase[i]])[0];
    }
}

/// Reads a collection between two frames, remembering their last mip levels.
pub(crate) struct PairReader<'a> {
    frames: &'a [MipmappedWavetable],
    near: [usize; 2],
}

impl<'a> PairReader<'a> {
    pub(crate) fn new(collection: &'a WavetableMorphCollection) -> PairReader<'a> {
        PairReader {
            frames: &collection.wavetables,
            near: [0; 2],
        }
    }

    /// The sound at each lane's frequency, sample of the block and phase (0 to 1).
    #[inline(always)]
    pub(crate) fn read<const N: usize>(
        &mut self,
        morph: &Morph,
        frequency: [f32; N],
        at: [usize; N],
        phase: [f32; N],
    ) -> [f32; N] {
        let last = self.frames.len() - 1;
        let mut tables = [[&self.frames[0].bank.tables[0]; N]; 2];
        let mut mix = [0f32; N];
        for k in 0..N {
            let lower = morph.lower[at[k]] as usize;
            let f = frequency[k];
            for (side, frame) in [lower, (lower + 1).min(last)].into_iter().enumerate() {
                let bank = &self.frames[frame].bank;
                tables[side][k] = &bank.tables[bank.select_near(&mut self.near[side], f)];
            }
            mix[k] = morph.mix[at[k]];
        }
        let lower = read_lanes(tables[0], phase);
        let upper = read_lanes(tables[1], phase);
        let mut out = [0f32; N];
        for k in 0..N {
            out[k] = lower[k] + mix[k] * (upper[k] - lower[k]);
        }
        out
    }
}

/// A block of a collection in the clean quality: read right across the ends of a
/// cycle, from tables that leave nothing to fold into what can be heard.
pub(crate) struct CleanMorph<'a> {
    frames: &'a [MipmappedWavetable],
    morph: &'a Morph,
    /// A speed in the terms of the tables' own limits: they were made to be read up
    /// to where their highest harmonic is at 2/3 of the sample rate.
    scale: f32,
}

/// Up to here a table's highest harmonic may fold: a user's wavetable has a table
/// an octave, and one that kept strictly below Nyquist would be missing up to
/// half of what can be heard. What folds lands above this.
const HEARD_HZ: f32 = 18_000.0;

impl<'a> CleanMorph<'a> {
    pub(crate) fn new(
        collection: &'a WavetableMorphCollection,
        morph: &'a Morph,
        rate: f32,
    ) -> CleanMorph<'a> {
        let limit = (rate - HEARD_HZ).max(0.5 * rate);
        CleanMorph {
            frames: &collection.wavetables,
            morph,
            scale: 2.0 / 3.0 * rate / limit,
        }
    }

    /// The table of `frame` for a speed in the tables' terms.
    #[inline(always)]
    fn table(&self, frame: usize, speed: f32) -> &'a Wavetable {
        self.frames[frame].bank.select_table(speed)
    }
}

/// The tables of one speed: the first two frames' of the block, and the speed for
/// any other.
#[derive(Clone, Copy)]
pub(crate) struct MorphLevel<'a> {
    speed: f32,
    pair: [&'a Wavetable; 2],
}

impl<'a> Waves for CleanMorph<'a> {
    type Level = MorphLevel<'a>;

    fn level(&self, speed: f32) -> MorphLevel<'a> {
        let speed = speed * self.scale;
        let (first, last) = (self.morph.range.0, self.frames.len() - 1);
        MorphLevel {
            speed,
            pair: [
                self.table(first, speed),
                self.table((first + 1).min(last), speed),
            ],
        }
    }

    fn same(&self, a: MorphLevel<'a>, b: MorphLevel<'a>) -> bool {
        let same = |a: &Wavetable, b: &Wavetable| std::ptr::eq(a, b);
        // Moving through frames, the others are not looked up: they fade.
        let one_pair = self.morph.range.0 == self.morph.range.1;
        a.speed == b.speed || (one_pair && (0..2).all(|i| same(a.pair[i], b.pair[i])))
    }

    #[inline(always)]
    fn read<const N: usize>(
        &self,
        level: &[MorphLevel<'a>; N],
        at: [usize; N],
        x: [f32; N],
    ) -> [f32; N] {
        let x = cycle_fraction(x);
        let (first, last) = (self.morph.range.0, self.frames.len() - 1);
        let mut p = [[[0f32; N]; 4]; 2];
        let mut frac = [[0f32; N]; 2];
        let mut mix = [0f32; N];
        for k in 0..N {
            let lower = self.morph.lower[at[k]] as usize;
            let tables = if lower == first {
                level[k].pair
            } else {
                let speed = level[k].speed;
                [
                    self.table(lower, speed),
                    self.table((lower + 1).min(last), speed),
                ]
            };
            for side in 0..2 {
                let (w, f) = seamless(tables[side], x[k]);
                frac[side][k] = f;
                for j in 0..4 {
                    p[side][j][k] = w[j];
                }
            }
            mix[k] = self.morph.mix[at[k]];
        }
        let lower = cubic(&p[0], frac[0]);
        let upper = cubic(&p[1], frac[1]);
        let mut out = [0f32; N];
        for k in 0..N {
            out[k] = lower[k] + mix[k] * (upper[k] - lower[k]);
        }
        out
    }
}

/// The four samples around `phase` (0 to 1) of a cycle, the last of which is
/// followed by the first (a table holds that one twice).
#[inline(always)]
fn seamless(table: &Wavetable, phase: f32) -> ([f32; 4], f32) {
    let n = table.table_size;
    let samples = &table.samples[..];
    let pos = phase * n as f32;
    let i = pos as usize;
    let frac = pos - i as f32;
    let p = if i >= 1 && i + 2 <= n {
        let w = &samples[i - 1..i + 3];
        [w[0], w[1], w[2], w[3]]
    } else {
        let w = |j: usize| samples[j % n];
        [w(i + n - 1), w(i), w(i + 1), w(i + 2)]
    };
    (p, frac)
}

/// A mipmapped wavetable that contains a bank of band-limited tables. The bank
/// is shared: a frame that has been built once is built again by nothing
/// (see [`mipmapped_frame`]).
pub struct MipmappedWavetable {
    pub bank: Arc<WavetableBank>,
}

/// A collection of mipmapped wavetables used for morphing between different waveforms.
pub struct WavetableMorphCollection {
    pub wavetables: Vec<MipmappedWavetable>,
}

impl Default for WavetableMorphCollection {
    fn default() -> Self {
        Self::new()
    }
}

impl WavetableMorphCollection {
    pub fn new() -> Self {
        Self {
            wavetables: Vec::new(),
        }
    }

    pub fn num_tables(&self) -> usize {
        self.wavetables.len()
    }

    /// Add a new mipmapped wavetable to the collection.
    pub fn add_wavetable(&mut self, wavetable: MipmappedWavetable) {
        self.wavetables.push(wavetable);
    }

    /// Generate a test morph collection containing basic waveforms.
    pub fn generate_test_collection(sample_rate: f32) -> Self {
        let banks = super::basic_banks(sample_rate);
        let mut collection = Self::new();
        for waveform in [
            Waveform::Sine,
            Waveform::Triangle,
            Waveform::Saw,
            Waveform::Square,
        ] {
            collection.add_wavetable(MipmappedWavetable {
                bank: banks[&waveform].clone(),
            });
        }
        collection
    }

    /// Given a morph value (0.0–1.0), select a pair of adjacent mipmapped wavetables and mix factor.
    pub fn select_pair_by_morph(
        &self,
        morph: f32,
    ) -> (&MipmappedWavetable, &MipmappedWavetable, f32) {
        let num_tables = self.wavetables.len();
        if num_tables == 0 {
            panic!("WavetableMorphCollection is empty!");
        }
        let clamped = morph.clamp(0.0, 1.0);
        let float_index = clamped * (num_tables as f32 - 1.0);
        // Never negative: `as` is the floor.
        let lower_index = float_index as usize;
        let upper_index = if lower_index < num_tables - 1 {
            lower_index + 1
        } else {
            lower_index
        };
        let mix = float_index - lower_index as f32;
        (
            &self.wavetables[lower_index],
            &self.wavetables[upper_index],
            mix,
        )
    }

    /// Lookup a sample given a phase (0.0–1.0), a morph value, and the effective frequency.
    /// This selects the appropriate mipmap level for each waveform based on frequency.
    #[inline]
    pub fn lookup_sample(&self, phase: f32, morph: f32, frequency: f32) -> f32 {
        let (wavetable1, wavetable2, mix) = self.select_pair_by_morph(morph);
        let table1 = wavetable1.bank.select_table(frequency);
        let table2 = wavetable2.bank.select_table(frequency);
        let pos1 = phase * table1.table_size as f32;
        let sample1 = cubic_interp(&table1.samples, pos1);
        let pos2 = phase * table2.table_size as f32;
        let sample2 = cubic_interp(&table2.samples, pos2);
        sample1 + mix * (sample2 - sample1)
    }
}

/// A bank of wavetable morph collections, keyed by a name.
pub struct WavetableSynthBank {
    pub collections: FxHashMap<String, Rc<WavetableMorphCollection>>,
}

impl WavetableSynthBank {
    pub fn new(sample_rate: f32) -> Self {
        let collection = WavetableMorphCollection::generate_test_collection(sample_rate);
        let mut collections = FxHashMap::default();
        collections.insert("default".to_string(), Rc::new(collection));
        Self { collections }
    }

    pub fn clear(&mut self) {
        self.collections.clear();
    }

    /// Add a new collection to the bank.
    pub fn add_collection(
        &mut self,
        name: impl Into<String>,
        collection: WavetableMorphCollection,
    ) {
        self.collections.insert(name.into(), Rc::new(collection));
    }

    /// Retrieve a collection by name.
    pub fn get_collection(&self, name: &str) -> Option<Rc<WavetableMorphCollection>> {
        self.collections.get(name).cloned()
    }
}

/// Helper function to generate a mipmapped bank for a given waveform.
pub fn generate_mipmapped_bank(
    waveform: Waveform,
    sample_rate: f32,
    max_table_size: usize,
) -> MipmappedWavetable {
    let bank = WavetableBank::new(waveform, max_table_size, sample_rate)
        .expect("Failed to generate mipmapped bank");
    log_console(&format!(
        "Generated mipmapped bank for {:?} waveform",
        waveform
    ));
    MipmappedWavetable {
        bank: Arc::new(bank),
    }
}

/// How much built frames the cache keeps (their samples and mip levels), in bytes.
#[cfg(target_arch = "wasm32")]
const FRAME_CACHE_BYTES: usize = 24 << 20;
#[cfg(not(target_arch = "wasm32"))]
const FRAME_CACHE_BYTES: usize = 96 << 20;

struct CachedFrame {
    samples: Vec<f32>,
    rate: f32,
    bank: Arc<WavetableBank>,
    bytes: usize,
}

#[derive(Default)]
struct FrameCache {
    frames: FxHashMap<u64, CachedFrame>,
    order: VecDeque<u64>,
    bytes: usize,
}

static CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static CACHE_MISSES: AtomicU64 = AtomicU64::new(0);

/// How many frames [`mipmapped_frame`] has found built and how many it has built.
pub fn frame_cache_stats() -> (u64, u64) {
    (
        CACHE_HITS.load(Ordering::Relaxed),
        CACHE_MISSES.load(Ordering::Relaxed),
    )
}

fn frame_cache() -> &'static Mutex<FrameCache> {
    static CACHE: OnceLock<Mutex<FrameCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(FrameCache::default()))
}

fn frame_key(samples: &[f32], rate: f32) -> u64 {
    let mut hasher = FxHasher::default();
    hasher.write_u32(rate.to_bits());
    hasher.write_usize(samples.len());
    for s in samples {
        hasher.write_u32(s.to_bits());
    }
    hasher.finish()
}

/// The mip levels of one cycle of a wavetable (`samples`, a power of two or
/// not, at engine rate `rate`), as [`generate_mipmapped_bank_dynamic`] builds
/// them. Building one costs a forward FFT and an inverse one for every level
/// (a dozen), so a bank is kept (up to a few tens of MB across all frames, the
/// oldest dropped first) and handed out again to any engine that asks for the
/// same cycle: a wavetable of 256 frames in which one frame was edited builds
/// that frame only when the patch is built again.
///
/// A cycle with nothing above the DC offset in it (a silent frame) is a silent
/// table: the DAW's loader refuses such a patch, this plays it as silence.
pub fn mipmapped_frame(samples: &[f32], rate: f32) -> Result<MipmappedWavetable, String> {
    let key = frame_key(samples, rate);
    {
        let cache = frame_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.frames.get(&key) {
            if hit.rate == rate && hit.samples == samples {
                CACHE_HITS.fetch_add(1, Ordering::Relaxed);
                return Ok(MipmappedWavetable {
                    bank: hit.bank.clone(),
                });
            }
        }
    }
    CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
    let size = samples.len();
    let bank = match generate_mipmapped_bank_dynamic(samples.to_vec(), size, rate) {
        Ok(bank) => bank,
        Err(e) if e.to_string().contains("No significant harmonics") => WavetableBank {
            tables: vec![Wavetable {
                samples: vec![0.0; size + 1],
                table_size: size,
                top_freq_hz: f32::MAX,
            }],
        },
        Err(e) => return Err(e.to_string()),
    };
    let bytes = size * 4
        + bank
            .tables
            .iter()
            .map(|t| t.samples.len() * 4)
            .sum::<usize>();
    let bank = Arc::new(bank);
    let mut cache = frame_cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = cache.frames.remove(&key) {
        cache.bytes -= old.bytes;
        cache.order.retain(|k| *k != key);
    }
    cache.bytes += bytes;
    cache.order.push_back(key);
    cache.frames.insert(
        key,
        CachedFrame {
            samples: samples.to_vec(),
            rate,
            bank: bank.clone(),
            bytes,
        },
    );
    while cache.bytes > FRAME_CACHE_BYTES && cache.order.len() > 1 {
        if let Some(oldest) = cache.order.pop_front() {
            if let Some(gone) = cache.frames.remove(&oldest) {
                cache.bytes -= gone.bytes;
            }
        }
    }
    Ok(MipmappedWavetable { bank })
}

/// A collection of the frames of one wavetable (a cycle each; their count
/// and the oscillator's `wave_index` morph along them), at engine rate `rate`.
pub fn collection_from_frames(
    frames: &[&[f32]],
    rate: f32,
) -> Result<WavetableMorphCollection, String> {
    let mut collection = WavetableMorphCollection::new();
    for frame in frames {
        collection.add_wavetable(mipmapped_frame(frame, rate)?);
    }
    Ok(collection)
}

/// Bytes the frame cache holds now (for tests and diagnostics).
pub fn frame_cache_bytes() -> usize {
    frame_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .bytes
}
