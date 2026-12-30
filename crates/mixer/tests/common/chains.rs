//! Chains of effects for tests of songs that have some.
#![allow(dead_code)]

use std::sync::Arc;

use cubed_dsp::chain_effects::ChainKind;
use cubed_tracker::native::{Chain, ChainEffect, NativeSong, Place};

pub fn effect(id: u32, kind: ChainKind, set: &[(&str, f32)]) -> ChainEffect {
    let mut effect = ChainEffect::new(kind).numbered(id);
    for (name, value) in set {
        effect.set(kind.param(name).expect(name), *value);
    }
    effect
}

pub fn chain(effects: &[ChainEffect]) -> Chain {
    Chain {
        effects: effects.to_vec(),
        ..Chain::default()
    }
}

/// An echo alone, 200 ms late.
pub fn echo(id: u32) -> ChainEffect {
    let set = [("time_ms", 200.0), ("mix", 1.0), ("feedback", 0.0)];
    effect(id, ChainKind::Delay, &set)
}

/// A gain: a compressor that turns nothing down.
pub fn gain(id: u32, db: f32) -> ChainEffect {
    let set = [
        ("threshold_db", 0.0),
        ("ratio", 1.0),
        ("makeup_db", db),
        ("mode", 1.0),
    ];
    effect(id, ChainKind::Compressor, &set)
}

/// The song has these effects.
pub fn put_chain(song: &mut NativeSong, place: Place, chain: Chain) {
    let studio = Arc::make_mut(song.studio.get_or_insert_with(Default::default));
    let chain = Some(Arc::new(chain));
    let Place::Track(track) = place else {
        studio.chains.song = chain;
        return;
    };
    let tracks = &mut studio.chains.tracks;
    tracks.resize(tracks.len().max(track as usize + 1), None);
    tracks[track as usize] = chain;
}
