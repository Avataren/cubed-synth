//! What every effect a chain offers has to keep, asked of all of them alike. An effect joins with
//! one entry in `ENTRIES`: its name, its kind, what it starts with on a track, the settings at
//! which it does nothing, and how loud it is at its start.
//!
//! `cargo test --release -p cubed-mixer --test chain_checks -- --nocapture` also prints what was
//! measured.

#[path = "common/chain_tracks.rs"]
mod chain_tracks;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::OnceLock;
use std::time::Instant;

use chain_tracks::{Noise, Sides, NAMES};
use cubed_dsp::Beat;
use cubed_mixer::effects::{Effect, EffectKind};
use cubed_mixer::loudness::LoudnessTable;
use cubed_mixer::Insert;

const RATES: [f32; 5] = [22_050.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0];
const RATE: f32 = 48_000.0;
const BLOCK: usize = 128;
const EVEN: &[usize] = &[BLOCK];
/// Pieces as a host with blocks of its own makes them.
const UNEVEN: &[usize] = &[128, 97, 128, 31, 3];

type Settings = &'static [(&'static str, f32)];

/// The settings at which an effect does nothing.
enum Neutral {
    /// The same sound, to the bit.
    Same(Settings),
    /// The same sound, as late as the effect says it is, to -120 dB.
    Late(Settings),
    /// There are none.
    Never,
}
use Neutral::{Late, Never, Same};

/// How loud an effect is at its start, in LU against the sound without it.
enum Loud {
    /// As loud as before, to this much, on the tracks named.
    Kept(f32, &'static [&'static str]),
    /// By so much louder on each of the four tracks: what was measured, written down.
    Is([f32; 4]),
}
use Loud::{Is, Kept};

struct Entry {
    name: &'static str,
    kind: EffectKind,
    /// What is not at its default when the effect is put on a track.
    start: Settings,
    neutral: Neutral,
    loud: Loud,
}

const ALL: &[&str] = &NAMES;

#[rustfmt::skip]
const ENTRIES: &[Entry] = &[
    Entry { name: "Equaliser", kind: EffectKind::Equalizer, start: &[("low_cut", 30.0), ("low_cut_slope", 1.0), ("high_cut_slope", 1.0)], neutral: Same(&[("low_cut", 10.0)]), loud: Kept(1.0, ALL) },
    Entry { name: "Filter", kind: EffectKind::Filter, start: &[("cutoff", 1_200.0), ("resonance", 0.25)], neutral: Never, loud: Is([-2.2, 0.7, 0.2, -1.7]) },
    Entry { name: "Compressor", kind: EffectKind::Compressor, start: &[("ratio", 3.0), ("auto_gain", 1.0), ("mode", 1.0)], neutral: Same(&[("ratio", 1.0)]), loud: Kept(1.0, ALL) },
    Entry { name: "Gate", kind: EffectKind::Gate, start: &[], neutral: Same(&[("range_db", 0.0)]), loud: Is([0.0; 4]) },
    Entry { name: "De-esser", kind: EffectKind::DeEsser, start: &[], neutral: Same(&[("range_db", 0.0)]), loud: Kept(1.0, &["voice"]) },
    Entry { name: "Transients", kind: EffectKind::Transients, start: &[("attack", 40.0)], neutral: Same(&[("attack", 0.0)]), loud: Is([3.6, 0.6, 0.2, 0.7]) },
    Entry { name: "Limiter", kind: EffectKind::Limiter, start: &[("threshold_db", -6.0), ("release_ms", 80.0), ("mode", 1.0)], neutral: Late(&[("threshold_db", 0.0)]), loud: Kept(1.0, ALL) },
    Entry { name: "Saturation", kind: EffectKind::Drive, start: &[], neutral: Late(&[("mix", 0.0)]), loud: Kept(1.0, ALL) },
    Entry { name: "Amplifier", kind: EffectKind::Amp, start: &[("level", -10.7)], neutral: Late(&[("mix", 0.0), ("level", 0.0), ("mono", 0.0)]), loud: Kept(1.0, &["guitar"]) },
    Entry { name: "Bitcrusher", kind: EffectKind::Bitcrusher, start: &[("bits", 8.0), ("downsample", 4.0), ("mix", 0.6), ("mode", 1.0)], neutral: Same(&[("mix", 0.0)]), loud: Kept(1.0, ALL) },
    Entry { name: "Chorus", kind: EffectKind::Motion, start: &[("rate", 0.6), ("depth", 0.5), ("delay", 6.0), ("feedback", 0.0), ("mix", 0.5)], neutral: Same(&[("mix", 0.0)]), loud: Is([-0.9, 0.2, 0.0, 0.0]) },
    Entry { name: "Flanger", kind: EffectKind::Motion, start: &[("mode", 3.0), ("rate", 0.25), ("depth", 0.7), ("delay", 2.0), ("feedback", 0.5), ("mix", 0.5)], neutral: Same(&[("mix", 0.0)]), loud: Is([2.3, -0.5, 1.1, -0.3]) },
    Entry { name: "Phaser", kind: EffectKind::Motion, start: &[("mode", 4.0), ("rate", 0.4), ("depth", 0.7), ("feedback", 0.4), ("stages", 1.0), ("centre", 800.0), ("mix", 0.5)], neutral: Same(&[("mix", 0.0)]), loud: Is([0.6, 0.1, -0.5, -0.8]) },
    Entry { name: "Tremolo", kind: EffectKind::Tremolo, start: &[], neutral: Same(&[("depth", 0.0)]), loud: Is([1.4, -0.4, 0.0, 0.1]) },
    Entry { name: "Rotary speaker", kind: EffectKind::Rotary, start: &[], neutral: Same(&[("mix", 0.0)]), loud: Is([-0.4, -1.3, -3.0, -0.1]) },
    Entry { name: "Echo", kind: EffectKind::TapeDelay, start: &[("tempo_sync", 1.0), ("division", 13.0), ("feedback", 0.35), ("mix", 0.25)], neutral: Same(&[("mix", 0.0)]), loud: Is([-0.8, 0.1, -0.5, 0.0]) },
    Entry { name: "Reverb", kind: EffectKind::Space, start: &[("style", 2.0), ("decay", 1.4), ("predelay", 15.0), ("low_cut", 180.0), ("high_cut", 9_000.0), ("mix", 0.2)], neutral: Same(&[("mix", 0.0)]), loud: Is([-0.3, -0.1, 0.0, 0.0]) },
    Entry { name: "Width", kind: EffectKind::StereoWidth, start: &[("width", 1.3), ("bassMono", 120.0), ("spread", 0.35)], neutral: Late(&[("width", 1.0), ("bassMono", 0.0), ("spread", 0.0)]), loud: Kept(1.0, ALL) },
    // The last two in the song's chain only. The crossovers turn the phase, so there is no setting
    // at which the bands do nothing.
    Entry { name: "Bands", kind: EffectKind::Bands, start: &[], neutral: Never, loud: Is([-2.5, -4.0, -3.3, -3.0]) },
    // (Its gain is found by measuring; here it is one that is heard.)
    Entry { name: "Loudness", kind: EffectKind::Loudness, start: &[("gain_db", 3.0)], neutral: Late(&[("gain_db", 0.0), ("ceiling_db", 0.0)]), loud: Is([3.0; 4]) },
];

impl Entry {
    /// The effect as it starts, with `more` settings.
    fn effect(&self, more: Settings) -> Effect {
        let mut effect = Effect::new(self.kind);
        for (key, value) in self.start.iter().chain(more) {
            assert!(effect.set(key, *value), "{}: {key}", self.name);
        }
        effect
    }
}

/// An effect that is played, with a song at 120 beats a minute.
struct Player {
    insert: Box<dyn Insert>,
    rate: f32,
    frame: usize,
}

impl Player {
    fn new(effect: &Effect, rate: f32) -> Player {
        Player {
            insert: effect.build_for_chain(rate, BLOCK),
            rate,
            frame: 0,
        }
    }

    fn run(&mut self, sides: &mut Sides, pieces: &[usize]) {
        let [left, right] = sides;
        let (mut from, mut pieces) = (0, pieces.iter().cycle());
        while from < left.len() {
            let to = (from + pieces.next().unwrap()).min(left.len());
            let place = self.frame as f64 / self.rate as f64 * 2.0;
            self.insert.beat(&Beat::running(120.0, place, self.rate));
            (self.insert).process(&mut left[from..to], &mut right[from..to]);
            self.frame += to - from;
            from = to;
        }
    }

    /// What comes out for `sides`.
    fn play(&mut self, sides: &Sides) -> Sides {
        let mut out = sides.clone();
        self.run(&mut out, EVEN);
        out
    }
}

fn tracks() -> &'static [Sides] {
    static TRACKS: OnceLock<Vec<Sides>> = OnceLock::new();
    TRACKS.get_or_init(|| chain_tracks::tracks(RATE))
}

/// White noise with peaks at the nominal level, both sides their own.
fn noise(frames: usize) -> Sides {
    let mut noise = Noise(7);
    let mut side = || (0..frames).map(|_| 0.4 * noise.next()).collect();
    [side(), side()]
}

fn silence(frames: usize) -> Sides {
    [vec![0.0; frames], vec![0.0; frames]]
}

fn power(sides: &Sides) -> f64 {
    let sum = |x: &[f32]| x.iter().map(|x| (*x as f64).powi(2)).sum::<f64>();
    (sum(&sides[0]) + sum(&sides[1])) / (2 * sides[0].len()) as f64
}

/// The power of `a` against that of `b`, in dB.
fn over(a: f64, b: f64) -> f64 {
    10.0 * (a.max(1e-30) / b.max(1e-30)).log10()
}

/// What `out` has that `sound`, `late` frames later, has not: against the sound, in dB.
fn beside(out: &Sides, sound: &Sides, late: usize) -> f64 {
    let off = [0, 1].map(|side| {
        let sound = &sound[side][..out[side].len() - late];
        (out[side][late..].iter().zip(sound))
            .map(|(a, b)| a - b)
            .collect::<Vec<f32>>()
    });
    over(power(&off), power(sound))
}

fn peak(sides: &Sides) -> f32 {
    (sides.iter().flatten()).fold(0.0, |peak, x| peak.max(x.abs()))
}

/// Every value to go to: both ends of each parameter.
fn ends(kind: EffectKind) -> impl Iterator<Item = (usize, &'static str, f32)> {
    (kind.params().iter().enumerate())
        .flat_map(|(i, info)| [info.min, info.max].map(|value| (i, info.name, value)))
}

/// Fails with everything that is wrong at once.
fn none(wrong: Vec<String>) {
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `sound`, so many times louder.
fn times(sound: &Sides, gain: f32) -> Sides {
    [0, 1].map(|side| sound[side].iter().map(|x| gain * x).collect())
}

/// 36 dB, as far as the input of a chain lifts a sound, for a track that peaks 12 dB over full
/// scale before that. (A power of two, so that a filter gives the same numbers, only larger.)
const LIFT: f32 = 256.0;

#[test]
fn an_effect_that_does_nothing_leaves_the_sound_alone() {
    let mut wrong = Vec::new();
    for entry in ENTRIES {
        let (Same(settings) | Late(settings)) = &entry.neutral else {
            continue;
        };
        // 12 dB down, so that no peak meets a ceiling; and as loud as a chain may make it,
        // which these two are there to prevent.
        let holds = matches!(entry.kind, EffectKind::Limiter | EffectKind::Loudness);
        for gain in [0.25, LIFT].into_iter().take(2 - holds as usize) {
            for (track, sound) in NAMES.iter().zip(tracks()) {
                let sound = &times(sound, gain);
                let mut player = Player::new(&entry.effect(settings), RATE);
                let late = player.insert.latency();
                let out = player.play(sound);
                let same = late == 0 && out == *sound;
                let off = beside(&out, sound, late);
                if !(same || matches!(entry.neutral, Late(_)) && off < -120.0) {
                    wrong.push(format!(
                        "{} on the {track} x {gain}: {off:.1} dB",
                        entry.name
                    ));
                }
            }
        }
    }
    none(wrong);
}

/// What only filters, moves or repeats a sound does the same to a loud one: nothing in it holds a
/// sound that a chain has lifted.
#[test]
fn a_loud_sound_goes_through_like_a_soft_one() {
    let mut wrong = Vec::new();
    for entry in ENTRIES {
        let plain = [
            "Equaliser",
            "Filter",
            "Chorus",
            "Flanger",
            "Phaser",
            "Tremolo",
            "Reverb",
            "Width",
        ];
        if !plain.contains(&entry.name) {
            continue;
        }
        for (track, sound) in NAMES.iter().zip(tracks()) {
            let play = |sound: &Sides| Player::new(&entry.effect(&[]), RATE).play(sound);
            let off = beside(&play(&times(sound, LIFT)), &times(&play(sound), LIFT), 0);
            if off >= -120.0 {
                wrong.push(format!("{} on the {track}: {off:.1} dB", entry.name));
            }
        }
    }
    none(wrong);
}

#[test]
fn an_effect_is_as_loud_and_as_plain_to_hear_as_it_should_be() {
    let loudness = |sides: &Sides| {
        let mut table = LoudnessTable::new(RATE);
        table.run(&sides[0], &sides[1]);
        table.measured().lufs
    };
    let mut wrong = Vec::new();
    println!("{:15} louder by, LU: {NAMES:?}; what it changes, dB", "");
    for entry in ENTRIES {
        let measured: Vec<(f32, f64)> = tracks()
            .iter()
            .map(|sound| {
                let mut player = Player::new(&entry.effect(&[]), RATE);
                // The first time round fills the echoes and the rooms.
                player.play(sound);
                let out = player.play(sound);
                let late = player.insert.latency();
                (loudness(&out) - loudness(sound), beside(&out, sound, late))
            })
            .collect();
        let louder: Vec<f32> = measured.iter().map(|(louder, _)| *louder).collect();
        let changed: Vec<f64> = measured.iter().map(|(_, changed)| *changed).collect();
        println!("{:15} {louder:6.2?} {changed:6.1?}", entry.name);
        for (i, louder) in louder.iter().enumerate() {
            let off = match &entry.loud {
                Kept(most, on) if on.contains(&NAMES[i]) => louder.abs() - most,
                Kept(..) => continue,
                Is(written) => (louder - written[i]).abs() - 0.3,
            };
            if off > 0.0 || off.is_nan() {
                wrong.push(format!("{} on the {}: {louder} LU", entry.name, NAMES[i]));
            }
        }
        let most = changed.iter().fold(f64::MIN, |m, c| m.max(*c));
        // An equaliser starts flat but for its low cut.
        if most < -30.0 && entry.kind != EffectKind::Equalizer {
            wrong.push(format!("{} is hardly heard: {most:.1} dB", entry.name));
        }
    }
    none(wrong);
}

/// The numbers a card shows are what one gets: a click through the effects that keep time.
#[test]
fn an_echo_and_a_room_keep_the_time_they_are_set_to() {
    let after_a_click = |name: &str| {
        let entry = ENTRIES.iter().find(|e| e.name == name).unwrap();
        let mut sides = silence(3 * RATE as usize);
        (sides[0][0], sides[1][0]) = (0.5, 0.5);
        Player::new(&entry.effect(&[]), RATE).play(&sides)[0].clone()
    };
    // Three quarters of a beat at 120 a minute, and once more, softer.
    let echo = after_a_click("Echo");
    let loudest = |from: f32, to: f32| {
        let (from, to) = ((from * RATE) as usize, (to * RATE) as usize);
        let most = |best: usize, i: usize| {
            if echo[i].abs() > echo[best].abs() {
                i
            } else {
                best
            }
        };
        let at = (from..to).fold(from, most);
        (at as f32 / RATE, echo[at].abs())
    };
    let ((first, loud), (second, soft)) = (loudest(0.1, 0.6), loudest(0.6, 0.9));
    assert!((first - 0.375).abs() < 0.004, "the first echo at {first} s");
    assert!(
        (second - 0.75).abs() < 0.008 && soft < 0.6 * loud,
        "{second} s, {soft} {loud}"
    );
    // From 5 to 35 dB down, twice: the time to 60 dB.
    let room = after_a_click("Reverb");
    let mut left = 0.0f64;
    let mut rest: Vec<f64> = (room.iter().skip(480).rev())
        .map(|x| {
            left += (*x as f64).powi(2);
            left
        })
        .collect();
    rest.reverse();
    let down = |db: f64| rest.iter().position(|e| over(*e, rest[0]) < -db).unwrap() as f32;
    let decay = 2.0 * (down(35.0) - down(5.0)) / RATE;
    println!("Echo {first} and {second} s, Reverb {decay} s");
    assert!(
        (decay / 1.4 - 1.0).abs() < 0.15,
        "the room decays in {decay} s"
    );
}

/// The sharpest bend: a step of `d` in a sound makes one of `d`.
fn kink(x: &[f32]) -> f32 {
    (x.windows(3)).fold(0.0, |most, w| most.max((w[2] - 2.0 * w[1] + w[0]).abs()))
}

/// A low note through an effect at its start; every setting goes to both its ends at once, and
/// then is drawn from one to the other in half a second.
#[test]
fn a_hand_on_a_knob_makes_no_click() {
    const PERIOD: usize = 480;
    let note: Vec<f32> = (0..PERIOD)
        .map(|i| 0.3 * (std::f32::consts::TAU * i as f32 / PERIOD as f32).sin())
        .collect();
    let mut wrong = Vec::new();
    for entry in ENTRIES {
        for (index, info) in entry.kind.params().iter().enumerate() {
            for (from, to) in [(info.max, info.min), (info.min, info.max)] {
                let mut player = Player::new(&entry.effect(&[]), RATE);
                // Seconds of the note, block by block, with a hand on the knob.
                let mut play = |seconds: f32, hand: &dyn Fn(f32) -> Option<f32>| {
                    let blocks = (seconds * RATE) as usize / BLOCK;
                    let mut out = Vec::with_capacity(blocks * BLOCK);
                    for block in 0..blocks {
                        if let Some(value) = hand(block as f32 / blocks as f32) {
                            player.insert.set_param(index, value);
                        }
                        let x = (0..BLOCK).map(|i| note[(player.frame + i) % PERIOD]);
                        let x: Vec<f32> = x.collect();
                        out.extend(player.play(&[x.clone(), x]).into_iter().next().unwrap());
                    }
                    out
                };
                let at = |value: f32| move |place: f32| (place == 0.0).then_some(value);
                let log = info.min > 0.0 && info.max / info.min >= 10.0;
                let drawn = move |place: f32| {
                    Some(if log {
                        from * (to / from).powf(place)
                    } else {
                        from + (to - from) * place
                    })
                };
                play(1.0, &|_| None);
                // As sharp as the sound is by itself: at the start, at both ends, between.
                let mut rest = kink(&play(0.5, &|_| None));
                let jump = kink(&play(0.5, &at(from)));
                rest = rest.max(kink(&play(0.5, &|_| None)));
                let jump_rest = rest;
                let sweep = kink(&play(0.5, &drawn));
                for place in [0.25, 0.5, 0.75, 1.0] {
                    let value = drawn(place).unwrap();
                    play(0.5, &at(value));
                    rest = rest.max(kink(&play(0.3, &|_| None)));
                }
                for (how, worst, rest) in [("at once", jump, jump_rest), ("drawn", sweep, rest)] {
                    if worst >= 2.0 * rest + 1e-3 {
                        let to = if how == "drawn" { to } else { from };
                        wrong.push(format!(
                            "{} {} to {to} {how}: {worst} against {rest}",
                            entry.name, info.name
                        ));
                    }
                }
            }
        }
    }
    none(wrong);
}

#[test]
fn garbage_is_gone_with_the_next_block() {
    let mut wrong = Vec::new();
    for entry in ENTRIES {
        for bad in [f32::NAN, f32::INFINITY, 1e9, -1e9, 1e38] {
            let mut player = Player::new(&entry.effect(&[]), RATE);
            player.play(&noise(4_800));
            let mut sides = noise(BLOCK);
            (sides[0][17], sides[1][90]) = (bad, bad);
            player.play(&sides);
            let next = player.play(&noise(BLOCK));
            let finite = next.iter().flatten().all(|x| x.is_finite());
            player.play(&silence(3 * RATE as usize));
            let left = peak(&player.play(&noise(4_800)));
            if !(finite && left < 4.0) {
                wrong.push(format!("{} after {bad}: {finite} {left}", entry.name));
            }
            for (index, ..) in ends(entry.kind) {
                player.insert.set_param(index, bad);
            }
            let after = player.play(&noise(4_800));
            if !after.iter().flatten().all(|x| x.is_finite()) {
                wrong.push(format!("{} set to {bad}", entry.name));
            }
        }
    }
    none(wrong);
}

/// Numbers too small for the processor's fast path make an effect many times dearer in the
/// silence after a sound.
#[test]
fn silence_costs_no_more_than_sound() {
    let mut wrong = Vec::new();
    for entry in ENTRIES {
        let mut player = Player::new(&entry.effect(&[]), RATE);
        // The quickest of many blocks: what others do on the computer only adds.
        let mut time = |sides: &Sides, seconds: usize| {
            let mut tiny = 0;
            let mut best = [f64::MAX; 8];
            let blocks = seconds * RATE as usize / BLOCK;
            for block in 0..blocks {
                let mut sides = sides.clone();
                let start = Instant::now();
                player.run(&mut sides, EVEN);
                let took = start.elapsed().as_secs_f64();
                // Each eighth by itself: the tail gets smaller and smaller.
                let part = &mut best[8 * block / blocks];
                *part = part.min(took);
                tiny += sides.iter().flatten().filter(|x| x.is_subnormal()).count();
            }
            (best.into_iter().fold(0.0, f64::max), tiny)
        };
        let (sound, _) = time(&noise(BLOCK), 1);
        let (rest, tiny) = time(&silence(BLOCK), 10);
        let ns = |time: f64| time * 1e9 / BLOCK as f64;
        println!(
            "{:15} {:5.1} ns a frame, in silence {:5.1}",
            entry.name,
            ns(sound),
            ns(rest)
        );
        // (Two more a frame are fine: a gate has its work to do just then.)
        if ns(rest) > 1.2 * ns(sound) + 2.0 || tiny > 0 {
            wrong.push(format!(
                "{}: {rest} s against {sound}, {tiny} tiny",
                entry.name
            ));
        }
    }
    none(wrong);
}

/// Effects that were there before chains take a step of their slow parts with every block, so a
/// block that comes in pieces is not quite the same; and their sound may not change, because songs
/// have it. In dB under the sound, as measured.
const NEARLY: [(&str, f64); 4] = [
    ("Chorus", -115.0),
    ("Phaser", -99.0),
    ("Echo", -85.0),
    ("Reverb", -109.0),
];

#[test]
fn the_size_of_the_blocks_is_not_in_the_sound() {
    let mut wrong = Vec::new();
    for entry in ENTRIES {
        for (track, sound) in NAMES.iter().zip(tracks()) {
            let play = |pieces: &[usize]| {
                let mut out = sound.clone();
                Player::new(&entry.effect(&[]), RATE).run(&mut out, pieces);
                out
            };
            let (even, uneven) = (play(EVEN), play(UNEVEN));
            let off = beside(&uneven, &even, 0);
            let nearly = NEARLY.iter().find(|(name, _)| *name == entry.name);
            if even != uneven && off >= nearly.map_or(-120.0, |(_, off)| *off) {
                wrong.push(format!("{} on the {track}: {off:.1} dB", entry.name));
            }
        }
    }
    none(wrong);
}

#[test]
fn it_stays_in_bounds_at_every_rate_and_every_end() {
    let mut wrong = Vec::new();
    for rate in RATES {
        let sound = noise((0.5 * rate) as usize);
        let level = power(&sound);
        for entry in ENTRIES {
            for (index, name, value) in ends(entry.kind) {
                let mut effect = entry.effect(&[]);
                effect.params[index] = value;
                let mut player = Player::new(&effect, rate);
                player.play(&sound);
                let louder = over(power(&player.play(&sound)), level);
                if louder >= 24.0 || louder.is_nan() {
                    wrong.push(format!(
                        "{rate} {} {name} {value}: {louder:.1} dB",
                        entry.name
                    ));
                }
            }
            // Everything anywhere at once: it may be loud, but it holds.
            let mut dice = Noise(5);
            for _ in 0..12 {
                let mut effect = entry.effect(&[]);
                for (value, info) in effect.params.iter_mut().zip(entry.kind.params()) {
                    *value = info.min + (info.max - info.min) * (0.5 + 0.5 * dice.next());
                }
                let mut player = Player::new(&effect, rate);
                let first = power(&player.play(&sound));
                player.play(&sound);
                let last = power(&player.play(&sound));
                if !(last.is_finite() && over(last, first) < 12.0) {
                    let params = &effect.params[..entry.kind.params().len()];
                    wrong.push(format!("{rate} {} grows: {params:?}", entry.name));
                }
            }
        }
    }
    none(wrong);
}

/// A chain lets an effect sleep that was given silence and gave under 1e-5 for as long as it said
/// it remembers, 2.5 s if it did not say. What it would still have given must be as quiet.
#[test]
fn an_effect_remembers_no_longer_than_it_says() {
    let mut wrong = Vec::new();
    for entry in ENTRIES {
        for (index, name, value) in ends(entry.kind) {
            let mut effect = entry.effect(&[]);
            effect.params[index] = value;
            let mut player = Player::new(&effect, RATE);
            player.play(&tracks()[0]);
            let (mut quiet, mut asleep, mut loudest) = (0, false, 0.0f32);
            for _ in 0..30 * RATE as usize / BLOCK {
                let left = peak(&player.play(&silence(BLOCK)));
                if asleep {
                    loudest = loudest.max(left);
                }
                quiet = if left < 1e-5 { quiet + BLOCK } else { 0 };
                asleep |= quiet >= player.insert.memory().unwrap_or(120_000);
            }
            // (A low sine may pass through nothing just then: twice as much is as quiet.)
            if loudest > 2e-5 {
                wrong.push(format!("{} {name} {value}: {loudest}", entry.name));
            }
        }
    }
    none(wrong);
}

thread_local! {
    static CALLS: Cell<u64> = const { Cell::new(0) };
}

struct Counting;

fn count() {
    let _ = CALLS.try_with(|calls| calls.set(calls.get() + 1));
}

// SAFETY: every call is handed on to the system's allocator as it is.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        System.realloc(ptr, layout, size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        count();
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn nothing_is_allocated_while_it_plays() {
    let mut wrong = Vec::new();
    for rate in RATES {
        for entry in ENTRIES {
            let mut player = Player::new(&entry.effect(&[]), rate);
            let mut sides = noise(BLOCK);
            let (key_left, key_right) = ([0.3; BLOCK], [0.2; BLOCK]);
            let before = CALLS.with(Cell::get);
            for (index, info) in entry.kind.params().iter().enumerate() {
                for step in 0..16 {
                    let value = info.min + (info.max - info.min) * step as f32 / 15.0;
                    player.insert.set_param(index, value);
                    player.run(&mut sides, if step % 2 == 0 { EVEN } else { UNEVEN });
                    for x in sides.iter_mut().flatten() {
                        *x = x.clamp(-0.5, 0.5);
                    }
                    let [left, right] = &mut sides;
                    (player.insert).process_keyed(left, right, (&key_left, &key_right));
                }
                player.insert.set_param(index, info.default);
                std::hint::black_box((player.insert.memory(), player.insert.reduction_db()));
                player.insert.skip(1_000);
                player.insert.reset();
            }
            let calls = CALLS.with(Cell::get) - before;
            if calls > 0 {
                wrong.push(format!("{} at {rate}: {calls} calls", entry.name));
            }
        }
    }
    none(wrong);
}
