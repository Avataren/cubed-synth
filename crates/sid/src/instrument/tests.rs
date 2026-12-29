//! An instrument against the player of songs, and what is this one's own.

use super::*;
use crate::goattracker::{hints_from_name, import};
use crate::player::frame_cycles;
use crate::song::{Instrument, Pattern, Row, TableRow, NOTE_KEY_OFF};
use crate::{SidModel, SidSong, SidSongPlayer, GT_TABLE_CLOCK_HZ};

const RATE: f64 = 48_000.0;

fn fixture(name: &str) -> SidSong {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    let bytes = std::fs::read(&path).unwrap();
    if name.ends_with(".asid") {
        SidSong::parse(&bytes).unwrap()
    } else {
        import(&bytes, hints_from_name(name)).unwrap().song
    }
}

/// A song's instrument in this one's terms. (Of its tables what the songs of the tests have.)
fn program_of(song: &SidSong, ins: &Instrument) -> (Program, Hands) {
    let mut program = Program {
        ad: ins.ad(),
        sr: ins.sr(),
        first: ins.first_wave,
        filter: 0,
        clock_hz: GT_TABLE_CLOCK_HZ,
        ..Program::default()
    };
    let mut hands = Hands {
        pulse: 0.0,
        cutoff: 0.0,
        resonance: 0.0,
        ..Hands::default()
    };
    // (The rows of one instrument, by their numbers in the song's table.)
    let rows = |table: &[TableRow], from: u8| -> (Vec<TableRow>, usize) {
        let mut out = Vec::new();
        let mut at = from as usize;
        loop {
            match at.checked_sub(1).and_then(|at| table.get(at)) {
                None => return (out, 0),
                Some(TableRow { left: 0xFF, right }) => {
                    return (out, (*right as usize + 1).saturating_sub(from as usize));
                }
                Some(row) => out.push(*row),
            }
            at += 1;
        }
    };

    let (wave, back) = rows(&song.tables.wave, ins.wave_ptr);
    program.wave = Table::default();
    let mut at = 0;
    let mut begins = Vec::new();
    // Where it goes back to a wait, that is one of the last row too.
    let again = back.checked_sub(1).map_or(0, |row| wave[row].left);
    for TableRow { left, right } in wave {
        let mut row = WaveRow {
            frames: 1,
            ..WaveRow::default()
        };
        (row.meant, row.note) = match right {
            0x80 => (Meant::Before, 0),
            up @ 0..=0x5F => (Meant::Key, i16::from(up)),
            down @ 0x60..=0x7F => (Meant::Key, i16::from(down) - 128),
            fixed => (Meant::Fixed, i16::from(fixed & 0x7F)),
        };
        if left > 0x0F {
            row.wave = left;
        }
        begins.push(at + 1);
        if (1..=0x0F).contains(&left) {
            // A wait: the row before stands longer.
            program.wave.rows[at - 1].frames += left;
        }
        program.wave.rows[at] = row;
        at += 1;
    }
    program.wave.count = at;
    if (1..=0x0F).contains(&again) {
        program.wave.rows[at - 1].frames += again;
    }
    program.wave.back = back.checked_sub(1).map_or(0, |row| begins[row]);

    let (pulse, back) = rows(&song.tables.pulse, ins.pulse_ptr);
    let mut value = 0;
    for (i, TableRow { left, right }) in pulse.iter().enumerate() {
        let frames = if *left >= 0x80 {
            value = i16::from(left & 0x0F) << 8 | i16::from(*right);
            1
        } else {
            value += i16::from(*left) * i16::from(*right as i8);
            *left
        };
        program.pulse.rows[i] = Line { to: value, frames };
    }
    (program.pulse.count, program.pulse.back) = (pulse.len(), back);
    if back > 0 && back == pulse.len() && pulse[back - 1].left < 0x80 {
        // A sweep that goes on for ever, round the width's twelve bits: here half of them, the
        // other half, and all of them back at once.
        let step = i16::from(pulse[back - 1].right as i8);
        let from = value - i16::from(pulse[back - 1].left) * step;
        let half = Line {
            to: from + 0x800,
            frames: (0x800 / step) as u8,
        };
        let whole = Line {
            to: from + 0x1000,
            ..half
        };
        let round = Line {
            to: from,
            frames: 0,
        };
        program.pulse.rows[back - 1..back + 2].copy_from_slice(&[half, whole, round]);
        program.pulse.count += 2;
    }

    let (filter, _) = rows(&song.tables.filter, ins.filter_ptr);
    if let [set, cutoff, sweep @ ..] = &filter[..] {
        program.filter = set.left >> 4 & 7;
        hands.resonance = f64::from(set.right >> 4);
        program.filtered = set.right & 7;
        let mut value = i16::from(cutoff.right) << 3;
        program.cutoff.rows[0] = Line {
            to: value,
            frames: 1,
        };
        for (i, TableRow { left, right }) in sweep.iter().enumerate() {
            value += i16::from(*left) * i16::from(*right as i8) * 8;
            program.cutoff.rows[i + 1] = Line {
                to: value,
                frames: *left,
            };
        }
        program.cutoff.count = sweep.len() + 1;
    }

    if ins.speed_ptr > 0 && ins.vibrato_delay > 0 {
        let row = song.tables.speed[ins.speed_ptr as usize - 1];
        program.vibrato = Vibrato {
            in_steps: true,
            frames: row.left + 2,
            delay: ins.vibrato_delay - 1,
        };
        hands.vibrato = f64::from(row.right);
    }
    (program, hands)
}

fn hz_of(note: u8) -> f64 {
    440.0 * ((f64::from(note) - 57.0) / 12.0).exp2()
}

/// Registers in which the two may differ in a note's first frame: the frequency, which is the note's
/// here and what was there before in the song, as are the pulse width and the filter's.
fn is_left_open(reg: usize) -> bool {
    matches!(reg, 0..=3) || reg >= 0x15
}

const FRAMES: usize = 220;
/// Frames in which a note begins, and in which the key comes up.
const DOWN: [(usize, u8); 2] = [(12, 33), (114, 45)];
const UP: [usize; 2] = [82, 190];

/// The same two notes as rows of a song, six frames each.
fn as_a_song(mut song: SidSong, number: usize) -> SidSong {
    let mut rows = vec![Row::default(); FRAMES / 6 + 1];
    for (frame, note) in DOWN {
        rows[frame / 6] = Row {
            note: note + 1,
            instrument: 1,
            ..Row::default()
        };
    }
    for frame in UP {
        // (The player reads a row's key off two frames early.)
        rows[(frame + 2) / 6].note = NOTE_KEY_OFF;
    }
    let empty = vec![Row::default(); rows.len()];
    // (Its hard restart is for the first note too if every voice begins on it.)
    song.instruments.swap(0, number - 1);
    song.patterns = [rows, empty].map(|rows| Pattern { rows }).into();
    song.subsongs.truncate(1);
    for (voice, list) in song.subsongs[0].orderlists.iter_mut().enumerate() {
        list.entries.truncate(1);
        (list.entries[0].pattern, list.entries[0].transpose) = (u8::from(voice > 0), 0);
        list.restart = 0;
    }
    song
}

/// Plays two notes of an instrument with the song's player, on a key of its preview or as rows of a
/// song (`rows`: then with the hard restart, and the filter's table as a song has it), and with
/// this one: all registers in all frames, and all samples.
fn compare(name: &str, number: usize, model: SidModel, rows: bool) {
    let mut song = fixture(name);
    let (program, mut hands) = program_of(&song, &song.instruments[number - 1]);
    if rows {
        song = as_a_song(song, number);
    }
    let what = format!("{name}, instrument {number}, {model:?}, rows: {rows}");
    let mut theirs = SidSongPlayer::with_model(song, model, RATE, 0).unwrap();
    theirs.set_preview(!rows);
    let mut heard = theirs.clone();
    let mut chip = theirs.chip().clone();
    let mut ours = Player::new();
    // (The song's player has the volume up from its first frame on.)
    chip.write_after(2 * WRITE_SPACING, REG_MODE_VOL, 0x0F);

    let samples = f64::from(frame_cycles(1)) * RATE / PAL_CLOCK_HZ;
    let (mut a, mut b) = (Vec::new(), Vec::new());
    let (mut to_frame, mut begun) = (0.0, false);
    for frame in 0..FRAMES {
        let early = if rows { usize::from(QUIET_FRAMES) } else { 0 };
        if let Some((_, note)) = DOWN.iter().find(|(at, _)| *at == frame + early) {
            hands.hz = hz_of(*note);
            begun = true;
            if rows {
                ours.start(Start::Hard, &mut chip);
            } else {
                theirs.preview_note_on(number, *note);
                heard.preview_note_on(number, *note);
                ours.start(Start::Gate, &mut chip);
            }
        }
        if UP.contains(&frame) {
            theirs.preview_note_off();
            heard.preview_note_off();
            ours.held = false;
        }
        theirs.frame();
        if begun {
            ours.frame(&program, &hands, &mut chip);
            let ours = ours.written.unwrap();
            // The cutoff stops at the end of the register, the song's goes round it.
            let open = ours[REG_FC_HI as usize] == 0xFF;
            let first = DOWN
                .iter()
                .any(|(at, _)| (at - early..=*at).contains(&frame));
            for (reg, ours) in ours.iter().enumerate() {
                // (The other two oscillators are not used.)
                let skip = (7..21).contains(&reg)
                    || (first && is_left_open(reg))
                    || (open && matches!(reg, 0x15 | 0x16));
                let theirs = theirs.chip().written(reg as u8);
                assert!(
                    skip || *ours == theirs,
                    "{what}: frame {frame}, register {reg}: {ours:#x}, not {theirs:#x}"
                );
            }
        }

        to_frame += samples;
        let n = f64::ceil(to_frame) as usize;
        to_frame -= n as f64;
        let from = a.len();
        a.resize(from + n, 0.0f32);
        b.resize(from + n, 0.0f32);
        heard.render(&mut a[from..]);
        chip.run(&mut b[from..], None);
    }

    // The first frame of a note has its own pulse width and filter here, those of the note before in
    // the song. What is left of a wave stands in the converter in that frame, and of a filter in
    // its state: such notes are compared from a few frames after the first to the second one.
    let at = |frame: usize| (frame as f64 * samples) as usize;
    let from = at(if program.filter == 0 {
        0
    } else {
        DOWN[0].0 + 12
    });
    let until = at(match (program.filter, program.pulse.count) {
        (0, 0) => FRAMES,
        (0, _) => DOWN[1].0 - 2,
        _ => 90,
    });
    let (a, b) = (&a[from..until], &b[from..until]);
    let peak = a.iter().fold(0.0f32, |peak, x| peak.max(x.abs()));
    let unequal = a.iter().zip(b).filter(|(a, b)| a != b).count();
    let apart = (a.iter().zip(b)).fold(0.0f32, |most, (a, b)| most.max((a - b).abs()));
    println!(
        "{what}: peak {peak:.3}, {unequal} of {} samples unequal, at most {apart:.1e}",
        a.len()
    );
    assert!(peak > 0.1, "{what}: {peak}");
    // (The note's pitch is there 13 cycles before its first waveform is: if the note before still
    // sounds, that is heard, at a hundred thousandth of it.)
    assert!(apart < 1e-5, "{what}: {apart}");
}

/// The song's player and this one write the same registers in every frame of a note, and make the
/// same sound.
#[test]
fn a_songs_instrument_is_the_same_note() {
    for model in [SidModel::Sid6581, SidModel::Sid8580] {
        for (name, number) in [
            ("sid/s3-chain.asid", 4),
            ("sid/s59-drum-example.asid", 1),
            ("sid/s59-drum-example.asid", 2),
            ("sid/s59-drum-example.asid", 3),
            ("goattracker/gt1_arpeggio.sng", 1),
            ("goattracker/gt1_arpeggio.sng", 3),
            ("goattracker/gt1_arpeggio.sng", 4),
            ("goattracker/gt1_arpeggio.sng", 5),
            ("goattracker/gt1_pulse.sng", 1),
            ("goattracker/gt1_pulse.sng", 3),
            ("goattracker/gt1_pulse.sng", 4),
            ("goattracker/gts5_basics.sng", 1),
        ] {
            compare(name, number, model, false);
        }
        // (In a song the vibrato and the pulse width rest in a row's first frame, which a note does
        // not know: so these have none.)
        for (name, number) in [
            ("sid/s59-drum-example.asid", 1),
            ("sid/s59-drum-example.asid", 3),
            ("goattracker/gt1_arpeggio.sng", 5),
            ("goattracker/gt1_filter.sng", 1),
            ("goattracker/gt1_commands.sng", 2),
        ] {
            compare(name, number, model, true);
        }
    }
}
