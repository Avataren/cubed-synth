//! `performance` and `combine` in patches the engine plays: what they are wired
//! into moves as a player would move it. `rotary` in the chain: its speed.
#![cfg(feature = "native-host")]

mod common;
use common::*;
use cubed_dsp::catalog::ModulationType::{self, Additive, Vca};
use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::{AutomationFrame, PortId};
use serde_json::{json, Value};

const OUT: PortId = PortId::AudioOutput0;

/// A note of a phrase, in seconds and Hz.
struct Note {
    start: f32,
    end: f32,
    hz: f32,
    velocity: f32,
}

fn note(start: f32, end: f32, hz: f32, velocity: f32) -> Note {
    Note {
        start,
        end,
        hz,
        velocity,
    }
}

/// A voice of an oscillator and an amplitude envelope, its effects off.
struct Patch {
    doc: PatchDoc,
}

impl Patch {
    fn new(waveform: usize) -> Patch {
        let mut doc = PatchDoc::new("control");
        for effect in doc.effects() {
            // (The limiter has no switch.)
            let _ = doc.set_param(&effect.id, "active", &json!(false));
        }
        let mut patch = Patch { doc };
        let osc = patch.id("oscillator");
        patch.set(&osc, "waveform", json!(waveform));
        let env = patch.id("envelope");
        for (key, value) in [("attack", 0.005), ("sustain", 1.0), ("release", 0.05)] {
            patch.set(&env, key, json!(value));
        }
        patch
    }

    fn id(&self, type_name: &str) -> String {
        let nodes = self.doc.nodes();
        let found = nodes.iter().find(|n| n.type_name == type_name);
        found.expect("a node of the init patch").id.clone()
    }

    fn add(&mut self, type_name: &str, settings: &[(&str, Value)]) -> String {
        let id = self.doc.add_node(type_name).unwrap();
        for (key, value) in settings {
            self.set(&id, key, value.clone());
        }
        id
    }

    fn set(&mut self, id: &str, key: &str, value: Value) {
        self.doc.set_param(id, key, &value).unwrap();
    }

    fn wire(&mut self, from: (&str, PortId), to: (&str, PortId), amount: f32, by: ModulationType) {
        let (doc, by) = (&mut self.doc, by.value());
        doc.connect(from.0, from.1, to.0, to.1, amount, by, 0)
            .unwrap();
    }

    /// The oscillator through a filter.
    fn filter(&mut self, cutoff: f32) -> String {
        let (osc, mixer) = (self.id("oscillator"), self.id("mixer"));
        let filter = self.add("filter", &[("cutoff", json!(cutoff))]);
        self.doc
            .disconnect(&osc, OUT, &mixer, PortId::AudioInput0)
            .unwrap();
        self.wire((&osc, OUT), (&filter, PortId::AudioInput0), 1.0, Additive);
        self.wire((&filter, OUT), (&mixer, PortId::AudioInput0), 1.0, Additive);
        filter
    }

    /// Plays on one voice; left and right.
    fn play(&self, notes: &[Note], seconds: f32) -> [Vec<f32>; 2] {
        assert_eq!(self.doc.validate(), Vec::<String>::new());
        cubed_dsp::seed::set_seed(7);
        let mut engine = engine_with(self.doc.value());
        let mut frame = AutomationFrame::with_dimensions(engine.num_voices(), 4, BLOCK);
        let mut out = [Vec::new(), Vec::new()];
        let mut hz = notes[0].hz;
        let mut velocity = notes[0].velocity;
        for block in 0..(seconds * RATE / BLOCK as f32) as usize {
            let time = (block * BLOCK) as f32 / RATE;
            let now = notes.iter().find(|n| time >= n.start && time < n.end);
            if let Some(now) = now {
                (hz, velocity) = (now.hz, now.velocity);
            }
            let gate = now.is_some() as u8 as f32;
            let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
            frame.set_voice_values(0, gate, hz, velocity, 1.0);
            engine.fill_macro_values(&mut frame);
            engine.process_with_frame_instrument(&frame, &mut l, &mut r);
            out[0].extend(l);
            out[1].extend(r);
        }
        assert!(out.iter().flatten().all(|x| x.is_finite()));
        out
    }
}

fn part(x: &[f32], from: f32, to: f32) -> &[f32] {
    &x[(from * RATE) as usize..(to * RATE) as usize]
}

/// The pitch of each cycle of a sine, in cents from `hz`, by its upward crossings.
fn cents(x: &[f32], hz: f32) -> Vec<f32> {
    let crossing = |i: &usize| x[*i - 1] <= 0.0 && x[*i] > 0.0;
    let at = |i: usize| i as f64 - (x[i] / (x[i] - x[i - 1])) as f64;
    let times: Vec<f64> = (1..x.len()).filter(crossing).map(at).collect();
    let pitch = |w: &[f64]| (1200.0 * (RATE as f64 / (w[1] - w[0]) / hz as f64).log2()) as f32;
    times.windows(2).map(pitch).collect()
}

fn mean(x: &[f32]) -> f32 {
    x.iter().sum::<f32>() / x.len() as f32
}

/// The same pitch from start to end. (The oscillator's own cycles differ by up to a
/// cent, a step of its table.)
fn holds(cents: &[f32]) -> bool {
    let (first, second) = cents.split_at(cents.len() / 2);
    let near = cents.iter().all(|c| (c - cents[0]).abs() < 1.5);
    near && (mean(first) - mean(second)).abs() < 0.05
}

fn widest(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

fn db(x: f32) -> f32 {
    20.0 * x.log10()
}

/// The level of `x` above about 3 kHz: its differences, 6 dB up an octave.
fn treble(x: &[f32]) -> f32 {
    let steps: Vec<f32> = x.windows(2).map(|w| w[1] - w[0]).collect();
    rms(&steps)
}

#[test]
fn a_vibrato_moves_the_voices_pitch_and_does_not_silence_it() {
    // (A node that took the pitch from a port and gave it back would be a loop in
    // the graph, which is silent.)
    let mut patch = Patch::new(0);
    let settings = [
        ("delay", json!(0.4)),
        ("fade", json!(0.5)),
        ("human", json!(0)),
    ];
    let player = patch.add("performance", &settings);
    let pitch = patch.id("global_frequency");
    let to = (pitch.as_str(), PortId::DetuneMod);
    patch.wire((&player, OUT), to, 0.35, Additive);
    for hz in [110.0, 440.0, 1_760.0] {
        let [x, _] = patch.play(&[note(0.0, 2.5, hz, 1.0)], 3.0);
        assert!(rms(part(&x, 0.2, 2.4)) > 0.05, "it sounds");
        let straight = widest(&cents(part(&x, 0.05, 0.38), hz));
        assert!(straight < 1.0, "{hz} Hz starts {straight} cents off");
        // 35 cents, rounded off by how long a cycle of the lowest note is.
        let vibrato = widest(&cents(part(&x, 1.2, 2.4), hz));
        assert!((33.0..36.2).contains(&vibrato), "{hz} Hz: {vibrato} cents");
    }
}

#[test]
fn drift_and_a_random_value_make_each_note_a_little_different() {
    let mut patch = Patch::new(0);
    let player = patch.add("performance", &[]);
    let pitch = patch.id("global_frequency");
    let to = (pitch.as_str(), PortId::DetuneMod);
    patch.wire((&player, PortId::AudioOutput1), to, 0.08, Additive);
    let mixer = patch.id("mixer");
    let to = (mixer.as_str(), PortId::ParamMod1);
    patch.wire((&player, PortId::AudioOutput3), to, 0.3, Additive);
    let notes: Vec<Note> = (0..12)
        .map(|i| note(0.5 * i as f32, 0.5 * i as f32 + 0.4, 440.0, 1.0))
        .collect();
    let [l, r] = patch.play(&notes, 6.0);
    let mut last = f32::MAX;
    for n in &notes {
        let sound = part(&l, n.start + 0.02, n.end);
        let off = cents(sound, 440.0);
        let mean = mean(&off);
        assert!(mean.abs() < 8.2 && (mean - last).abs() > 0.01, "{mean}");
        assert!(holds(&off));
        last = mean;
    }
    let side: Vec<f32> = l.iter().zip(&r).map(|(l, r)| l - r).collect();
    let ratio = rms(&side) / rms(&l);
    assert!((0.02..0.6).contains(&ratio), "it wanders about: {ratio}");
}

#[test]
fn velocity_times_an_envelope_opens_a_filter_in_octaves() {
    // A saw at a closed filter; the sweep is four octaves at full velocity.
    let mut patch = Patch::new(2);
    let filter = patch.filter(300.0);
    let shape = [
        ("attack", json!(0.0)),
        ("decay", json!(0.5)),
        ("sustain", json!(0.0)),
        ("decayCurve", json!(0.0)),
    ];
    let sweep = patch.add("envelope", &shape);
    let velocity = patch.id("global_velocity");
    let settings = [("curve", json!(2)), ("range", json!(4.0))];
    let combine = patch.add("combine", &settings);
    let input = |port| (combine.as_str(), port);
    patch.wire((&sweep, OUT), input(PortId::AudioInput0), 1.0, Additive);
    patch.wire((&velocity, OUT), input(PortId::AudioInput1), 1.0, Additive);
    let to = (filter.as_str(), PortId::CutoffMod);
    patch.wire((&combine, OUT), to, 1.0, Vca);
    let bright = |velocity: f32, from: f32| {
        let [x, _] = patch.play(&[note(0.0, 1.0, 110.0, velocity)], 1.2);
        db(treble(part(&x, from, from + 0.05)) / rms(part(&x, from, from + 0.05)))
    };
    let (hard, medium, soft) = (bright(1.0, 0.01), bright(0.5, 0.01), bright(0.1, 0.01));
    assert!(
        hard > medium + 4.0 && medium > soft + 3.0,
        "{hard} {medium} {soft}"
    );
    // It falls evenly and ends where every note ends.
    let along: Vec<f32> = [0.01, 0.12, 0.24, 0.36].map(|t| bright(1.0, t)).to_vec();
    assert!(along.windows(2).all(|w| w[0] > w[1] + 1.0), "{along:?}");
    assert!((bright(1.0, 0.8) - bright(0.1, 0.8)).abs() < 0.2);
}

#[test]
fn the_key_shortens_a_decay_as_it_does_on_a_string() {
    // Twice as fast an octave up. A straight ramp of 4 s, times 2^key, is the
    // exponent of the level: 2^(-8 * 2^key * t / 4 s), 6 dB in 0.5 s at the centre.
    let mut patch = Patch::new(0);
    let player = patch.add("performance", &[("key_centre", json!(57))]);
    let ramp = [
        ("attack", json!(0.0)),
        ("decay", json!(4.0)),
        ("sustain", json!(0.0)),
        ("decayCurve", json!(0.0)),
    ];
    let ramp = patch.add("envelope", &ramp);
    let speed = patch.add("combine", &[("curve", json!(2))]);
    let level = patch.add("combine", &[("curve", json!(2)), ("range", json!(8.0))]);
    let key = (player.as_str(), PortId::AudioOutput2);
    patch.wire(key, (&speed, PortId::AudioInput0), 1.0, Additive);
    patch.wire((&speed, OUT), (&level, PortId::AudioInput0), -1.0, Additive);
    // 1 less the envelope.
    let invert = 1;
    patch
        .doc
        .connect(&ramp, OUT, &level, PortId::AudioInput1, 1.0, 2, invert)
        .unwrap();
    let mixer = patch.id("mixer");
    patch.wire((&level, OUT), (&mixer, PortId::GainMod), 1.0, Vca);
    for (hz, half) in [(110.0, 1.0f32), (220.0, 0.5), (440.0, 0.25), (880.0, 0.125)] {
        let [x, _] = patch.play(&[note(0.0, 2.0, hz, 1.0)], 2.0);
        let (from, to) = (0.05, 0.05 + half);
        let fall = db(rms(part(&x, to, to + 0.05)) / rms(part(&x, from, from + 0.05)));
        assert!((fall + 6.02).abs() < 0.25, "{hz} Hz: {fall} dB in {half} s");
    }
}

#[test]
fn a_held_value_is_taken_once_a_note() {
    // An LFO read when the note starts: still for the note, another each time.
    let mut patch = Patch::new(0);
    let lfo = patch.add("lfo", &[("frequency", json!(0.37))]);
    let hold = patch.add("combine", &[("op", json!(7)), ("steps", json!(12))]);
    patch.wire((&lfo, OUT), (&hold, PortId::AudioInput0), 1.0, Additive);
    let pitch = patch.id("global_frequency");
    let to = (pitch.as_str(), PortId::DetuneMod);
    patch.wire((&hold, OUT), to, 12.0, Additive);
    let notes: Vec<Note> = (0..8)
        .map(|i| note(0.4 * i as f32, 0.4 * i as f32 + 0.35, 440.0, 1.0))
        .collect();
    let [x, _] = patch.play(&notes, 3.2);
    let mut heard = Vec::new();
    for n in &notes {
        let off = cents(part(&x, n.start + 0.02, n.end), 440.0);
        let semitones = off[0] / 100.0;
        assert!((semitones - semitones.round()).abs() < 0.02, "{semitones}");
        assert!(holds(&off));
        heard.push(semitones.round() as i32);
    }
    heard.dedup();
    assert!(heard.len() >= 6, "{heard:?}");
}

#[test]
fn a_rotary_speakers_speed_changes_without_a_dip() {
    let mut patch = Patch::new(0);
    let rotary = patch.add("rotary", &[("depth", json!(0.0))]);
    let mut engine = engine_with(patch.doc.value());
    let mut frame = AutomationFrame::with_dimensions(engine.num_voices(), 4, BLOCK);
    // The level of every three blocks, which are eight cycles.
    let mut render = |engine: &mut cubed_dsp::audio_engine::native::AudioEngine, times| {
        let mut out = Vec::new();
        for _ in 0..3 * times {
            let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
            frame.set_voice_values(0, 1.0, 1_000.0, 1.0, 1.0);
            engine.fill_macro_values(&mut frame);
            engine.process_with_frame_instrument(&frame, &mut l, &mut r);
            out.extend(l);
        }
        out.chunks(3 * BLOCK).map(rms).collect::<Vec<f32>>()
    };
    let before = render(&mut engine, 100)[99];
    assert!(before > 0.05, "{before}");
    let edit = patch.doc.set_param(&rotary, "speed", &json!(2)).unwrap();
    engine.edit_param(edit.edit.unwrap()).unwrap();
    for level in render(&mut engine, 40) {
        assert!(db(level / before).abs() < 0.2, "{level} from {before}");
    }
}

/// What is above 6 kHz, against the whole, in dB: a click is there, a low sine and
/// what bends it are not.
fn clicks(x: &[f32]) -> f32 {
    let coef = 1.0 - (-std::f32::consts::TAU * 6_000.0 / RATE).exp();
    let mut high = x.to_vec();
    for _ in 0..6 {
        let mut low = high[0];
        for x in &mut high {
            low += coef * (*x - low);
            *x -= low;
        }
    }
    db(high.iter().fold(0.0f32, |m, x| m.max(x.abs()))
        / x.iter().fold(0.0f32, |m, x| m.max(x.abs())))
}

#[test]
fn a_phrase_through_all_of_them_is_clean() {
    // Staccato and legato, soft and hard, low and high, on one voice, with a
    // vibrato, a pan and a tremolo per note, a rotary speaker and an equaliser.
    let mut patch = Patch::new(0);
    let env = patch.id("envelope");
    patch.set(&env, "attack", json!(0.02));
    let player = patch.add(
        "performance",
        &[("delay", json!(0.1)), ("fade", json!(0.2))],
    );
    let (pitch, mixer) = (patch.id("global_frequency"), patch.id("mixer"));
    let to = (pitch.as_str(), PortId::DetuneMod);
    patch.wire((&player, OUT), to, 0.3, Additive);
    let to = (mixer.as_str(), PortId::ParamMod1);
    patch.wire((&player, PortId::AudioOutput1), to, 0.3, Additive);
    // A tremolo between 0.7 and 1, by the same vibrato.
    let settings = [("a_amount", json!(0.15)), ("offset", json!(0.85))];
    let tremolo = patch.add("combine", &settings);
    patch.wire(
        (&player, OUT),
        (&tremolo, PortId::AudioInput0),
        1.0,
        Additive,
    );
    patch.wire((&tremolo, OUT), (&mixer, PortId::GainMod), 1.0, Vca);
    let phrase = [
        note(0.0, 0.9, 110.0, 0.4),
        note(0.95, 1.1, 220.0, 1.0),
        note(1.15, 1.3, 330.0, 0.7),
        note(1.35, 1.5, 440.0, 1.0),
        // No gap: the pitch goes on without a new note.
        note(1.5, 1.9, 554.37, 1.0),
        note(1.9, 3.0, 659.26, 1.0),
        note(3.02, 4.5, 82.41, 0.3),
    ];
    let plain = patch.play(&phrase, 5.0);
    patch.add("rotary", &[("speed", json!(2)), ("drive", json!(0))]);
    patch.add(
        "equalizer",
        &[("low_gain", json!(4)), ("mid1_gain", json!(-3))],
    );
    let whole = patch.play(&phrase, 5.0);
    for x in plain.iter().chain(&whole) {
        let still = mean(x) / rms(x);
        assert!(still.abs() < 2e-3, "DC: {still}");
        assert!(clicks(x) < -60.0, "a click: {} dB", clicks(x));
        assert!(rms(part(x, 4.8, 5.0)) < 1e-4, "it ends");
    }
}

/// Added to a patch it plays at once: every note strikes the envelope again, at its own pitch, at
/// the tempo the host says; taken away again, the key is a key.
#[test]
fn an_arpeggiator_plays_as_soon_as_it_is_there() {
    let mut patch = Patch::new(0);
    let env = patch.id("envelope");
    for (key, value) in [("decay", 0.05), ("sustain", 0.0), ("release", 0.02)] {
        patch.set(&env, key, json!(value));
    }
    let plain = patch.play(&[note(0.0, 1.9, 220.0, 1.0)], 2.0);
    let arp = patch.add("arpeggiator", &[("chord", json!(3)), ("octaves", json!(1))]);
    // (120 beats a minute where nobody says more: an eighth of a second for a sixteenth.)
    let [left, _] = patch.play(&[note(0.0, 1.9, 220.0, 1.0)], 2.0);
    for (i, semitones) in [0.0f32, 3.0, 7.0, 0.0, 3.0, 7.0].into_iter().enumerate() {
        let from = i as f32 * 0.125;
        let struck = widest(part(&left, from, from + 0.03));
        let before = widest(part(&left, from + 0.11, from + 0.124));
        assert!(
            struck > 0.1 && before < 0.1 * struck,
            "{i}: {before} {struck}"
        );
        let hz = 220.0 * (semitones / 12.0).exp2();
        let cents = cents(part(&left, from + 0.01, from + 0.05), hz);
        assert!(mean(&cents).abs() < 3.0, "{i}: {cents:?}");
    }
    // A voice has one, and the gate mixer's input is the engine's own to wire.
    assert!(patch.doc.add_node("arpeggiator").is_err());
    patch.doc.remove_node(&arp).unwrap();
    assert_eq!(patch.play(&[note(0.0, 1.9, 220.0, 1.0)], 2.0), plain);
}
