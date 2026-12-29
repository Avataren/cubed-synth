//! A MIDI song and a live MIDI synth allocate nothing and free nothing once they
//! are built: the blocks (sequencer, voices, engines, sends, output stage), the
//! transport, every kind of message, system exclusives, notes taken from each
//! other, programs that were not built, previews, mute and solo, the end of a
//! song, and the reads of the status and levels. A counting allocator in a test
//! binary of its own counts what the thread under test asks for. That nothing
//! locks is by construction: the synth is plain data its thread owns, and what
//! others read of it are atomics.

#![cfg(feature = "songs")]

#[path = "common/midi_songs.rs"]
mod midi_songs;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use cubed_midi::{Event, Message, MidiFile, Sequence};
use cubed_mixer::midi::{
    LiveSounds, MidiBank, MidiSongPlayer, MidiSynth, MidiSynthSource, Recordings, SynthOptions,
    BLOCK,
};
use cubed_mixer::songs::{open_midi, SongData, SongOptions, SongPlayer};
use cubed_mixer::{wire, Command, SongControl, SongLoop, Source, SourceEvent, VoiceId};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static CALLS: Cell<u64> = const { Cell::new(0) };
}

/// Counts what the thread that switched counting on asks of the allocator.
struct Counting;

fn count() {
    if COUNTING.with(Cell::get) {
        CALLS.with(|n| n.set(n.get() + 1));
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        System.realloc(ptr, layout, new_size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count();
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Allocations, reallocations and frees while a closure ran.
fn calls_in<R>(f: impl FnOnce() -> R) -> (R, u64) {
    CALLS.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));
    let result = f();
    COUNTING.with(|c| c.set(false));
    (result, CALLS.with(Cell::get))
}

const RATE: f32 = 48_000.0;

fn dense() -> Vec<u8> {
    midi_songs::dense(2).write()
}

fn song(bytes: &[u8], looped: bool, stopped: bool) -> Box<dyn Source> {
    song_with(bytes, looped, stopped, Recordings::Off)
}

fn song_with(bytes: &[u8], looped: bool, stopped: bool, recordings: Recordings) -> Box<dyn Source> {
    // Few voices, so that they are taken from each other all the time.
    let synth = SynthOptions {
        max_voices: 24,
        recordings,
        ..SynthOptions::default()
    };
    let options = SongOptions {
        looped,
        ..SongOptions::default()
    };
    open_midi(
        bytes,
        MidiBank::general_midi(),
        RATE,
        options,
        stopped,
        &synth,
    )
    .unwrap()
}

#[test]
fn a_playing_song_is_driven_without_an_allocation() {
    drive(song(&dense(), true, true));
}

/// Notes that are kept and played from memory: with room for all of them, and with room for so
/// few that every note throws others out.
#[test]
fn a_song_that_keeps_its_notes_allocates_nothing_either() {
    for megabytes in [64, 1, 0] {
        let on = Recordings::On { megabytes };
        drive(song_with(&dense(), true, true, on));
    }
}

/// Another synth takes over, the one before dies away and is fetched.
#[test]
fn a_song_changes_its_sounds_without_an_allocation() {
    let sequence = Arc::new(Sequence::new(&midi_songs::dense(8)));
    let options = SynthOptions::default();
    let bank = MidiBank::general_midi();
    let mut player = MidiSongPlayer::new(sequence, bank, RATE, &options).unwrap();
    player.control(SongControl::Play);
    player.set_scopes(true);
    let mut data = SongData::Synth(Box::new(player.sounds().build(bank).unwrap()));
    let mut again = SongData::Synth(Box::new(player.sounds().build(bank).unwrap()));
    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
    let mut back = [SongData::Nothing, SongData::Nothing];
    let ((), calls) = calls_in(|| {
        for block in 0..1200 {
            match block {
                300 => player.deliver(&mut data),
                310 => player.deliver(&mut again),
                600 => player.deliver(&mut back[0]),
                1100 => player.deliver(&mut back[1]),
                _ => {}
            }
            player.render(&mut left, &mut right);
        }
    });
    assert_eq!(calls, 0);
    for data in [&data, &again] {
        assert!(matches!(data, SongData::Nothing), "{}", data.name());
    }
    for data in &back {
        assert!(matches!(data, SongData::Synth(_)), "{}", data.name());
    }
}

fn drive(mut song: Box<dyn Source>) {
    let reader = song.song_reader().unwrap();
    let encoded = |control: SongControl| {
        let mut bytes = Vec::new();
        let voice = VoiceId(3);
        let event = SourceEvent::Song(control);
        assert!(wire::encode(
            &Command::SourceEvent { voice, event },
            &mut bytes
        ));
        bytes
    };
    let controls: Vec<Vec<u8>> = [
        SongControl::Play,
        SongControl::Scopes(true),
        SongControl::Mute {
            channel: 3,
            on: true,
        },
        SongControl::Solo {
            channel: 9,
            on: true,
        },
        SongControl::SoloMask(0),
        SongControl::Seek { order: 1, row: 7 },
        SongControl::Timing {
            speed: 0,
            tempo: 250,
        },
        SongControl::Loop(SongLoop::Pattern { order: 0 }),
        SongControl::Loop(SongLoop::Range {
            order: 0,
            row0: 9,
            row1: 3,
        }),
        SongControl::PreviewOn {
            instrument: 4,
            note: 60,
            velocity: 0.8,
            duration: 900,
        },
        SongControl::PreviewOff,
        SongControl::Loop(SongLoop::None),
        SongControl::Looped(false),
        SongControl::Stop,
        SongControl::Seek {
            order: 9000,
            row: 9000,
        },
        SongControl::Play,
        SongControl::Looped(true),
        SongControl::MuteMask(!0),
        SongControl::MuteMask(0),
        SongControl::Seek { order: 0, row: 0 },
        SongControl::Timing { speed: 0, tempo: 0 },
    ]
    .into_iter()
    .map(encoded)
    .collect();
    let (peak, calls) = calls_in(|| {
        let mut peak = 0.0f32;
        for block in 0..2_500 {
            if block % 97 == 0 {
                let bytes = &controls[block / 97 % controls.len()];
                for command in wire::decode(bytes) {
                    if let Ok(Command::SourceEvent { event, .. }) = command {
                        song.event(event);
                    }
                }
            }
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            assert!(song.render(&mut left, &mut right));
            peak = left.iter().fold(peak, |a, x| a.max(x.abs()));
            let status = reader.status();
            assert!(status.order <= 4095);
        }
        peak
    });
    assert!(peak > 0.01);
    assert_eq!(calls, 0);
}

#[test]
fn a_song_that_ends_allocates_nothing_either() {
    let mut song = song(&dense(), false, false);
    let (frames, calls) = calls_in(|| {
        let mut frames = 0;
        // Chunks of any length.
        for n in (1..=700).cycle().step_by(37) {
            let (mut left, mut right) = ([0.0; 700], [0.0; 700]);
            frames += n;
            if !song.render(&mut left[..n], &mut right[..n]) || frames > 2_000_000 {
                break;
            }
        }
        frames
    });
    assert!(frames < 2_000_000, "it ends");
    assert_eq!(calls, 0);
}

/// Every status byte with every sort of data, and system exclusives.
#[test]
fn a_live_synth_takes_every_message_without_an_allocation() {
    let sounds = LiveSounds::new()
        .program(0, (0, 0), 0)
        .program(1, (0, 0), 33)
        .program(2, (0, 0), 80)
        // (An organ, whose wheel changes a setting of an effect.)
        .program(3, (0, 0), 16)
        .kit(9, 0, 1 << 36 | 1 << 42 | 1 << 46);
    let bank = MidiBank::general_midi();
    let options = SynthOptions::default();
    let mut source = MidiSynthSource::build(bank, &sounds, RATE, &options).unwrap();
    let ((), calls) = calls_in(|| {
        let mut dice = 7u32;
        let mut roll = || {
            dice = dice.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (dice >> 24) as u8
        };
        for _ in 0..1_500 {
            for _ in 0..8 {
                source.event(SourceEvent::Midi([roll(), roll(), roll()]));
                source.event(SourceEvent::Midi([
                    0x90 + roll() % 4,
                    roll() & 127,
                    roll() & 127,
                ]));
            }
            source.event(SourceEvent::NoteOn {
                note: roll(),
                velocity: roll() as f32 / 200.0,
                duration: roll() as u32 * 20,
            });
            source.event(SourceEvent::NoteOff { note: roll() });
            source.event(SourceEvent::Midi([0xB3, 1, roll() & 127]));
            source.event(SourceEvent::Midi([0xB0, 64, roll() & 127]));
            if roll() == 0 {
                source.event(SourceEvent::AllNotesOff);
            }
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            source.render(&mut left, &mut right);
            assert!(left.iter().all(|x| x.abs() < 1.0));
        }
    });
    assert_eq!(calls, 0);

    let mut synth = MidiSynth::new(bank, sounds.uses(), RATE, &options).unwrap();
    let ((), calls) = calls_in(|| {
        for head in [0x41u8, 0x43, 0x7E, 0x7F] {
            for i in 0..=255u8 {
                synth.sysex(3, &[head, 0x10, i, 0x12, 0x40, i, 0x7F, i, 4]);
                synth.sysex(4, &[head, 0x7F, 0x09, i & 3]);
                synth.sysex(5, &[]);
                synth.event(6, Event::SysEx(&[head, 0x7F, 0x04, i & 3, 0, i]));
            }
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            synth.render(&mut left, &mut right);
        }
    });
    assert_eq!(calls, 0);
}

/// Lines of a violin, a viola, a cello and a bass whose notes touch, overlap or leave a rest.
#[test]
fn a_line_of_solo_strings_allocates_nothing() {
    let bank = MidiBank::general_midi();
    let sounds = (0..4).fold(LiveSounds::new(), |sounds, i| {
        sounds.program(i, (0, 0), 40 + i)
    });
    let options = SynthOptions::default();
    let mut synth = MidiSynth::new(bank, sounds.uses(), RATE, &options).unwrap();
    let ((), calls) = calls_in(|| {
        for block in 0..4_000usize {
            let (count, at) = (block / 300, block % 300);
            for channel in 0..4 {
                let base = [67, 60, 48, 36][channel as usize];
                let key = |count: usize| base + (count * 5 % 7) as u8;
                let velocity = 80;
                // How many blocks of overlap (or rest) there are.
                let late = [0, 3, 40, 290][channel as usize];
                if at == 0 {
                    let key = key(count);
                    synth.message(
                        7,
                        Message::NoteOn {
                            channel,
                            key,
                            velocity,
                        },
                    );
                }
                if at == late && (count > 0 || late == 290) {
                    let key = key(count - (late < 290) as usize);
                    synth.message(
                        3,
                        Message::NoteOff {
                            channel,
                            key,
                            velocity,
                        },
                    );
                }
            }
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            synth.render(&mut left, &mut right);
            assert!(left.iter().all(|x| x.abs() < 1.0));
        }
    });
    assert_eq!(calls, 0);
}

/// Pianos under a pedal, slapped and popped basses, a guitar that slides, winds in a line, toms.
#[test]
fn a_band_of_physical_models_allocates_nothing() {
    let bank = MidiBank::general_midi();
    const PROGRAMS: [u8; 8] = [0, 4, 36, 37, 29, 73, 71, 57];
    const TOMS: [u8; 6] = [41, 43, 45, 47, 48, 50];
    let sounds = (0..8).fold(LiveSounds::new(), |sounds, i| {
        sounds.program(i, (0, 0), PROGRAMS[i as usize])
    });
    let toms = TOMS.iter().fold(0u128, |keys, key| keys | 1 << key);
    let sounds = sounds.kit(9, 0, toms);
    let options = SynthOptions::default();
    let mut synth = MidiSynth::new(bank, sounds.uses(), RATE, &options).unwrap();
    let ((), calls) = calls_in(|| {
        let mut loudest = 0.0f32;
        for block in 0..3_000usize {
            let (count, at) = (block / 90, block % 90);
            for channel in 0..8u8 {
                let base = [60, 55, 31, 40, 52, 72, 65, 50][channel as usize];
                let key = |count: usize| base + (count * 5 % 7) as u8;
                let velocity = 60 + (count * 17 % 60) as u8;
                if at == 0 {
                    let (controller, value) = (64, if count % 4 < 3 { 127 } else { 0 });
                    if channel == 0 {
                        synth.message(1, midi_songs::cc(channel, controller, value));
                    }
                    synth.message(5, midi_songs::on(channel, key(count), velocity));
                }
                if at == 4 && count > 0 {
                    let key = key(count - 1);
                    let off = Message::NoteOff {
                        channel,
                        key,
                        velocity,
                    };
                    synth.message(9, off);
                }
            }
            if at % 15 == 0 {
                let tom = TOMS[(count + at / 15) % TOMS.len()];
                synth.message(2, midi_songs::on(9, tom, 120));
            }
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            synth.render(&mut left, &mut right);
            loudest = left.iter().fold(loudest, |most, x| most.max(x.abs()));
        }
        assert!(loudest > 0.05 && loudest <= 1.0, "{loudest}");
    });
    assert_eq!(calls, 0);
}

/// The TB-303: one voice that goes from note to note, slides, accents and patterns.
#[test]
fn an_acid_line_allocates_nothing() {
    let bank = cubed_mixer::midi::classic_bank("tb303").unwrap().unwrap();
    let count = bank.programs().len() as u8;
    // Sixteen channels hold sixteen of its sounds.
    for first in (0..count).step_by(16) {
        let channels = 16.min(count - first);
        let sounds = (0..channels).fold(LiveSounds::new(), |sounds, i| {
            sounds.program(i, (0, 0), first + i)
        });
        let options = SynthOptions::default();
        let mut synth = MidiSynth::new(&bank, sounds.uses(), RATE, &options).unwrap();
        let ((), calls) = calls_in(|| {
            for block in 0..3_000usize {
                // A key each fifty blocks; every third is still held when the next one goes down.
                let (key, at) = (36 + (block / 50 % 5) as u8, block % 50);
                let tied = block / 50 % 3 == 2;
                for channel in 0..channels {
                    let velocity = if block / 50 % 2 == 0 { 120 } else { 80 };
                    if at == 0 {
                        synth.message(
                            0,
                            Message::NoteOn {
                                channel,
                                key,
                                velocity,
                            },
                        );
                    }
                    if at == if tied { 49 } else { 25 } || (at == 5 && block > 50) {
                        let key = if at == 5 {
                            36 + (block / 50 + 4) as u8 % 5
                        } else {
                            key
                        };
                        synth.message(
                            0,
                            Message::NoteOff {
                                channel,
                                key,
                                velocity,
                            },
                        );
                    }
                }
                let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
                synth.render(&mut left, &mut right);
                assert!(left.iter().all(|x| x.is_finite()));
            }
        });
        assert_eq!(calls, 0);
    }
}

/// Every sound and kit of every classic synth, with bends, controllers, notes that overlap and
/// more of them than there are voices.
#[test]
fn the_classic_synths_allocate_nothing() {
    for name in [
        "juno106", "tr808", "tb303", "cz101", "prophet5", "tx81z", "sid", "opl",
    ] {
        let bank = cubed_mixer::midi::classic_bank(name).unwrap().unwrap();
        let programs = bank.programs().len() as u8;
        // Eight sounds at a time, and a kit whole beside them if there is one left.
        for first in (0..programs).step_by(8) {
            let count = 8.min(programs - first);
            let mut sounds = (0..count).fold(LiveSounds::new(), |sounds, i| {
                // (Those past the 128th are in the bank after.)
                let at = first + i;
                sounds.program(i, (at / 128, 0), at % 128)
            });
            let kit = bank.kits().get(first as usize / 8);
            if let Some(kit) = kit {
                sounds = sounds.kit(9, kit.program, kit.keys().fold(0, |keys, k| keys | 1 << k));
            }
            let options = SynthOptions::default();
            let mut synth = MidiSynth::new(&bank, sounds.uses(), RATE, &options).unwrap();
            let (loudest, calls) = calls_in(|| {
                let mut loudest = 0.0f32;
                for block in 0..1_200u32 {
                    let channel = (block % count as u32) as u8;
                    let (key, velocity) = (30 + (block * 11 % 60) as u8, 30 + (block % 97) as u8);
                    let controller = [1, 71, 74, 2, 5, 65][block as usize % 6];
                    let value = (block * 5 % 128) as u8;
                    let note = if block % 32 < 16 {
                        Message::NoteOn {
                            channel,
                            key,
                            velocity,
                        }
                    } else {
                        Message::NoteOff {
                            channel,
                            key,
                            velocity,
                        }
                    };
                    let bend = Message::PitchBend {
                        channel,
                        value: (block * 97 % 16_384) as i16 - 8_192,
                    };
                    synth.message(0, note);
                    synth.message(
                        5,
                        Message::ControlChange {
                            channel,
                            controller,
                            value,
                        },
                    );
                    synth.message(9, bend);
                    if kit.is_some() && block % 3 == 0 {
                        let key = 27 + (block / 3 % 61) as u8;
                        synth.message(
                            70,
                            Message::NoteOn {
                                channel: 9,
                                key,
                                velocity,
                            },
                        );
                    }
                    let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
                    synth.render(&mut left, &mut right);
                    assert!(left.iter().all(|x| x.is_finite()), "{name} {first}");
                    loudest = left.iter().fold(loudest, |most, x| most.max(x.abs()));
                }
                loudest
            });
            assert_eq!(calls, 0, "{name} {first}");
            assert!(loudest > 0.01, "{name} {first}: {loudest}");
        }
    }
}

/// Real files, where `CUBED_MIDI_FILES` names a folder of them.
#[test]
fn real_files_allocate_nothing() {
    let Ok(folder) = std::env::var("CUBED_MIDI_FILES") else {
        return;
    };
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if MidiFile::parse(&bytes).is_err() {
            continue;
        }
        let mut song = song(&bytes, false, false);
        let ((), calls) = calls_in(|| {
            let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
            for _ in 0..6_000 {
                song.render(&mut left, &mut right);
            }
        });
        assert_eq!(calls, 0, "{}", path.display());
    }
}
