//! Broken files, thousands of them, the same ones every time. Whatever the
//! bytes, the parser ends without a panic, what it returns is no larger than
//! the file can hold, it survives being written and read again, and it can be
//! played to its end.

mod common;
use common::*;
use cubed_midi::{EventKind, Meta, MidiFile, Receiver, Sequence, Sequencer};
use std::sync::Arc;

/// Holds a file to all of the above; whether it parsed.
fn survives(bytes: &[u8], random: &mut Random) -> bool {
    let Ok(file) = MidiFile::parse(bytes) else {
        return false;
    };
    let events: usize = file.tracks.iter().map(|t| t.events.len()).sum();
    assert!(events <= bytes.len() / 2 + 1, "{events} events");
    assert!(file.tracks.len() <= bytes.len() / 8);
    let data: usize = file
        .tracks
        .iter()
        .flat_map(|t| &t.events)
        .map(|event| match &event.kind {
            EventKind::SysEx(data) | EventKind::Escape(data) => data.len(),
            EventKind::Meta(Meta::Text(_, data) | Meta::Other(_, data)) => data.len(),
            _ => 0,
        })
        .sum();
    assert!(data <= bytes.len(), "{data} bytes of data");
    for track in &file.tracks {
        assert!(track.events.windows(2).all(|w| w[0].tick <= w[1].tick));
        assert!(track.events.last().is_none_or(|e| e.tick <= track.end));
    }
    // (A gap can only be too long to write where events between were dropped.)
    let writable = file.tracks.iter().all(|t| {
        let ticks = t.events.iter().map(|e| e.tick).chain([t.end]);
        let mut before = 0;
        ticks.into_iter().all(|tick| {
            let gap = tick - std::mem::replace(&mut before, tick);
            gap <= 0x0FFF_FFFF
        })
    });
    if writable {
        assert!(MidiFile::parse(&file.write()).unwrap() == file);
    }

    let sequence = Arc::new(Sequence::new(&file));
    assert!(sequence.events().len() <= bytes.len());
    assert!(sequence.duration().is_finite());
    let end = sequence.end();
    let mut sequencer = Sequencer::new(sequence, 44_100.0);
    let mut receiver = Receiver::new();
    sequencer.set_looped(random.below(2) == 0);
    sequencer.set_tempo_scale(20.0);
    sequencer.play();
    for _ in 0..3 {
        for _ in 0..8 {
            // Up to twenty seconds of song in a block: the hostile ones are long.
            sequencer.advance(1 + random.below(44_100), |_, event| {
                receiver.event(event, |_| {});
            });
        }
        assert!(sequencer.position().tick <= end);
        sequencer.seek_tick(random.next() % (end + 1));
    }
    true
}

/// Spoils a file in one to eight places.
fn mutate(bytes: &mut Vec<u8>, random: &mut Random) {
    for _ in 0..1 + random.below(8) {
        if bytes.is_empty() {
            return;
        }
        let at = random.below(bytes.len());
        // Bytes that mean something to the parser are worth more than others.
        let telling = [0, 0x7F, 0x80, 0x90, 0xC0, 0xF0, 0xF7, 0xFF, 0x2F, 0x51];
        match random.below(7) {
            0 => bytes[at] = random.next() as u8,
            1 => bytes[at] = telling[random.below(telling.len())],
            2 => bytes[at] ^= 1 << random.below(8),
            3 => bytes.insert(at, telling[random.below(telling.len())]),
            4 => {
                bytes.remove(at);
            }
            5 => bytes.truncate(at),
            _ => {
                // A piece of the file again, somewhere else.
                let length = random.below(40).min(bytes.len() - at);
                let piece = bytes[at..at + length].to_vec();
                let to = random.below(bytes.len());
                bytes.splice(to..to, piece);
            }
        }
    }
}

#[test]
fn spoiled_files_are_read_and_played() {
    let mut random = Random(0xF11E);
    let mut parsed = 0;
    for seed in 0..12 {
        let whole = random_song(seed, 1 + seed as usize % 4, 60).write();
        assert!(survives(&whole, &mut random));
        for _ in 0..150 {
            let mut bytes = whole.clone();
            mutate(&mut bytes, &mut random);
            parsed += survives(&bytes, &mut random) as usize;
        }
    }
    // Lenient is the point: nearly all of them still have music.
    assert!(parsed > 12 * 150 * 9 / 10, "{parsed} parsed");
}

#[test]
fn random_bytes_are_read_and_played() {
    let mut random = Random(0xB17E);
    let mut parsed = 0;
    for round in 0..3000 {
        let length = random.below(400);
        let noise: Vec<u8> = (0..length).map(|_| random.next() as u8).collect();
        let bytes = match round % 3 {
            0 => noise,
            // Noise where the events should be, and where the chunks should be.
            1 => smf(round as u16 % 4, 1 + random.below(500) as u16, &[&noise]),
            _ => [header(1, 1, 96), b"MTrk".to_vec(), noise].concat(),
        };
        parsed += survives(&bytes, &mut random) as usize;
    }
    assert!(parsed >= 1000, "{parsed} parsed");
}

#[test]
fn a_file_made_of_track_names_takes_no_time() {
    // Every chunk's length is wrong, so each makes the parser look for the next
    // (a count of 0 is no count: it takes all there are).
    let mut bytes = header(1, 0, 96);
    for _ in 0..100_000 {
        bytes.extend(*b"MTrk\xFF\xFF\xFF\xFF");
    }
    assert_eq!(MidiFile::parse(&bytes).unwrap().tracks.len(), 100_000);
    // The same with names it does not know, which it looks through once.
    let mut bytes = header(1, 1, 96);
    for _ in 0..100_000 {
        bytes.extend(*b"JUNK\xFF\xFF\xFF\xFF");
    }
    assert!(MidiFile::parse(&bytes).is_err());
}
