//! Chains for the cost measurements (`examples/clip_song.rs`, `tests/native_budget.rs`), of effects
//! that do something: as they come, some of them are flat and cost next to nothing. Included with
//! `#[path]` by both.

use std::sync::Arc;

use cubed_dsp::chain_effects::ChainKind::{self, *};
use cubed_tracker::native::{Chain, ChainEffect, Chains};

/// What a track of a usual mix has, and the song.
pub const EACH: [ChainKind; 2] = [Equalizer, Compressor];
pub const SONG: [ChainKind; 6] = [Equalizer, Compressor, Drive, StereoWidth, Limiter, Loudness];

/// These effects on each track, and those on the song.
pub fn chains(tracks: &[Vec<ChainKind>], song: &[ChainKind]) -> Chains {
    let mut ids = 1..;
    let mut chain = |kinds: &[ChainKind]| {
        let effects = kinds.iter().zip(&mut ids);
        let effects: Vec<_> = effects.map(|(k, id)| in_use(*k).numbered(id)).collect();
        (!effects.is_empty()).then(|| {
            Arc::new(Chain {
                effects,
                ..Chain::default()
            })
        })
    };
    Chains {
        tracks: tracks.iter().map(|kinds| chain(kinds)).collect(),
        song: chain(song),
        ..Chains::default()
    }
}

fn in_use(kind: ChainKind) -> ChainEffect {
    let values: &[(&str, f32)] = match kind {
        Equalizer => &[
            ("low_cut", 60.0),
            ("low_gain", 3.0),
            ("mid1_gain", -3.0),
            ("mid2_gain", 2.0),
            ("high_gain", 2.0),
        ],
        Compressor => &[("mode", 1.0), ("threshold_db", -24.0)],
        StereoWidth => &[("width", 1.2), ("bassMono", 120.0)],
        Limiter => &[("mode", 2.0)],
        Loudness => &[("gain_db", 6.0)],
        _ => &[],
    };
    let mut effect = ChainEffect::new(kind);
    for (key, value) in values {
        let param = kind.param(key).expect("a parameter of the effect");
        effect.set(param, *value);
    }
    effect
}
