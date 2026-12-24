//! Says what is in a MIDI file: `cargo run -p cubed-midi --example midi_info -- song.mid`

use cubed_midi::sequence::PatchUse;
use cubed_midi::{gm, Event, KeyEvent, MidiFile, Receiver, Sequence, Sequencer};
use std::sync::Arc;

fn main() {
    for path in std::env::args().skip(1) {
        println!("{path}");
        if let Err(error) = describe(&path) {
            println!("  {error}");
        }
    }
}

fn describe(path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let file = MidiFile::parse(&std::fs::read(path)?)?;
    let events: usize = file.tracks.iter().map(|t| t.events.len()).sum();
    println!(
        "  {:?}, {:?}, {} tracks, {events} events",
        file.format,
        file.division,
        file.tracks.len()
    );
    let sequence = Arc::new(Sequence::new(&file));
    println!(
        "  title {:?}, {:.2} s, {} bars, {:.1} bpm at the start, loop {:?}",
        sequence.title().unwrap_or(""),
        sequence.duration(),
        sequence.bars().position_of(sequence.end()).bar + 1,
        sequence.tempo().bpm_at(0),
        sequence.loop_points()
    );
    for PatchUse {
        drums,
        program,
        channels,
        keys,
        ..
    } in sequence.patches()
    {
        let name = if *drums {
            "(drum kit)"
        } else {
            gm::program_name(*program)
        };
        println!(
            "  {program:3} {name}: {} keys on channels {:?}",
            keys.count_ones(),
            (0..16)
                .filter(|c| channels & (1 << c) != 0)
                .map(|c| c + 1)
                .collect::<Vec<_>>()
        );
    }

    // Play it through: how many notes at once, and does every one end?
    let mut sequencer = Sequencer::new(sequence, 48_000.0);
    let mut receiver = Receiver::new();
    let (mut starts, mut most, mut exclusives) = (0, 0, 0);
    sequencer.play();
    while sequencer.is_playing() {
        sequencer.advance(128, |_, event| {
            exclusives += matches!(event, Event::SysEx(_)) as usize;
            receiver.event(event, |key| {
                starts += matches!(key, KeyEvent::On { .. }) as usize;
            });
        });
        let sounding: u32 = (0..16)
            .map(|c| receiver.keys().sounding(c).count_ones())
            .sum();
        most = most.max(sounding);
    }
    println!(
        "  {starts} notes, {most} at once at most, {exclusives} system exclusives, {:?} rules",
        receiver.channels.system
    );
    Ok(())
}
