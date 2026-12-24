//! What the native song's voice bank sounds like: pitch, the gate gap between
//! notes, the pulse of a stolen voice, tracks that share a note, glides, pan and
//! macros, the slot volume, mute and solo fades, an engine that goes to sleep
//! without losing an echo, and bit-identical renders. The bank is driven with
//! the sequencer's commands directly, so each test says exactly what the bank
//! was told; `native_bank.rs` is where it is driven by the sequencer and held
//! against the DAW.

#![cfg(feature = "songs")]

use std::sync::Arc;

use cubed_dsp::live::ParamEdit;
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::traits::PortId;
use cubed_mixer::songs::{BankSlot, LaneKind, NativeBuild, VoiceBank};
use cubed_tracker::native::{
    InterpKind, MacroGlide, NativeCommand, NativeCtx, PitchEnd, VolumeEnd,
};
use serde_json::{json, Value};

const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;

// ---- patches ---------------------------------------------------------------

const GLOBAL_FREQUENCY: &str = "00000000-0000-4000-8000-000000000001";
const GLIDE: &str = "00000000-0000-4000-8000-000000000002";
const GLOBAL_VELOCITY: &str = "00000000-0000-4000-8000-000000000003";
const GATE_MIXER: &str = "00000000-0000-4000-8000-000000000004";
const MIXER: &str = "00000000-0000-4000-8000-000000000005";
const OSCILLATOR: &str = "00000000-0000-4000-8000-000000000006";
const ENVELOPE: &str = "00000000-0000-4000-8000-000000000007";
const FILTER: &str = "00000000-0000-4000-8000-000000000008";

fn connection(from: &str, to: &str, target: u32, amount: f64, modulation: i32) -> Value {
    json!({
        "fromId": from, "toId": to, "target": target, "amount": amount,
        "modulationType": modulation, "modulationTransformation": 0,
    })
}

/// A plain patch: one saw (or sine) oscillator through a filter to the voice mixer
/// under an amp envelope; `voices` voices, no effects, a 5 ms attack, a 100 ms release.
fn patch(voices: usize, waveform: i32) -> Value {
    let node = |id: &str, kind: &str, name: &str| json!({"id": id, "type": kind, "name": name});
    json!({
        "metadata": {"id": "test", "name": "Test", "version": 1},
        "synthState": {
            "layout": {
                "voiceCount": voices,
                "canonicalVoice": {
                    "id": 0,
                    "nodes": {
                        "global_frequency": [node(GLOBAL_FREQUENCY, "global_frequency", "Global Frequency")],
                        "glide": [node(GLIDE, "glide", "Glide")],
                        "global_velocity": [node(GLOBAL_VELOCITY, "global_velocity", "Global Velocity")],
                        "gatemixer": [node(GATE_MIXER, "gatemixer", "Gate Mixer")],
                        "mixer": [node(MIXER, "mixer", "Mixer")],
                        "oscillator": [node(OSCILLATOR, "oscillator", "Oscillator")],
                        "filter": [node(FILTER, "filter", "Filter")],
                        "envelope": [node(ENVELOPE, "envelope", "Amp Envelope")],
                    },
                    "connections": [
                        connection(GATE_MIXER, GLIDE, 26, 1.0, 2),
                        connection(GLOBAL_FREQUENCY, GLIDE, 0, 1.0, 2),
                        connection(GATE_MIXER, ENVELOPE, 26, 1.0, 2),
                        connection(GLIDE, FILTER, 9, 1.0, 2),
                        connection(GLIDE, OSCILLATOR, 9, 1.0, 2),
                        connection(OSCILLATOR, FILTER, 0, 1.0, 2),
                        connection(FILTER, MIXER, 0, 1.0, 2),
                        connection(ENVELOPE, MIXER, 17, 1.0, 0),
                    ],
                },
                "globalNodes": {},
            },
            "oscillators": {OSCILLATOR: {
                "id": OSCILLATOR, "phase_mod_amount": 0, "freq_mod_amount": 0,
                "detune_oct": 0, "detune_semi": 0, "detune_cents": 0, "detune": 0,
                "hard_sync": false, "gain": 0.8, "feedback_amount": 0, "waveform": waveform,
                "active": true, "unison_voices": 1, "spread": 0, "wave_index": 0,
            }},
            "filters": {FILTER: {
                "id": FILTER, "cutoff": 8000, "resonance": 0.2, "keytracking": 0,
                "comb_frequency": 220, "comb_dampening": 0.5, "oversampling": 0, "gain": 0.5,
                "filter_type": 0, "filter_slope": 0, "active": true,
            }},
            "envelopes": {ENVELOPE: {
                "id": ENVELOPE, "attack": 0.005, "decay": 0.1, "sustain": 0.7, "release": 0.1,
                "active": true, "attackCurve": 0, "decayCurve": 0, "releaseCurve": 0,
            }},
            "glides": {GLIDE: {"id": GLIDE, "time": 0, "active": false}},
            "velocity": {"sensitivity": 1, "randomize": 0, "active": true},
            "noise": {"noiseType": 0, "cutoff": 1, "gain": 1, "is_enabled": false},
        },
        "audioAssets": {},
    })
}

/// A sine through to the mixer with a very short envelope: a note that is easy
/// to see begin and end, and sounds at the level it is given.
fn click_patch(voices: usize) -> Value {
    let mut p = patch(voices, 0);
    let env = &mut p["synthState"]["envelopes"][ENVELOPE];
    env["attack"] = json!(0.001);
    env["decay"] = json!(0.001);
    env["sustain"] = json!(1.0);
    env["release"] = json!(0.002);
    p
}

fn text(p: &Value) -> Arc<str> {
    Arc::from(p.to_string())
}

fn slot(slot: u8, p: &Value, volume: f32) -> BankSlot {
    BankSlot {
        slot,
        patch: text(p),
        volume,
    }
}

/// The patch with macro 0 routed to the mixer's stereo pan.
fn pan_patch(voices: usize) -> Value {
    let mut doc = PatchDoc::from_value(patch(voices, 0)).unwrap();
    doc.set_macro_route(0, MIXER, PortId::StereoPan, 1.0, 2, 0)
        .unwrap();
    doc.into_value()
}

/// The patch with macro 0 as the voice's gain (closed at 0), open to start with.
fn macro_gain_patch(voices: usize) -> Value {
    let mut doc = PatchDoc::from_value(patch(voices, 0)).unwrap();
    doc.set_macro_route(0, MIXER, PortId::GainMod, 1.0, 0, 0)
        .unwrap();
    doc.set_macro_value(0, 1.0).unwrap();
    doc.into_value()
}

// ---- the rig ---------------------------------------------------------------

/// A bank and the sequencer's part played by the test.
struct Rig {
    bank: VoiceBank,
    head: u64,
}

fn ctx(slot: u8, track: usize, t: f64) -> NativeCtx {
    NativeCtx {
        time: t,
        order: 0,
        pattern: 0,
        row: 0,
        track,
        instrument: slot,
        tick_seconds: 0.02,
    }
}

impl Rig {
    fn new(slots: &[BankSlot]) -> Rig {
        Rig::with_build(slots, &NativeBuild::default())
    }

    fn with_build(slots: &[BankSlot], build: &NativeBuild) -> Rig {
        Rig {
            bank: VoiceBank::build(slots, RATE, build).unwrap(),
            head: 0,
        }
    }

    fn cmd(&mut self, slot: u8, track: usize, t: f64, command: NativeCommand) {
        self.bank.command(self.head, &ctx(slot, track, t), &command);
    }

    fn note(&mut self, slot: u8, track: usize, t: f64, hz: f64, velocity: u8) {
        self.cmd(
            slot,
            track,
            t,
            NativeCommand::NoteOn {
                midi: 69.0,
                velocity,
                frequency: hz,
                pan: None,
                offset: None,
            },
        );
    }

    fn off(&mut self, slot: u8, track: usize, t: f64) {
        self.cmd(slot, track, t, NativeCommand::NoteOff { midi: None });
    }

    fn pitch(&mut self, slot: u8, track: usize, t: f64, hz: f64, end: PitchEnd) {
        self.cmd(
            slot,
            track,
            t,
            NativeCommand::Pitch {
                frequency: hz,
                source: None,
                end,
            },
        );
    }

    /// Renders `frames` frames (a multiple of 128) from where the rig is.
    fn render(&mut self, frames: usize) -> (Vec<f32>, Vec<f32>) {
        assert_eq!(frames % BLOCK, 0);
        let (mut left, mut right) = (Vec::new(), Vec::new());
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        for _ in 0..frames / BLOCK {
            self.bank.render_block(self.head, &mut l, &mut r);
            self.head += BLOCK as u64;
            left.extend_from_slice(&l);
            right.extend_from_slice(&r);
        }
        (left, right)
    }

    /// Renders blocks until the head is at `frame` or past it (the left channel).
    fn run_to(&mut self, frame: u64) -> Vec<f32> {
        let mut out = Vec::new();
        let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
        while self.head < frame {
            self.bank.render_block(self.head, &mut l, &mut r);
            self.head += BLOCK as u64;
            out.extend_from_slice(&l);
        }
        out
    }

    /// The gate lane's waiting events of a voice, as `(frame, value)`.
    fn gate(&self, slot: u8, voice: usize) -> Vec<(u64, f32)> {
        self.bank
            .voice_events(slot, voice, LaneKind::Gate)
            .iter()
            .map(|e| (e.frame, e.value))
            .collect()
    }

    /// Renders up to `seconds` of song time.
    fn render_until(&mut self, seconds: f64) -> (Vec<f32>, Vec<f32>) {
        let frames = (seconds * RATE as f64) as usize / BLOCK * BLOCK;
        let todo = frames.saturating_sub(self.head as usize);
        self.render(todo)
    }
}

// ---- measuring -------------------------------------------------------------

fn at(seconds: f64) -> usize {
    (seconds * RATE as f64).round() as usize
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

/// Upward zero crossings: how many periods of a clean tone the samples hold.
fn crossings(x: &[f32]) -> usize {
    x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count()
}

fn hz_of(x: &[f32], from: f64, to: f64) -> f64 {
    crossings(&x[at(from)..at(to)]) as f64 / (to - from)
}

fn bits(x: &[f32]) -> Vec<u32> {
    x.iter().map(|s| s.to_bits()).collect()
}

// ============================================================================
// Pitch
// ============================================================================

#[test]
fn a_plain_saw_plays_the_frequency_it_is_told() {
    // PatchDoc::new's patch with a saw: the lane carries the frequency to the
    // oscillator and the zero crossings count it back.
    let mut doc = PatchDoc::new("saw");
    let osc = doc
        .nodes()
        .into_iter()
        .find(|n| n.type_name == "oscillator")
        .unwrap()
        .id;
    doc.set_param(&osc, "waveform", &json!(2)).unwrap();
    for hz in [110.0, 220.0, 440.0, 880.0] {
        let mut rig = Rig::new(&[slot(1, doc.value(), 1.0)]);
        rig.note(1, 0, 0.0, hz, 127);
        let (l, _) = rig.render_until(0.6);
        let measured = hz_of(&l, 0.2, 0.6);
        assert!(
            (measured - hz).abs() < hz * 0.02 + 2.5,
            "{hz} Hz played as {measured} Hz"
        );
    }
}

#[test]
fn the_frequency_is_the_one_in_the_command_not_the_note_number() {
    // The DAW's bank plays `frequency`: a command that says MIDI 69 and 523.25 Hz
    // sounds at 523.25 Hz.
    let mut rig = Rig::new(&[slot(1, &patch(2, 0), 1.0)]);
    rig.note(1, 0, 0.0, 523.25, 127);
    let (l, _) = rig.render_until(0.6);
    assert!((hz_of(&l, 0.2, 0.6) - 523.25).abs() < 4.0);
}

#[test]
fn a_pitch_slide_runs_exponentially_from_where_the_pitch_is_to_its_end() {
    let mut rig = Rig::new(&[slot(1, &patch(2, 0), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    // An octave up between 0.2 s and 0.7 s: the DAW's one ramp for a row of 1xx.
    rig.pitch(1, 0, 0.2, 440.0, PitchEnd::Step);
    rig.pitch(1, 0, 0.2, 880.0, PitchEnd::Exponential { until: 0.7 });
    let (l, _) = rig.render_until(1.0);
    for (t0, t1) in [
        (0.1, 0.19),
        (0.3, 0.4),
        (0.45, 0.55),
        (0.6, 0.69),
        (0.8, 0.95),
    ] {
        let mid = (t0 + t1) / 2.0;
        let expected = 440.0 * 2f64.powf(((mid - 0.2) / 0.5f64).clamp(0.0, 1.0));
        let measured = hz_of(&l, t0, t1);
        assert!(
            (measured - expected).abs() < expected * 0.04 + 8.0,
            "at {mid} s: {measured} Hz, expected {expected} Hz"
        );
    }
}

#[test]
fn vibrato_steps_move_the_pitch_between_the_values_they_say() {
    // A vibrato is a pitch command per tick: here 20 ms of 440 and 20 ms of 494.
    let mut rig = Rig::new(&[slot(1, &patch(2, 0), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    for k in 1..30 {
        let hz = if k % 2 == 0 { 440.0 } else { 494.0 };
        rig.pitch(1, 0, 0.02 * k as f64, hz, PitchEnd::Step);
    }
    let (l, _) = rig.render_until(0.6);
    let low = hz_of(&l, 0.24, 0.26);
    let high = hz_of(&l, 0.26, 0.28);
    assert!((low - 440.0).abs() < 60.0, "{low}");
    assert!((high - 494.0).abs() < 60.0, "{high}");
    // Over a whole cycle of the vibrato the mean is the mean of the two.
    let mean = hz_of(&l, 0.2, 0.52);
    assert!((mean - 467.0).abs() < 8.0, "{mean}");
}

#[test]
fn a_pitch_below_20_hz_is_20_hz() {
    let mut rig = Rig::new(&[slot(1, &patch(2, 0), 1.0)]);
    rig.note(1, 0, 0.0, 3.0, 127);
    assert_eq!(
        rig.bank.voice_events(1, 0, LaneKind::Pitch)[0].value,
        20.0,
        "the lane holds 20 Hz"
    );
    let (l, _) = rig.render_until(1.2);
    let hz = hz_of(&l, 0.2, 1.2);
    assert!((hz - 20.0).abs() < 2.5, "{hz}");
    // The DAW's 0 Hz arpeggio step is the same 20 Hz.
    rig.pitch(1, 0, 1.3, 0.0, PitchEnd::Step);
    assert_eq!(rig.bank.voice_events(1, 0, LaneKind::Pitch)[0].value, 20.0);
}

#[test]
fn the_first_note_of_a_voice_starts_from_silence_as_every_note_does() {
    // The warm-up that makes the engine allocate everything it needs leaves the
    // voices' envelopes where it found them: a long release, a short attack, and
    // the first note still rises from nothing (a warm-up that held its gate for
    // four blocks started this note at two thirds of its level).
    let mut p = patch(1, 0);
    p["synthState"]["envelopes"][ENVELOPE]["attack"] = json!(0.02);
    p["synthState"]["envelopes"][ENVELOPE]["release"] = json!(0.6);
    p["synthState"]["envelopes"][ENVELOPE]["sustain"] = json!(1.0);
    let mut rig = Rig::new(&[slot(1, &p, 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 64);
    let (l, _) = rig.render_until(0.2);
    let first = rms(&l[..at(0.003)]);
    let steady = rms(&l[at(0.1)..at(0.2)]);
    assert!(steady > 0.05, "{steady}");
    assert!(first < 0.3 * steady, "{first} against {steady}");
}

// ============================================================================
// Gates
// ============================================================================

/// The build strikes every voice to warm it up. If their releases then ran on, a song's first seconds
/// would cost as much as all its voices at once, and it would stutter where it only just fits.
#[test]
fn no_voice_runs_until_a_note_plays_it() {
    let mut p = patch(8, 1);
    p["synthState"]["envelopes"][ENVELOPE]["release"] = json!(3.0);
    let slots = [slot(1, &p, 1.0), slot(2, &p, 1.0)];
    let mut bank = VoiceBank::build(&slots, RATE, &NativeBuild::default()).unwrap();
    assert_eq!([1, 2].map(|s| bank.running_voices(s)), [Some(0); 2]);
    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
    bank.restart(0);
    bank.render_block(0, &mut left, &mut right);
    assert_eq!([1, 2].map(|s| bank.running_voices(s)), [Some(0); 2]);
}

#[test]
fn a_one_voice_instrument_drops_its_gate_before_the_next_note() {
    let mut rig = Rig::new(&[slot(1, &click_patch(1), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 64);
    rig.note(1, 0, 0.5, 660.0, 64);
    let gate: Vec<(u64, f32)> = rig
        .bank
        .voice_events(1, 0, LaneKind::Gate)
        .iter()
        .map(|e| (e.frame, e.value))
        .collect();
    // On at 0; off 5 ms before the second note (240 frames at 48 kHz); on at 0.5 s.
    assert_eq!(gate, [(0, 1.0), (24_000 - 240, 0.0), (24_000, 1.0)]);

    let (l, _) = rig.render_until(0.8);
    let before = rms(&l[at(0.45)..at(0.49)]);
    // The envelope's 2 ms release is over by 0.4986 s; the new note's 1 ms attack
    // has not begun before 0.5 s.
    let gap = rms(&l[at(0.4986)..at(0.4999)]);
    let after = rms(&l[at(0.52)..at(0.56)]);
    assert!(before > 0.05 && after > 0.05, "{before} {after}");
    assert!(gap < 0.01 * before, "the gap is silent: {gap} vs {before}");
}

#[test]
fn a_note_that_arrives_late_still_retriggers_the_voice_its_track_held() {
    // The sequencer runs ahead of the block so a note never arrives with less
    // than a gate lead to spare; if one does (it starts at the block's first
    // frame) there is no room to drop the gate before it, and the gate is pulsed.
    let mut rig = Rig::new(&[slot(1, &click_patch(1), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 64);
    rig.render_until(0.1);
    let head = rig.head;
    rig.note(1, 0, head as f64 / RATE as f64, 660.0, 64);
    let record = rig.bank.last_note().unwrap();
    assert!(record.pulse && !record.stolen_held, "{record:?}");
    let gate: Vec<(u64, f32)> = rig
        .bank
        .voice_events(1, 0, LaneKind::Gate)
        .iter()
        .map(|e| (e.frame, e.value))
        .collect();
    assert_eq!(gate, [(head, 0.0), (head + 240, 1.0)]);
}

#[test]
fn a_voice_that_is_taken_while_held_pulses_its_gate() {
    // One voice, two tracks: track 1's note takes the voice track 0 still holds.
    let mut rig = Rig::new(&[slot(1, &click_patch(1), 1.0)]);
    rig.note(1, 0, 0.1, 440.0, 64);
    rig.note(1, 1, 0.3, 660.0, 64);
    let record = rig.bank.last_note().unwrap();
    assert!(record.stolen_held && record.pulse, "{record:?}");
    let gate: Vec<(u64, f32)> = rig
        .bank
        .voice_events(1, 0, LaneKind::Gate)
        .iter()
        .map(|e| (e.frame, e.value))
        .collect();
    // Down at the note, up one gate lead (5 ms) later.
    assert_eq!(gate, [(4_800, 1.0), (14_400, 0.0), (14_640, 1.0)]);
    let (l, _) = rig.render_until(0.5);
    let before = rms(&l[at(0.25)..at(0.29)]);
    // Down at 0.3 s, up at 0.305: silent in between (the 2 ms release is over).
    let pulse = rms(&l[at(0.3036)..at(0.3049)]);
    let after = rms(&l[at(0.32)..at(0.36)]);
    assert!(before > 0.05 && after > 0.05);
    assert!(pulse < 0.01 * before, "{pulse} vs {before}");
}

#[test]
fn a_mono_instrument_with_a_glide_keeps_its_gate_through_the_next_note() {
    let mut p = click_patch(1);
    p["synthState"]["glides"][GLIDE] = json!({"id": GLIDE, "time": 0.1, "active": true});
    let mut rig = Rig::new(&[slot(1, &p, 1.0)]);
    // Track 1 takes the voice track 0 holds: legato, no pulse. (The same track
    // starting its next note still drops the gate: its owner path is not skipped.)
    rig.note(1, 0, 0.1, 440.0, 127);
    rig.note(1, 1, 0.3, 660.0, 127);
    let gate: Vec<(u64, f32)> = rig
        .bank
        .voice_events(1, 0, LaneKind::Gate)
        .iter()
        .map(|e| (e.frame, e.value))
        .collect();
    assert_eq!(
        gate,
        [(4_800, 1.0), (14_400, 1.0)],
        "legato: no gap, no pulse"
    );
    assert!(!rig.bank.last_note().unwrap().pulse);
}

#[test]
fn two_tracks_on_one_note_do_not_release_each_other() {
    let mut rig = Rig::new(&[slot(1, &click_patch(8), 1.0)]);
    rig.note(1, 0, 0.1, 440.0, 40);
    rig.note(1, 1, 0.1, 440.0, 40);
    let a = rig.bank.owner_of(0).unwrap();
    let b = rig.bank.owner_of(1).unwrap();
    assert_ne!(a.1, b.1, "each track has a voice of its own");
    rig.off(1, 0, 0.4);
    let (l, _) = rig.render_until(0.8);
    let peaks = rig.bank.track_peaks();
    assert!(peaks[0] < 1e-3, "track 0 has been released: {}", peaks[0]);
    assert!(peaks[1] > 0.05, "track 1 plays on: {}", peaks[1]);
    // Two voices of one pitch are twice as loud as one, then one.
    let both = rms(&l[at(0.2)..at(0.35)]);
    let one = rms(&l[at(0.5)..at(0.7)]);
    assert!((both / one - 2.0).abs() < 0.25, "{both} {one}");
}

#[test]
fn a_key_off_releases_the_voice_the_track_owns_whatever_the_row_names() {
    // Track 0 plays instrument 1 and then instrument 2; the key-off row names
    // instrument 1 but it is instrument 2's voice that is released.
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0), slot(2, &click_patch(2), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.note(2, 0, 0.1, 550.0, 127);
    assert_eq!(rig.bank.owner_of(0).map(|o| o.0), Some(2));
    rig.off(1, 0, 0.3);
    assert_eq!(rig.bank.owner_of(0), None);
    let gate2 = rig.bank.voice_events(2, 0, LaneKind::Gate);
    assert_eq!(
        gate2.last().map(|e| (e.frame, e.value)),
        Some((14_400, 0.0))
    );
    // Instrument 1's voice was released 5 ms before instrument 2's note.
    let gate1 = rig.bank.voice_events(1, 0, LaneKind::Gate);
    assert_eq!(
        gate1.last().map(|e| (e.frame, e.value)),
        Some((4_800 - 240, 0.0))
    );
}

#[test]
fn a_key_off_nobody_owns_is_ignored() {
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0)]);
    rig.off(1, 3, 0.1);
    rig.off(1, 0, 0.2);
    assert!(rig.bank.voice_events(1, 0, LaneKind::Gate).is_empty());
    assert!(rig.bank.voice_events(1, 1, LaneKind::Gate).is_empty());
    // Two key-offs in a row, after a note: the second is a no-op (the DAW erases
    // everything the instrument has scheduled).
    rig.note(1, 0, 0.3, 440.0, 127);
    rig.note(1, 1, 0.4, 440.0, 127);
    rig.off(1, 0, 0.5);
    rig.off(1, 0, 0.5);
    assert_eq!(rig.bank.voice_events(1, 1, LaneKind::Gate).len(), 1);
}

#[test]
fn a_stolen_voice_keeps_its_old_track_as_owner_as_the_daw_does() {
    // A mono instrument and three tracks: tracks 1 and 2 take the voice track 0
    // holds. Track 0 is still its "owner": its next key-off releases the voice
    // while it plays track 2's note. (The DAW's TrackVoiceRegistry does the same;
    // songs written there were tuned to it.)
    let mut rig = Rig::new(&[slot(1, &click_patch(1), 1.0)]);
    rig.note(1, 0, 0.1, 440.0, 127);
    rig.note(1, 1, 0.2, 550.0, 127);
    rig.note(1, 2, 0.3, 660.0, 127);
    assert_eq!(rig.bank.owner_of(0), Some((1, 0)), "still its owner");
    assert_eq!(
        rig.bank.last_voice_of(1, 0),
        None,
        "but no longer its voice"
    );
    // Its pitch command goes nowhere.
    rig.pitch(1, 0, 0.35, 880.0, PitchEnd::Step);
    assert_eq!(
        rig.bank
            .voice_events(1, 0, LaneKind::Pitch)
            .last()
            .unwrap()
            .value,
        660.0
    );
    rig.off(1, 0, 0.4);
    let gate = rig.bank.voice_events(1, 0, LaneKind::Gate);
    assert_eq!(gate.last().map(|e| (e.frame, e.value)), Some((19_200, 0.0)));
}

// ============================================================================
// Pan, macros
// ============================================================================

#[test]
fn pan_is_macro_0_of_the_voice_and_moves_the_sound_between_the_speakers() {
    let levels = |pan: f64| {
        let mut rig = Rig::new(&[slot(1, &pan_patch(2), 1.0)]);
        rig.note(1, 0, 0.0, 330.0, 127);
        rig.cmd(1, 0, 0.0, NativeCommand::Pan { pan });
        let (l, r) = rig.render_until(0.4);
        (rms(&l[at(0.15)..at(0.4)]), rms(&r[at(0.15)..at(0.4)]))
    };
    let (ll, lr) = levels(-1.0);
    let (rl, rr) = levels(1.0);
    assert!(ll > 8.0 * lr, "hard left: {ll} {lr}");
    assert!(rr > 8.0 * rl, "hard right: {rl} {rr}");
    let (cl, cr) = levels(0.0);
    assert!((cl / cr - 1.0).abs() < 0.2, "the middle: {cl} {cr}");
}

#[test]
fn an_instrument_macro_reaches_every_voice() {
    let mut rig = Rig::new(&[slot(1, &macro_gain_patch(4), 1.0)]);
    for (track, hz) in [(0, 220.0), (1, 330.0), (2, 440.0)] {
        rig.note(1, track, 0.0, hz, 127);
    }
    // Macro 0 closes every voice at 0.3 s, opens them at 0.6 s.
    for (t, v) in [(0.3, 0.0), (0.6, 1.0)] {
        rig.cmd(
            1,
            0,
            t,
            NativeCommand::Macro {
                index: 0,
                value: v,
                ramp: None,
            },
        );
    }
    rig.render_until(0.25);
    let open: Vec<f32> = rig.bank.track_peaks()[..3].to_vec();
    assert!(open.iter().all(|&p| p > 0.03), "{open:?}");
    rig.render_until(0.45);
    let closed: Vec<f32> = rig.bank.track_peaks()[..3].to_vec();
    assert!(closed.iter().all(|&p| p < 1e-3), "{closed:?}");
    // The preview voice is an instrument voice too.
    assert!(rig.bank.preview_on(rig.head, 1, 69, 0.5, 0));
    rig.render(BLOCK * 40);
    assert!(
        rig.bank.preview_peak() < 1e-3,
        "{}",
        rig.bank.preview_peak()
    );
    rig.render_until(0.75);
    let reopened: Vec<f32> = rig.bank.track_peaks()[..3].to_vec();
    assert!(reopened.iter().all(|&p| p > 0.03), "{reopened:?}");
}

#[test]
fn a_macro_glide_ends_at_its_target_on_every_voice() {
    let mut rig = Rig::new(&[slot(1, &macro_gain_patch(4), 1.0)]);
    rig.note(1, 0, 0.0, 330.0, 127);
    rig.cmd(
        1,
        0,
        0.1,
        NativeCommand::Macro {
            index: 0,
            value: 1.0,
            ramp: Some(MacroGlide {
                target: 0.0,
                until: 0.6,
                kind: InterpKind::Linear,
            }),
        },
    );
    let (l, _) = rig.render_until(0.8);
    let early = rms(&l[at(0.2)..at(0.25)]);
    let middle = rms(&l[at(0.33)..at(0.38)]);
    let late = rms(&l[at(0.65)..at(0.75)]);
    assert!(
        early > middle && middle > 3.0 * late.max(1e-6),
        "{early} {middle} {late}"
    );
    assert!(late < 1e-3, "{late}");
}

// ============================================================================
// Levels
// ============================================================================

#[test]
fn the_slot_volume_scales_every_voice_and_follows_edits() {
    let level = |volume: f32| {
        let mut rig = Rig::new(&[slot(1, &click_patch(2), volume)]);
        rig.note(1, 0, 0.0, 440.0, 40);
        let (l, _) = rig.render_until(0.4);
        rms(&l[at(0.1)..at(0.4)])
    };
    let full = level(1.0);
    assert!((level(0.5) / full - 0.5).abs() < 0.03);
    // 40/127 * 2 is still under full scale: twice as loud.
    assert!((level(2.0) / full - 2.0).abs() < 0.06);

    // `min(1, level * volume)`: a loud note under a big volume is held at 1.
    let mut loud = Rig::new(&[slot(1, &click_patch(2), 2.0)]);
    loud.note(1, 0, 0.0, 440.0, 127);
    let (a, _) = loud.render_until(0.3);
    let mut plain = Rig::new(&[slot(1, &click_patch(2), 1.0)]);
    plain.note(1, 0, 0.0, 440.0, 127);
    let (b, _) = plain.render_until(0.3);
    assert!((rms(&a[at(0.1)..]) / rms(&b[at(0.1)..]) - 1.0).abs() < 0.01);

    // An edit (SongControl::SetPatchParam) is heard at once and glides.
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 60);
    rig.render_until(0.2);
    let was = rms(&rig.render_until(0.3).0);
    rig.bank
        .edit_param(rig.head, 1, ParamEdit::gain(0.0))
        .unwrap();
    let (l, _) = rig.render_until(0.45);
    assert!(was > 0.05);
    assert!(
        rms(&l[at(0.35) - at(0.3)..]) < 1e-3,
        "{}",
        rms(&l[at(0.35) - at(0.3)..])
    );
    assert_eq!(rig.bank.slot_volume(1), Some(0.0));
    rig.bank
        .edit_param(rig.head, 1, ParamEdit::gain(3.0))
        .unwrap();
    assert_eq!(rig.bank.slot_volume(1), Some(2.0), "held to 0..2");
}

#[test]
fn a_patch_edit_reaches_every_voice_of_the_instrument() {
    // `SongControl::SetPatchParam` with a node and a parameter is the engine's own
    // edit: the oscillator's gain, on every voice of the instrument.
    let mut doc = PatchDoc::from_value(click_patch(2)).unwrap();
    let edit = doc
        .set_param(OSCILLATOR, "gain", &json!(0.2))
        .unwrap()
        .edit
        .unwrap();
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 40);
    rig.note(1, 1, 0.0, 660.0, 40);
    let (l, _) = rig.render_until(0.3);
    let before = rms(&l[at(0.1)..]);
    rig.bank.edit_param(rig.head, 1, edit).unwrap();
    rig.render_until(0.6);
    let (l, _) = rig.render_until(0.9);
    let after = rms(&l[at(0.1)..]);
    assert!((after / before - 0.25).abs() < 0.05, "{after} {before}");
    // A node the instrument does not have, and a slot it does not have, are refused.
    assert!(rig
        .bank
        .edit_param(rig.head, 1, ParamEdit::new(77, 0, 1.0))
        .is_err());
    assert!(rig
        .bank
        .edit_param(rig.head, 9, ParamEdit::gain(1.0))
        .is_err());
}

#[test]
fn a_macro_edit_moves_every_voice_and_is_where_a_restart_goes_back_to() {
    let mut rig = Rig::new(&[slot(1, &macro_gain_patch(3), 1.0)]);
    rig.note(1, 0, 0.0, 330.0, 40);
    rig.note(1, 1, 0.0, 440.0, 40);
    rig.render_until(0.2);
    let open = rig.bank.track_peaks()[0];
    assert!(open > 0.01);
    rig.bank
        .edit_param(rig.head, 1, ParamEdit::macro_value(0, 0.0))
        .unwrap();
    rig.render_until(0.3);
    assert!(rig.bank.track_peaks()[0] < 1e-3 && rig.bank.track_peaks()[1] < 1e-3);
    // The edited value is the macro's base now: a restart keeps it closed.
    rig.bank.restart(rig.head);
    rig.note(1, 2, 0.35, 330.0, 40);
    rig.render_until(0.5);
    assert!(rig.bank.track_peaks()[2] < 1e-3);
}

#[test]
fn a_command_for_the_wrong_instrument_goes_nowhere() {
    // The track's voice is on instrument 1; a pitch command whose row names
    // instrument 2 has no voice of the track on 2: dropped, as the DAW drops it.
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0), slot(2, &click_patch(2), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 64);
    rig.pitch(2, 0, 0.1, 880.0, PitchEnd::Step);
    rig.cmd(
        2,
        0,
        0.1,
        NativeCommand::Volume {
            volume: 0.1,
            end: VolumeEnd::Step,
        },
    );
    rig.cmd(2, 0, 0.1, NativeCommand::Pan { pan: 1.0 });
    assert_eq!(rig.bank.voice_events(1, 0, LaneKind::Pitch).len(), 1);
    assert_eq!(rig.bank.voice_events(1, 0, LaneKind::Gain).len(), 1);
    assert!(rig.bank.voice_events(1, 0, LaneKind::Macro(0)).is_empty());
    assert!(rig.bank.voice_events(2, 0, LaneKind::Pitch).is_empty());
    // An instrument id no slot has, a slot with no engine, a track past 32: dropped.
    rig.pitch(0, 0, 0.1, 880.0, PitchEnd::Step);
    rig.pitch(3, 0, 0.1, 880.0, PitchEnd::Step);
    rig.pitch(1, 32, 0.1, 880.0, PitchEnd::Step);
    rig.note(3, 0, 0.1, 880.0, 64);
    rig.note(1, 40, 0.1, 880.0, 64);
    assert_eq!(rig.bank.voice_events(1, 0, LaneKind::Pitch).len(), 1);
    assert_eq!(rig.bank.notes_started(), 1);
}

#[test]
fn the_bank_works_at_44100_hz() {
    use cubed_mixer::songs::{gate_lead_frames, lead_frames, ramp_anchor_frames};
    // 5 ms is 220.5 frames: the gate lead is 221; the look-ahead is 20 ms.
    assert_eq!(gate_lead_frames(44_100.0), 221);
    assert_eq!(lead_frames(44_100.0), 882);
    assert_eq!(ramp_anchor_frames(44_100.0), 4_410);
    assert_eq!(
        (gate_lead_frames(48_000.0), lead_frames(48_000.0)),
        (240, 960)
    );
    assert_eq!(gate_lead_frames(22_050.0), 128, "never below one block");
    let mut bank = VoiceBank::build(
        &[slot(1, &patch(2, 0), 1.0)],
        44_100.0,
        &NativeBuild::default(),
    )
    .unwrap();
    bank.command(
        0,
        &ctx(1, 0, 0.0),
        &NativeCommand::NoteOn {
            midi: 69.0,
            velocity: 100,
            frequency: 441.0,
            pan: None,
            offset: None,
        },
    );
    let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
    let mut out = Vec::new();
    for b in 0..(44_100 / BLOCK) {
        bank.render_block((b * BLOCK) as u64, &mut l, &mut r);
        out.extend_from_slice(&l);
    }
    // 441 Hz at 44.1 kHz: 100 samples a period; 0.2 s to 0.9 s is 308 periods.
    let n = crossings(&out[8_820..39_690]);
    assert!((n as i64 - 308).abs() <= 2, "{n}");
}

#[test]
fn an_oversampled_instrument_plays_the_same_song_a_few_frames_later() {
    // A note, a slide and an ending: the lanes are the bank's own, the
    // voices take them at twice and four times the rate.
    let play = |oversampling: u32| {
        let mut p = patch(2, 0);
        p["synthState"]["oversampling"] = json!(oversampling);
        let mut rig = Rig::new(&[slot(1, &p, 0.8)]);
        rig.note(1, 0, 0.0, 220.0, 127);
        rig.pitch(1, 0, 0.2, 440.0, PitchEnd::Exponential { until: 0.3 });
        rig.off(1, 0, 0.4);
        rig.render_until(0.7).0
    };
    let plain = play(1);
    assert!(rms(&plain[at(0.1)..at(0.4)]) > 0.1);
    for (oversampling, late) in [(2, 23), (4, 26)] {
        let over = play(oversampling);
        let error: Vec<f32> = plain
            .iter()
            .zip(&over[late..])
            .map(|(a, b)| a - b)
            .collect();
        // The oscillator starts at a pass of the voice, not at the block's sample:
        // a hair of phase, and the rest is equal.
        let left = rms(&error) / rms(&plain);
        assert!(left < 0.05, "{oversampling}x: {left}");
        assert_eq!(rms(&over[at(0.65)..]), 0.0, "and it ends");
    }
}

#[test]
fn a_volume_command_is_a_step_a_ramp_or_a_glide() {
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 64);
    rig.cmd(
        1,
        0,
        0.1,
        NativeCommand::Volume {
            volume: 0.25,
            end: VolumeEnd::Step,
        },
    );
    rig.cmd(
        1,
        0,
        0.3,
        NativeCommand::Volume {
            volume: 0.0,
            end: VolumeEnd::Linear { until: 0.5 },
        },
    );
    let (l, _) = rig.render_until(0.7);
    let full = rms(&l[at(0.05)..at(0.09)]);
    let half = rms(&l[at(0.15)..at(0.25)]);
    let mid = rms(&l[at(0.38)..at(0.42)]);
    let end = rms(&l[at(0.55)..at(0.65)]);
    assert!((half / full - 0.5).abs() < 0.05, "{half} {full}");
    assert!((mid / half - 0.5).abs() < 0.1, "halfway down: {mid} {half}");
    assert!(end < 1e-3, "{end}");
}

#[test]
fn a_volume_ramp_after_a_long_hold_is_a_step_not_the_daws_unanchored_glide() {
    // The DAW ramps "from the previous event": after 0.9 s of nothing that is a
    // 0.9 s glide from the note's start. The bank starts a ramp where the command
    // is, and one it would only have as a glide from far back is a step.
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.cmd(
        1,
        0,
        0.9,
        NativeCommand::Volume {
            volume: 0.25,
            end: VolumeEnd::FromPrevious,
        },
    );
    let events: Vec<_> = rig
        .bank
        .voice_events(1, 0, LaneKind::Gain)
        .iter()
        .map(|e| (e.frame, e.value, format!("{:?}", e.seg)))
        .collect();
    assert_eq!(
        events,
        [
            (0, 1.0, "Set".to_string()),
            (43_200, 0.25, "Set".to_string())
        ]
    );
    // Within 100 ms of the previous event it is the DAW's ramp.
    rig.cmd(
        1,
        0,
        0.94,
        NativeCommand::Volume {
            volume: 0.5,
            end: VolumeEnd::FromPrevious,
        },
    );
    let last = rig.bank.voice_events(1, 0, LaneKind::Gain).last().unwrap();
    assert_eq!(format!("{:?}", last.seg), "Linear");
}

// ============================================================================
// Mute and solo
// ============================================================================

/// What a voice's capture tap shows, per block, summed over the voices.
fn captured(rig: &mut Rig, frames: usize) -> Vec<f32> {
    let mut out = Vec::new();
    let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
    for _ in 0..frames / BLOCK {
        rig.bank.render_block(rig.head, &mut l, &mut r);
        rig.head += BLOCK as u64;
        let mut sum = [0.0f32; BLOCK];
        rig.bank.for_each_capture(|_, samples| {
            for (s, c) in sum.iter_mut().zip(samples) {
                *s += c;
            }
        });
        out.extend_from_slice(&sum);
    }
    out
}

#[test]
fn muting_fades_a_voice_at_most_one_sixty_fourth_a_sample() {
    // The same notes twice: the reference as it is, the other muted from 0.3 s
    // and heard again from 0.6 s. The voice is captured before its effects, so
    // the ratio of the two captures is the fade.
    // (Three stretches of 0.3 s, a whole number of blocks each.)
    let part = at(0.3) / BLOCK * BLOCK;
    let run = |toggle: bool| {
        let mut rig = Rig::new(&[slot(1, &patch(2, 0), 1.0)]);
        rig.bank.set_capture(true);
        rig.note(1, 0, 0.0, 440.0, 64);
        rig.note(1, 1, 0.0, 660.0, 64);
        let mut out = captured(&mut rig, part);
        if toggle {
            rig.bank.set_audible(!1);
        }
        out.extend(captured(&mut rig, part));
        if toggle {
            rig.bank.set_audible(u32::MAX);
        }
        out.extend(captured(&mut rig, part));
        out
    };
    let reference = run(false);
    let muted = run(true);
    assert_eq!(reference.len(), muted.len());
    assert!(rms(&reference) > 0.05);
    // Before the mute the two are the same bits.
    assert_eq!(bits(&reference[..part]), bits(&muted[..part]));
    // The captures hold two voices; only track 0's fades, so work with the
    // difference: reference - muted is track 0's (440 Hz) voice times (1 - fade).
    let solo = {
        let mut rig = Rig::new(&[slot(1, &patch(2, 0), 1.0)]);
        rig.bank.set_capture(true);
        rig.note(1, 0, 0.0, 440.0, 64);
        captured(&mut rig, 3 * part)
    };
    let mut fade = Vec::new();
    for i in part - 200..3 * part {
        if solo[i].abs() > 0.02 {
            fade.push((i, (reference[i] - muted[i]) / solo[i]));
        }
    }
    // fade[i] is 1 - the fade: 0 while heard, 1 once muted.
    let silent = fade.iter().filter(|(_, f)| (*f - 1.0).abs() < 1e-3).count();
    let heard = fade.iter().filter(|(_, f)| f.abs() < 1e-3).count();
    assert!(silent > 100 && heard > 100, "{silent} {heard}");
    // Consecutive samples of the fade never differ by more than 1/64 (+ the
    // division's rounding): it is a ramp of 64 samples, not a step.
    let mut worst: f32 = 0.0;
    for pair in fade.windows(2) {
        if pair[1].0 == pair[0].0 + 1 {
            worst = worst.max((pair[1].1 - pair[0].1).abs());
        }
    }
    assert!(worst > 0.01, "a fade happened: {worst}");
    assert!(worst <= 1.0 / 64.0 + 1e-3, "{worst}");
}

#[test]
fn a_track_that_is_not_heard_is_silent_from_the_first_sample() {
    // The mask is set before the first block and a note starts at frame 0 on a
    // muted track: nothing of it is ever heard (per-channel solo renders).
    let mut rig = Rig::new(&[slot(1, &patch(2, 0), 1.0)]);
    rig.bank.set_capture(true);
    rig.bank.set_audible(0b10);
    rig.note(1, 0, 0.0, 440.0, 64);
    rig.note(1, 1, 0.0, 660.0, 64);
    let first = rig.render(BLOCK);
    assert!(
        peak(&first.0) > 0.0,
        "track 1 sounds in the very first block"
    );
    assert_eq!(
        rig.bank.track_peaks()[0],
        0.0,
        "track 0 is silent from sample 0"
    );
    assert!(rig.bank.track_peaks()[1] > 0.0);
    let mut seen = 0.0f32;
    for _ in 0..80 {
        rig.render(BLOCK);
        assert_eq!(rig.bank.track_peaks()[0], 0.0, "track 0 never");
        seen = seen.max(rig.bank.track_peaks()[1]);
    }
    assert!(seen > 0.05, "track 1 is heard: {seen}");
}

#[test]
fn a_muted_track_keeps_its_note_and_is_heard_again_where_it_is() {
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.bank.set_audible(0);
    let (l, _) = rig.render_until(0.3);
    assert!(rms(&l[at(0.1)..]) < 1e-6);
    rig.bank.set_audible(u32::MAX);
    let (l, _) = rig.render_until(0.4);
    assert!(rms(&l[at(0.05)..]) > 0.05, "the note is still held");
}

// ============================================================================
// Preview
// ============================================================================

#[test]
fn a_preview_plays_on_its_own_voice_whatever_the_song_does() {
    let mut rig = Rig::new(&[slot(1, &click_patch(1), 1.0)]);
    rig.note(1, 0, 0.0, 220.0, 127);
    rig.bank.set_audible(0);
    rig.render_until(0.1);
    assert!(rig.bank.preview_on(rig.head, 1, 69, 0.5, 0));
    // The song's one voice is muted; the preview voice is not.
    let (l, _) = rig.render_until(0.3);
    let level = rms(&l[at(0.15) - at(0.1)..]);
    assert!(level > 0.02, "{level}");
    assert!(rig.bank.preview_active());
    assert!((hz_of(&l, 0.15 - 0.1, 0.3 - 0.1) - 440.0).abs() < 12.0);
    // The transport does not touch it.
    rig.bank.stop(rig.head);
    let (l, _) = rig.render_until(0.4);
    assert!(rms(&l[at(0.35) - at(0.3)..]) > 0.02);
    rig.bank.preview_off(rig.head);
    rig.render_until(0.6);
    assert!(!rig.bank.preview_active());
    assert!(
        !rig.bank.preview_on(rig.head, 9, 60, 1.0, 0),
        "no engine for slot 9"
    );
}

#[test]
fn a_second_preview_retriggers_the_voice_with_a_pulse() {
    let mut rig = Rig::new(&[slot(1, &click_patch(1), 1.0)]);
    assert!(rig.bank.preview_on(0, 1, 60, 1.0, 0));
    rig.render_until(0.2);
    let head = rig.head;
    assert!(rig.bank.preview_on(head, 1, 64, 1.0, 0));
    let gate: Vec<(u64, f32)> = rig
        .bank
        .voice_events(1, 1, LaneKind::Gate)
        .iter()
        .map(|e| (e.frame, e.value))
        .collect();
    // Down at the new note, up one gate lead later: the envelope starts again.
    assert_eq!(gate, [(head, 0.0), (head + 240, 1.0)]);
    let (l, _) = rig.render_until(0.4);
    assert!(
        rms(&l[at(0.0036)..at(0.0049)]) < 1e-3,
        "silent in the pulse"
    );
    assert!(rms(&l[at(0.05)..at(0.15)]) > 0.05, "and plays after it");
}

#[test]
fn a_retrigger_can_ask_for_more_than_full_scale_and_the_slot_volume_brings_it_back() {
    // The DAW sends a retrigger's velocity as 0..255 and the voice's gain is
    // `min(1, velocity / 127 * slot volume)`: 254 at a slot volume of 0.5 is 1.
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 0.5)]);
    rig.cmd(
        1,
        0,
        0.0,
        NativeCommand::Retrigger {
            midi: 69.0,
            velocity: 254,
            frequency: 440.0,
        },
    );
    let level = rig.bank.voice_events(1, 0, LaneKind::Gain)[0].value;
    assert!((level - 2.0).abs() < 1e-6, "{level}");
    assert_eq!((level * 0.5f32).min(1.0), 1.0);
}

#[test]
fn a_preview_with_a_duration_ends_by_itself() {
    let mut rig = Rig::new(&[slot(1, &click_patch(1), 1.0)]);
    assert!(rig.bank.preview_on(0, 1, 60, 1.0, at(0.2) as u64));
    let (l, _) = rig.render_until(0.5);
    assert!(rms(&l[at(0.1)..at(0.19)]) > 0.05);
    assert!(rms(&l[at(0.25)..at(0.4)]) < 1e-3);
    assert!(!rig.bank.preview_active());
}

// ============================================================================
// Transport
// ============================================================================

#[test]
fn stop_releases_every_voice_and_drops_what_was_scheduled() {
    let mut rig = Rig::new(&[slot(1, &click_patch(4), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.note(1, 1, 0.0, 550.0, 127);
    rig.note(1, 2, 0.5, 660.0, 127);
    rig.render_until(0.1);
    rig.bank.stop(rig.head);
    assert_eq!(rig.bank.owner_of(0), None);
    let (l, _) = rig.render_until(0.8);
    assert!(
        rms(&l[at(0.3) - at(0.1)..]) < 1e-3,
        "the note at 0.5 s never plays"
    );
    // A new note after the stop takes voice 0 again.
    rig.note(1, 0, 0.85, 440.0, 127);
    assert_eq!(rig.bank.last_note().unwrap().voice, 0);
}

#[test]
fn restart_puts_the_macros_and_the_global_volume_back() {
    let mut rig = Rig::new(&[slot(1, &macro_gain_patch(2), 1.0)]);
    rig.cmd(
        1,
        0,
        0.0,
        NativeCommand::Macro {
            index: 0,
            value: 0.0,
            ramp: None,
        },
    );
    rig.bank.global_volume(0, 0.0, 0.25);
    rig.render_until(0.1);
    rig.bank.restart(rig.head);
    rig.note(1, 0, 0.12, 440.0, 127);
    let (l, _) = rig.render_until(0.4);
    // The macro is open again (1.0, the patch's value) and the volume is 1.
    assert!(rms(&l[at(0.25) - at(0.1)..]) > 0.05);
}

#[test]
fn the_song_volume_scales_the_mix() {
    let mut rig = Rig::new(&[slot(1, &click_patch(1), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.bank.global_volume(0, 0.2, 0.5);
    let (l, _) = rig.render_until(0.4);
    let before = rms(&l[at(0.1)..at(0.19)]);
    let after = rms(&l[at(0.25)..at(0.39)]);
    assert!((after / before - 0.5).abs() < 0.05, "{after} {before}");
}

#[test]
fn all_notes_off_releases_every_voice_idle_ones_too() {
    let mut rig = Rig::new(&[slot(1, &click_patch(3), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.bank.all_notes_off(0, 0.3);
    for voice in 0..3 {
        let gate = rig.bank.voice_events(1, voice, LaneKind::Gate);
        assert_eq!(
            gate.last().map(|e| (e.frame, e.value)),
            Some((14_400, 0.0)),
            "voice {voice}"
        );
    }
    assert_eq!(rig.bank.owner_of(0), None);
    // The round robin carries on where it was (voice 1 is next), as the DAW's does.
    rig.note(1, 1, 0.5, 440.0, 127);
    assert_eq!(rig.bank.last_note().unwrap().voice, 1);
}

// ============================================================================
// Sleep: an engine rests when it is silent, but not before its tail is out
// ============================================================================

fn delay_patch() -> Value {
    let mut p = click_patch(2);
    p["synthState"]["delays"] = json!({
        "10001": {"id": "10001", "delayMs": 300.0, "feedback": 0.4, "wetMix": 0.7, "active": true}
    });
    p
}

#[test]
fn the_echo_of_a_short_note_is_heard_and_then_the_engine_sleeps() {
    let mut rig = Rig::new(&[slot(1, &delay_patch(), 1.0)]);
    // One 20 ms note, then silence: the delay repeats it after 300 ms.
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.off(1, 0, 0.02);
    let (l, _) = rig.render_until(1.2);
    let dry = peak(&l[at(0.005)..at(0.05)]);
    let gap = peak(&l[at(0.1)..at(0.28)]);
    let echo = peak(&l[at(0.3)..at(0.36)]);
    let echo2 = peak(&l[at(0.6)..at(0.66)]);
    assert!(dry > 0.05, "{dry}");
    assert!(gap < 1e-3 * dry, "silence between: {gap}");
    assert!(echo > 0.1 * dry, "the first echo is heard: {echo} vs {dry}");
    assert!(echo2 > 0.01 * dry, "and the second: {echo2}");
    assert!(
        rig.bank.tail_blocks(1).unwrap() as f64 * BLOCK as f64 / RATE as f64 > 0.4,
        "the engine waits at least the echo's time and more"
    );
    assert!(
        rig.bank.is_awake(1),
        "still awake at 1.2 s: the echoes go on"
    );
    // Long after, it sleeps; a command wakes it.
    rig.render_until(8.0);
    assert!(!rig.bank.is_awake(1), "asleep after the tail");
    rig.note(1, 0, 8.1, 440.0, 127);
    assert!(rig.bank.is_awake(1));
    let (l, _) = rig.render(at(0.2) / BLOCK * BLOCK);
    assert!(peak(&l) > 0.05, "and it plays");
}

/// A bitcrusher has no step at zero: it must not hold a constant for the engine to
/// stay awake over.
#[test]
fn a_crushed_engine_sleeps_too() {
    for (bits, factor, mix) in [(10, 3, 0.18), (11, 2, 0.12), (4, 8, 1.0)] {
        let mut p = click_patch(1);
        p["synthState"]["bitcrushers"] = json!({"10007": {
            "id": "10007", "active": true, "bits": bits, "downsampleFactor": factor, "mix": mix,
        }});
        let mut rig = Rig::new(&[slot(1, &p, 1.0)]);
        rig.note(1, 0, 0.0, 440.0, 127);
        rig.off(1, 0, 0.2);
        rig.render_until(0.25);
        assert!(rig.bank.is_awake(1));
        rig.render_until(8.0);
        assert!(!rig.bank.is_awake(1), "{bits} bits, mix {mix}");
    }
}

#[test]
fn an_engine_that_is_asleep_costs_no_sound_and_keeps_its_level_at_zero() {
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.off(1, 0, 0.05);
    rig.render_until(3.0);
    assert!(!rig.bank.is_awake(1));
    let (l, r) = rig.render(BLOCK * 10);
    assert_eq!(peak(&l), 0.0);
    assert_eq!(peak(&r), 0.0);
    assert!(rig.bank.track_peaks().iter().all(|&p| p == 0.0));
}

// ============================================================================
// Scopes: what each track sounds, from the voices that play for it
// ============================================================================

/// What the bank's tracks sounded over `frames` frames (a multiple of 128): every track's scope
/// (`tracks` of them) and the mix's mono `(l + r) / 2`.
fn scoped(rig: &mut Rig, frames: usize, tracks: usize) -> (Vec<Vec<f32>>, Vec<f32>) {
    let mut scopes = vec![Vec::new(); tracks];
    let mut mix = Vec::new();
    let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
    for _ in 0..frames / BLOCK {
        rig.bank.render_block(rig.head, &mut l, &mut r);
        rig.head += BLOCK as u64;
        mix.extend(l.iter().zip(&r).map(|(a, b)| (a + b) * 0.5));
        for (t, scope) in scopes.iter_mut().enumerate() {
            let block = rig.bank.track_scope(t);
            assert_eq!(block.len(), BLOCK, "track {t}");
            scope.extend_from_slice(block);
        }
    }
    (scopes, mix)
}

/// The frames the engine's output limiter looks ahead (1.5 ms: the DAW's master chain has one on
/// in every patch), so the mix is this much later than the voices a scope is made of.
const LIMITER_LAG: usize = 72;

/// A patch with its compressor switched off: the chain a patch gets when it says nothing has one
/// on at -12 dB (with the limiter, the DAW's master dynamics), which a scope, made before the
/// effects, does not show.
fn uncompressed(mut p: Value) -> Value {
    p["synthState"]["compressors"] = json!({"10005": {
        "id": "10005", "active": false, "thresholdDb": -12.0, "ratio": 4.0,
        "attackMs": 10.0, "releaseMs": 80.0, "makeupGainDb": 3.0, "mix": 0.5,
    }});
    p
}

/// The most the tracks' scopes, summed, differ from the mix a limiter's lookahead later: the
/// patches under test have no compressor and play below the limiter's threshold, so what is
/// left of the effects is that delay.
fn sum_error(scopes: &[Vec<f32>], mix: &[f32]) -> f32 {
    sum_error_outside(scopes, mix, 0..0)
}

/// [`sum_error`] without the frames in `skip`: the song's volume is applied to the mix after
/// the limiter and to a scope before it, so they differ for a lookahead around a step of it.
fn sum_error_outside(scopes: &[Vec<f32>], mix: &[f32], skip: std::ops::Range<usize>) -> f32 {
    (0..mix.len() - LIMITER_LAG)
        .filter(|i| !skip.contains(i))
        .map(|i| (scopes.iter().map(|s| s[i]).sum::<f32>() - mix[i + LIMITER_LAG]).abs())
        .fold(0.0, f32::max)
}

#[test]
fn a_scope_is_empty_until_the_capture_is_on_and_flat_for_a_track_that_has_not_sounded() {
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0)]);
    assert!(rig.bank.track_scope(0).is_empty());
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.render(BLOCK * 20);
    assert!(rig.bank.track_scope(0).is_empty(), "off: nothing is kept");
    rig.bank.set_capture(true);
    assert_eq!(rig.bank.track_scope(0), &[0.0; BLOCK], "on, before a block");
    let (scopes, _) = scoped(&mut rig, BLOCK * 20, 3);
    assert!(peak(&scopes[0]) > 0.05, "track 0 sounds");
    assert_eq!(peak(&scopes[1]), 0.0, "track 1 never played");
    assert_eq!(peak(&scopes[2]), 0.0);
    assert!(rig.bank.track_scope(32).is_empty(), "no such track");
    rig.bank.set_capture(false);
    assert!(rig.bank.track_scope(0).is_empty(), "off again");
    rig.bank.set_capture(true);
    assert_eq!(peak(rig.bank.track_scope(0)), 0.0, "and on: no stale block");
}

#[test]
fn the_tracks_scopes_add_up_to_the_mix() {
    // Three tracks on two instruments, a song volume change in the middle, one track ending
    // while the others play: with no effect on the patches the mix is the voices, so the
    // scopes, summed, are the mix (the audio is stereo in the mix and mono in a scope, the
    // plain patch is centred).
    let mut rig = Rig::new(&[
        slot(1, &uncompressed(patch(3, 0)), 0.5),
        slot(2, &uncompressed(click_patch(2)), 1.0),
    ]);
    rig.bank.set_capture(true);
    rig.note(1, 0, 0.0, 220.0, 100);
    rig.note(1, 1, 0.05, 330.0, 90);
    rig.note(2, 2, 0.1, 660.0, 127);
    rig.off(1, 1, 0.3);
    rig.bank.global_volume(0, 0.4, 0.5);
    rig.note(2, 2, 0.5, 880.0, 127);
    let (scopes, mix) = scoped(&mut rig, at(1.0) / BLOCK * BLOCK, 3);
    assert!(peak(&mix) > 0.1);
    for (t, scope) in scopes.iter().enumerate() {
        assert!(rms(scope) > 0.01, "track {t} sounds");
    }
    let step = at(0.4);
    let error = sum_error_outside(&scopes, &mix, step - LIMITER_LAG..step + LIMITER_LAG);
    assert!(
        error <= 1e-6 * peak(&mix).max(1.0),
        "scopes summed against the mix: {error} (peak {})",
        peak(&mix)
    );
    // The song volume is in the scopes as in the mix: the loud part before 0.4 s against the
    // quiet part after.
    let loud = rms(&scopes[0][at(0.2)..at(0.38)]);
    let quiet = rms(&scopes[0][at(0.5)..at(0.98)]);
    assert!((quiet / loud - 0.5).abs() < 0.1, "{quiet} {loud}");
}

#[test]
fn a_scope_leaves_the_audio_as_it_was() {
    let run = |capture: bool| {
        let mut rig = Rig::new(&[slot(1, &delay_patch(), 1.0), slot(2, &patch(2, 1), 0.7)]);
        rig.bank.set_capture(capture);
        rig.note(1, 0, 0.0, 440.0, 127);
        rig.note(2, 1, 0.1, 330.0, 90);
        rig.note(1, 2, 0.15, 550.0, 100);
        rig.note(2, 1, 0.3, 250.0, 70);
        rig.off(1, 0, 0.4);
        rig.bank.set_audible(!2);
        rig.bank.global_volume(0, 0.6, 0.4);
        rig.render_until(1.5)
    };
    let (l, r) = run(false);
    let (cl, cr) = run(true);
    assert!(peak(&l) > 0.1);
    assert_eq!(bits(&l), bits(&cl));
    assert_eq!(bits(&r), bits(&cr));
}

#[test]
fn a_muted_track_is_flat_from_its_first_sample_and_the_others_play_on() {
    let mut rig = Rig::new(&[slot(1, &uncompressed(click_patch(2)), 1.0)]);
    rig.bank.set_capture(true);
    rig.bank.set_audible(!1);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.note(1, 1, 0.0, 660.0, 127);
    let (scopes, mix) = scoped(&mut rig, BLOCK * 40, 2);
    assert_eq!(peak(&scopes[0]), 0.0, "muted from the first sample");
    assert!(rms(&scopes[1]) > 0.1);
    assert!(sum_error(&scopes, &mix) < 1e-6);
    // Unmuting brings it back through the fade (64 samples), and muting again ends it.
    rig.bank.set_audible(u32::MAX);
    let (scopes, _) = scoped(&mut rig, BLOCK * 10, 2);
    assert!(rms(&scopes[0]) > 0.1, "heard again where it is");
    rig.bank.set_audible(!1);
    scoped(&mut rig, BLOCK, 2);
    let (scopes, _) = scoped(&mut rig, BLOCK * 4, 2);
    assert_eq!(peak(&scopes[0]), 0.0);
}

#[test]
fn a_voice_that_changes_track_in_the_middle_of_a_block_changes_scope_at_that_frame() {
    // One voice. Track 0 holds it, track 1 takes it at a frame inside a block (a held steal:
    // the gate pulses, down at the note and up 5 ms later, so the old note's 2 ms release
    // is heard after the note's frame, and belongs to the voice's new track).
    let mut rig = Rig::new(&[slot(1, &uncompressed(click_patch(1)), 1.0)]);
    rig.bank.set_capture(true);
    rig.note(1, 0, 0.0, 440.0, 127);
    let note = 5_000 + 37; // inside the block 39 (4,992..5,120)
    rig.note(1, 1, note as f64 / RATE as f64, 550.0, 127);
    let (scopes, mix) = scoped(&mut rig, BLOCK * 80, 2);
    assert!(sum_error(&scopes, &mix) < 1e-6);
    let before = &scopes[0][..note];
    assert!(
        rms(&before[before.len() - 500..]) > 0.1,
        "track 0 sounds up to the note"
    );
    assert!(
        scopes[0][note..].iter().all(|&x| x == 0.0),
        "and nothing of it from the note's frame"
    );
    assert!(
        scopes[1][..note].iter().all(|&x| x == 0.0),
        "track 1 nothing before"
    );
    assert!(
        rms(&scopes[1][note + 600..note + 2000]) > 0.1,
        "track 1 sounds after its note (and the gate's 5 ms gap)"
    );
    // The same note started with the gate-low lead ahead (the old track's key-off before):
    // the old note's release before the new note stays on the old track.
    let mut rig = Rig::new(&[slot(1, &uncompressed(click_patch(1)), 1.0)]);
    rig.bank.set_capture(true);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.off(1, 0, 4_900.0 / RATE as f64);
    rig.note(1, 1, note as f64 / RATE as f64, 550.0, 127);
    let (scopes, mix) = scoped(&mut rig, BLOCK * 80, 2);
    assert!(sum_error(&scopes, &mix) < 1e-6);
    assert!(
        rms(&scopes[0][4_900..4_900 + 90]) > 0.01,
        "the release of the old note is on the old track"
    );
    assert!(scopes[0][note..].iter().all(|&x| x == 0.0));
    assert!(scopes[1][..note].iter().all(|&x| x == 0.0));
    assert!(rms(&scopes[1][note + 200..note + 2000]) > 0.1);
}

#[test]
fn a_stolen_voices_sound_is_the_new_tracks_and_the_stale_owner_moves_none_of_it() {
    // The stale-owner quirk (see `a_stolen_voice_keeps_its_old_track_as_owner...`): track 0
    // still owns the voice track 2 plays on, and its key-off releases it. The voice's release
    // is on track 2's scope, and track 0's stays flat.
    let mut rig = Rig::new(&[slot(1, &uncompressed(patch(1, 0)), 1.0)]);
    rig.bank.set_capture(true);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.note(1, 1, 0.1, 550.0, 127);
    rig.note(1, 2, 0.2, 660.0, 127);
    rig.off(1, 0, 0.4);
    assert_eq!(
        rig.bank.owner_of(0),
        None,
        "the key-off consumed the stale owner"
    );
    let (scopes, mix) = scoped(&mut rig, at(0.7) / BLOCK * BLOCK, 3);
    assert!(sum_error(&scopes, &mix) < 1e-6);
    let at_ms = |s: f64| at(s);
    assert!(rms(&scopes[0][at_ms(0.02)..at_ms(0.09)]) > 0.05);
    assert!(rms(&scopes[1][at_ms(0.12)..at_ms(0.19)]) > 0.05);
    assert!(rms(&scopes[2][at_ms(0.22)..at_ms(0.39)]) > 0.05);
    assert!(
        rms(&scopes[2][at_ms(0.4)..at_ms(0.5)]) > 0.0 && peak(&scopes[2][at_ms(0.4)..]) > 0.01,
        "the release that track 0's key-off caused is track 2's tail"
    );
    assert_eq!(
        peak(&scopes[0][at_ms(0.11)..]),
        0.0,
        "track 0 was cut at the steal"
    );
    assert_eq!(peak(&scopes[1][at_ms(0.21)..]), 0.0);
}

#[test]
fn a_sleeping_engine_adds_silence_and_a_scope_is_made_before_the_effects() {
    let mut rig = Rig::new(&[
        slot(1, &uncompressed(delay_patch()), 1.0),
        slot(2, &uncompressed(click_patch(1)), 1.0),
    ]);
    rig.bank.set_capture(true);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.off(1, 0, 0.02);
    // The echo at 0.3 s is in the mix and not in the track's scope: it is made by the delay
    // after the voices are summed.
    let (scopes, mix) = scoped(&mut rig, at(0.7) / BLOCK * BLOCK, 2);
    assert!(
        peak(&scopes[0][at(0.1)..]) == 0.0,
        "the voice is silent after 0.1 s"
    );
    assert!(
        peak(&mix[at(0.3)..at(0.36)]) > 0.01,
        "the echo is in the mix"
    );
    // Long after, engine 1 sleeps; engine 2 starts a note: only track 1 has a scope.
    scoped(&mut rig, at(8.0) / BLOCK * BLOCK, 2);
    assert!(!rig.bank.is_awake(1));
    rig.note(2, 1, 8.8, 330.0, 127);
    let (scopes, mix) = scoped(&mut rig, at(0.5) / BLOCK * BLOCK, 2);
    assert_eq!(peak(&scopes[0]), 0.0, "the sleeping engine's track is flat");
    assert!(rms(&scopes[1]) > 0.1);
    assert!(sum_error(&scopes, &mix) < 1e-6);
    // And a block in which every engine sleeps reads flat, not stale.
    rig.off(2, 1, 9.0);
    scoped(&mut rig, at(5.0) / BLOCK * BLOCK, 2);
    assert!(!rig.bank.is_awake(1) && !rig.bank.is_awake(2));
    let (scopes, _) = scoped(&mut rig, BLOCK * 3, 2);
    assert_eq!(peak(&scopes[0]) + peak(&scopes[1]), 0.0);
}

#[test]
fn the_scope_of_a_preview_is_not_a_track_and_the_tracks_keep_their_own() {
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0)]);
    rig.bank.set_capture(true);
    assert!(rig.bank.preview_on(0, 1, 69, 1.0, 0));
    rig.note(1, 3, 0.0, 330.0, 127);
    let (scopes, mix) = scoped(&mut rig, BLOCK * 30, 4);
    assert!(rms(&scopes[3]) > 0.1);
    assert_eq!(peak(&scopes[0]) + peak(&scopes[1]) + peak(&scopes[2]), 0.0);
    // The mix has the preview too: louder than the track's own scope.
    assert!(
        rms(&mix) > rms(&scopes[3]) * 1.2,
        "{} {}",
        rms(&mix),
        rms(&scopes[3])
    );
}

// ============================================================================
// The sleep rule: an engine with a gate high never sleeps
// ============================================================================

const LFO: &str = "00000000-0000-4000-8000-000000000009";

/// A patch whose level is also a square LFO at 1 Hz that starts in its low half: silent for the first
/// half second of a note, with the gate high and no command to come, then 0.5 s of sound, and so on.
fn tremolo_patch() -> Value {
    let mut p = patch(1, 0);
    let voice = &mut p["synthState"]["layout"]["canonicalVoice"];
    voice["nodes"]["lfo"] = json!([{"id": LFO, "type": "lfo", "name": "LFO"}]);
    voice["connections"]
        .as_array_mut()
        .unwrap()
        .push(connection(LFO, MIXER, 17, 1.0, 0));
    p["synthState"]["lfos"] = json!({LFO: {
        "id": LFO, "frequency": 1.0, "phaseOffset": 0.5, "waveform": 2, "useAbsolute": false,
        "useNormalized": true, "triggerMode": 0, "gain": 1.0, "active": true,
        "loopMode": 0, "loopStart": 0.0, "loopEnd": 1.0,
    }});
    p
}

#[test]
fn a_held_note_keeps_its_engine_awake_so_a_decayed_drum_and_an_lfo_that_starts_late_are_never_cut()
{
    // P11 measured the rule that lets an engine sleep while a gate is high and its output is silent for
    // a whole tail: it saved at most 0.8 points of real time on the 15 real songs and the worst cases,
    // and it changed the audio of 2 of 20 of them. So the rule stays conservative: an engine sleeps only
    // with no gate and a quiet tail. Two cases it protects, which a rule on silence alone would cut:
    //
    // A drum that decayed to nothing with its gate held: silent, awake, and asleep after the key-off.
    let mut rig = Rig::new(&[slot(1, &drum_patch(1), 1.0)]);
    rig.note(1, 0, 0.0, 220.0, 127);
    let (l, _) = rig.render_until(4.0);
    assert!(peak(&l[..at(0.05)]) > 0.05, "the hit");
    assert_eq!(peak(&l[at(0.5)..]), 0.0, "decayed to nothing");
    assert!(rig.bank.is_awake(1), "the gate is still high: awake");
    rig.off(1, 0, 4.1);
    rig.render_until(8.0);
    assert!(
        !rig.bank.is_awake(1),
        "released and quiet for its tail: asleep"
    );

    // An LFO that keeps the voice silent for longer than the engine's whole tail with the gate high and
    // nothing to tell it otherwise, then lets it through: it must not be put to sleep (it would never
    // wake: its LFO would stand still).
    let mut rig = Rig::new(&[slot(1, &tremolo_patch(), 1.0)]);
    let tail = rig.bank.tail_blocks(1).unwrap() as usize * BLOCK;
    rig.note(1, 0, 0.0, 220.0, 127);
    let (l, _) = rig.render_until(2.4);
    let quiet = l.iter().position(|x| x.abs() >= 1e-5).unwrap_or(l.len());
    assert!(
        quiet > tail,
        "the voice is silent for {quiet} frames, longer than the engine's tail of {tail}: a rule on silence alone would put it to sleep"
    );
    assert!(rig.bank.is_awake(1), "and it never did");
    assert!(
        rms(&l[at(0.6)..at(0.9)]) > 0.05,
        "the LFO's high half is heard"
    );
    assert!(rms(&l[at(1.6)..at(1.9)]) > 0.05, "and again a second later");
}

// ============================================================================
// Determinism
// ============================================================================

/// A patch whose sound depends on what the build seeds: a velocity table that is
/// all random and drives the level, and the convolver on at full wet (its random
/// plate impulse response is generated when the engine is built).
fn random_patch() -> Value {
    let mut p = patch(3, 2);
    p["synthState"]["velocity"] = json!({"sensitivity": 1, "randomize": 1.0, "active": true});
    p["synthState"]["layout"]["canonicalVoice"]["connections"]
        .as_array_mut()
        .unwrap()
        .extend([
            connection(GATE_MIXER, GLOBAL_VELOCITY, 26, 1.0, 2),
            connection(GLOBAL_VELOCITY, MIXER, 17, 1.0, 0),
        ]);
    p["synthState"]["convolvers"] =
        json!({"10003": {"id": "10003", "wetMix": 0.8, "active": true}});
    p
}

fn play_random(build: &NativeBuild) -> (Vec<f32>, Vec<f32>) {
    let mut rig = Rig::with_build(
        &[slot(1, &random_patch(), 1.0), slot(2, &patch(2, 0), 0.7)],
        build,
    );
    rig.note(1, 0, 0.0, 220.0, 127);
    rig.note(1, 1, 0.1, 330.0, 100);
    rig.note(2, 2, 0.2, 440.0, 90);
    rig.off(1, 0, 0.4);
    rig.note(1, 0, 0.5, 247.0, 127);
    rig.render_until(2.0)
}

#[test]
fn two_banks_from_the_same_song_render_the_same_bits() {
    let build = NativeBuild::default();
    let (a_l, a_r) = play_random(&build);
    let (b_l, b_r) = play_random(&build);
    assert!(rms(&a_l) > 0.01 && a_l.iter().all(|s| s.is_finite()));
    assert_eq!(bits(&a_l), bits(&b_l));
    assert_eq!(bits(&a_r), bits(&b_r));
    // The seed is what makes the random parts the same: another one is another sound.
    let other = NativeBuild {
        seed: 0xFEED_0000,
        ..NativeBuild::default()
    };
    let (c_l, _) = play_random(&other);
    assert_ne!(bits(&a_l), bits(&c_l));
}

#[test]
fn the_voice_limit_holds_an_instrument_to_fewer_voices() {
    let build = NativeBuild {
        voice_limit: 2,
        ..NativeBuild::default()
    };
    let bank = VoiceBank::build(&[slot(1, &patch(8, 0), 1.0)], RATE, &build).unwrap();
    assert_eq!(bank.voice_count(1), Some(2));
    let bank =
        VoiceBank::build(&[slot(1, &patch(5, 0), 1.0)], RATE, &NativeBuild::default()).unwrap();
    assert_eq!(bank.voice_count(1), Some(5));
}

#[test]
fn a_bank_can_move_to_the_audio_thread() {
    fn send<T: Send + 'static>() {}
    send::<VoiceBank>();
}

#[test]
fn a_bad_patch_names_its_slot() {
    let bad = BankSlot {
        slot: 7,
        patch: Arc::from("{\"synthState\": 3}"),
        volume: 1.0,
    };
    let err = match VoiceBank::build(&[bad], RATE, &NativeBuild::default()) {
        Ok(_) => panic!("a bad patch builds"),
        Err(e) => e,
    };
    assert!(err.contains("07"), "{err}");
    let none = BankSlot {
        slot: 7,
        patch: Arc::from("[1, 2]"),
        volume: 1.0,
    };
    assert!(VoiceBank::build(&[none], RATE, &NativeBuild::default()).is_err());
}

// ============================================================================
// The transport and the first note: a Play or Seek lands its first row on the head
// ============================================================================

/// A drum: a click that decays to nothing in 50 ms with the gate still high.
fn drum_patch(voices: usize) -> Value {
    let mut p = patch(voices, 0);
    let env = &mut p["synthState"]["envelopes"][ENVELOPE];
    env["attack"] = json!(0.001);
    env["decay"] = json!(0.05);
    env["sustain"] = json!(0.0);
    env["release"] = json!(0.05);
    p
}

#[test]
fn the_first_hit_after_a_restart_is_heard_on_a_drum_whose_gate_was_still_high() {
    // The song player starts the sequencer at the head it restarted the bank at, so
    // the first row's note lands on the very frame the transport dropped the gate
    // on. The drum had decayed to nothing with its gate held: if the note erased the
    // gate-low the envelope would never be retriggered and the hit would be dead.
    let mut rig = Rig::new(&[slot(1, &drum_patch(1), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    let (l, _) = rig.render_until(0.5);
    let first = peak(&l[..at(0.1)]);
    assert!(first > 0.05, "{first}");
    assert!(
        peak(&l[at(0.4)..]) < 1e-3,
        "decayed, with the gate still high"
    );

    let head = rig.head;
    rig.bank.restart(head);
    rig.note(1, 0, head as f64 / RATE as f64, 440.0, 127);
    let record = rig.bank.last_note().unwrap();
    assert!(record.pulse && !record.stolen_held, "{record:?}");
    assert_eq!(
        rig.gate(1, 0),
        [(head, 0.0), (head + 240, 1.0)],
        "down at the note, up one gate lead later"
    );
    let (l, _) = rig.render_until(0.8);
    let again = peak(&l[..at(0.1)]);
    assert!(again > 0.5 * first, "the hit after the restart: {again}");
}

#[test]
fn the_first_note_after_a_restart_pulses_voice_zero_of_a_polyphonic_instrument() {
    let mut rig = Rig::new(&[slot(1, &patch(8, 0), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.render_until(0.3);
    let head = rig.head;
    rig.bank.restart(head);
    rig.note(1, 0, head as f64 / RATE as f64, 440.0, 127);
    let record = rig.bank.last_note().unwrap();
    assert_eq!(record.voice, 0, "a restart starts the round robin over");
    assert!(record.pulse && !record.stolen_held, "{record:?}");
    assert_eq!(rig.gate(1, 0), [(head, 0.0), (head + 240, 1.0)]);
}

#[test]
fn a_mono_glide_instrument_also_retriggers_its_first_note_after_a_restart() {
    // Legato is a note taken over from a note that is still held; a restart ended
    // that note, so the first one after it starts the envelope again.
    let mut p = click_patch(1);
    p["synthState"]["glides"][GLIDE] = json!({"id": GLIDE, "time": 0.1, "active": true});
    let mut rig = Rig::new(&[slot(1, &p, 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.render_until(0.2);
    let head = rig.head;
    rig.bank.restart(head);
    rig.note(1, 1, head as f64 / RATE as f64, 660.0, 127);
    assert!(rig.bank.last_note().unwrap().pulse);
    assert_eq!(rig.gate(1, 0), [(head, 0.0), (head + 240, 1.0)]);
}

#[test]
fn a_restart_does_not_delay_a_note_that_has_a_gate_lead_to_spare_or_a_voice_that_was_idle() {
    // Started a gate lead after the restart (what the song player is told to do),
    // the first note is not delayed: the gate fell at the head, the note is on time.
    let mut rig = Rig::new(&[slot(1, &patch(8, 0), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.render_until(0.3);
    let head = rig.head;
    rig.bank.restart(head);
    rig.note(1, 0, (head + 240) as f64 / RATE as f64, 440.0, 127);
    assert!(!rig.bank.last_note().unwrap().pulse);
    assert_eq!(rig.gate(1, 0), [(head, 0.0), (head + 240, 1.0)]);

    // A bank nothing played yet: the first note of the song starts at frame 0 on a
    // gate that was low, and is not delayed by a pulse.
    let mut fresh = Rig::new(&[slot(1, &patch(8, 0), 1.0)]);
    fresh.bank.restart(0);
    fresh.note(1, 0, 0.0, 440.0, 127);
    assert!(!fresh.bank.last_note().unwrap().pulse);
    assert_eq!(fresh.gate(1, 0), [(0, 1.0)]);
}

#[test]
fn a_note_with_less_than_a_gate_lead_of_room_pulses_the_voice_its_track_held() {
    // The gate-low is written a gate lead before the note, but not before the head:
    // a note that arrives with less room than that has a gap shorter than the
    // DAW's, so it pulses instead (down at the note, up one gate lead later).
    let room = |frames: u64| {
        let mut rig = Rig::new(&[slot(1, &click_patch(1), 1.0)]);
        rig.note(1, 0, 0.0, 440.0, 64);
        rig.render_until(0.1);
        let head = rig.head;
        rig.note(1, 0, (head + frames) as f64 / RATE as f64, 660.0, 64);
        (rig.bank.last_note().unwrap(), rig.gate(1, 0), head)
    };
    let (record, gate, head) = room(100);
    assert!(record.pulse && !record.stolen_held, "{record:?}");
    assert_eq!(gate, [(head, 0.0), (head + 100, 0.0), (head + 340, 1.0)]);
    let (record, _, _) = room(239);
    assert!(record.pulse, "one frame short of a gate lead");
    let (record, gate, head) = room(240);
    assert!(!record.pulse, "a whole gate lead: the plain gap");
    assert_eq!(gate, [(head, 0.0), (head + 240, 1.0)]);
}

// ============================================================================
// Mute and solo: a voice that changes track keeps the old track's fade until the new note
// ============================================================================

/// A one-voice instrument and the commands as the sequencer hands them over: the
/// note on track 0 starts the song, and 1088 frames (what the look-ahead leaves)
/// before a note at frame 24000 on `track` the bank is told about it.
fn steal_rig(audible: u32, steal: bool) -> Rig {
    let mut rig = Rig::new(&[slot(1, &patch(1, 0), 1.0)]);
    rig.bank.set_audible(audible);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.run_to(22_912);
    if steal {
        rig.note(1, 1, 24_000.0 / RATE as f64, 660.0, 127);
    }
    rig
}

#[test]
fn a_muted_track_holding_a_voice_is_not_heard_before_an_audible_track_takes_it() {
    // Track 0 is muted and holds the only voice; track 1 is heard and takes the
    // voice at frame 24000. Nothing sounds before that frame: the voice's fade
    // follows the track that plays it NOW, not the one that is about to.
    let mut rig = steal_rig(0b10, true);
    let before = rig.run_to(24_000 - 64);
    assert!(
        peak(&before) < 1e-5,
        "the muted note leaks before the note that takes the voice: {}",
        peak(&before)
    );
    let after = rig.run_to(24_000 + 9_600);
    assert!(
        peak(&after[at(0.04)..]) > 0.05,
        "the new note, on a heard track, sounds"
    );
}

#[test]
fn an_audible_track_holding_a_voice_plays_on_until_a_muted_track_takes_it() {
    // The other way round: track 0 is heard and its note must go on, bit for bit as
    // if nothing were coming, until the muted note's frame.
    let mut with = steal_rig(0b01, true);
    let mut without = steal_rig(0b01, false);
    let a = with.run_to(23_936);
    let b = without.run_to(23_936);
    assert_eq!(a.len(), b.len());
    assert!(peak(&a) > 0.1, "track 0 plays");
    let first_difference = a
        .iter()
        .zip(&b)
        .position(|(x, y)| x.to_bits() != y.to_bits());
    assert_eq!(
        first_difference, None,
        "nothing changes before the stealing note"
    );
    // From its frame the voice is the muted track's: silent once the fade is out.
    let rest = with.run_to(24_000 + 4_800);
    assert!(peak(&rest[24_000 - 23_936 + 128..]) < 1e-5);
}

#[test]
fn notes_that_wait_on_one_voice_each_take_their_own_tracks_fade_at_their_own_frame() {
    // Three tracks on one voice, the two stealing notes both handed over before
    // either starts: track 1 (muted) at 23500, track 2 (heard) at 23900. The voice
    // is track 1's, and silent, from 23500 to 23900, and track 2's after.
    let mut rig = Rig::new(&[slot(1, &patch(1, 0), 1.0)]);
    rig.bank.set_audible(0b101);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.run_to(22_912);
    rig.note(1, 1, 23_500.0 / RATE as f64, 660.0, 127);
    rig.note(1, 2, 23_900.0 / RATE as f64, 880.0, 127);
    let out = rig.run_to(23_900 + 9_600);
    let from = 22_912;
    let range = |a: usize, b: usize| &out[a - from..b - from];
    assert!(peak(range(22_912, 23_500 - 1)) > 0.1, "track 0 plays on");
    assert!(
        peak(range(23_500 + 64 + 8, 23_900)) < 1e-5,
        "the muted track's note is silent: {}",
        peak(range(23_500 + 64 + 8, 23_900))
    );
    assert!(
        peak(range(23_900 + 4_800, 23_900 + 9_600)) > 0.05,
        "the heard track's note sounds"
    );
    assert_eq!(rig.bank.owner_of(2), Some((1, 0)));
}

#[test]
fn a_stop_forgets_the_notes_still_waiting_on_a_voice() {
    // Track 0 holds the voice, a muted track's note is waiting to take it at frame
    // 24000, and the song is stopped at 23040. The note is gone with the rest of the
    // future, so the voice stays track 0's: its release rings out, bit for bit as it
    // does when no note was ever waiting.
    let run = |waiting: bool| {
        let mut rig = steal_rig(0b01, waiting);
        let mut out = rig.run_to(23_040);
        rig.bank.stop(23_040);
        out.extend(rig.run_to(23_040 + 9_600));
        out
    };
    let (with, without) = (run(true), run(false));
    let first_difference = with
        .iter()
        .zip(&without)
        .position(|(x, y)| x.to_bits() != y.to_bits());
    assert_eq!(first_difference, None);
    assert!(
        peak(&with[24_064 - 22_912..24_320 - 22_912]) > 0.01,
        "the release is still ringing after the frame the cancelled note was to start at"
    );
}

#[test]
fn more_notes_waiting_on_one_voice_than_it_keeps_track_of_do_no_harm() {
    // Eight tracks start a note on one voice, 60 frames apart, all handed over before
    // the first starts: the voice ends up the last track's.
    let mut rig = Rig::new(&[slot(1, &click_patch(1), 1.0)]);
    for track in 0..8usize {
        rig.note(
            1,
            track,
            (23_000 + 60 * track) as f64 / RATE as f64,
            440.0,
            64,
        );
    }
    rig.run_to(30_000);
    assert_eq!(rig.bank.last_note().unwrap().track, 7);
    assert_eq!(rig.bank.last_voice_of(1, 7), Some(0));
    assert_eq!(rig.bank.lane_overflows(), 0);
    assert!(rig.bank.track_peaks().iter().all(|p| p.is_finite()));
}

// ============================================================================
// Key-offs: the owner first, as the DAW asks it
// ============================================================================

#[test]
fn a_key_off_that_names_an_instrument_with_no_engine_still_releases_the_owner() {
    // The row names instrument 5 (no patch, so no engine) or none at all (0); the
    // track owns a voice on instrument 1 and the DAW releases that one.
    for named in [5u8, 0] {
        let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0)]);
        rig.note(1, 0, 0.1, 440.0, 127);
        assert_eq!(rig.bank.owner_of(0), Some((1, 0)));
        rig.off(named, 0, 0.3);
        assert_eq!(rig.bank.owner_of(0), None, "row names {named}");
        assert_eq!(rig.gate(1, 0), [(4_800, 1.0), (14_400, 0.0)]);
        assert_eq!(rig.bank.last_voice_of(1, 0), None);
    }
}

#[test]
fn a_key_off_nobody_owns_releases_the_voice_the_track_last_had_on_the_instrument_it_names() {
    // Track 0 plays instrument 1, then 2 (which it owns from then on); a key-off
    // releases 2's voice. A second key-off, naming instrument 1, finds no owner and
    // the DAW asks the last voice of the track on 1: that one, which is no
    // longer the track's note, is released again.
    let mut rig = Rig::new(&[slot(1, &click_patch(2), 1.0), slot(2, &click_patch(2), 1.0)]);
    rig.note(1, 0, 0.0, 440.0, 127);
    rig.note(2, 0, 0.2, 550.0, 127);
    rig.off(2, 0, 0.4);
    assert_eq!(rig.bank.owner_of(0), None);
    assert_eq!(rig.bank.last_voice_of(1, 0), Some(0), "survives the switch");
    assert_eq!(rig.gate(1, 0), [(0, 1.0), (9_600 - 240, 0.0)]);
    rig.off(1, 0, 0.5);
    assert_eq!(
        rig.gate(1, 0),
        [(0, 1.0), (9_600 - 240, 0.0), (24_000, 0.0)],
        "the row's instrument, its last voice"
    );
    assert_eq!(rig.bank.last_voice_of(1, 0), None);
    // Nothing left to ask: a third key-off is ignored (the DAW's stray-key-off quirks
    // are not copied: the README's list).
    rig.off(1, 0, 0.6);
    assert_eq!(rig.gate(1, 0).len(), 3);
    assert!(rig.gate(2, 1).is_empty());
}

// ============================================================================
// Edits
// ============================================================================

#[test]
fn a_macro_edit_keeps_the_macro_changes_the_song_has_scheduled_ahead() {
    // The song moves macro 1 to 0.8 at 10 ms; a live edit of the macro to 0.3 now
    // sets it from the head and leaves what is coming alone.
    let mut rig = Rig::new(&[slot(1, &patch(2, 0), 1.0)]);
    rig.cmd(
        1,
        0,
        0.01,
        NativeCommand::Macro {
            index: 1,
            value: 0.8,
            ramp: None,
        },
    );
    rig.bank
        .edit_param(0, 1, ParamEdit::macro_value(1, 0.3))
        .unwrap();
    for voice in 0..=2 {
        let events: Vec<(u64, f32)> = rig
            .bank
            .voice_events(1, voice, LaneKind::Macro(1))
            .iter()
            .map(|e| (e.frame, e.value))
            .collect();
        assert_eq!(events, [(0, 0.3), (480, 0.8)], "voice {voice}");
    }
}
