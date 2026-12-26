//! A synth patch as a mixer voice, played by note events.

use cubed_mixer::{
    BusId, BusSettings, Command, Event, Mixer, MixerConfig, PlaySource, SourceEvent, SourceId,
    SynthSource, VoiceId,
};

const RATE: f32 = 48_000.0;
const BUS: BusId = BusId(1);

fn patch() -> String {
    std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../dsp/tests/real_patch.json"
    ))
    .unwrap()
}

fn mixer_with(source: SynthSource) -> Mixer {
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: RATE,
        ..MixerConfig::default()
    });
    mixer.apply(Command::SetBus(BUS, BusSettings::default()));
    mixer.apply(Command::PrepareSource(SourceId(0), Box::new(source)));
    mixer.apply(Command::PlaySource(PlaySource::new(
        VoiceId(1),
        SourceId(0),
        BUS,
    )));
    mixer
}

fn note(mixer: &mut Mixer, event: SourceEvent) {
    mixer.apply(Command::SourceEvent {
        voice: VoiceId(1),
        event,
    });
}

fn rms_of(mixer: &mut Mixer, frames: usize) -> f32 {
    // Odd block lengths, so the synth's own blocks do not line up.
    let mut sum = 0.0;
    let mut done = 0;
    while done < frames {
        let n = (frames - done).min(97);
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        mixer.process(&mut l, &mut r);
        sum += l.iter().map(|s| s * s).sum::<f32>();
        done += n;
    }
    (sum / frames as f32).sqrt()
}

#[test]
fn notes_play_and_release() {
    let mut mixer = mixer_with(SynthSource::from_patch(&patch(), RATE).unwrap());
    assert!(rms_of(&mut mixer, 4_800) < 1e-4, "silent before a note");
    note(
        &mut mixer,
        SourceEvent::NoteOn {
            note: 60,
            velocity: 1.0,
            duration: 0,
        },
    );
    let held = rms_of(&mut mixer, 12_000);
    assert!(held > 0.01, "the note is heard: {held}");
    note(&mut mixer, SourceEvent::NoteOff { note: 60 });
    rms_of(&mut mixer, 48_000);
    let after = rms_of(&mut mixer, 4_800);
    assert!(after < held * 0.1, "released: {after} vs {held}");
    // A held synth voice plays on until it is stopped.
    assert_eq!(mixer.stats().voices, 1);
}

#[test]
fn more_notes_than_voices_steal_the_oldest() {
    let mut mixer = mixer_with(SynthSource::from_patch(&patch(), RATE).unwrap());
    for k in 0..12 {
        note(
            &mut mixer,
            SourceEvent::NoteOn {
                note: 48 + k,
                velocity: 0.8,
                duration: 0,
            },
        );
        rms_of(&mut mixer, 512);
    }
    let chord = rms_of(&mut mixer, 9_600);
    assert!(chord.is_finite() && chord > 0.01, "{chord}");
    note(&mut mixer, SourceEvent::AllNotesOff);
    rms_of(&mut mixer, 96_000);
    assert!(rms_of(&mut mixer, 4_800) < chord * 0.1);
}

#[test]
fn a_one_shot_note_ends_its_voice() {
    let mut mixer = mixer_with(SynthSource::from_patch(&patch(), RATE).unwrap().one_shot());
    note(
        &mut mixer,
        SourceEvent::NoteOn {
            note: 72,
            velocity: 1.0,
            duration: 4_800,
        },
    );
    let mut ended = false;
    let (mut l, mut r) = (vec![0.0; 128], vec![0.0; 128]);
    for _ in 0..(RATE as usize * 10 / 128) {
        mixer.process(&mut l, &mut r);
        mixer.drain_events(|e| ended |= e == Event::Ended(VoiceId(1)));
        if ended {
            break;
        }
    }
    assert!(ended, "the voice ends after its note dies away");
}

#[test]
fn an_oversampled_patch_plays_as_loud_and_says_how_late() {
    let play = |oversampling: u32| {
        let mut patch: serde_json::Value = serde_json::from_str(&patch()).unwrap();
        patch["synthState"]["oversampling"] = oversampling.into();
        let source = SynthSource::from_patch(&patch.to_string(), RATE).unwrap();
        let late = source.voice_latency_frames();
        let mut mixer = mixer_with(source);
        note(
            &mut mixer,
            SourceEvent::NoteOn {
                note: 60,
                velocity: 1.0,
                duration: 0,
            },
        );
        (late, rms_of(&mut mixer, 24_000))
    };
    let (late, plain) = play(1);
    assert_eq!(late, 0);
    for (oversampling, frames) in [(2, 23), (4, 26)] {
        let (late, level) = play(oversampling);
        assert_eq!(late, frames);
        assert!((level / plain - 1.0).abs() < 0.1, "{level} for {plain}");
    }
}

/// A plucked patch: an envelope that has fallen to nothing after 0.15 s, held or not.
fn pluck(voices: usize) -> String {
    let mut doc = cubed_dsp::patch_edit::PatchDoc::new("pluck");
    let env = doc
        .nodes()
        .iter()
        .find(|n| n.type_name == "envelope")
        .map(|n| n.id.clone())
        .unwrap();
    for (key, value) in [
        ("attack", 0.001),
        ("decay", 0.15),
        ("sustain", 0.0),
        ("release", 0.02),
    ] {
        doc.set_param(&env, key, &serde_json::json!(value)).unwrap();
    }
    doc.set_voice_count(voices).unwrap();
    doc.to_json()
}

fn on(note: u8, duration: u32) -> SourceEvent {
    SourceEvent::NoteOn {
        note,
        velocity: 1.0,
        duration,
    }
}

#[test]
fn a_note_that_takes_a_held_voice_is_struck_like_any_other() {
    let mut mixer = mixer_with(SynthSource::from_patch(&pluck(2), RATE).unwrap());
    note(&mut mixer, on(60, 0));
    let first = rms_of(&mut mixer, 4_800);
    note(&mut mixer, on(64, 0));
    rms_of(&mut mixer, 48_000);
    // Both voices are held, long silent. Take one, then the other.
    for k in [67, 72] {
        note(&mut mixer, on(k, 0));
        let stolen = rms_of(&mut mixer, 4_800);
        assert!(stolen > 0.8 * first, "{stolen}, a first note {first}");
        rms_of(&mut mixer, 48_000);
    }
}

#[test]
fn taking_a_loud_voice_does_not_click() {
    let mut mixer = mixer_with(SynthSource::from_patch(&pluck(2), RATE).unwrap());
    let mut step_after = |events: &[SourceEvent]| {
        for event in events {
            note(&mut mixer, *event);
        }
        let (mut l, mut r) = (vec![0.0; 1_200], vec![0.0; 1_200]);
        mixer.process(&mut l, &mut r);
        l.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()))
    };
    let struck = step_after(&[on(45, 0), on(48, 0)]);
    let stolen = step_after(&[on(50, 0)]);
    assert!(stolen < 1.5 * struck, "{stolen}, struck {struck}");
}

#[test]
fn a_note_let_go_at_once_is_still_heard() {
    for voices in [1, 4] {
        let mut mixer = mixer_with(SynthSource::from_patch(&pluck(voices), RATE).unwrap());
        note(&mut mixer, on(60, 0));
        note(&mut mixer, SourceEvent::NoteOff { note: 60 });
        assert!(rms_of(&mut mixer, 1_200) > 0.01, "{voices} voices");
        assert!(rms_of(&mut mixer, 9_600) < 0.01);
        assert!(rms_of(&mut mixer, 4_800) < 1e-4, "and it ends");
    }
}

#[test]
fn a_repeated_note_is_struck_again_on_a_patch_of_one_voice() {
    let mut mixer = mixer_with(SynthSource::from_patch(&pluck(1), RATE).unwrap());
    note(&mut mixer, on(60, 0));
    let first = rms_of(&mut mixer, 4_800);
    rms_of(&mut mixer, 24_000);
    note(&mut mixer, on(60, 0));
    assert!(
        rms_of(&mut mixer, 4_800) > 0.8 * first,
        "without a note off"
    );
    rms_of(&mut mixer, 24_000);
    note(&mut mixer, SourceEvent::NoteOff { note: 60 });
    note(&mut mixer, on(62, 0));
    assert!(
        rms_of(&mut mixer, 4_800) > 0.8 * first,
        "with one just before"
    );
    rms_of(&mut mixer, 24_000);
    note(&mut mixer, on(65, 0));
    assert!(
        rms_of(&mut mixer, 4_800) > 0.8 * first,
        "over a note that is held"
    );
}

/// A patch of one voice ties its notes when it says so: with a glide that is on, or with
/// `playing`. The envelope goes on (here: stays silent).
#[test]
fn one_voice_that_glides_plays_legato() {
    let of = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut patch: serde_json::Value = serde_json::from_str(&pluck(1)).unwrap();
        change(&mut patch);
        let source = SynthSource::from_patch(&patch.to_string(), RATE).unwrap();
        let mut mixer = mixer_with(source);
        note(&mut mixer, on(60, 0));
        let first = rms_of(&mut mixer, 4_800);
        rms_of(&mut mixer, 24_000);
        note(&mut mixer, on(65, 0));
        rms_of(&mut mixer, 4_800) / first
    };
    let glide = |active: bool, time: f64| {
        of(&|patch| {
            let glides = patch["synthState"]["glides"].as_object_mut().unwrap();
            for glide in glides.values_mut() {
                glide["active"] = active.into();
                glide["time"] = time.into();
            }
        })
    };
    assert!(glide(true, 0.05) < 0.01, "a glide");
    assert!(glide(false, 0.05) > 0.8, "one that is off");
    assert!(glide(true, 0.0) > 0.8, "one that takes no time");
}

#[cfg(feature = "songs")]
#[test]
fn one_voice_that_says_it_is_tied_plays_legato() {
    let tied = |mono: bool, legato: bool| {
        let mut patch: serde_json::Value = serde_json::from_str(&pluck(1)).unwrap();
        patch["playing"] = serde_json::json!({"mono": mono, "legato": legato});
        let source = SynthSource::from_patch(&patch.to_string(), RATE).unwrap();
        let mut mixer = mixer_with(source);
        note(&mut mixer, on(60, 0));
        let first = rms_of(&mut mixer, 4_800);
        rms_of(&mut mixer, 24_000);
        note(&mut mixer, on(65, 0));
        rms_of(&mut mixer, 4_800) / first
    };
    assert!(tied(true, true) < 0.01);
    assert!(tied(true, false) > 0.8);
    assert!(tied(false, true) > 0.8);
}

#[test]
fn a_notes_duration_ends_it() {
    let mut mixer = mixer_with(SynthSource::from_patch(&patch(), RATE).unwrap());
    note(&mut mixer, on(60, 9_600));
    let held = rms_of(&mut mixer, 9_600);
    rms_of(&mut mixer, 48_000);
    let after = rms_of(&mut mixer, 4_800);
    assert!(held > 0.01 && after < 0.1 * held, "{held} then {after}");
}

/// Debris that starts to fall a second after the note.
#[test]
fn a_one_shot_waits_for_what_is_still_to_come() {
    use cubed_dsp::{patch_edit::PatchDoc, PortId};
    let mut doc = PatchDoc::new("debris");
    for kind in ["oscillator", "envelope"] {
        let node = doc.nodes().into_iter().find(|n| n.type_name == kind);
        doc.remove_node(&node.unwrap().id).unwrap();
    }
    let mixer = doc.nodes().into_iter().find(|n| n.type_name == "mixer");
    let debris = doc.add_node("particles").unwrap();
    for (key, value) in [("mode", 1.0), ("delay", 1.0), ("density", 200.0)] {
        doc.set_param(&debris, key, &serde_json::json!(value))
            .unwrap();
    }
    let (out, into) = (PortId::AudioOutput0, PortId::AudioInput0);
    doc.connect(&debris, out, &mixer.unwrap().id, into, 1.0, 2, 0)
        .unwrap();
    let source = SynthSource::from_patch(&doc.to_json(), RATE).unwrap();
    let mut mixer = mixer_with(source.one_shot());
    note(&mut mixer, on(60, 4_800));
    assert!(rms_of(&mut mixer, 40_000) < 1e-4, "silent before");
    assert!(rms_of(&mut mixer, 24_000) > 1e-3, "and it falls");
    let mut ended = false;
    let (mut l, mut r) = (vec![0.0; 128], vec![0.0; 128]);
    for _ in 0..(RATE as usize * 10 / 128) {
        mixer.process(&mut l, &mut r);
        mixer.drain_events(|e| ended |= e == Event::Ended(VoiceId(1)));
    }
    assert!(ended, "it ends when nothing more comes");
}

/// The init patch with a short release and one of its effects running.
fn patch_with(effect: &str, params: &[(&str, f64)]) -> String {
    use serde_json::json;
    let mut doc = cubed_dsp::patch_edit::PatchDoc::new("effect");
    let find = |doc: &cubed_dsp::patch_edit::PatchDoc, kind: &str| {
        let node = doc.nodes().into_iter().find(|n| n.type_name == kind);
        node.unwrap().id
    };
    let (env, effect) = (find(&doc, "envelope"), find(&doc, effect));
    doc.set_param(&env, "release", &json!(0.01)).unwrap();
    doc.set_param(&effect, "active", &json!(true)).unwrap();
    for (key, value) in params {
        doc.set_param(&effect, key, &json!(value)).unwrap();
    }
    doc.to_json()
}

/// A 50 ms one-shot note of a patch: the loudest from half a second on, and the
/// seconds until its voice ends, if it does within ten.
fn one_shot(patch: &str) -> (f32, Option<f32>) {
    let mut mixer = mixer_with(SynthSource::from_patch(patch, RATE).unwrap().one_shot());
    note(&mut mixer, on(60, 2_400));
    let (mut l, mut r) = (vec![0.0; 128], vec![0.0; 128]);
    let (mut late, mut ended) = (0f32, false);
    for block in 0..(RATE as usize * 10 / 128) {
        mixer.process(&mut l, &mut r);
        let time = (block * 128) as f32 / RATE;
        if time > 0.5 {
            late = l.iter().fold(late, |peak, x| peak.max(x.abs()));
        }
        mixer.drain_events(|e| ended |= e == Event::Ended(VoiceId(1)));
        if ended {
            return (late, Some(time));
        }
    }
    (late, None)
}

#[test]
fn a_one_shot_waits_for_its_echo() {
    let echo = [
        ("tempo_sync", 0.0),
        ("delayMs", 900.0),
        ("feedback", 0.0),
        ("wetMix", 0.5),
    ];
    let (late, ended) = one_shot(&patch_with("delay", &echo));
    assert!(
        late > 0.01,
        "the echo after 0.9 s: {late}, ended at {ended:?}"
    );
    assert!(
        ended.is_some_and(|s| s < 3.0),
        "and then it ends: {ended:?}"
    );
}

#[test]
fn a_one_shot_with_a_bitcrusher_ends() {
    // Its silence is a constant half a step off zero.
    let (_, ended) = one_shot(&patch_with("bitcrusher", &[("bits", 8.0), ("mix", 1.0)]));
    assert!(ended.is_some_and(|s| s < 2.0), "it ended at {ended:?}");
}

#[test]
fn a_note_takes_a_silent_voice_before_one_that_rings_on() {
    use serde_json::json;
    let mut doc = cubed_dsp::patch_edit::PatchDoc::new("tail");
    let env = doc.nodes().into_iter().find(|n| n.type_name == "envelope");
    doc.set_param(&env.unwrap().id, "release", &json!(3.0))
        .unwrap();
    doc.set_voice_count(3).unwrap();
    let json = doc.to_json();
    // The pitch of the longest held note as it ends, once two others are long over;
    // the note that follows is an octave up, so it has nothing at that pitch.
    let tail = |another: bool| {
        let mut mixer = mixer_with(SynthSource::from_patch(&json, RATE).unwrap());
        note(&mut mixer, on(60, 0));
        note(&mut mixer, on(72, 480));
        note(&mut mixer, on(72, 480));
        rms_of(&mut mixer, 5 * 48_000);
        note(&mut mixer, SourceEvent::NoteOff { note: 60 });
        rms_of(&mut mixer, 2_400);
        if another {
            note(&mut mixer, on(72, 480));
        }
        let (mut l, mut r) = (vec![0.0; 128], vec![0.0; 128]);
        let (mut re, mut im) = (0.0f32, 0.0f32);
        for frame in 0..12_032 {
            if frame % 128 == 0 {
                mixer.process(&mut l, &mut r);
            }
            let turn = std::f32::consts::TAU * 261.6256 / RATE * frame as f32;
            re += l[frame % 128] * turn.cos();
            im += l[frame % 128] * turn.sin();
        }
        2.0 * re.hypot(im) / 12_032.0
    };
    let (alone, with) = (tail(false), tail(true));
    assert!(alone > 0.01, "it rings: {alone}");
    assert!(with > 0.9 * alone, "cut from {alone} to {with}");
}
