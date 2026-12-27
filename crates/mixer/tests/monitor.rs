//! A synth that monitors: what comes in at the computer's input (`Mixer::set_input`) sounds
//! through a patch with an `audio_input` node while `SourceEvent::Monitor` is on, with keys played
//! or not, and goes on when a rebuilt synth takes over.

use cubed_dsp::patch_edit::PatchDoc;
use cubed_dsp::traits::PortId;
use cubed_mixer::{
    swap_commands, BusId, BusSettings, Command, HeldNote, Mixer, MixerConfig, PlaySource,
    SourceEvent, SourceId, Start, SynthBuild, SynthSource, VoiceId,
};

const RATE: f32 = 48_000.0;
const BUS: BusId = BusId(1);
const VOICE: VoiceId = VoiceId(1);
/// What a voice's mixer leaves of a side in the middle.
const CENTRE: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// The input into both sides of the voice, as it is, and no more.
fn clean() -> String {
    let mut doc = PatchDoc::new("Clean");
    for effect in doc.effects() {
        doc.remove_node(&effect.id).unwrap();
    }
    let nodes = doc.nodes();
    let first = |kind: &str| {
        nodes
            .iter()
            .find(|n| n.type_name == kind)
            .unwrap()
            .id
            .clone()
    };
    doc.remove_node(&first("oscillator")).unwrap();
    doc.remove_node(&first("envelope")).unwrap();
    let mixer = first("mixer");
    for c in doc.connections() {
        if c.to_id == mixer {
            doc.disconnect(&c.from_id, c.from_port.unwrap(), &c.to_id, c.to_port)
                .unwrap();
        }
    }
    let input = doc.add_node("audio_input").unwrap();
    for (from, to) in [
        (PortId::AudioOutput0, PortId::AudioInput0),
        (PortId::AudioOutput1, PortId::AudioInput1),
    ] {
        doc.connect(&input, from, &mixer, to, 1.0, 2, 0).unwrap();
    }
    assert_eq!(doc.validate(), Vec::<String>::new());
    doc.to_json()
}

fn event(event: SourceEvent) -> Command {
    let voice = VOICE;
    Command::SourceEvent { voice, event }
}

fn key(note: u8) -> Command {
    event(SourceEvent::NoteOn {
        note,
        velocity: 0.3,
        duration: 0,
    })
}

fn synth(json: &str, monitor: bool) -> Box<SynthSource> {
    let build = SynthBuild {
        monitor,
        ..SynthBuild::default()
    };
    Box::new(SynthSource::from_patch_with(json, RATE, &build).unwrap())
}

/// A mixer with the synth playing on a bus.
fn playing(synth: Box<SynthSource>, start: Start) -> Mixer {
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: RATE,
        ..MixerConfig::default()
    });
    mixer.apply(Command::SetBus(BUS, BusSettings::default()));
    mixer.apply(Command::PrepareSource(SourceId(0), synth));
    mixer.apply(Command::PlaySource(PlaySource {
        start,
        ..PlaySource::new(VOICE, SourceId(0), BUS)
    }));
    mixer
}

/// A tone for each side, on and on.
struct Tones(usize);

impl Tones {
    fn at(i: usize) -> [f32; 2] {
        let wave = |hz: f32| (i as f32 * std::f32::consts::TAU * hz / RATE).sin();
        [0.4 * wave(375.0), 0.2 * wave(750.0)]
    }

    /// Plays them into the mixer for `blocks` blocks of `size`: what comes out, by frames.
    fn play(&mut self, mixer: &mut Mixer, blocks: usize, size: usize) -> Vec<[f32; 2]> {
        let mut heard = Vec::new();
        for _ in 0..blocks {
            let came: Vec<[f32; 2]> = (self.0..self.0 + size).map(Tones::at).collect();
            self.0 += size;
            let side = |s: usize| came.iter().map(|f| f[s]).collect::<Vec<_>>();
            let (mut left, mut right) = (vec![0.0; size], vec![0.0; size]);
            if mixer.listens() {
                mixer.set_input(&side(0), &side(1));
            }
            mixer.process(&mut left, &mut right);
            heard.extend(left.into_iter().zip(right).map(|(l, r)| [l, r]));
        }
        heard
    }
}

fn loudest(heard: &[[f32; 2]]) -> f32 {
    heard.iter().flatten().fold(0.0, |a, x| a.max(x.abs()))
}

/// The largest step from one frame to the next: a click is one the tones do not have.
fn step(heard: &[[f32; 2]]) -> f32 {
    let steps = heard
        .windows(2)
        .flat_map(|w| [w[1][0] - w[0][0], w[1][1] - w[0][1]]);
    steps.fold(0.0, |a, x| a.max(x.abs()))
}

/// How far what is heard is from the tones that came in `late` frames before.
fn off(heard: &[[f32; 2]], first: usize, late: usize) -> f32 {
    let frames = heard.iter().enumerate().flat_map(|(i, now)| {
        let came = Tones::at(first + i - late);
        [now[0] - came[0] * CENTRE, now[1] - came[1] * CENTRE]
    });
    frames.fold(0.0, |a, x| a.max(x.abs()))
}

/// Steps of the tones, and what a fade of 10 ms adds.
const STEP: f32 = 0.4 * CENTRE * 0.0492 + 0.002;

#[test]
fn what_comes_in_is_heard_at_once_while_it_is_monitored() {
    let mut mixer = playing(synth(&clean(), false), Start::Now);
    let mut tones = Tones(0);
    assert!(!mixer.listens());
    assert_eq!(loudest(&tones.play(&mut mixer, 40, 128)), 0.0);

    mixer.apply(event(SourceEvent::Monitor(true)));
    assert!(mixer.listens());
    let mut all = tones.play(&mut mixer, 8, 128);
    let first = tones.0;
    let heard = tones.play(&mut mixer, 40, 128);
    assert!(off(&heard, first, 0) < 1e-3, "{}", off(&heard, first, 0));
    all.extend(heard);

    // Switched off it fades, and then it costs nothing.
    mixer.apply(event(SourceEvent::Monitor(false)));
    all.extend(tones.play(&mut mixer, 40, 128));
    assert!(step(&all) < STEP, "{}", step(&all));
    assert!(!mixer.listens());
    assert_eq!(loudest(&all[all.len() - 128..]), 0.0);
}

#[test]
fn keys_and_their_release_leave_it_open_and_as_loud() {
    let mut mixer = playing(synth(&clean(), true), Start::Now);
    let mut tones = Tones(0);
    let mut all = tones.play(&mut mixer, 10, 128);
    for command in [
        key(60),
        key(67),
        event(SourceEvent::NoteOff { note: 67 }),
        event(SourceEvent::NoteOff { note: 60 }),
        event(SourceEvent::AllNotesOff),
    ] {
        mixer.apply(command);
        let first = tones.0;
        let heard = tones.play(&mut mixer, 20, 128);
        assert!(off(&heard, first, 0) < 1e-3, "{}", off(&heard, first, 0));
        all.extend(heard);
    }
    assert!(step(&all) < STEP, "{}", step(&all));
}

#[test]
fn blocks_that_are_no_blocks_of_the_engine_lose_nothing() {
    // The device's own size, and a voice that starts within a block.
    for (size, start) in [
        (100, Start::Now),
        (37, Start::Now),
        (128, Start::AtFrame(50)),
    ] {
        let mut mixer = playing(synth(&clean(), true), start);
        let mut tones = Tones(0);
        tones.play(&mut mixer, 9_600 / size, size);
        let first = tones.0;
        let heard = tones.play(&mut mixer, 48_000 / size, size);
        let late =
            (0..128).min_by(|a, b| off(&heard, first, *a).total_cmp(&off(&heard, first, *b)));
        let late = late.unwrap();
        println!("blocks of {size}: {late} frames late");
        assert!(
            off(&heard, first, late) < 1e-3,
            "{size}: {}",
            off(&heard, first, late)
        );
    }
}

#[test]
fn a_patch_without_an_input_plays_as_before() {
    let json = PatchDoc::new("init").to_json();
    let run = |monitor: bool| {
        cubed_dsp::seed::set_seed(7);
        let mut mixer = playing(synth(&json, monitor), Start::Now);
        mixer.apply(event(SourceEvent::Monitor(monitor)));
        assert!(!mixer.listens());
        mixer.apply(key(60));
        mixer.set_input(&[0.5; 128], &[0.5; 128]);
        Tones(0).play(&mut mixer, 100, 128)
    };
    assert!(run(true) == run(false), "to the bit");
    assert!(loudest(&run(true)) > 0.05);
}

#[test]
fn a_synth_that_takes_over_goes_on_with_it() {
    let json = clean();
    let mut mixer = playing(synth(&json, true), Start::Now);
    let mut tones = Tones(0);
    let mut all = tones.play(&mut mixer, 40, 128);
    let build = SynthBuild {
        monitor: true,
        warm_blocks: 20,
        held: vec![HeldNote {
            note: 64,
            velocity: 0.5,
        }],
        ..SynthBuild::default()
    };
    let next = Box::new(SynthSource::from_patch_with(&json, RATE, &build).unwrap());
    mixer.apply(Command::PrepareSource(SourceId(1), next));
    for command in swap_commands(VOICE, PlaySource::new(VoiceId(2), SourceId(1), BUS), 2_000) {
        mixer.apply(command);
    }
    let first = tones.0;
    let heard = tones.play(&mut mixer, 60, 128);
    println!("off by {} while it changes over", off(&heard, first, 0));
    // (The new voice's rise goes through the smoothing every gain has and is some 9 ms behind the
    // old one's fall, whatever they play: a fifth less in the middle of 2,000 frames.)
    assert!(off(&heard, first, 0) < 0.07, "{}", off(&heard, first, 0));
    assert!(off(&heard[50 * 128..], first + 50 * 128, 0) < 1e-3);
    assert!(!mixer.is_playing(VOICE) && mixer.is_playing(VoiceId(2)));
    all.extend(heard);
    assert!(step(&all) < STEP, "{}", step(&all));
}
