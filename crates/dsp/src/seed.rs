//! A seed source for the crate's random number generators that needs no OS
//! randomness: a splitmix64 stream the host seeds.
//!
//! Native builds seed their RNGs from the OS and only fall back to this stream
//! if that fails. wasm32 builds without the `wasm` feature (a host's own
//! AudioWorklet module, whose global scope has no `crypto`) always use it, so
//! the host should call [`set_seed`] once at startup with entropy from its main
//! thread. Unseeded, the stream starts from a fixed value: deterministic, never
//! an error.
//!
//! [`with_deterministic`] goes the other way: for the duration of a closure
//! every seed the crate draws on that thread (the impulse responses of the
//! reverbs, the random table of the velocity node) comes from a splitmix64
//! stream of the caller's seed, never from the OS, so two builds of the same
//! patch inside it are the same sound.

use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

const GOLDEN_GAMMA: u64 = 0x9e37_79b9_7f4a_7c15;

static STATE: AtomicU64 = AtomicU64::new(GOLDEN_GAMMA);

/// Restarts the stream from `seed`.
pub fn set_seed(seed: u64) {
    STATE.store(seed, Ordering::Relaxed);
}

/// Fills `bytes` with the stream's next values.
pub fn fill(bytes: &mut [u8]) {
    for chunk in bytes.chunks_mut(8) {
        let state = STATE
            .fetch_add(GOLDEN_GAMMA, Ordering::Relaxed)
            .wrapping_add(GOLDEN_GAMMA);
        let word = mix(state).to_le_bytes();
        chunk.copy_from_slice(&word[..chunk.len()]);
    }
}

thread_local! {
    /// The state of the deterministic stream of the innermost
    /// [`with_deterministic`] on this thread, `None` outside any.
    static DETERMINISTIC: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Runs `f` with this thread's seeds taken from a deterministic stream of
/// `seed`: every [`crate::impulse_generator::fill_seed`] call made by `f` on
/// this thread (so every reverb impulse response and velocity random table `f`
/// builds, on any platform) reads the splitmix64 stream that starts at `seed`
/// instead of the OS, the JS `crypto`, or the host's [`set_seed`] stream, which
/// are not touched. The same `seed` and the same sequence of builds give the
/// same bytes, so an engine built inside is bit-for-bit reproducible.
///
/// Nests: an inner call runs its own stream and the outer one continues from
/// where it stopped when the inner returns (also when `f` panics). Node ids
/// ([`crate::NodeId::new`]) are not seeded: never sort or compare by them.
///
/// Only the calling thread is affected; threads `f` spawns draw as usual.
pub fn with_deterministic<R>(seed: u64, f: impl FnOnce() -> R) -> R {
    /// Puts the outer stream back, also on unwind.
    struct Restore(Option<u64>);
    impl Drop for Restore {
        fn drop(&mut self) {
            DETERMINISTIC.with(|state| state.set(self.0));
        }
    }
    let _restore = Restore(DETERMINISTIC.with(|state| state.replace(Some(seed))));
    f()
}

/// Fills `bytes` from the deterministic stream and returns `true` when this
/// thread is inside [`with_deterministic`]; otherwise leaves `bytes` alone and
/// returns `false`. The first thing `fill_seed` asks.
pub(crate) fn fill_deterministic(bytes: &mut [u8]) -> bool {
    DETERMINISTIC.with(|cell| {
        let Some(mut state) = cell.get() else {
            return false;
        };
        for chunk in bytes.chunks_mut(8) {
            state = state.wrapping_add(GOLDEN_GAMMA);
            let word = mix(state).to_le_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
        cell.set(Some(state));
        true
    })
}

/// Moves the deterministic stream past a read of `len` bytes that is not made:
/// what is built without something the seeds used to be spent on still gets the
/// seeds it always got.
pub(crate) fn skip_deterministic(len: usize) {
    DETERMINISTIC.with(|cell| {
        if let Some(state) = cell.get() {
            let words = len.div_ceil(8) as u64;
            cell.set(Some(state.wrapping_add(GOLDEN_GAMMA.wrapping_mul(words))));
        }
    });
}

/// splitmix64's output function.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_gives_same_bytes_and_calls_differ() {
        let mut first = [0u8; 20];
        let mut second = [0u8; 20];
        set_seed(42);
        fill(&mut first);
        fill(&mut second);
        assert_ne!(first, second);

        let mut again = [0u8; 20];
        set_seed(42);
        fill(&mut again);
        assert_eq!(first, again);
    }

    fn draw(len: usize) -> Vec<u8> {
        let mut bytes = vec![0u8; len];
        assert!(fill_deterministic(&mut bytes));
        bytes
    }

    #[test]
    fn the_deterministic_stream_is_the_splitmix_stream_of_its_seed() {
        // The bytes splitmix64 gives from 42 (a 20-byte read is three words,
        // the last cut short), worked out here with `mix` and not through
        // `set_seed` and `fill`: those share the process-wide `STATE` with
        // `same_seed_gives_same_bytes_and_calls_differ`, and tests run on
        // parallel threads.
        let mut expected = [0u8; 20];
        let mut state = 42u64;
        for chunk in expected.chunks_mut(8) {
            state = state.wrapping_add(GOLDEN_GAMMA);
            chunk.copy_from_slice(&mix(state).to_le_bytes()[..chunk.len()]);
        }
        let got = with_deterministic(42, || draw(20));
        assert_eq!(got, expected);
    }

    #[test]
    fn a_skipped_read_leaves_the_next_one_where_it_was() {
        for len in [1, 8, 20, 4096] {
            let read = with_deterministic(7, || (draw(len), draw(16)).1);
            let skipped = with_deterministic(7, || {
                skip_deterministic(len);
                draw(16)
            });
            assert_eq!(read, skipped, "{len} bytes");
        }
    }

    #[test]
    fn outside_it_nothing_is_drawn() {
        let mut bytes = [7u8; 5];
        assert!(!fill_deterministic(&mut bytes));
        assert_eq!(bytes, [7; 5]);
    }

    #[test]
    fn a_read_of_any_length_continues_the_stream() {
        // 3 + 9 + 4 bytes are 3 words: each call takes whole words.
        let (a, b) = with_deterministic(5, || (draw(3), draw(9)));
        let whole = with_deterministic(5, || draw(8 + 16));
        assert_eq!(a, whole[..3]);
        assert_eq!(b, whole[8..17]);
    }

    #[test]
    fn nesting_restores_the_outer_stream() {
        let undisturbed = with_deterministic(1, || (draw(8), draw(8), draw(8)));
        let (first, inner, second) = with_deterministic(1, || {
            let first = draw(8);
            let inner = with_deterministic(2, || draw(8));
            (first, inner, draw(8))
        });
        assert_eq!(first, undisturbed.0);
        assert_eq!(
            second, undisturbed.1,
            "the outer stream goes on where it was"
        );
        assert_ne!(inner, undisturbed.1);
        assert!(
            !fill_deterministic(&mut [0u8; 1]),
            "and ends with the outer call"
        );
    }

    #[test]
    fn a_panic_inside_leaves_nothing_behind() {
        let result = std::panic::catch_unwind(|| with_deterministic(3, || panic!("boom")));
        assert!(result.is_err());
        assert!(!fill_deterministic(&mut [0u8; 1]));
    }
}
