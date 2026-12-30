//! The effects that follow a level, listening to another track and listened to, with every
//! setting on the move, and the loudness meter: nothing of it allocates.

use cubed_mixer::effects::{Effect, EffectKind};
use cubed_mixer::loudness::{HopSums, LoudnessMeter};
use cubed_rt_check::{allocations_during, CountingAllocator};

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
/// Three seconds.
const BLOCKS: usize = 1_125;

/// Noise that comes and goes.
fn sound(seed: &mut u32, block: usize) -> [f32; BLOCK] {
    let level = if (block / 40).is_multiple_of(3) {
        0.0
    } else {
        0.7
    };
    std::array::from_fn(|_| {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        level * (*seed as i32 as f32 / 2_147_483_648.0)
    })
}

#[test]
fn an_effect_with_a_key_allocates_nothing() {
    for kind in [
        EffectKind::Compressor,
        EffectKind::Limiter,
        EffectKind::Gate,
        EffectKind::DeEsser,
        EffectKind::Transients,
        EffectKind::Bands,
        EffectKind::Loudness,
    ] {
        let params = kind.params();
        let mut insert = Effect::new(kind).build(RATE, BLOCK);
        let (mut seed, mut most) = (7, 0.0f32);
        for block in 0..BLOCKS {
            let (mut left, mut right) = (sound(&mut seed, block), sound(&mut seed, block));
            let key = sound(&mut seed, block + 60);
            let events = allocations_during(|| {
                // Each setting in its turn, now here and now there.
                let index = block / 5 % params.len();
                let part = (block * 37 % 100) as f32 / 99.0;
                let info = &params[index];
                insert.set_param(index, info.min + part * (info.max - info.min));
                insert.listen(block / 200 % 2 == 1);
                match block / 100 % 3 {
                    0 => insert.process(&mut left, &mut right),
                    1 => insert.process_keyed(&mut left, &mut right, (&key, &key)),
                    _ if block % 2 == 0 => insert.skip(BLOCK),
                    _ => insert.process(&mut left, &mut right),
                }
                most = most.max(insert.reduction_db());
                std::hint::black_box(insert.memory());
                if block % 300 == 299 {
                    insert.reset();
                }
            });
            assert_eq!(events, 0, "{}: block {block}", kind.name());
        }
        assert!(most > 0.0, "{} had nothing to do", kind.name());
    }
}

#[test]
fn the_loudness_meter_allocates_nothing() {
    let mut sums = HopSums::new(RATE);
    let mut meter = LoudnessMeter::new();
    let mut seed = 3;
    for block in 0..BLOCKS {
        let (left, right) = (sound(&mut seed, block), sound(&mut seed, block));
        let events = allocations_during(|| {
            sums.run(&left, &right, |hop| meter.take(&hop));
            if block % 25 == 0 {
                std::hint::black_box(meter.read());
            }
        });
        assert_eq!(events, 0, "block {block}");
    }
    assert!(meter.read().integrated > -30.0);
}
