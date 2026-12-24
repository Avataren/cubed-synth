//! Messages to bytes and back, and the live stream parser.

mod common;
use common::*;
use cubed_midi::{Message, Parsed, StreamParser};

/// What a parser makes of a stream, system exclusives in square brackets.
fn parse(parser: &mut StreamParser, bytes: &[u8]) -> Vec<Result<Message, Vec<u8>>> {
    let mut out = Vec::new();
    for byte in bytes {
        match parser.push(*byte) {
            Some(Parsed::Message(message)) => out.push(Ok(message)),
            Some(Parsed::SysEx(data)) => out.push(Err(data.to_vec())),
            None => {}
        }
    }
    out
}

fn messages_in(bytes: &[u8]) -> Vec<Message> {
    parse(&mut StreamParser::new(), bytes)
        .into_iter()
        .map(|found| found.expect("no system exclusive here"))
        .collect()
}

#[test]
fn the_bytes_of_each_message_are_the_standards() {
    let cases: [(Message, &[u8]); 13] = [
        (off(2, 60), &[0x82, 60, 64]),
        (on(0, 60, 100), &[0x90, 60, 100]),
        (
            Message::PolyPressure {
                channel: 15,
                key: 1,
                pressure: 2,
            },
            &[0xAF, 1, 2],
        ),
        (control(9, 7, 127), &[0xB9, 7, 127]),
        (program(3, 40), &[0xC3, 40]),
        (
            Message::ChannelPressure {
                channel: 4,
                pressure: 9,
            },
            &[0xD4, 9],
        ),
        (bend(1, 0), &[0xE1, 0, 0x40]),
        (Message::Clock, &[0xF8]),
        (Message::Start, &[0xFA]),
        (Message::Continue, &[0xFB]),
        (Message::Stop, &[0xFC]),
        (Message::ActiveSensing, &[0xFE]),
        (Message::Reset, &[0xFF]),
    ];
    for (message, bytes) in cases {
        assert_eq!(&*message.encode(), bytes, "{message:?}");
        assert_eq!(Message::decode(bytes), Some((message, bytes.len())));
    }
}

#[test]
fn every_channel_message_survives_encoding() {
    for status in 0x80..=0xEF {
        for a in 0..128 {
            for b in [0, 1, 63, 64, 127] {
                let message = Message::from_parts(status, a, b).unwrap();
                let (back, used) = Message::decode(&message.encode()).unwrap();
                assert_eq!((back, used), (message, message.encode().len()));
                assert_eq!(message.channel(), Some(status & 0x0F));
            }
        }
    }
}

#[test]
fn a_bend_is_signed_and_reaches_both_ends() {
    for (value, low, high) in [
        (-8192, 0, 0),
        (-1, 0x7F, 0x3F),
        (0, 0, 0x40),
        (1, 1, 0x40),
        (8191, 0x7F, 0x7F),
    ] {
        assert_eq!(&*bend(0, value).encode(), [0xE0, low, high]);
        assert_eq!(
            Message::from_parts(0xE0, low, high),
            Some(bend(0, value)),
            "{value}"
        );
    }
    assert_eq!(&*bend(0, i16::MAX).encode(), [0xE0, 0x7F, 0x7F]);
    assert_eq!(&*bend(0, i16::MIN).encode(), [0xE0, 0, 0]);
}

#[test]
fn values_out_of_range_never_make_a_status_byte() {
    let bytes = on(200, 255, 255).encode();
    assert_eq!(&*bytes, [0x98, 127, 127]);
}

#[test]
fn decode_refuses_what_is_not_a_whole_message() {
    for bytes in [
        &[][..],
        &[0x90],
        &[0x90, 60],
        &[60, 100],
        &[0x90, 60, 0x80],
        &[0xF0, 1, 0xF7],
        &[0xF2, 0, 0],
        &[0xF9],
    ] {
        assert_eq!(Message::decode(bytes), None, "{bytes:02X?}");
    }
    // What follows a message is left alone.
    assert_eq!(Message::decode(&[0xC0, 5, 0x90]), Some((program(0, 5), 2)));
}

#[test]
fn a_note_on_without_velocity_is_a_note_off() {
    assert_eq!(on(3, 60, 0).plain(), off(3, 60));
    assert_eq!(on(3, 60, 1).plain(), on(3, 60, 1));
}

#[test]
fn a_status_byte_may_be_left_out_when_it_repeats() {
    assert_eq!(
        messages_in(&[0x90, 60, 100, 64, 101, 60, 0, 0xC1, 5, 6]),
        [
            on(0, 60, 100),
            on(0, 64, 101),
            on(0, 60, 0),
            program(1, 5),
            program(1, 6)
        ]
    );
}

#[test]
fn realtime_bytes_can_stand_anywhere() {
    assert_eq!(
        messages_in(&[0x90, 0xF8, 60, 0xFE, 100, 0xFA, 64, 0xF8, 100]),
        [
            Message::Clock,
            Message::ActiveSensing,
            on(0, 60, 100),
            Message::Start,
            Message::Clock,
            on(0, 64, 100)
        ]
    );
    // Inside a system exclusive as well, which goes on around it.
    assert_eq!(
        parse(
            &mut StreamParser::new(),
            &[0xF0, 0x7E, 0xF8, 0x7F, 9, 1, 0xF7]
        ),
        [Ok(Message::Clock), Err(vec![0x7E, 0x7F, 9, 1])]
    );
    // The two undefined ones are nothing, and disturb nothing.
    assert_eq!(messages_in(&[0x90, 60, 0xF9, 0xFD, 100]), [on(0, 60, 100)]);
}

#[test]
fn stray_data_bytes_are_passed_over() {
    assert_eq!(messages_in(&[1, 2, 3, 0x90, 60, 100]), [on(0, 60, 100)]);
    // A message cut short by the next one's status is forgotten.
    assert_eq!(messages_in(&[0x90, 60, 0xB0, 7, 100]), [control(0, 7, 100)]);
    // An end of nothing.
    assert_eq!(messages_in(&[0xF7, 5, 0xC0, 1]), [program(0, 1)]);
}

#[test]
fn system_common_messages_are_stepped_over_and_end_the_running_status() {
    // Song position (two data bytes), song select (one), tune request (none).
    assert_eq!(
        messages_in(&[0x90, 60, 100, 0xF2, 1, 2, 60, 100, 0xC0, 9]),
        [on(0, 60, 100), program(0, 9)]
    );
    assert_eq!(
        messages_in(&[0xF3, 1, 0xF6, 1, 2, 0xC0, 9]),
        [program(0, 9)]
    );
}

#[test]
fn a_system_exclusive_comes_without_its_frame() {
    let mut parser = StreamParser::new();
    let found = parse(
        &mut parser,
        &[0x90, 60, 100, 0xF0, 1, 2, 3, 0xF7, 60, 100, 0xF0, 0xF7],
    );
    // The running status does not go on after it.
    assert_eq!(found, [Ok(on(0, 60, 100)), Err(vec![1, 2, 3]), Err(vec![])]);
}

#[test]
fn a_system_exclusive_too_long_for_the_buffer_is_skipped_whole() {
    let mut parser = StreamParser::<4>::default();
    let mut found = Vec::new();
    let mut stream = vec![0xF0];
    stream.extend([5; 5]);
    stream.push(0xF7);
    // Exactly full fits.
    stream.extend([0xF0, 1, 2, 3, 4, 0xF7]);
    stream.extend([0xC0, 7]);
    for byte in stream {
        match parser.push(byte) {
            Some(Parsed::SysEx(data)) => found.push(data.to_vec()),
            Some(Parsed::Message(message)) => assert_eq!(message, program(0, 7)),
            None => {}
        }
    }
    assert_eq!(found, [vec![1, 2, 3, 4]]);
}

#[test]
fn a_system_exclusive_cut_off_is_dropped() {
    let mut parser = StreamParser::new();
    assert_eq!(
        parse(&mut parser, &[0xF0, 1, 2, 0x90, 60, 100, 0xF7]),
        [Ok(on(0, 60, 100))]
    );
    // And by the start of another.
    assert_eq!(
        parse(&mut parser, &[0xF0, 1, 2, 0xF0, 3, 0xF7]),
        [Err(vec![3])]
    );
}

#[test]
fn a_reset_parser_waits_for_a_status() {
    let mut parser = StreamParser::new();
    assert!(parse(&mut parser, &[0x90, 60]).is_empty());
    parser.reset();
    assert!(parse(&mut parser, &[100, 60, 100]).is_empty());
    assert_eq!(parse(&mut parser, &[0xC0, 1]), [Ok(program(0, 1))]);
}
