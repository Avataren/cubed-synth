//! What follows the tempo in a patch is heard on the song's beat, whichever way its note comes: a
//! cell, a clip, a key on a track, a MIDI file, a synth or a MIDI synth played beside the song or
//! alone, a patch by itself; and not from a recording of another tempo.

#![cfg(feature = "songs")]

#[path = "common/clip_song.rs"]
mod clip_song;
#[path = "common/midi_bank.rs"]
mod midi_bank;
#[path = "common/midi_songs.rs"]
mod midi_songs;

use std::sync::Arc;

use clip_song::{cells, clip, onsets, put};
use cubed_midi::{Meta, MidiFile, Sequence, Track};
use cubed_mixer::midi::{
    LiveSounds, MidiBank, MidiSongPlayer, MidiSynthSource, Recordings, SynthOptions,
};
use cubed_mixer::songs::{LiveControl, NativeBuild, NativeSongPlayer, PlayerSong, SongOptions};
use cubed_mixer::{
    BusId, Command, Mixer, MixerConfig, PlaySource, SongControl, SongLoop, Source, SourceEvent,
    SourceId, SynthBuild, SynthSource, VoiceId,
};
use cubed_tracker::native::{NativeSong, Number};
use midi_songs::QUARTER;
use serde_json::{json, Value};

const RATE: f32 = 48_000.0;
/// Frames of a sixteenth at 120 beats a minute.
const STEP: usize = 6_000;
const SONG: VoiceId = VoiceId(0);
const KEYS: VoiceId = VoiceId(1);

/// A sound on the first of two sixteenths, on the song's beat.
fn on_beat() -> Value {
    midi_bank::Patch::steps("steps", json!({"tempo_sync": true, "restart": false}))
}

fn mixer(block: usize, song: Option<Box<dyn Source>>, keys: Option<Box<dyn Source>>) -> Mixer {
    let mut mixer = Mixer::new(MixerConfig {
        sample_rate: RATE,
        max_block: block,
        ..Default::default()
    });
    for (voice, source) in [(SONG, song), (KEYS, keys)] {
        let Some(source) = source else { continue };
        let slot = SourceId(voice.0 as u32);
        mixer.apply(Command::PrepareSource(slot, source));
        mixer.apply(Command::PlaySource(PlaySource::new(
            voice,
            slot,
            BusId::MASTER,
        )));
    }
    mixer
}

fn run(mixer: &mut Mixer, frames: usize) -> Vec<f32> {
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    mixer.process(&mut left, &mut right);
    left
}

fn tell(mixer: &mut Mixer, voice: VoiceId, event: SourceEvent) {
    mixer.apply(Command::SourceEvent { voice, event });
}

/// Two patterns of sixteen rows at 120 beats a minute.
fn empty_song() -> NativeSong {
    let mut song = clip_song::song(&[on_beat().to_string()], &[16, 16], 2);
    song.bpm = Number::from(120);
    song
}

fn native(song: &NativeSong, build: &NativeBuild) -> Box<dyn Source> {
    let options = SongOptions::default();
    let player = NativeSongPlayer::new(song.clone(), RATE, options, false, build).unwrap();
    Box::new(PlayerSong::new(player, true, true))
}

/// The steps that sound begin within a frame of these.
fn begin_at(sound: &[f32], due: &[usize], what: &str) {
    let found = onsets(sound);
    assert!(found.len() >= due.len(), "{what}: {found:?}, not {due:?}");
    for (a, b) in found.iter().zip(due) {
        assert!(a.abs_diff(*b) <= 1, "{what}: {found:?}, not {due:?}");
    }
}

/// Rows of a tracker: the note is on the fifth, the steps begin on every other, and from the ninth
/// on they are at 90 beats a minute (8,000 frames).
#[test]
fn a_cell_and_a_clip_play_it_on_the_beat() {
    let due: Vec<usize> = [4, 6, 8].map(|row| row * STEP).to_vec();
    let due = [&due[..], &[8 * STEP + 16_000, 8 * STEP + 32_000]].concat();
    for block in [128, 480] {
        let mut song = empty_song();
        cells(
            &mut song,
            0,
            0,
            &[(4, "C-4", 1, "", ""), (8, "", 0, "", "F5A")],
        );
        let mut mixer = mixer(block, Some(native(&song, &NativeBuild::default())), None);
        begin_at(&run(&mut mixer, 90_000), &due, "a cell");

        let mut song = empty_song();
        cells(&mut song, 0, 0, &[(8, "", 0, "", "F5A")]);
        put(&mut song, 0, 1, clip(1, &[(4 * 240, 12 * 240, 60, 100)]));
        let mut mixer = self::mixer(block, Some(native(&song, &NativeBuild::default())), None);
        begin_at(&run(&mut mixer, 90_000), &due, "a clip");
    }
}

/// Keys held while the song plays: on a track of the song, on a synth beside it, and on a MIDI
/// synth beside it. They are struck where they happen to be, and play the rest of the step that
/// is on or wait for the next that sounds.
#[test]
fn a_key_beside_the_song_plays_it_on_the_songs_beat() {
    let build = NativeBuild {
        armed: vec![(1, 1)],
        ..NativeBuild::default()
    };
    let bank = bank();
    let sounds = LiveSounds::new().program(0, (0, 0), 0);
    let options = SynthOptions::default();
    for way in ["the song's own", "a synth", "a MIDI synth"] {
        for block in [128, 480] {
            let mut song = empty_song();
            cells(&mut song, 0, 0, &[(8, "", 0, "", "F5A")]);
            let keys: Option<Box<dyn Source>> = match way {
                "a synth" => Some(Box::new(
                    SynthSource::from_patch(&on_beat().to_string(), RATE).unwrap(),
                )),
                "a MIDI synth" => Some(Box::new(
                    MidiSynthSource::build(&bank, &sounds, RATE, &options).unwrap(),
                )),
                _ => None,
            };
            let mut mixer = mixer(block, Some(native(&song, &build)), keys);
            // Into the second step, which is silent.
            let before = run(&mut mixer, 9_600);
            assert!(onsets(&before).is_empty(), "{way}");
            let key = |down: bool| match way {
                "a synth" if down => SourceEvent::NoteOn {
                    note: 60,
                    velocity: 1.0,
                    duration: 0,
                },
                "a synth" => SourceEvent::NoteOff { note: 60 },
                _ => SourceEvent::Midi([if down { 0x90 } else { 0x80 }, 60, 127]),
            };
            if way == "the song's own" {
                mixer.apply(Command::SongLive {
                    voice: SONG,
                    control: LiveControl::KeyOn {
                        track: 1,
                        slot: 1,
                        pitch: 60,
                        velocity: 100,
                        touch: 1.0,
                    },
                });
            } else {
                tell(&mut mixer, KEYS, key(true));
            }
            let sound = run(&mut mixer, 90_000 - 9_600);
            let due = [2 * STEP, 4 * STEP, 6 * STEP, 8 * STEP, 64_000, 80_000];
            begin_at(&sound, &due.map(|at| at - 9_600), way);
        }
    }
}

/// A bank whose first program is the steps.
fn bank() -> MidiBank {
    let bank = json!({
        "name": "test",
        "level": 0.1,
        "patches": {"steps": on_beat()},
        "programs": [{"program": 0, "patch": "steps", "reverb": 0.0, "chorus": 0.0}],
        "kits": [],
    });
    MidiBank::parse(&bank.to_string()).unwrap()
}

fn midi(recordings: Recordings, tempos: &[(u64, f64)]) -> Box<dyn Source> {
    let mut track = Track::new();
    for &(quarter, bpm) in tempos {
        track.add(quarter * QUARTER as u64, Meta::bpm(bpm));
    }
    for bar in 0..2 {
        track.note(
            bar * 4 * QUARTER as u64,
            4 * QUARTER as u64 - 40,
            0,
            60,
            127,
        );
    }
    track.end = 8 * QUARTER as u64;
    let sequence = Arc::new(Sequence::new(&MidiFile::single(QUARTER, track)));
    let options = SynthOptions {
        recordings,
        ..SynthOptions::default()
    };
    let player = MidiSongPlayer::new(sequence, &bank(), RATE, &options).unwrap();
    Box::new(PlayerSong::new(player, true, true))
}

#[test]
fn a_midi_file_plays_it_on_its_beat() {
    for block in [128, 480] {
        let mut mixer = mixer(
            block,
            Some(midi(Recordings::Off, &[(0, 120.0), (2, 60.0)])),
            None,
        );
        tell(&mut mixer, SONG, SourceEvent::Song(SongControl::Play));
        let due = [0, 12_000, 24_000, 36_000, 48_000, 72_000, 96_000, 120_000];
        begin_at(&run(&mut mixer, 140_000), &due, "a MIDI file");
    }
}

/// The notes of a song that goes round come from memory the second time. Not these: they are of
/// the tempo they were heard at.
#[test]
fn no_recording_of_another_tempo_is_played() {
    let song = midi(Recordings::On { megabytes: 32 }, &[(0, 120.0)]);
    let mut mixer = mixer(128, Some(song), None);
    tell(
        &mut mixer,
        SONG,
        SourceEvent::Song(SongControl::Loop(SongLoop::None)),
    );
    tell(&mut mixer, SONG, SourceEvent::Song(SongControl::Play));
    // Two rounds, and the tempo is turned in the third, on its first quarter.
    run(&mut mixer, 2 * 192_000);
    tell(
        &mut mixer,
        SONG,
        SourceEvent::Song(SongControl::Timing {
            tempo: 80,
            speed: 0,
        }),
    );
    let sound = run(&mut mixer, 100_000);
    begin_at(
        &sound,
        &[0, 18_000, 36_000, 54_000, 72_000, 90_000],
        "round three",
    );
}

/// Nothing plays: a key begins the steps, which are as long as the tempo says that is set; and
/// when that is changed under it, as long as the new one from there on.
#[test]
fn a_synth_alone_has_the_tempo_that_was_set() {
    let synth = SynthSource::from_patch(&on_beat().to_string(), RATE).unwrap();
    let mut mixer = mixer(128, None, Some(Box::new(synth)));
    let key = |down: bool| match down {
        true => SourceEvent::NoteOn {
            note: 60,
            velocity: 1.0,
            duration: 0,
        },
        false => SourceEvent::NoteOff { note: 60 },
    };
    run(&mut mixer, 1_280);
    tell(&mut mixer, KEYS, key(true));
    begin_at(
        &run(&mut mixer, 48_000),
        &[0, 12_000, 24_000, 36_000],
        "120 of itself",
    );
    tell(&mut mixer, KEYS, key(false));
    run(&mut mixer, 12_800);
    mixer.apply(Command::SetTempo(90.0));
    tell(&mut mixer, KEYS, key(true));
    let sound = run(&mut mixer, 12_800);
    assert!(onsets(&sound).len() <= 1);
    // 1.6 steps of 8,000 frames were played: what is left of the second takes as long at 180.
    mixer.apply(Command::SetTempo(180.0));
    let sound = run(&mut mixer, 24_000);
    begin_at(&sound, &[1_600, 9_600, 17_600], "90 and then 180");
}

/// A patch by itself, without a mixer or a word of a tempo.
#[test]
fn a_patch_by_itself_plays_at_120() {
    let mut synth = SynthSource::from_patch(&on_beat().to_string(), RATE).unwrap();
    synth.event(SourceEvent::NoteOn {
        note: 60,
        velocity: 1.0,
        duration: 0,
    });
    let (mut left, mut right) = (vec![0.0; 48_000], vec![0.0; 48_000]);
    synth.render(&mut left, &mut right);
    begin_at(&left, &[0, 12_000, 24_000, 36_000], "by itself");
}

/// A synth that is built again from an edited patch, to take the place of one that plays: where
/// the song's beat is, its steps are already when it is swapped in.
#[test]
fn a_synth_that_takes_over_is_on_the_beat() {
    let mut song = empty_song();
    cells(&mut song, 0, 0, &[(0, "", 0, "", "F64")]);
    let mut mixer = mixer(128, Some(native(&song, &NativeBuild::default())), None);
    run(&mut mixer, 128 * 40);
    let build = SynthBuild {
        held: vec![cubed_mixer::HeldNote {
            note: 60,
            velocity: 1.0,
        }],
        warm_blocks: 100,
        ..SynthBuild::default()
    };
    let patch = on_beat().to_string();
    let mut synth = SynthSource::from_patch_on(&patch, RATE, &build, Some(&mixer.beat())).unwrap();
    let (mut left, mut right) = (vec![0.0; 30_000], vec![0.0; 30_000]);
    synth.render(&mut left, &mut right);
    // 7,200 frames a step at 100. It is in the first, which sounds.
    let from = 128 * 40;
    begin_at(&left, &[0, 14_400 - from, 28_800 - from], "taken over");
    assert!(onsets(&left[7_200 - from + 600..14_400 - from - 10]).is_empty());
}
