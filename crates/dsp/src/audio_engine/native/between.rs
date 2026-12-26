//! The place between a patch's voices and its effects, for a host that keeps what the voices play
//! or plays something in their stead.

use super::*;

/// What a host does between the voices and the effects of a block. It runs on the audio thread.
pub trait BetweenVoices {
    /// A voice's block as it left its patch, before its gain. Not called for a voice at rest, nor in
    /// an engine whose voices run at a higher rate ([`AudioEngine::oversampling`]), where a voice has
    /// no block of its own at the output's rate.
    fn heard(&mut self, voice: usize, left: &[f32], right: &[f32]);

    /// Adds to the sum of the voices, gains and all, what the host itself has to play: it goes
    /// through the patch's effects like a voice.
    fn add(&mut self, left: &mut [f32], right: &mut [f32]);
}

impl AudioEngine {
    /// As [`process_with_frame_instrument`](Self::process_with_frame_instrument) (`patch_gain`) or
    /// [`process_with_frame`](Self::process_with_frame) at a gain of 1, with `host` between the
    /// voices and the effects. A host that adds nothing changes no sample.
    pub fn process_with_frame_between(
        &mut self,
        frame: &AutomationFrame,
        patch_gain: bool,
        host: &mut dyn BetweenVoices,
        output_left: &mut [f32],
        output_right: &mut [f32],
    ) {
        self.take_beat(frame);
        self.process_audio_internal(
            frame.gates(),
            frame.frequencies(),
            frame.gains(),
            self.frame_gain_lanes(frame),
            frame.velocities(),
            frame.macro_buffers(),
            frame.macro_buffer_len(),
            1.0,
            patch_gain,
            Some(host),
            output_left,
            output_right,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch_edit::PatchDoc;

    const BLOCK: usize = 128;

    #[derive(Default)]
    struct Host {
        heard: Vec<(usize, Vec<f32>)>,
        adds: f32,
    }

    impl BetweenVoices for Host {
        fn heard(&mut self, voice: usize, left: &[f32], right: &[f32]) {
            assert_eq!(left.len(), right.len());
            self.heard.push((voice, left.to_vec()));
        }

        fn add(&mut self, left: &mut [f32], _right: &mut [f32]) {
            left.iter_mut().for_each(|x| *x += self.adds);
        }
    }

    fn play(host: Option<&mut Host>, blocks: usize) -> Vec<f32> {
        crate::seed::with_deterministic(7, || {
            let mut patch = PatchDoc::new("test").into_value();
            patch["synthState"]["effectChain"] = serde_json::json!([]);
            let mut engine = AudioEngine::new_empty(48_000.0, 1, BLOCK);
            engine
                .init_with_patch_voices(&patch.to_string(), 2)
                .unwrap();
            let mut frame = AutomationFrame::with_dimensions(2, MACRO_COUNT, BLOCK);
            frame.enable_gain_lanes();
            frame.set_voice_values(1, 1.0, 220.0, 1.0, 1.0);
            frame.gain_lane_mut(1).fill(0.5);
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            let mut out = Vec::new();
            let mut host = host;
            for _ in 0..blocks {
                match host.as_deref_mut() {
                    Some(host) => engine
                        .process_with_frame_between(&frame, false, host, &mut left, &mut right),
                    None => engine.process_with_frame(&frame, 1.0, &mut left, &mut right),
                }
                out.extend_from_slice(&left);
            }
            out
        })
    }

    #[test]
    fn a_host_hears_each_voice_before_its_gain_and_changes_nothing() {
        let plain = play(None, 20);
        assert!(plain.iter().any(|x| x.abs() > 1e-3));
        let mut host = Host::default();
        assert_eq!(play(Some(&mut host), 20), plain);
        assert_eq!(host.heard.len(), 20);
        for ((voice, heard), plain) in host.heard.iter().zip(plain.chunks(BLOCK)) {
            assert_eq!(*voice, 1);
            assert!(heard.iter().zip(plain).all(|(x, y)| x * 0.5 == *y));
        }
    }

    #[test]
    fn what_a_host_adds_is_heard() {
        let plain = play(None, 4);
        let mut host = Host {
            adds: 0.25,
            ..Host::default()
        };
        let added = play(Some(&mut host), 4);
        assert!(added
            .iter()
            .zip(&plain)
            .all(|(a, b)| (a - b - 0.25).abs() < 1e-6));
    }
}
