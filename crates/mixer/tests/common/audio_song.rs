//! Native songs with recordings, for the tests of what is heard of them.
#![allow(dead_code)]

use std::sync::Arc;

use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::traits::PortId;
use cubed_mixer::songs::{AudioPlay, SongData};
use cubed_tracker::native::{
    AudioClip, AudioTrack, NativeSong, Recording, SongAudio, SongTimes, Take,
};

/// What the patch below leaves of its input: its mixer has the pan in the middle.
pub const CENTRE: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// A patch that is nothing but its input: no envelope, no effect.
pub fn listener() -> PatchDoc {
    let mut doc = PatchDoc::new("Clean");
    for effect in doc.effects() {
        doc.remove_node(&effect.id).unwrap();
    }
    for kind in ["oscillator", "envelope"] {
        let id = node(&doc, kind);
        doc.remove_node(&id).unwrap();
    }
    let input = doc.add_node("audio_input").unwrap();
    let mixer = node(&doc, "mixer");
    for c in doc.connections() {
        if c.to_id == mixer {
            let from = c.from_port.expect("a port");
            doc.disconnect(&c.from_id, from, &c.to_id, c.to_port)
                .unwrap();
        }
    }
    for (from, to) in [
        (PortId::AudioOutput0, PortId::AudioInput0),
        (PortId::AudioOutput1, PortId::AudioInput1),
    ] {
        doc.connect(&input, from, &mixer, to, 1.0, 2, 0).unwrap();
    }
    assert_eq!(doc.validate(), Vec::<String>::new());
    doc
}

pub fn node(doc: &PatchDoc, kind: &str) -> String {
    let node = doc.nodes().into_iter().find(|n| n.type_name == kind);
    node.expect("the patch has one").id
}

/// A recording of one channel, called `id`.
pub fn recording(id: &str, samples: Vec<i16>, rate: f64) -> Arc<Recording> {
    let mut recording = Recording::new(id, samples, 1, rate, 1.0).unwrap();
    recording.id = id.into();
    Arc::new(recording)
}

/// Counts up from 1, a frame a step: it says where it was read.
pub fn ramp(frames: usize) -> Vec<i16> {
    (1..=frames).map(|i| i as i16).collect()
}

pub fn sine(hz: f64, rate: f64, seconds: f64) -> Vec<i16> {
    let frames = (rate * seconds) as usize;
    let turn = std::f64::consts::TAU * hz / rate;
    (0..frames)
        .map(|i| ((i as f64 * turn).sin() * 16_000.0).round() as i16)
        .collect()
}

pub fn take(track: u8, (order, tick): (u16, u32), seconds: f64, recording: &str) -> AudioClip {
    AudioClip {
        id: 0,
        track,
        order,
        tick,
        seconds,
        takes: vec![Take {
            recording: recording.into(),
            from: 0.0,
        }],
        take: 0,
        gain: 1.0,
        fade_in: 0.0,
        fade_out: 0.0,
        mute: false,
        name: None,
    }
}

/// Puts recordings and clips into a song, on the tracks that the clips are on, all through one
/// instrument. Clips without an id get one.
pub fn record(
    song: &mut NativeSong,
    slot: u8,
    recordings: &[Arc<Recording>],
    clips: Vec<AudioClip>,
) {
    let mut clips = clips;
    let most = clips.iter().map(|c| c.id).max().unwrap_or(0);
    for (i, clip) in clips.iter_mut().filter(|c| c.id == 0).enumerate() {
        clip.id = most + 1 + i as u32;
    }
    clips.sort_by_key(|c| (c.track, c.order, c.tick));
    let mut tracks: Vec<u8> = clips.iter().map(|c| c.track).collect();
    tracks.dedup();
    song.audio = Some(Arc::new(SongAudio {
        tracks: tracks
            .into_iter()
            .map(|track| AudioTrack { track, slot })
            .collect(),
        recordings: recordings.to_vec(),
        clips,
        rev: 1,
    }));
}

/// What brings a player to the recordings of a song whose patterns it has.
pub fn audio_of(song: &NativeSong, rate: f32) -> SongData {
    let play = AudioPlay::new(song, &SongTimes::new(song), rate);
    SongData::Audio(play.map(Arc::new))
}
