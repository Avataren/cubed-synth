//! Standard MIDI Files: hand-assembled bytes with the events they mean, the
//! damage real files come with, and the writer.

mod common;
use common::*;
use cubed_midi::file::{decode_text, TrackEvent};
use cubed_midi::{
    Division, EventKind, Format, Message, Meta, MidiFile, ParseError, TextKind, Track,
};

const END: [u8; 4] = [0x00, 0xFF, 0x2F, 0x00];

/// The events of a file's track, as (tick, event).
fn events(file: &MidiFile, track: usize) -> Vec<(u64, EventKind)> {
    file.tracks[track]
        .events
        .iter()
        .map(|e| (e.tick, e.kind.clone()))
        .collect()
}

fn notes(file: &MidiFile, track: usize) -> Vec<(u64, Message)> {
    file.tracks[track]
        .events
        .iter()
        .filter_map(|e| match e.kind {
            EventKind::Message(message) => Some((e.tick, message)),
            _ => None,
        })
        .collect()
}

fn parse(bytes: &[u8]) -> MidiFile {
    MidiFile::parse(bytes).unwrap()
}

/// A track of one note, with its end.
const NOTE: [u8; 12] = [0, 0x90, 60, 100, 96, 0x80, 60, 64, 0, 0xFF, 0x2F, 0];

fn assert_note(file: &MidiFile, track: usize) {
    assert_eq!(notes(file, track), [(0, on(0, 60, 100)), (96, off(0, 60))]);
}

#[test]
fn a_format_0_file_byte_by_byte() {
    #[rustfmt::skip]
    let bytes = [
        b'M', b'T', b'h', b'd', 0, 0, 0, 6, 0, 0, 0, 1, 0, 96,
        b'M', b'T', b'r', b'k', 0, 0, 0, 59,
        0x00, 0xFF, 0x58, 4, 6, 3, 36, 8,             // 6/8
        0x00, 0xFF, 0x51, 3, 0x07, 0xA1, 0x20,        // 500 000 us
        0x00, 0xFF, 0x59, 2, 0xFD, 1,                 // c minor
        0x00, 0xC0, 5,
        0x00, 0xB0, 7, 100,
        0x00, 0x90, 0x3C, 0x64,
        0x00, 0x40, 0x65,                             // running status
        0x81, 0x40, 0x3C, 0x00,                       // 192 ticks on
        0x00, 0x40, 0x00,
        0x00, 0xE0, 0x00, 0x00,
        0x83, 0xFF, 0x7F, 0xD0, 0x11,                 // 65 535 ticks on
        0x00, 0xA0, 0x3C, 0x12,
        0x0A, 0xFF, 0x2F, 0,
    ];
    let file = parse(&bytes);
    assert_eq!(file.format, Format::Single);
    assert_eq!(file.division, Division::TicksPerQuarter(96));
    let expected: Vec<(u64, EventKind)> = vec![
        (
            0,
            Meta::TimeSignature {
                numerator: 6,
                denominator_power: 3,
                clocks_per_click: 36,
                thirty_seconds_per_quarter: 8,
            }
            .into(),
        ),
        (0, Meta::Tempo(500_000).into()),
        (
            0,
            Meta::KeySignature {
                sharps: -3,
                minor: true,
            }
            .into(),
        ),
        (0, program(0, 5).into()),
        (0, control(0, 7, 100).into()),
        (0, on(0, 60, 100).into()),
        (0, on(0, 64, 101).into()),
        (192, on(0, 60, 0).into()),
        (192, on(0, 64, 0).into()),
        (192, bend(0, -8192).into()),
        (
            65_727,
            Message::ChannelPressure {
                channel: 0,
                pressure: 0x11,
            }
            .into(),
        ),
        (
            65_727,
            Message::PolyPressure {
                channel: 0,
                key: 60,
                pressure: 0x12,
            }
            .into(),
        ),
    ];
    assert_eq!(events(&file, 0), expected);
    assert_eq!(file.tracks[0].end, 65_737);
}

#[test]
fn tracks_of_format_1_and_2_are_kept_apart() {
    let second = [&[0x10, 0xC1, 9][..], &END].concat();
    for (number, format) in [(1, Format::Parallel), (2, Format::Sequential)] {
        let file = parse(&smf(number, 480, &[&NOTE, &second]));
        assert_eq!(file.format, format);
        assert_note(&file, 0);
        assert_eq!(events(&file, 1), [(16, program(1, 9).into())]);
    }
}

#[test]
fn every_meta_event_is_read() {
    let mut track = Vec::new();
    let mut expected: Vec<EventKind> = Vec::new();
    let mut add = |kind: u8, data: &[u8], meta: Meta| {
        track.extend([0, 0xFF, kind, data.len() as u8]);
        track.extend(data);
        expected.push(meta.into());
    };
    add(0x00, &[1, 2], Meta::SequenceNumber(0x0102));
    for (kind, text) in [
        (0x01, TextKind::Text),
        (0x02, TextKind::Copyright),
        (0x03, TextKind::TrackName),
        (0x04, TextKind::InstrumentName),
        (0x05, TextKind::Lyric),
        (0x06, TextKind::Marker),
        (0x07, TextKind::CuePoint),
        (0x08, TextKind::ProgramName),
        (0x09, TextKind::DeviceName),
    ] {
        add(kind, b"la", Meta::text(text, "la"));
    }
    add(0x0A, b"?", Meta::Other(0x0A, b"?".to_vec()));
    add(0x20, &[4], Meta::ChannelPrefix(4));
    add(0x21, &[1], Meta::Port(1));
    add(0x51, &[0x0F, 0x42, 0x40], Meta::Tempo(1_000_000));
    add(0x54, &[1, 2, 3, 4, 5], Meta::SmpteOffset([1, 2, 3, 4, 5]));
    add(0x7F, &[0x43, 0x7B], Meta::Other(0x7F, vec![0x43, 0x7B]));
    track.extend(END);

    let file = parse(&smf(0, 96, &[&track]));
    let found: Vec<EventKind> = events(&file, 0).into_iter().map(|e| e.1).collect();
    assert_eq!(found, expected);
}

#[test]
fn text_is_utf_8_or_else_latin_1() {
    assert_eq!(decode_text("Blåbær ♪".as_bytes()), "Blåbær ♪");
    assert_eq!(decode_text(b"Copyright \xA9 1995"), "Copyright © 1995");
}

#[test]
fn an_smpte_division_is_frames_and_ticks() {
    for (high, frames_per_second) in [(0xE8, 24), (0xE7, 25), (0xE3, 29), (0xE2, 30)] {
        let file = parse(&smf(0, (high << 8) | 40, &[&NOTE]));
        assert_eq!(
            file.division,
            Division::Smpte {
                frames_per_second,
                ticks_per_frame: 40
            }
        );
    }
}

#[test]
fn a_system_exclusive_is_whole_split_or_unended() {
    #[rustfmt::skip]
    let track = [
        0, 0xF0, 5, 0x7E, 0x7F, 9, 1, 0xF7,
        // In three packets, with a lyric between two of them.
        10, 0xF0, 2, 1, 2,
        10, 0xF7, 1, 3,
        5, 0xFF, 5, 1, b'a',
        5, 0xF7, 2, 4, 0xF7,
        // An escape, for bytes to be sent as they are.
        0, 0xF7, 2, 0xF3, 1,
        // One whose end was forgotten: whole all the same, where it began.
        1, 0xF0, 2, 7, 8,
        1, 0xFF, 5, 1, b'b',
        1, 0x90, 60, 100,
        // And one at the very end.
        1, 0xF0, 1, 9,
    ];
    let file = parse(&smf(0, 96, &[&track]));
    assert_eq!(
        events(&file, 0),
        [
            (0, EventKind::SysEx(vec![0x7E, 0x7F, 9, 1])),
            (25, Meta::text(TextKind::Lyric, "a").into()),
            (30, EventKind::SysEx(vec![1, 2, 3, 4])),
            (30, EventKind::Escape(vec![0xF3, 1])),
            (31, EventKind::SysEx(vec![7, 8])),
            (32, Meta::text(TextKind::Lyric, "b").into()),
            (33, on(0, 60, 100).into()),
            (34, EventKind::SysEx(vec![9])),
        ]
    );
}

// ---- The damage real files come with ----

#[test]
fn a_riff_wrapper_is_opened() {
    let midi = smf(0, 96, &[&NOTE]);
    let riff = |chunks: &[(&[u8; 4], &[u8])]| {
        let mut body = b"RMID".to_vec();
        for (id, data) in chunks {
            body.extend_from_slice(*id);
            body.extend((data.len() as u32).to_le_bytes());
            body.extend_from_slice(data);
            if data.len() % 2 == 1 {
                body.push(0);
            }
        }
        let mut file = b"RIFF".to_vec();
        file.extend((body.len() as u32).to_le_bytes());
        file.extend(body);
        file
    };
    let plain = parse(&midi);
    assert_eq!(parse(&riff(&[(b"data", &midi)])), plain);
    assert_eq!(parse(&riff(&[(b"INFO", b"odd"), (b"data", &midi)])), plain);
    // What follows the song in the wrapper is not part of it.
    let bank = chunk(b"MTrk", &NOTE);
    assert_eq!(parse(&riff(&[(b"data", &midi), (b"DLS ", &bank)])), plain);
    // A size of 0, by a writer that never came back to fill it in.
    let mut unsized_data = riff(&[(b"data", &midi)]);
    unsized_data[16..20].fill(0);
    assert_eq!(parse(&unsized_data), plain);
}

#[test]
fn bytes_before_the_header_are_skipped() {
    let mut bytes = vec![0; 128];
    bytes[1..5].copy_from_slice(b"song");
    bytes.extend(smf(0, 96, &[&NOTE]));
    assert_note(&parse(&bytes), 0);
}

#[test]
fn chunks_it_does_not_know_are_skipped() {
    let mut bytes = header(1, 2, 96);
    bytes.extend(chunk(b"XFIH", b"karaoke MThd"));
    bytes.extend(chunk(b"MTrk", &NOTE));
    bytes.extend(chunk(b"XFKM", &[0xFF; 9]));
    bytes.extend(chunk(b"MTrk", &NOTE));
    let file = parse(&bytes);
    assert_eq!(file.tracks.len(), 2);
    assert_note(&file, 0);
    assert_note(&file, 1);
}

#[test]
fn an_unknown_chunk_with_a_wrong_length_does_not_hide_the_tracks() {
    let mut bytes = header(1, 1, 96);
    bytes.extend(chunk_claiming(b"JUNK", 50_000, b"abc"));
    bytes.extend(chunk(b"MTrk", &NOTE));
    assert_note(&parse(&bytes), 0);
}

#[test]
fn a_track_count_of_none_or_too_many_is_what_is_there() {
    for claimed in [0, 2, 7, 0xFFFF] {
        let mut bytes = header(1, claimed, 96);
        bytes.extend(chunk(b"MTrk", &NOTE));
        bytes.extend(chunk(b"MTrk", &NOTE));
        let file = parse(&bytes);
        assert_eq!(file.tracks.len(), 2, "{claimed} claimed");
        assert_note(&file, 1);
    }
    // Several tracks cannot be format 0.
    let mut bytes = header(0, 2, 96);
    bytes.extend(chunk(b"MTrk", &NOTE));
    bytes.extend(chunk(b"MTrk", &NOTE));
    assert_eq!(parse(&bytes).format, Format::Parallel);
}

#[test]
fn what_an_older_save_left_behind_the_tracks_is_not_played() {
    let song = smf(1, 96, &[&NOTE, &NOTE]);
    let plain = parse(&song);
    assert_eq!(plain.tracks.len(), 2);
    let old = chunk(b"MTrk", &NOTE);
    // The rest of an old track, then a whole one; or a whole one at once.
    let rest: &[u8] = &[0x45, 0x64, 0x00, 0x90, 0x3C, 0x50, 0x00, 0xFF, 0x2F, 0x00];
    for left in [[rest, &old].concat(), old.clone(), rest.to_vec()] {
        assert_eq!(parse(&[&song[..], &left].concat()), plain, "{left:02x?}");
    }
}

#[test]
fn a_track_length_that_is_wrong_is_worked_around() {
    for claimed in [0, 1, 5, 11, 13, 40, 5_000, u32::MAX] {
        let mut bytes = header(1, 2, 96);
        bytes.extend(chunk_claiming(b"MTrk", claimed, &NOTE));
        bytes.extend(chunk(b"MTrk", &NOTE));
        let file = parse(&bytes);
        assert_eq!(file.tracks.len(), 2, "{claimed} claimed");
        assert_note(&file, 0);
        assert_note(&file, 1);

        // The last track has no other after it to tell where it ends.
        let mut bytes = header(0, 1, 96);
        bytes.extend(chunk_claiming(b"MTrk", claimed, &NOTE));
        assert_note(&parse(&bytes), 0);
    }
}

#[test]
fn a_header_with_a_wrong_length_or_format_is_worked_around() {
    let fields = [0, 1, 0, 1, 0, 96];
    for (claimed, extra) in [(0, 0), (3, 0), (6, 0), (10, 4), (900, 0), (u32::MAX, 3)] {
        let mut bytes = chunk_claiming(b"MThd", claimed, &fields);
        bytes.extend(vec![0; extra]);
        bytes.extend(chunk(b"MTrk", &NOTE));
        let file = parse(&bytes);
        assert_eq!(file.division, Division::TicksPerQuarter(96), "{claimed}");
        assert_note(&file, 0);
    }
    assert_eq!(parse(&smf(77, 96, &[&NOTE])).format, Format::Parallel);
}

#[test]
fn tracks_without_a_header_play_at_a_usual_speed() {
    let file = parse(&chunk(b"MTrk", &NOTE));
    assert_eq!(file.division, Division::TicksPerQuarter(120));
    assert_note(&file, 0);
}

#[test]
fn a_file_cut_short_plays_up_to_the_cut() {
    let whole = smf(1, 96, &[&NOTE, &NOTE]);
    for length in 0..whole.len() {
        match MidiFile::parse(&whole[..length]) {
            Ok(file) => {
                // 14 of header, 8 of chunk, 4 to the end of the first event.
                assert!(length >= 22);
                assert_eq!(!notes(&file, 0).is_empty(), length >= 26, "{length}");
            }
            Err(error) => assert!(length < 22, "{length}: {error}"),
        }
    }
}

#[test]
fn a_track_without_an_end_ends_at_its_last_event() {
    let file = parse(&smf(0, 96, &[&NOTE[..8]]));
    assert_note(&file, 0);
    assert_eq!(file.tracks[0].end, 96);
}

#[test]
fn nothing_after_the_end_of_a_track_is_played() {
    let track = [&NOTE[..], &[0, 0x90, 61, 1]].concat();
    let file = parse(&smf(0, 96, &[&track]));
    assert_eq!(notes(&file, 0).len(), 2);
}

#[test]
fn a_running_status_goes_on_after_meta_events_and_system_exclusives() {
    #[rustfmt::skip]
    let track = [
        0, 0x90, 60, 100,
        1, 0xFF, 5, 1, b'a',
        1, 61, 100,
        1, 0xF0, 2, 1, 0xF7,
        1, 62, 100,
    ];
    assert_eq!(
        notes(&parse(&smf(0, 96, &[&track])), 0),
        [
            (0, on(0, 60, 100)),
            (2, on(0, 61, 100)),
            (4, on(0, 62, 100))
        ]
    );
}

#[test]
fn bytes_that_make_no_sense_in_a_track_are_stepped_over() {
    #[rustfmt::skip]
    let track = [
        // Data before any status.
        5, 1, 2, 3, 0x90, 60, 100,
        // System messages, which a file has no room for: song position with its
        // data, tune request, clock.
        1, 0xF2, 1, 2,
        1, 0xF6,
        1, 0xF8,
        // A velocity with its top bit set.
        1, 0x90, 61, 0x85,
        // A tempo too short to be one.
        1, 0xFF, 0x51, 1, 7,
        1, 0x80, 60, 64,
    ];
    let file = parse(&smf(0, 96, &[&track]));
    assert_eq!(
        events(&file, 0),
        [
            (5, on(0, 60, 100).into()),
            (9, on(0, 61, 5).into()),
            (10, Meta::Other(0x51, vec![7]).into()),
            (11, off(0, 60).into()),
        ]
    );
}

#[test]
fn a_length_past_the_end_of_the_track_takes_what_is_there() {
    let file = parse(&smf(0, 96, &[&[0, 0xFF, 1, 100, b'h', b'i']]));
    assert_eq!(
        events(&file, 0),
        [(0, Meta::text(TextKind::Text, "hi").into())]
    );
    // A system exclusive says itself where it ends, so what follows is saved.
    let track = [&[0, 0xF0, 100, 1, 2, 0xF7][..], &NOTE].concat();
    let file = parse(&smf(0, 96, &[&track]));
    assert_eq!(events(&file, 0)[0], (0, EventKind::SysEx(vec![1, 2])));
    assert_note(&file, 0);
}

#[test]
fn a_second_file_behind_the_first_is_left_alone() {
    let mut bytes = smf(0, 96, &[&NOTE]);
    bytes.extend(smf(0, 480, &[&NOTE]));
    let file = parse(&bytes);
    assert_eq!(file.tracks.len(), 1);
    assert_eq!(file.division, Division::TicksPerQuarter(96));
}

#[test]
fn only_a_file_with_nothing_to_play_is_an_error() {
    let error = |bytes: &[u8]| MidiFile::parse(bytes).unwrap_err();
    assert_eq!(error(&[]), ParseError::Empty);
    assert_eq!(error(b"hello, world"), ParseError::NotMidi);
    assert_eq!(error(&header(1, 3, 96)), ParseError::NoTracks);
    assert!(matches!(error(b"MUS\x1a...."), ParseError::OtherFormat(_)));
    assert!(matches!(
        error(b"RIFF\x04\0\0\0WAVE"),
        ParseError::OtherFormat(_)
    ));
    assert_eq!(
        error(b"MUS\x1a....").to_string(),
        "this is a Doom MUS file, not a Standard MIDI File"
    );
    // A track with nothing in it is a song all the same: a silent one.
    assert!(parse(&smf(0, 96, &[&END])).tracks[0].events.is_empty());
}

// ---- The writer ----

/// A file with one of everything the model has.
fn everything() -> MidiFile {
    let mut conductor = Track::new();
    conductor
        .add(0, Meta::text(TextKind::TrackName, "Everything"))
        .add(0, Meta::SequenceNumber(7))
        .add(0, Meta::SmpteOffset([0x61, 2, 3, 4, 5]))
        .add(0, Meta::bpm(133.0))
        .add(
            0,
            Meta::TimeSignature {
                numerator: 7,
                denominator_power: 3,
                clocks_per_click: 12,
                thirty_seconds_per_quarter: 8,
            },
        )
        .add(
            0,
            Meta::KeySignature {
                sharps: -7,
                minor: true,
            },
        )
        .add(900, Meta::text(TextKind::Marker, "loopStart"))
        .add(900, Meta::Other(0x7F, vec![0; 300]))
        .add(200_000_000, Meta::Tempo(0xFF_FFFF));
    conductor.end = 200_000_001;
    let mut music = Track::new();
    music
        .add(0, Meta::Port(1))
        .add(0, Meta::ChannelPrefix(3))
        .add(0, EventKind::SysEx(vec![0x7E, 0x7F, 9, 1]))
        .add(0, EventKind::SysEx(vec![]))
        .add(0, EventKind::SysEx(vec![1, 0xF7, 2, 0xF7]))
        .add(1, EventKind::Escape(vec![0xF0, 1, 0xF7]))
        .add(1, EventKind::Escape(vec![]))
        .add(2, bend(3, -5))
        .add(2, bend(3, 6))
        .add(3, program(3, 127))
        .add(3, on(3, 60, 0))
        .note(127, 1, 3, 60, 100)
        .note(128, 16_383, 3, 61, 100)
        .note(16_384, 2_097_151, 3, 62, 100)
        .note(2_097_152, 0x0FFF_FFF0, 3, 63, 100);
    MidiFile::parallel(960, vec![conductor, music, Track::new()])
}

#[test]
fn what_is_written_reads_back_the_same() {
    let file = everything();
    assert_eq!(parse(&file.write()), file);
    for division in [
        Division::TicksPerQuarter(0),
        Division::TicksPerQuarter(0x7FFF),
        Division::Smpte {
            frames_per_second: 25,
            ticks_per_frame: 40,
        },
        Division::Smpte {
            frames_per_second: 128,
            ticks_per_frame: 0,
        },
    ] {
        let file = MidiFile {
            division,
            ..everything()
        };
        assert_eq!(parse(&file.write()), file);
    }
    let sequential = MidiFile {
        format: Format::Sequential,
        ..everything()
    };
    assert_eq!(parse(&sequential.write()), sequential);
    let single = MidiFile::single(96, everything().tracks.remove(1));
    assert_eq!(parse(&single.write()), single);
}

#[test]
fn the_writer_leaves_out_a_status_that_repeats() {
    let mut track = Track::new();
    track
        .add(0, on(0, 60, 100))
        .add(0, on(0, 64, 100))
        .add(1, Meta::text(TextKind::Text, "!"))
        .add(1, on(0, 60, 0));
    #[rustfmt::skip]
    let expected = [
        0, 0x90, 60, 100,
        0, 64, 100,
        1, 0xFF, 1, 1, b'!',
        // Not after a meta event: the standard says so.
        0, 0x90, 60, 0,
        0, 0xFF, 0x2F, 0,
    ];
    assert_eq!(
        MidiFile::single(96, track).write(),
        smf(0, 96, &[&expected])
    );
}

#[test]
fn models_no_file_can_hold_are_written_as_near_as_can_be() {
    // Out of order, with an end before the last event.
    let shuffled = Track {
        events: vec![
            TrackEvent {
                tick: 20,
                kind: program(0, 2).into(),
            },
            TrackEvent {
                tick: 10,
                kind: program(0, 1).into(),
            },
        ],
        end: 5,
    };
    let file = parse(&MidiFile::single(96, shuffled).write());
    assert_eq!(notes(&file, 0), [(10, program(0, 1)), (20, program(0, 2))]);
    assert_eq!(file.tracks[0].end, 20);

    // A gap longer than the format's largest number keeps its length.
    let mut far = Track::new();
    far.add(1 << 40, program(0, 1));
    let file = parse(&MidiFile::single(96, far).write());
    assert_eq!(notes(&file, 0), [(1 << 40, program(0, 1))]);

    // A clock is no file event: it goes in an escape.
    let mut clock = Track::new();
    clock.add(0, Message::Clock);
    let file = parse(&MidiFile::single(96, clock).write());
    assert_eq!(events(&file, 0), [(0, EventKind::Escape(vec![0xF8]))]);

    // An end-of-track among the events would hide the rest.
    let mut ended = Track::new();
    ended
        .add(0, Meta::Other(0x2F, vec![]))
        .add(1, program(0, 1));
    let file = parse(&MidiFile::single(96, ended).write());
    assert_eq!(notes(&file, 0), [(1, program(0, 1))]);

    // Two tracks are not format 0.
    let mut two = MidiFile::single(96, Track::new());
    two.tracks.push(Track::new());
    assert_eq!(parse(&two.write()).format, Format::Parallel);
}

#[test]
fn a_file_becomes_a_single_track() {
    let mut first = Track::new();
    first
        .add(0, Meta::text(TextKind::TrackName, "song"))
        .note(0, 10, 0, 60, 100);
    let mut second = Track::new();
    second
        .add(0, Meta::Port(0))
        .add(0, Meta::text(TextKind::TrackName, "part"))
        .note(5, 10, 1, 62, 100);
    second.end = 40;
    let mut file = MidiFile::parallel(96, vec![first, second]);
    let single = file.to_single();
    assert_eq!(single.format, Format::Single);
    assert_eq!(single.tracks[0].end, 40);
    assert_eq!(
        events(&single, 0),
        [
            (0, Meta::text(TextKind::TrackName, "song").into()),
            (0, on(0, 60, 100).into()),
            (5, on(1, 62, 100).into()),
            (10, off(0, 60).into()),
            (15, off(1, 62).into()),
        ]
    );
    // Format 2: one after another.
    file.format = Format::Sequential;
    let single = file.to_single();
    assert_eq!(
        notes(&single, 0),
        [
            (0, on(0, 60, 100)),
            (10, off(0, 60)),
            (15, on(1, 62, 100)),
            (25, off(1, 62)),
        ]
    );
    assert_eq!(single.tracks[0].end, 50);
}
