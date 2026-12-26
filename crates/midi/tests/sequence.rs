//! Tracks to one list, ticks to seconds, and the playback cursor.

mod common;
use common::*;
use cubed_midi::message::cc;
use cubed_midi::sequence::{BarMap, BarPosition};
use cubed_midi::{
    Channels, Division, Event, EventKind, Format, LoopRegion, Message, Meta, MidiFile, Receiver,
    Sequence, Sequencer, System, TempoMap, TextKind, Track,
};
use std::sync::Arc;

const RATE: f64 = 48_000.0;
/// Frames in a tick at 480 ticks per quarter and 120 bpm.
const TICK: usize = 50;

fn ppq(ticks: u16) -> Division {
    Division::TicksPerQuarter(ticks)
}

/// The messages of a sequence, with their ticks.
fn listed(file: &MidiFile) -> Vec<(u64, Message)> {
    Sequence::new(file)
        .events()
        .filter_map(|(tick, event)| match event {
            Event::Message(message) => Some((tick, message)),
            _ => None,
        })
        .collect()
}

fn sequencer(file: &MidiFile) -> Sequencer {
    Sequencer::new(Arc::new(Sequence::new(file)), RATE)
}

/// A sequencer that plays, its first jump already taken.
fn playing(file: &MidiFile) -> Sequencer {
    let mut sequencer = sequencer(file);
    sequencer.advance(0, |_, _| {});
    sequencer.play();
    sequencer
}

/// Notes of key 60 up, one every `step` ticks and half as long.
fn scale(notes: u64, step: u64) -> MidiFile {
    let mut track = Track::new();
    for i in 0..notes {
        track.note(i * step, step / 2, 0, 60 + (i % 60) as u8, 100);
    }
    track.end = notes * step;
    MidiFile::single(480, track)
}

fn note_ons(heard: &[(usize, Heard)]) -> Vec<(usize, u8)> {
    messages(heard)
        .into_iter()
        .filter_map(|(frame, message)| match message {
            Message::NoteOn { key, .. } => Some((frame, key)),
            _ => None,
        })
        .collect()
}

// ---- Time ----

#[test]
fn seconds_follow_the_tempo() {
    let map = TempoMap::new(ppq(480), &[(960, 1_000_000), (1440, 250_000)]);
    for (tick, seconds) in [
        (0, 0.0),
        (480, 0.5),
        (960, 1.0),
        (1200, 1.5),
        (1440, 2.0),
        (2400, 2.5),
    ] {
        assert_eq!(map.seconds_at(tick), seconds, "tick {tick}");
        assert_eq!(map.tick_at(seconds), tick, "{seconds} s");
    }
    assert_eq!(map.bpm_at(0), 120.0);
    assert_eq!(map.bpm_at(960), 60.0);
    assert_eq!(map.tempo_at(u64::MAX), 250_000);
}

#[test]
fn a_tick_goes_to_seconds_and_back() {
    let mut random = Random(1);
    let changes: Vec<(u64, u32)> = (0..500)
        .map(|_| {
            (
                random.below(200_000) as u64,
                1 + random.below(0xFF_FFFF) as u32,
            )
        })
        .collect();
    for division in [1, 96, 480, 960, 0x7FFF] {
        let map = TempoMap::new(ppq(division), &changes);
        for tick in 0..210_000 {
            assert_eq!(map.tick_at(map.seconds_at(tick)), tick, "at {division}");
        }
    }
}

#[test]
fn a_time_between_two_ticks_belongs_to_the_first() {
    let map = TempoMap::new(ppq(480), &[(100, 731_123)]);
    for tick in [0, 57, 99, 100, 5_000] {
        let (here, next) = (map.seconds_at(tick), map.seconds_at(tick + 1));
        assert_eq!(map.tick_at((here + next) / 2.0), tick);
        assert_eq!(map.tick_at(next - 1e-9), tick);
    }
    // Up to the last instant before the next one.
    for tick in 1..100_000 {
        assert_eq!(map.tick_at(map.seconds_at(tick).next_down()), tick - 1);
    }
    assert_eq!(map.tick_at(-1.0), 0);
    assert_eq!(map.tick_at(f64::NAN), 0);
}

#[test]
fn a_long_song_of_many_tempos_gathers_no_error() {
    // Ten hours, with a tempo change on every beat. Summed exactly here, in
    // whole microseconds.
    let mut random = Random(2);
    let (mut micros, mut changes) = (0u64, Vec::new());
    let mut beats = 0;
    while micros < 36_000_000_000 {
        let tempo = 300_000 + random.below(400_000) as u32;
        changes.push((beats * 480, tempo));
        micros += tempo as u64;
        beats += 1;
    }
    let map = TempoMap::new(ppq(480), &changes);
    let exact = micros as f64 / 1e6;
    let error = (map.seconds_at(beats * 480) - exact).abs();
    assert!(error <= exact * f64::EPSILON, "{error} s after {exact} s");
}

#[test]
fn tempos_come_in_any_order_and_the_last_at_a_tick_counts() {
    let map = TempoMap::new(
        ppq(480),
        &[(480, 1), (0, 600_000), (480, 300_000), (0, 400_000)],
    );
    assert_eq!(map.tempo_at(0), 400_000);
    assert_eq!(map.tempo_at(479), 400_000);
    assert_eq!(map.tempo_at(480), 300_000);
}

#[test]
fn a_tempo_of_nothing_does_not_stop_the_song() {
    let map = TempoMap::new(ppq(480), &[(480, 0)]);
    assert_eq!(map.seconds_at(960), 1.0);
    // Nor does a division of nothing: 120 ticks per quarter then.
    let map = TempoMap::new(ppq(0), &[]);
    assert_eq!(map.seconds_at(120), 0.5);
}

#[test]
fn smpte_ticks_have_a_fixed_length() {
    let division = |frames_per_second, ticks_per_frame| Division::Smpte {
        frames_per_second,
        ticks_per_frame,
    };
    let map = TempoMap::new(division(25, 40), &[(0, 1_000_000)]);
    assert_eq!(map.seconds_at(1000), 1.0);
    assert_eq!(map.tick_at(1.0), 1000);
    assert_eq!(map.ticks_per_quarter(), 500);
    // 29 is NTSC: 30 000 frames in 1001 seconds.
    let map = TempoMap::new(division(29, 100), &[]);
    assert_eq!(map.seconds_at(3_000_000), 1001.0);
    for tick in 0..10_000 {
        assert_eq!(map.tick_at(map.seconds_at(tick)), tick);
    }
}

#[test]
fn bars_follow_the_time_signatures() {
    // Two bars of 4/4, then 6/8, then 3/4 in the middle of a 6/8 bar.
    let map = BarMap::new(480, &[(3840, 6, 3), (3840 + 1440 + 700, 3, 2)]);
    let at = |bar, beat, tick| BarPosition { bar, beat, tick };
    for (tick, position) in [
        (0, at(0, 0, 0)),
        (479, at(0, 0, 479)),
        (1920, at(1, 0, 0)),
        (3839, at(1, 3, 479)),
        (3840, at(2, 0, 0)),
        (3840 + 1440 + 250, at(3, 1, 10)),
        (5980, at(4, 0, 0)),
        (5980 + 1440 + 480, at(5, 1, 0)),
    ] {
        assert_eq!(map.position_of(tick), position, "tick {tick}");
        assert_eq!(
            map.tick_of(position.bar, position.beat) + position.tick,
            tick
        );
    }
    assert_eq!(
        (map.beats_in(0), map.beats_in(3), map.beats_in(9)),
        (4, 6, 3)
    );
    // Signatures of nothing are passed over, absurd ones still count.
    let odd = BarMap::new(1, &[(0, 0, 2), (0, 255, 255)]);
    assert_eq!(odd.position_of(255), at(1, 0, 0));
}

// ---- Tracks to one list ----

#[test]
fn tracks_are_merged_in_time_order_and_in_file_order_within_a_tick() {
    let mut a = Track::new();
    a.add(0, control(0, 7, 1)).add(20, control(0, 7, 2));
    let mut b = Track::new();
    b.add(0, control(1, 7, 3))
        .add(10, control(1, 7, 4))
        .add(20, control(1, 7, 5));
    assert_eq!(
        listed(&MidiFile::parallel(480, vec![a, b])),
        [
            (0, control(0, 7, 1)),
            (0, control(1, 7, 3)),
            (10, control(1, 7, 4)),
            (20, control(0, 7, 2)),
            (20, control(1, 7, 5)),
        ]
    );
}

#[test]
fn a_note_finds_its_program_set_and_the_last_note_ended() {
    let mut notes = Track::new();
    notes.note(0, 10, 0, 60, 100).add(10, on(0, 60, 90));
    // The off of the first note comes after the on of the second.
    notes.events.swap(1, 2);
    let mut setup = Track::new();
    setup
        .add(0, control(0, cc::BANK_MSB, 1))
        .add(0, program(0, 5))
        .add(10, control(0, 7, 80))
        .add(10, bend(0, 3));
    assert_eq!(
        listed(&MidiFile::parallel(480, vec![notes, setup])),
        [
            (0, control(0, cc::BANK_MSB, 1)),
            (0, program(0, 5)),
            (0, on(0, 60, 100)),
            (10, off(0, 60)),
            (10, control(0, 7, 80)),
            (10, bend(0, 3)),
            (10, on(0, 60, 90)),
        ]
    );
}

#[test]
fn a_note_of_no_length_starts_before_it_ends() {
    let mut track = Track::new();
    // One alone, and one that is struck where the note before it ends.
    track
        .note(0, 0, 9, 36, 100)
        .note(10, 10, 9, 38, 100)
        .note(20, 0, 9, 38, 90);
    assert_eq!(
        listed(&MidiFile::single(480, track)),
        [
            (0, on(9, 36, 100)),
            (0, off(9, 36)),
            (10, on(9, 38, 100)),
            (20, off(9, 38)),
            (20, on(9, 38, 90)),
            (20, off(9, 38)),
        ]
    );
}

#[test]
fn what_is_about_the_notes_just_struck_stays_behind_them() {
    let touch = Message::PolyPressure {
        channel: 0,
        key: 60,
        pressure: 9,
    };
    let mut track = Track::new();
    track
        .add(0, on(0, 60, 100))
        .add(0, touch)
        .add(0, control(0, cc::SOSTENUTO, 127))
        .add(0, on(0, 64, 100))
        .add(0, control(0, cc::PORTAMENTO_CONTROL, 60))
        .add(0, on(0, 67, 100))
        .add(0, control(0, 7, 90));
    let order: Vec<Message> = listed(&MidiFile::single(480, track))
        .into_iter()
        .map(|(_, message)| message)
        .collect();
    assert_eq!(
        order,
        [
            control(0, 7, 90),
            on(0, 60, 100),
            touch,
            control(0, cc::SOSTENUTO, 127),
            on(0, 64, 100),
            control(0, cc::PORTAMENTO_CONTROL, 60),
            on(0, 67, 100),
        ]
    );
}

#[test]
fn a_note_on_without_velocity_arrives_as_a_note_off() {
    let mut track = Track::new();
    track.add(0, on(0, 60, 100)).add(5, on(0, 60, 0));
    assert_eq!(
        listed(&MidiFile::single(480, track)),
        [(0, on(0, 60, 100)), (5, off(0, 60))]
    );
}

#[test]
fn the_end_of_an_overlapped_note_does_not_cut_the_next_one_short() {
    // The first note ends two ticks after the second starts.
    let mut track = Track::new();
    track.note(0, 102, 0, 60, 100).note(100, 100, 0, 60, 90);
    assert_eq!(
        listed(&MidiFile::single(480, track)),
        [(0, on(0, 60, 100)), (100, on(0, 60, 90)), (200, off(0, 60))]
    );
    // Two tracks that play the same: one note, that ends where both do.
    let mut one = Track::new();
    one.note(0, 50, 0, 60, 100);
    let twice = MidiFile::parallel(480, vec![one.clone(), one]);
    assert_eq!(
        listed(&twice),
        [(0, on(0, 60, 100)), (0, on(0, 60, 100)), (50, off(0, 60))]
    );
}

#[test]
fn a_note_that_never_ends_in_the_file_does_not_make_others_hang() {
    let mut track = Track::new();
    track
        .add(0, on(0, 60, 100))
        .note(100, 50, 0, 60, 100)
        .note(400, 50, 0, 60, 100);
    let ends: Vec<u64> = listed(&MidiFile::single(480, track))
        .into_iter()
        .filter(|(_, m)| matches!(m, Message::NoteOff { .. }))
        .map(|(tick, _)| tick)
        .collect();
    assert_eq!(ends, [150, 450]);
}

#[test]
fn escapes_give_what_a_synth_would_find_in_them() {
    let mut track = Track::new();
    track
        .add(1, EventKind::Escape(vec![0xF0, 1, 2, 0xF7, 0xC0, 9, 0xF8]))
        // Two exclusives in one event.
        .add(2, EventKind::SysEx(vec![3, 0xF7, 0xF0, 4]));
    let sequence = Sequence::new(&MidiFile::single(480, track));
    let found: Vec<(u64, Event<'_>)> = sequence.events().collect();
    assert_eq!(
        found,
        [
            (1, Event::SysEx(&[1, 2])),
            (1, Event::Message(program(0, 9))),
            (2, Event::SysEx(&[3])),
            (2, Event::SysEx(&[4])),
        ]
    );
}

/// A track on a MIDI port, that plays `key` on `channel` with a program.
fn part(port: u8, channel: u8, key: u8) -> Track {
    let mut track = Track::new();
    track
        .add(0, Meta::Port(port))
        .add(0, program(channel, key))
        .note(0, 10, channel, key, 100);
    track
}

fn channels_of_keys(file: &MidiFile) -> Vec<(u8, u8)> {
    let mut found: Vec<(u8, u8)> = listed(file)
        .into_iter()
        .filter_map(|(_, message)| match message {
            Message::NoteOn { channel, key, .. } => Some((key, channel)),
            _ => None,
        })
        .collect();
    found.sort();
    found
}

#[test]
fn parts_on_a_second_port_get_channels_of_their_own() {
    let tracks = vec![
        part(0, 0, 60),
        part(0, 9, 36),
        part(1, 0, 61),
        part(1, 9, 37),
    ];
    let file = MidiFile::parallel(480, tracks);
    // Channel 1 is taken, 2 is free; the drums stay where drums are.
    assert_eq!(
        channels_of_keys(&file),
        [(36, 9), (37, 9), (60, 0), (61, 1)]
    );
    assert!(listed(&file).contains(&(0, program(1, 61))));
}

#[test]
fn ports_that_do_not_meet_keep_their_channels() {
    // As from a sequencer that names an output for each track, all one synth.
    let tracks = vec![part(3, 0, 60), part(5, 1, 61), part(0, 2, 62)];
    assert_eq!(
        channels_of_keys(&MidiFile::parallel(480, tracks)),
        [(60, 0), (61, 1), (62, 2)]
    );
}

#[test]
fn ports_share_a_channel_when_none_is_left() {
    let mut tracks: Vec<Track> = (0..16).map(|c| part(0, c, 40 + c)).collect();
    tracks.push(part(1, 4, 100));
    let found = channels_of_keys(&MidiFile::parallel(480, tracks));
    assert_eq!(found.last(), Some(&(100, 4)));
}

#[test]
fn the_pieces_of_a_format_2_file_follow_each_other() {
    let mut first = Track::new();
    first
        .add(0, Meta::Tempo(1_000_000))
        .note(0, 480, 0, 60, 100);
    first.end = 960;
    let mut second = Track::new();
    second.note(0, 480, 0, 62, 100);
    let file = MidiFile {
        format: Format::Sequential,
        division: ppq(480),
        tracks: vec![first, second],
    };
    assert_eq!(
        listed(&file),
        [
            (0, on(0, 60, 100)),
            (480, off(0, 60)),
            (960, on(0, 62, 100)),
            (1440, off(0, 62)),
        ]
    );
    // The second begins at the usual tempo, not the first one's.
    let sequence = Sequence::new(&file);
    assert_eq!(sequence.duration(), 2.5);
    let alone = Sequence::of_track(&file, 1);
    assert_eq!(alone.duration(), 0.5);
    assert_eq!(alone.events().len(), 2);
    assert_eq!(Sequence::of_track(&file, 9).events().len(), 0);
}

#[test]
fn texts_and_the_title_are_kept_for_a_display() {
    let mut conductor = Track::new();
    conductor
        .add(0, Meta::text(TextKind::TrackName, " Song "))
        .add(480, Meta::text(TextKind::Marker, "Chorus"));
    let mut voice = Track::new();
    voice
        .add(0, Meta::text(TextKind::TrackName, "Voice"))
        .add(240, Meta::text(TextKind::Lyric, "la"));
    let sequence = Sequence::new(&MidiFile::parallel(480, vec![conductor, voice]));
    assert_eq!(sequence.title(), Some("Song"));
    let texts: Vec<_> = sequence
        .texts()
        .iter()
        .map(|t| (t.seconds, t.track, t.kind, t.text.as_str()))
        .collect();
    assert_eq!(
        texts,
        [
            (0.0, 0, TextKind::TrackName, " Song "),
            (0.0, 1, TextKind::TrackName, "Voice"),
            (0.25, 1, TextKind::Lyric, "la"),
            (0.5, 0, TextKind::Marker, "Chorus"),
        ]
    );
}

#[test]
fn the_patches_a_song_needs_are_known_before_it_plays() {
    let mut track = Track::new();
    track
        .add(0, program(0, 5))
        .add(0, program(1, 5))
        // Never heard.
        .add(0, program(2, 99))
        .note(0, 10, 0, 60, 100)
        .note(0, 10, 1, 62, 100)
        .note(0, 10, 9, 36, 100)
        .add(20, program(0, 6))
        .note(20, 10, 0, 61, 100);
    let sequence = Sequence::new(&MidiFile::single(480, track));
    let patches: Vec<_> = sequence
        .patches()
        .iter()
        .map(|p| (p.drums, p.program, p.channels, p.keys))
        .collect();
    assert_eq!(
        patches,
        [
            (false, 5, 0b11, 1 << 60 | 1 << 62),
            (false, 6, 0b01, 1 << 61),
            (true, 0, 1 << 9, 1 << 36),
        ]
    );
    assert_eq!(sequence.channels(), 0b11 | 1 << 9);
}

#[test]
fn loop_points_are_found_as_games_write_them() {
    let region = |start, end| Some(LoopRegion { start, end });
    let song = |marks: &[(u64, EventKind)]| {
        let mut track = Track::new();
        for (tick, kind) in marks {
            track.add(*tick, kind.clone());
        }
        track.end = 1000;
        Sequence::new(&MidiFile::single(480, track)).loop_points()
    };
    let text = |kind, text| EventKind::Meta(Meta::text(kind, text));
    let start = || text(TextKind::Marker, "loopStart");
    let end = || text(TextKind::Marker, "loopEnd");
    let rpg = |value| EventKind::Message(control(3, 111, value));

    assert_eq!(song(&[]), None);
    assert_eq!(song(&[(100, start()), (900, end())]), region(100, 900));
    assert_eq!(song(&[(100, start())]), region(100, 1000));
    assert_eq!(song(&[(900, end())]), region(0, 900));
    assert_eq!(
        song(&[
            (100, text(TextKind::Text, "LOOPSTART ")),
            (900, text(TextKind::CuePoint, "loopend"))
        ]),
        region(100, 900)
    );
    assert_eq!(song(&[(100, text(TextKind::Lyric, "loopStart"))]), None);
    // RPG Maker's controller, whatever its value; the first one.
    assert_eq!(song(&[(200, rpg(0)), (300, rpg(127))]), region(200, 1000));
    assert_eq!(song(&[(100, start()), (200, rpg(0))]), region(100, 1000));
    // Marks that make no loop.
    assert_eq!(song(&[(500, start()), (400, end())]), region(500, 1000));
    assert_eq!(song(&[(1000, start())]), None);
}

// ---- The cursor ----

#[test]
fn events_come_on_the_frame_nearest_to_their_time() {
    let mut track = Track::new();
    track
        .add(0, Meta::Tempo(500_000))
        .note(0, 480, 0, 60, 100)
        .add(480, Meta::Tempo(333_333))
        .note(481, 480, 0, 62, 100);
    let mut sequencer = playing(&MidiFile::single(480, track));
    // A tick of the second tempo is 33.3333 frames.
    assert_eq!(
        messages(&play(&mut sequencer, 48_000, &[128])),
        [
            (0, on(0, 60, 100)),
            (24_000, off(0, 60)),
            (24_033, on(0, 62, 100)),
            (40_033, off(0, 62)),
        ]
    );
}

#[test]
fn the_size_of_the_blocks_changes_nothing() {
    for seed in 0..4 {
        let file = random_song(seed, 4, 300);
        let sequence = Arc::new(Sequence::new(&file));
        let frames = 700_000;
        let run = |blocks: &[usize]| {
            let mut sequencer = Sequencer::new(sequence.clone(), 44_100.0);
            // A loop that does not end on a whole frame.
            assert!(sequencer.set_loop(Some(LoopRegion {
                start: 601,
                end: 2999
            })));
            sequencer.play();
            let mut heard = play(&mut sequencer, frames / 2, blocks);
            sequencer.set_tempo_scale(1.37);
            sequencer.set_mute(3, true);
            heard.extend(play(&mut sequencer, frames / 2, blocks));
            (heard, sequencer.position())
        };
        let whole = run(&[frames]);
        assert!(whole.1.loops >= 3, "{} loops", whole.1.loops);
        assert!(whole.0.len() > 1000);
        for blocks in [&[1][..], &[64], &[128], &[1, 64, 7, 128, 1000, 3]] {
            let other = run(blocks);
            assert!(other == whole, "seed {seed}, blocks of {blocks:?} differ");
        }
    }
}

#[test]
fn a_song_that_does_not_loop_stops_at_its_end() {
    let mut sequencer = playing(&scale(2, 480));
    let heard = play(&mut sequencer, 2 * 480 * TICK + 1000, &[128]);
    assert_eq!(
        heard.last(),
        Some(&(2 * 480 * TICK, Heard::Release(u16::MAX)))
    );
    assert!(!sequencer.is_playing());
    assert!(sequencer.ended());
    let position = sequencer.position();
    assert_eq!((position.tick, position.seconds), (960, 1.0));
    assert!(play(&mut sequencer, 1000, &[128]).is_empty());
    // Played again, it starts at the top.
    sequencer.play();
    assert!(!sequencer.ended());
    let again = play(&mut sequencer, 128, &[128]);
    assert_eq!(again[0], (0, Heard::Jump { cut: true }));
    assert_eq!(note_ons(&again), [(0, 60)]);
}

#[test]
fn events_on_the_last_tick_are_played() {
    let mut track = Track::new();
    track.add(480, control(0, 7, 1)).add(480, on(0, 60, 100));
    let file = MidiFile::single(480, track);
    let mut once = playing(&file);
    assert_eq!(play(&mut once, 480 * TICK + 1, &[128]).len(), 3);
    let mut looped = playing(&file);
    looped.set_looped(true);
    let heard = play(&mut looped, 480 * TICK + 1, &[128]);
    assert_eq!(note_ons(&heard), [(480 * TICK, 60)]);
    assert_eq!(heard.last().unwrap().1, Heard::Jump { cut: false });
}

#[test]
fn stopping_lets_go_of_the_notes_and_playing_goes_on_from_there() {
    let mut sequencer = playing(&scale(4, 480));
    play(&mut sequencer, 100 * TICK, &[128]);
    sequencer.stop();
    let stopped = play(&mut sequencer, 5000, &[128]);
    assert_eq!(stopped, [(0, Heard::Release(u16::MAX))]);
    assert_eq!(sequencer.position().tick, 100);
    sequencer.play();
    let heard = play(&mut sequencer, 400 * TICK, &[128]);
    assert_eq!(note_ons(&heard), [(380 * TICK, 61)]);
}

#[test]
fn a_new_sequencer_clears_the_receiver_and_waits() {
    let mut sequencer = sequencer(&scale(1, 480));
    assert!(!sequencer.is_playing());
    assert_eq!(
        play(&mut sequencer, 1000, &[128]),
        [(0, Heard::Jump { cut: true })]
    );
    assert_eq!(sequencer.position().tick, 0);
}

#[test]
fn a_seek_moves_to_a_tick_or_a_time_also_while_stopped() {
    let mut sequencer = playing(&scale(8, 480));
    sequencer.seek_tick(960);
    let heard = play(&mut sequencer, 1, &[1]);
    assert_eq!(heard[0], (0, Heard::Jump { cut: true }));
    assert_eq!(note_ons(&heard), [(0, 62)]);

    sequencer.stop();
    sequencer.seek_seconds(1.49);
    assert!((sequencer.position().seconds - 1.49).abs() < 1e-12);
    assert_eq!(sequencer.position().tick, 1430);
    assert_eq!(
        play(&mut sequencer, 100, &[100]),
        [(0, Heard::Jump { cut: true })]
    );
    sequencer.play();
    assert_eq!(note_ons(&play(&mut sequencer, 481, &[128])), [(480, 63)]);

    // Out of the song is its nearest end.
    sequencer.seek_seconds(f64::INFINITY);
    assert_eq!(sequencer.position().tick, 8 * 480);
    sequencer.seek_seconds(f64::NAN);
    assert_eq!(sequencer.position().tick, 0);
    sequencer.seek_tick(u64::MAX);
    assert_eq!(sequencer.position().tick, 8 * 480);
}

#[test]
fn a_seek_leaves_the_channels_as_playing_up_to_there_does() {
    let mut systems = Vec::new();
    for seed in 0..12 {
        let sequence = Arc::new(Sequence::new(&random_song(seed, 3, 250)));
        let mut random = Random(seed);
        for _ in 0..12 {
            let tick = random.below(sequence.end() as usize + 1) as u64;
            // A tick is longer than a frame here, so the frames up to the
            // tick's hold just the events before it.
            let frames = (sequence.tempo().seconds_at(tick) * RATE).round() as usize;
            let mut played = Receiver::new();
            let mut sequencer = Sequencer::new(sequence.clone(), RATE);
            sequencer.play();
            sequencer.advance(frames, |_, event| played.event(event, |_| {}));

            let mut sought = Receiver::new();
            // In some other state before, and with a note down.
            sought.message(control(0, 7, 3), |_| {});
            sought.message(on(0, 60, 100), |_| {});
            let mut sequencer = Sequencer::new(sequence.clone(), RATE);
            sequencer.seek_tick(tick);
            sequencer.advance(0, |_, event| sought.event(event, |_| {}));
            assert_eq!(sought.channels, played.channels, "seed {seed}, tick {tick}");
            assert_eq!(sequencer.position().bpm, sequence.tempo().bpm_at(tick));
            assert!((0..16).all(|c| sought.keys().sounding(c) == 0));
            systems.push(played.channels.system);
        }
    }
    // The songs did go through all of them.
    for system in [System::Gm, System::Gm2, System::Gs, System::Xg] {
        assert!(systems.contains(&system), "{system:?}");
    }
}

/// The number an event is handed out with is its place in the list, round after round and after a
/// jump; what is not of the list has none.
#[test]
fn an_event_is_told_by_its_place_in_the_song() {
    let file = scale(8, 240);
    let mut sequencer = sequencer(&file);
    let sequence = sequencer.sequence().clone();
    let events: Vec<_> = sequence.events().map(|(_, event)| event).collect();
    sequencer.set_looped(true);
    sequencer.play();
    let (mut told, mut own) = (Vec::new(), 0);
    for block in 0..2_500 {
        if block == 1_800 {
            sequencer.seek_tick(3 * 240);
        }
        sequencer.advance_numbered(100, |_, number, event| match number {
            Some(number) => {
                assert_eq!(
                    format!("{event:?}"),
                    format!("{:?}", events[number as usize])
                );
                told.push(number);
            }
            None => {
                assert!(matches!(event, Event::Jump { .. } | Event::Release { .. }));
                own += 1;
            }
        });
    }
    assert!(told.len() > 2 * events.len(), "{}", told.len());
    assert!((0..events.len() as u32).all(|n| told.contains(&n)));
    assert!(own >= 3, "{own}");
}

#[test]
fn a_loop_goes_back_to_its_start_and_to_the_state_there() {
    let mut track = Track::new();
    track
        .add(0, program(0, 1))
        .note(0, 480, 0, 60, 100)
        .add(480, program(0, 2))
        .note(480, 480, 0, 61, 100)
        // Runs over the end of the loop.
        .add(960, program(0, 3))
        .note(960, 5000, 0, 62, 100)
        .note(1440, 480, 0, 63, 100);
    let mut sequencer = playing(&MidiFile::single(480, track));
    assert!(sequencer.set_loop(Some(LoopRegion {
        start: 480,
        end: 1440
    })));
    let mut receiver = Receiver::new();
    let mut heard = Vec::new();
    for block in 0..(480 * TICK * 8 / 100) {
        sequencer.advance(100, |frame, event| {
            let looped = matches!(event, Event::Jump { cut: false, .. });
            receiver.event(event, |_| {});
            let tick = (block * 100 + frame) / TICK;
            if looped {
                // The note that ran on has been let go, not left to hang.
                assert_eq!(receiver.keys().sounding(0), 0);
                heard.push((tick, 0, receiver.channels[0].program));
            } else if let Event::Message(Message::NoteOn { key, .. }) = event {
                heard.push((tick, key, receiver.channels[0].program));
            }
        });
    }
    assert_eq!(
        heard,
        [
            (0, 60, 1),
            (480, 61, 2),
            (960, 62, 3),
            (1440, 0, 1),
            (1440, 61, 2),
            (1920, 62, 3),
            (2400, 0, 1),
            (2400, 61, 2),
            (2880, 62, 3),
            (3360, 0, 1),
            (3360, 61, 2),
        ]
    );
    assert_eq!(sequencer.position().loops, 3);
    assert!(sequencer.ended());
}

#[test]
fn a_loop_keeps_time_over_many_rounds() {
    // A loop of 1000 ticks at 333 333 us per quarter of 480: 33 333.3 frames.
    let mut track = Track::new();
    track.add(0, Meta::Tempo(333_333)).note(0, 10, 0, 60, 100);
    track.end = 1000;
    let mut sequencer = playing(&MidiFile::single(480, track));
    sequencer.set_looped(true);
    let rounds = 3000;
    let length = 1000.0 * 333_333.0 / 480.0 / 1e6 * RATE;
    let frames = (length * rounds as f64) as usize;
    let starts = note_ons(&play(&mut sequencer, frames, &[4096]));
    assert_eq!(starts.len(), rounds);
    for (round, (frame, _)) in starts.iter().enumerate() {
        let exact = round as f64 * length;
        assert!((*frame as f64 - exact).abs() <= 0.5001, "round {round}");
    }
}

#[test]
fn looping_uses_the_files_own_points_or_the_whole_song() {
    let mut file = scale(4, 480);
    let mut sequencer = playing(&file);
    sequencer.set_looped(true);
    assert_eq!(
        sequencer.looped(),
        Some(LoopRegion {
            start: 0,
            end: 1920
        })
    );
    let heard = note_ons(&play(&mut sequencer, 5 * 480 * TICK, &[128]));
    assert_eq!(heard.last(), Some(&(4 * 480 * TICK, 60)));
    // Switched off while it plays, it runs out.
    sequencer.set_looped(false);
    play(&mut sequencer, 4 * 480 * TICK, &[128]);
    assert!(!sequencer.is_playing());

    file.tracks[0].add(960, control(0, cc::RPG_MAKER_LOOP, 0));
    let mut sequencer = playing(&file);
    sequencer.set_looped(true);
    let heard = note_ons(&play(&mut sequencer, 5 * 480 * TICK, &[128]));
    assert_eq!(heard.last(), Some(&(4 * 480 * TICK, 62)));
}

#[test]
fn from_behind_the_loop_a_song_plays_to_its_end_and_then_into_it() {
    let mut sequencer = playing(&scale(6, 480));
    sequencer.set_loop(Some(LoopRegion {
        start: 480,
        end: 960,
    }));
    sequencer.seek_tick(4 * 480);
    let heard = note_ons(&play(&mut sequencer, 4 * 480 * TICK, &[128]));
    let beat = 480 * TICK;
    assert_eq!(heard, [(0, 64), (beat, 65), (2 * beat, 61), (3 * beat, 61)]);
    // The same when the loop is set from there.
    let mut sequencer = playing(&scale(6, 480));
    sequencer.seek_tick(5 * 480);
    sequencer.set_loop(Some(LoopRegion {
        start: 480,
        end: 960,
    }));
    let heard = note_ons(&play(&mut sequencer, 2 * beat, &[128]));
    assert_eq!(heard, [(0, 65), (beat, 61)]);
}

#[test]
fn a_loop_of_next_to_nothing_is_refused() {
    let mut sequencer = playing(&scale(4, 480));
    for (start, end) in [(100, 100), (200, 100), (100, 101), (5000, 6000)] {
        assert!(!sequencer.set_loop(Some(LoopRegion { start, end })));
        assert_eq!(sequencer.looped(), None);
    }
    // A song of no length has nothing to go round in: it ends.
    let mut sequencer = playing(&MidiFile::single(480, Track::new()));
    sequencer.set_looped(true);
    assert_eq!(
        play(&mut sequencer, 128, &[128]),
        [
            (0, Heard::Jump { cut: true }),
            (0, Heard::Release(u16::MAX))
        ]
    );
    // The shortest one there is, played as fast as it goes at the lowest rate,
    // is half a frame long. It still comes to the end of its block: two rounds
    // a frame, the last of them on the first frame of the next.
    let mut track = Track::new();
    track.add(0, Meta::Tempo(10_000)).note(0, 1, 0, 60, 100);
    track.end = 1;
    let sequence = Arc::new(Sequence::new(&MidiFile::single(1, track)));
    let mut sequencer = Sequencer::new(sequence, 0.0);
    sequencer.set_looped(true);
    assert!(sequencer.looped().is_some());
    sequencer.set_tempo_scale(1e9);
    sequencer.play();
    assert_eq!(note_ons(&play(&mut sequencer, 100, &[100])).len(), 199);
}

#[test]
fn the_tempo_scale_changes_the_speed_from_where_it_is() {
    let mut sequencer = playing(&scale(8, 480));
    let beat = 480 * TICK;
    assert_eq!(note_ons(&play(&mut sequencer, beat, &[128])), [(0, 60)]);
    sequencer.set_tempo_scale(2.0);
    assert_eq!(sequencer.position().tick, 480);
    assert_eq!(sequencer.position().bpm, 240.0);
    assert_eq!(
        note_ons(&play(&mut sequencer, beat, &[128])),
        [(0, 61), (beat / 2, 62)]
    );
    sequencer.set_tempo_scale(0.5);
    assert_eq!(
        note_ons(&play(&mut sequencer, 2 * beat + 1, &[128])),
        [(0, 63), (2 * beat, 64)]
    );
    // Out of range is the nearest there is; NaN is nothing.
    sequencer.set_tempo_scale(f64::NAN);
    assert_eq!(sequencer.tempo_scale(), 0.5);
    sequencer.set_tempo_scale(0.0);
    assert!(sequencer.tempo_scale() > 0.0);
}

#[test]
fn a_change_of_tempo_scale_skips_and_repeats_no_event() {
    let file = random_song(9, 3, 300);
    let expected = Sequence::new(&file).events().len();
    let mut sequencer = playing(&file);
    let mut random = Random(3);
    let mut events = 0;
    while sequencer.is_playing() {
        sequencer.set_tempo_scale(0.5 + random.below(100) as f64 / 40.0);
        sequencer.advance(random.below(700), |_, event| {
            events += !matches!(event, Event::Release { .. }) as usize;
        });
    }
    assert_eq!(events, expected);
}

/// Four channels that strike a note every beat.
fn quartet() -> MidiFile {
    let tracks = (0..4).map(|channel| {
        let mut track = Track::new();
        for beat in 0..8 {
            track.add(beat * 480, control(channel, 7, beat as u8)).note(
                beat * 480,
                400,
                channel,
                60,
                100,
            );
        }
        track
    });
    MidiFile::parallel(480, tracks.collect())
}

#[test]
fn a_muted_channel_keeps_its_state_and_strikes_no_note() {
    let mut sequencer = playing(&quartet());
    let beat = 480 * TICK;
    let channels = |heard: &[(usize, Heard)]| -> Vec<u8> {
        messages(heard)
            .iter()
            .filter(|(_, m)| matches!(m, Message::NoteOn { .. }))
            .map(|(_, m)| m.channel().unwrap())
            .collect()
    };
    play(&mut sequencer, beat / 2, &[128]);
    sequencer.set_mute(1, true);
    let heard = play(&mut sequencer, beat, &[128]);
    // The sounding note is let go at once, not at the next beat.
    assert_eq!(heard[0], (0, Heard::Release(1 << 1)));
    assert_eq!(channels(&heard), [0, 2, 3]);
    assert!(messages(&heard).contains(&(beat / 2, control(1, 7, 1))));

    // A solo is heard muted or not, and alone.
    sequencer.set_solo(1, true);
    let heard = play(&mut sequencer, beat, &[128]);
    assert_eq!(heard[0], (0, Heard::Release(!(1 << 1) & !(1 << 1))));
    assert_eq!(channels(&heard), [1]);

    sequencer.set_solo(1, false);
    sequencer.set_mute(1, false);
    let heard = play(&mut sequencer, beat, &[128]);
    assert_eq!(channels(&heard), [0, 1, 2, 3]);

    sequencer.set_masks(0b0101, 0);
    assert_eq!((sequencer.mutes(), sequencer.solos()), (0b0101, 0));
    let heard = play(&mut sequencer, beat, &[128]);
    assert_eq!(channels(&heard), [1, 3]);
    // A channel there is not changes nothing.
    sequencer.set_mute(16, true);
    sequencer.set_solo(200, true);
    assert_eq!((sequencer.mutes(), sequencer.solos()), (0b0101, 0));
}

#[test]
fn the_position_counts_bars_and_beats() {
    let mut track = Track::new();
    track.add(
        0,
        Meta::TimeSignature {
            numerator: 3,
            denominator_power: 2,
            clocks_per_click: 24,
            thirty_seconds_per_quarter: 8,
        },
    );
    track.end = 48_000;
    let mut sequencer = playing(&MidiFile::single(480, track));
    play(&mut sequencer, (3 * 480 + 490) * TICK, &[128]);
    let position = sequencer.position();
    assert!(position.playing);
    assert_eq!(position.tick, 1930);
    assert_eq!(
        position.bar,
        BarPosition {
            bar: 1,
            beat: 1,
            tick: 10
        }
    );
    assert_eq!(position.bpm, 120.0);
}

#[test]
fn an_smpte_file_plays_at_its_own_clock() {
    let mut track = Track::new();
    track.add(0, Meta::Tempo(100)).add(1000, on(0, 60, 100));
    let file = MidiFile {
        format: Format::Single,
        division: Division::Smpte {
            frames_per_second: 25,
            ticks_per_frame: 40,
        },
        tracks: vec![track],
    };
    let mut sequencer = playing(&file);
    assert_eq!(
        note_ons(&play(&mut sequencer, 48_001, &[128])),
        [(48_000, 60)]
    );
}

#[test]
fn the_state_a_jump_carries_is_the_default_at_the_top() {
    let mut sequencer = sequencer(&scale(1, 480));
    sequencer.advance(0, |_, event| {
        let Event::Jump { state, cut: true } = event else {
            panic!("{event:?}");
        };
        assert_eq!(*state, Channels::default());
    });
}

// ---- The beat ----

#[test]
fn quarters_go_on_through_the_tempos() {
    let map = TempoMap::new(ppq(480), &[(960, 1_000_000), (1440, 250_000)]);
    for (seconds, quarters) in [
        (0.0, 0.0),
        (0.25, 0.5),
        (1.0, 2.0),
        (1.5, 2.5),
        (2.0, 3.0),
        (2.5, 5.0),
        (f64::NAN, 0.0),
    ] {
        assert!((map.quarters_at(seconds) - quarters).abs() < 1e-12);
    }
    assert_eq!(map.next_change(0.0), Some(1.0));
    assert_eq!(map.next_change(1.0), Some(2.0));
    assert_eq!(map.next_change(2.0), None);
}

/// The beat a block is told of is where the notes of the song are, whatever the tempo does, at any
/// size of block, scaled, looped and sought.
#[test]
fn the_beat_is_where_the_songs_notes_are() {
    // A note on every quarter, and a tempo that changes six times on the way.
    let mut track = Track::new();
    for i in 0..16u64 {
        track.note(i * 480, 100, 0, 60 + i as u8, 100);
    }
    for (i, bpm) in [120, 97, 143, 60, 240, 111].into_iter().enumerate() {
        let tick = [0, 700, 1500, 2400, 4000, 5003][i];
        track.add(tick, Meta::Tempo(60_000_000 / bpm));
    }
    track.end = 16 * 480;
    let file = MidiFile::single(480, track);
    for scale in [1.0, 1.37] {
        for frames in [64, 128, 441, 4096] {
            let mut sequencer = playing(&file);
            sequencer.set_looped(true);
            sequencer.set_tempo_scale(scale);
            sequencer.seek_tick(480 * 3);
            let (mut heard, mut place, mut goes_back) = (0, 3.0f64, 0);
            while heard < 40 {
                let (now, then) = sequencer.beats(frames);
                assert_eq!(now.frame, 0);
                if (place - 16.0).abs() < 1e-6 && now.place < 1.0 {
                    // The song's end is on the block's edge.
                    (place, goes_back) = (0.0, goes_back + 1);
                }
                assert!(
                    (now.place - place).abs() < 1e-6,
                    "{} for {place}",
                    now.place
                );
                let pace = |b: &cubed_midi::Beats| b.bpm / 60.0 / RATE;
                // Where the beat is at a frame, by what was said.
                let at = |frame: usize| match then {
                    Some(b) if frame >= b.frame => b.place + (frame - b.frame) as f64 * pace(&b),
                    _ => now.place + frame as f64 * pace(&now),
                };
                place = at(frames);
                if then.is_some_and(|b| b.place < now.place) {
                    goes_back += 1;
                }
                sequencer.advance(frames, |frame, event| {
                    if let Event::Message(Message::NoteOn { key, .. }) = event {
                        let quarter = (key - 60) as f64;
                        let frames_off = (at(frame) - quarter) / pace(&now);
                        // (In a long block with two changes of tempo the first is met, and the
                        // block's end.)
                        let near = if frames > 1000 { 400.0 } else { 1.01 };
                        assert!(
                            frames_off.abs() < near,
                            "{quarter}: {frames_off} frames off"
                        );
                        heard += 1;
                    }
                });
            }
            assert!(goes_back >= 1);
        }
    }
    // Seven quarters of 240 blocks each, round and round.
    let mut track = Track::new();
    track.note(0, 100, 0, 60, 100);
    track.end = 7 * 480;
    let mut sequencer = playing(&MidiFile::single(480, track));
    sequencer.set_looped(true);
    for block in 0..5 * 7 * 240 {
        let due = (block % (7 * 240)) as f64 / 240.0;
        let (now, _) = sequencer.beats(100);
        assert!((now.place - due).abs() < 1e-6, "{block}: {now:?}");
        sequencer.advance(100, |_, _| ());
    }
    // Stopped, it stands where it is.
    let mut stopped = self::sequencer(&file);
    stopped.seek_tick(960);
    let (now, then) = stopped.beats(128);
    assert!((now.place - 2.0).abs() < 1e-9);
    assert_eq!((now.bpm.round(), then), (97.0, None));
}
