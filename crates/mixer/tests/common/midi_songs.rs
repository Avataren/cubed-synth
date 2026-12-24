//! MIDI songs written by code, for the tests and the example.

#![allow(dead_code)]

use cubed_midi::{Message, MidiFile, Track};

/// Ticks per quarter note of the songs here.
pub const QUARTER: u16 = 480;

/// A controller change.
pub fn cc(channel: u8, controller: u8, value: u8) -> Message {
    Message::ControlChange {
        channel,
        controller,
        value,
    }
}

pub fn on(channel: u8, key: u8, velocity: u8) -> Message {
    Message::NoteOn {
        channel,
        key,
        velocity,
    }
}

pub fn off(channel: u8, key: u8) -> Message {
    Message::NoteOff {
        channel,
        key,
        velocity: 64,
    }
}

pub fn program(channel: u8, program: u8) -> Message {
    Message::ProgramChange { channel, program }
}

/// `bars` bars at 140 bpm with something on all sixteen channels all the time:
/// held four-note pads, chords on every beat under a pedal, bass and lead lines
/// in sixteenths, drums, and volume, pan, bend and modulation moving
/// throughout. More than nearly any real song asks for.
pub fn dense(bars: u64) -> MidiFile {
    const PROGRAMS: [u8; 16] = [0, 48, 33, 80, 16, 24, 88, 56, 40, 0, 4, 11, 64, 73, 95, 30];
    let sixteenth = QUARTER as u64 / 4;
    let end = bars * 16 * sixteenth;
    let mut tracks = Vec::new();
    let mut tempo = Track::new();
    tempo.add(0, cubed_midi::Meta::bpm(140.0));
    tracks.push(tempo);
    for channel in 0..16u8 {
        let mut track = Track::new();
        track.add(0, program(channel, PROGRAMS[channel as usize]));
        track.add(0, cc(channel, 7, 90));
        track.add(0, cc(channel, 10, 8 * channel + 4));
        track.add(0, cc(channel, 91, 50));
        track.add(0, cc(channel, 93, if channel % 3 == 0 { 40 } else { 0 }));
        for step in 0..bars * 16 {
            let at = step * sixteenth;
            let root = 36 + [0, 5, 7, 3][(step / 16) as usize % 4];
            let velocity = 60 + ((step * 37 + channel as u64 * 11) % 60) as u8;
            match channel {
                9 => {
                    track.note(at, sixteenth / 2, 9, 42, velocity);
                    if step % 4 == 0 {
                        track.note(at, sixteenth, 9, 36, 110);
                    }
                    if step % 8 == 4 {
                        track.note(at, sixteenth, 9, 38, 110);
                    }
                    if step % 16 == 0 {
                        track.note(at, sixteenth, 9, 49, 100);
                    }
                    if step % 16 >= 13 {
                        track.note(at, sixteenth, 9, 45 + (step % 3) as u8, 100);
                    }
                }
                // Pads: four notes a bar.
                1 | 6 | 14 => {
                    if step % 16 == 0 {
                        for note in [0, 7, 12, 16] {
                            track.note(at, 15 * sixteenth, channel, root + 12 + note, velocity);
                        }
                    }
                }
                // Chords on the beat, held by the pedal.
                0 | 4 | 5 | 10 | 15 => {
                    if step % 16 == 0 {
                        track.add(at, cc(channel, 64, 0));
                        track.add(at + 10, cc(channel, 64, 127));
                    }
                    if step % 4 == 0 {
                        for note in [12, 16, 19, 24] {
                            let note = root + note + (step / 4 % 4) as u8;
                            track.note(at, 2 * sixteenth, channel, note, velocity);
                        }
                    }
                }
                // Lines.
                _ => {
                    let note = root + [0, 12, 7, 10, 15, 3][(step % 6) as usize];
                    let up = if channel == 2 { 0 } else { 24 };
                    track.note(at, sixteenth - 5, channel, note + up, velocity);
                }
            }
            track.add(at + 3, cc(channel, 11, 80 + (step * 5 % 47) as u8));
            if channel % 4 == 3 {
                track.add(at + 5, cc(channel, 1, (step * 9 % 127) as u8));
                let value = ((step * 700) % 8000) as i16 - 4000;
                track.add(at + 7, Message::PitchBend { channel, value });
            }
        }
        track.end = track.end.max(end);
        tracks.push(track);
    }
    MidiFile::parallel(QUARTER, tracks)
}
