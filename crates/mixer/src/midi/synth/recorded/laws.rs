//! Measures how loud the patches of the bank are for each velocity and what they do when a key
//! comes up, for the table that says it (`recordings/laws.rs`), and whether the table is right.

use std::f64::consts::LN_10;
use std::sync::Arc;

use cubed_midi::{Message, MidiFile, Sequence, Sequencer, Track};

use crate::midi::bank::Vibrato;
use crate::midi::part::{Part, PartBuild};
use crate::midi::recordings::{After, Laws, Patch};
use crate::midi::voice::Pace;
use crate::midi::{MidiBank, MidiSynth, Sound, SynthOptions, BLOCK};

const RATE: f32 = 48_000.0;
const VELOCITIES: [u8; 8] = [15, 26, 40, 56, 72, 88, 104, 120];
/// Ticks of a thousandth of a second.
const QUARTER: u16 = 500;

/// A sound of the bank and how a file asks for it.
struct Asked {
    name: String,
    text: String,
    patch: Patch,
    channel: u8,
    select: Vec<Message>,
    /// The key of a drum.
    key: Option<u8>,
}

/// Every sound of the bank that can be recorded, once.
fn sounds() -> Vec<Asked> {
    let bank = MidiBank::general_midi();
    let mut all: Vec<Asked> = Vec::new();
    let mut add = |name: String, sound: &Sound, playing, select, channel, key| {
        let text = bank.patch_json(sound);
        if all.iter().any(|known| known.text == text) {
            return;
        }
        let build = PartBuild {
            channel: 0,
            patch: &text,
            name: bank.patch_name(sound),
            playing,
            polyphony: 1,
            strings: 0,
            vibrato: Vibrato {
                rate: 1.0,
                depth: 0.0,
                delay: 0.0,
                wheel: 0.0,
            },
            wheel: &[],
            pan: 0.0,
            patch_gain: true,
            seed: 1,
        };
        let part = Part::build(&build, &Pace::new(RATE)).unwrap();
        let patch = *part.recorded();
        if patch.takes > 0 {
            all.push(Asked {
                name,
                text,
                patch,
                channel,
                select,
                key,
            });
        }
    };
    for program in bank.programs().iter().filter(|p| !p.mono) {
        let (msb, lsb) = program.banks[0];
        let bank = [(0, msb), (32, lsb)].map(|(controller, value)| Message::ControlChange {
            channel: 0,
            controller,
            value,
        });
        let program_change = Message::ProgramChange {
            channel: 0,
            program: program.program,
        };
        let select = bank.into_iter().chain([program_change]).collect();
        let name = format!("{} {}", program.program, program.name);
        add(name, &program.sound, program.playing, select, 0, None);
    }
    for kit in bank.kits() {
        for key in kit.keys() {
            let drum = kit.drum(key).unwrap();
            let select = vec![Message::ProgramChange {
                channel: 9,
                program: kit.program,
            }];
            let name = format!("{}, {key} {}", kit.name, drum.name);
            add(name, &drum.sound, drum.playing, select, 9, Some(key));
        }
    }
    all
}

/// The energy of each block of a note for every velocity, held for so many milliseconds, as it
/// leaves the patch. `None` if one of them is silent.
fn notes(asked: &Asked, key: u8, held: u64, velocities: &[u8], seed: u64) -> Option<Vec<Vec<f64>>> {
    let mut track = Track::new();
    for message in &asked.select {
        track.add(0, *message);
    }
    for (i, velocity) in velocities.iter().enumerate() {
        let key = asked.key.unwrap_or(key);
        track.note(200 + 1_200 * i as u64, held, asked.channel, key, *velocity);
    }
    track.end = 200 + 1_200 * velocities.len() as u64;
    let sequence = Arc::new(Sequence::new(&MidiFile::single(QUARTER, track)));
    let options = SynthOptions {
        seed,
        ..SynthOptions::default()
    };
    let bank = MidiBank::general_midi();
    let mut synth = MidiSynth::new(bank, sequence.patches(), RATE, &options).unwrap();
    synth.rehearse(&sequence, 16);
    let blocks = (sequence.duration() * RATE as f64) as usize / BLOCK;
    let mut sequencer = Sequencer::new(sequence, RATE as f64);
    sequencer.play();
    for _ in 0..blocks {
        sequencer.advance_numbered(BLOCK, |frame, number, event| {
            synth.song_event(frame, number, event);
        });
        synth.render(&mut [0.0; BLOCK], &mut [0.0; BLOCK]);
    }
    let energies = synth.library.as_ref()?.energies(400);
    let heard = |note: &Vec<f64>| note.iter().sum::<f64>() > 0.0;
    (energies.len() == velocities.len() && energies.iter().all(heard)).then_some(energies)
}

/// How loud the patch itself is for each velocity: the logarithm of its amplitude, over the first
/// 0.6 s of a note of half a second.
fn levels(asked: &Asked, key: u8, velocities: &[u8], seed: u64) -> Option<Vec<f64>> {
    let notes = notes(asked, key, 500, velocities, seed)?;
    let level = |note: &Vec<f64>| 0.5 * note[..225].iter().sum::<f64>().ln();
    Some(notes.iter().map(level).collect())
}

/// What a patch does when its key comes up: the same notes held for 450 and for
/// 900 ms.
fn after(asked: &Asked, keys: &[u8]) -> After {
    let db = |note: &[f64], blocks: std::ops::Range<usize>| {
        let mean = note[blocks.clone()].iter().sum::<f64>() / blocks.len() as f64;
        10.0 * (mean + 1e-12).log10()
    };
    // How much quieter the longer note is before its key comes up and after, and how much of the
    // sound is gone where the shorter one has ended and the longer one has not.
    let (mut level, mut release, mut gone, mut pairs) = (0.0, 0.0, 0.0, 0.0);
    for (key, seed) in keys.iter().flat_map(|key| [(*key, 1), (*key, 2)]) {
        let held = |ms: u64| notes(asked, key, ms, &[60, 80, 100], seed);
        let (Some(short), Some(long)) = (held(450), held(900)) else {
            continue;
        };
        for (short, long) in short.iter().zip(&long) {
            // (Not what has all but died away by then.)
            if db(long, 191..330) < db(long, 0..50) - 45.0 {
                continue;
            }
            pairs += 1.0;
            // From 60 ms after the first key is up until the second is.
            gone += db(long, 191..330) - db(short, 191..330);
            // 20 ms before a key comes up, and from 13 to 60 ms after.
            level += db(short, 160..168) - db(long, 329..337);
            release += db(short, 174..191) - db(long, 343..360);
        }
    }
    if gone <= 1.8 * pairs {
        After::Rings
    } else if level > 3.0 * pairs && release < 0.35 * level {
        After::Same
    } else {
        After::Falls
    }
}

fn along(velocity: u8) -> f64 {
    (velocity as f64 / 127.0).ln()
}

/// The `a` and `b` of `a x + b x^2` that come nearest to all runs, each at a height of its own.
fn fit(runs: &[Vec<f64>]) -> (f64, f64) {
    let (mut xx, mut xz, mut zz, mut xy, mut zy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for run in runs {
        let points: Vec<[f64; 3]> = (VELOCITIES.iter().zip(run))
            .map(|(v, y)| [along(*v), along(*v).powi(2), *y])
            .collect();
        let mean = |i: usize| points.iter().map(|p| p[i]).sum::<f64>() / points.len() as f64;
        let means = [mean(0), mean(1), mean(2)];
        for point in &points {
            let [x, z, y] = std::array::from_fn(|i| point[i] - means[i]);
            xx += x * x;
            xz += x * z;
            zz += z * z;
            xy += x * y;
            zy += z * y;
        }
    }
    let area = xx * zz - xz * xz;
    if area == 0.0 {
        return (0.0, 0.0);
    }
    ((xy * zz - zy * xz) / area, (zy * xx - xy * xz) / area)
}

/// Runs something for every sound, on a few threads.
fn each<T: Send>(sounds: &[Asked], run: impl Fn(&Asked) -> T + Sync) -> Vec<T> {
    let share = sounds.len().div_ceil(6);
    std::thread::scope(|scope| {
        let threads: Vec<_> = (sounds.chunks(share))
            .map(|share| scope.spawn(|| share.iter().map(&run).collect::<Vec<_>>()))
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect()
    })
}

fn write(sounds: &[Asked]) {
    let laws = each(sounds, |asked| {
        let keys: &[u8] = if asked.key.is_some() {
            &[0]
        } else {
            &[43, 60, 77]
        };
        let runs: Vec<_> = (keys.iter())
            .flat_map(|key| (1..=3).filter_map(|seed| levels(asked, *key, &VELOCITIES, seed)))
            .collect();
        let (a, b) = fit(&runs);
        (a, b, after(asked, keys))
    });
    let mut rows: Vec<_> = (sounds.iter().zip(laws))
        .map(|(asked, law)| (Laws::print(&asked.text), law, &asked.name))
        .collect();
    rows.sort_by_key(|row| row.0);
    let mut text = String::from(
        "//! How loud the patches of the bank are for each velocity, and what they do when a key \
         comes up.\n\
         //!\n\
         //! Written by a test: `LAWS_WRITE=1 cargo test --release -p cubed-mixer --features songs \
         laws`.\n\n\
         use super::After;\n\n\
         /// A patch's [`print`](super::table::print), the two numbers of its\n\
         /// [`loudness`](super::table::Patch::loudness) and its \
         what it does [after](After) a note.\n\
         #[rustfmt::skip]\n\
         pub(super) const LAWS: &[(u32, f32, f32, After)] = &[\n",
    );
    for (print, (a, b, after), name) in rows {
        text += &format!("    ({print:#010x}, {a:.2}, {b:.2}, After::{after:?}), // {name}\n");
    }
    text += "];\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/midi/recordings/laws.rs");
    std::fs::write(path, text).unwrap();
}

/// A patch that is not in the table is played from memory less often, and one whose law is
/// another one by now at a wrong level.
#[test]
fn the_laws_are_those_of_the_bank() {
    let sounds = sounds();
    if std::env::var_os("LAWS_WRITE").is_some() {
        return write(&sounds);
    }
    let missing: Vec<&str> = (sounds.iter())
        .filter(|asked| !Laws::know(&asked.text))
        .map(|asked| asked.name.as_str())
        .collect();
    assert!(
        missing.is_empty(),
        "the bank changed: run this test with LAWS_WRITE=1 ({} sounds are new, such as {:?})",
        missing.len(),
        &missing[..missing.len().min(5)]
    );
    // How much louder it gets from one end of a layer to the other, against the table, over
    // three layers and with two seeds.
    let apart = each(&sounds, |asked| {
        let law = |v: u8| asked.patch.loudness(v as f32 / 127.0).ln() as f64;
        let ends = [32, 47, 64, 79, 96, 111];
        let off = |seed| {
            let heard = levels(asked, 60, &ends, seed)?;
            let rise = |i: usize| (heard[i + 1] - heard[i]) - (law(ends[i + 1]) - law(ends[i]));
            Some(20.0 / LN_10 * (rise(0) + rise(2) + rise(4)) / 3.0)
        };
        let (a, b) = (off(1)?, off(2)?);
        // What is another noise each time is as far off as it is from itself, and what seems to
        // be off by more is heard ten times again: the start of a slow bow is 1.5 dB louder or
        // softer from note to note.
        let mut apart = ((a + b) * 0.5).abs() - (a - b).abs();
        if apart >= 1.0 {
            let again: Vec<f64> = (3..13).filter_map(off).collect();
            apart = (again.iter().sum::<f64>() / again.len() as f64).abs();
        }
        Some((apart, asked.name.clone()))
    });
    let apart: Vec<_> = apart.into_iter().flatten().collect();
    assert!(apart.len() > 300);
    for (apart, name) in apart {
        // (That one is as loud as the wind that blows it.)
        let fits = apart < 1.0 || name.ends_with("Aeolian Harp");
        assert!(fits, "{name} is {apart:.1} dB off its law");
    }
}
