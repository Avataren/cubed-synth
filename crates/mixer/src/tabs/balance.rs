//! A bass that a file mixes far over its guitars, brought nearer to them.
//!
//! Many files have the bass at full volume, for the small synthesizers of their time, that had
//! little of it to give. With the sounds of our bank such a bass is all that is heard.

use cubed_tab::score::{Change, Kind};

use super::music::Part;

const FIRST: u8 = 24;
const FIRST_BASS: u8 = 32;
const LAST: u8 = 39;

/// How loud the guitars and basses of General MIDI (programs 24 to 39) are in our bank: a note of
/// velocity 95 at full volume, in LUFS. (A test holds it to the bank.)
const LOUDNESS: [f32; 16] = [
    -23.4, -27.4, -22.0, -30.7, -26.5, -27.5, -25.5, -22.9, // guitars
    -24.5, -17.7, -19.1, -25.0, -27.8, -21.2, -26.7, -25.2, // basses
];

/// How far a bass may be over the guitars, in decibels.
const OVER: f32 = 3.0;
/// What it is made softer by at most: a file may mean it.
const MOST: f32 = 12.0;

/// A volume that nobody hears.
const SILENT: f32 = 0.05;

/// What sounds in a part: its power, summed over the ticks, and the ticks something sounds in.
#[derive(Clone, Copy, Default)]
struct Heard {
    power: f64,
    ticks: f64,
}

impl Heard {
    fn db(&self) -> f32 {
        10.0 * (self.power / self.ticks.max(1.0)).max(1e-12).log10() as f32
    }
}

/// `basses`: of a part's notes those that a bass plays, or those that a guitar does.
fn heard(part: &Part, basses: bool) -> Heard {
    let mut out = Heard::default();
    if part.mute || part.kind == Kind::Drums {
        return out;
    }
    let (mut volume, mut program) = (part.volume, part.program);
    let mut changes = part.changes.iter().peekable();
    let mut until = 0;
    for n in part.notes.iter().filter(|n| !n.mute) {
        while let Some((_, change)) = changes.next_if(|(tick, _)| *tick <= n.tick) {
            match change {
                Change::Volume(v) => volume = *v,
                Change::Program(p) => program = *p,
                Change::Pan(_) => {}
            }
        }
        if !(FIRST..=LAST).contains(&program) || (program >= FIRST_BASS) != basses {
            continue;
        }
        // (What is turned down to nothing is not in the song.)
        if volume < SILENT {
            continue;
        }
        // (Volume and velocity are both squared.)
        let level = volume.clamp(0.0, 1.0) * n.vel as f32 / 95.0;
        let db = LOUDNESS[(program - FIRST) as usize] + 40.0 * level.max(1e-3).log10();
        out.power += 10f64.powf(db as f64 / 10.0) * n.len as f64;
        out.ticks += n.end().saturating_sub(n.tick.max(until)) as f64;
        until = until.max(n.end());
    }
    out
}

/// For each of `parts` that is a bass mixed far over the guitars among them, how much softer it
/// is to be, in decibels: its place, and that.
pub(super) fn too_loud(parts: &[&Part]) -> Vec<(usize, f32)> {
    let mut guitars = Heard::default();
    for one in parts.iter().map(|p| heard(p, false)) {
        guitars.power += one.power;
        guitars.ticks += one.ticks;
    }
    if guitars.power <= 0.0 {
        return Vec::new();
    }
    let over = |part: &&Part| {
        let bass = heard(part, true);
        match bass.power > 0.0 {
            true => (bass.db() - guitars.db() - OVER).min(MOST),
            false => 0.0,
        }
    };
    let all = parts.iter().map(over).enumerate();
    // (What nobody hears is left as it is.)
    all.filter(|(_, by)| *by >= 1.0).collect()
}

/// Makes a part softer by so many decibels, wherever it says how loud it is.
pub(super) fn soften(part: &mut Part, by: f32) {
    let factor = 10f32.powf(-by / 40.0);
    part.volume *= factor;
    for (_, change) in &mut part.changes {
        if let Change::Volume(v) = change {
            *v *= factor;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi::{LiveSounds, MidiBank, MidiSynth, SynthOptions, BLOCK};
    use cubed_midi::Message;

    const RATE: f32 = 48_000.0;

    /// The power of a sound to the ear, in LUFS: the shelf and the high-pass of BS.1770 at 48 kHz.
    fn lufs(sides: [&[f32]; 2]) -> f32 {
        let filter = |x: &[f64], b: [f64; 3], a: [f64; 2]| -> Vec<f64> {
            let (mut s1, mut s2) = (0.0, 0.0);
            let step = |x: &f64| {
                let y = b[0] * x + s1;
                (s1, s2) = (b[1] * x - a[0] * y + s2, b[2] * x - a[1] * y);
                y
            };
            x.iter().map(step).collect()
        };
        let power = |side: &[f32]| {
            let x: Vec<f64> = side.iter().map(|x| *x as f64).collect();
            let x = filter(
                &x,
                [1.535_124_86, -2.691_696_19, 1.198_392_81],
                [-1.690_659_29, 0.732_480_77],
            );
            let x = filter(&x, [1.0, -2.0, 1.0], [-1.990_047_45, 0.990_072_25]);
            x.iter().map(|x| x * x).sum::<f64>() / x.len() as f64
        };
        -0.691 + 10.0 * (power(sides[0]) + power(sides[1])).log10() as f32
    }

    /// The first 0.6 s of a note, at velocity 95 and full volume, on the keys of a riff.
    fn measured(program: u8) -> f32 {
        let keys: &[u8] = match program < FIRST_BASS {
            true => &[40, 45, 52, 59],
            false => &[28, 33, 38, 43],
        };
        let bank = MidiBank::general_midi();
        let one = |key: &u8| {
            let sounds = LiveSounds::new().program(0, (0, 0), program);
            let options = SynthOptions::default();
            let mut synth = MidiSynth::new(bank, sounds.uses(), RATE, &options).unwrap();
            for (controller, value) in [(91, 0), (93, 0), (7, 127)] {
                let message = Message::ControlChange {
                    channel: 0,
                    controller,
                    value,
                };
                synth.message(0, message);
            }
            let note = Message::NoteOn {
                channel: 0,
                key: *key,
                velocity: 95,
            };
            synth.message(0, note);
            let (mut left, mut right) = (Vec::new(), Vec::new());
            while left.len() < (RATE * 0.6) as usize {
                let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
                synth.render(&mut l, &mut r);
                left.extend(l);
                right.extend(r);
            }
            10f32.powf(lufs([&left, &right]) / 10.0)
        };
        10.0 * (keys.iter().map(one).sum::<f32>() / keys.len() as f32).log10()
    }

    #[test]
    fn the_table_is_what_the_bank_sounds_like() {
        let now: Vec<f32> = (FIRST..=LAST).map(measured).collect();
        let far = now.iter().zip(LOUDNESS).any(|(a, b)| (a - b).abs() > 1.5);
        assert!(!far, "LOUDNESS is now {now:.1?}");
    }
}
