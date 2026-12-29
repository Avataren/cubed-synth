use cubed_dsp::Touch;

use super::*;
use crate::midi::strip::Strip;
use crate::midi::voice::NoteStart;

const RATE: f32 = 48_000.0;
const AS_EVER: Strike = Strike {
    frequency: 440.0,
    level: 1.0,
    after: After::Falls,
};

fn note(key: u8, one_shot: bool) -> NoteStart {
    NoteStart {
        key,
        note: key as f32,
        velocity: 0.8,
        level: 1.0,
        glide: 0.0,
        glide_frames: 1.0,
        one_shot,
        group: 0,
        per_key: 2,
        gate: u32::MAX,
        preview: false,
        live: false,
        string: 0,
        touch: Touch::NONE,
        away: 0.0,
    }
}

fn sound(takes: u8) -> PartSound {
    PartSound {
        sound: 0,
        patch: Patch {
            takes,
            layer: 0.2,
            macros: 0,
            rings: false,
            law: (0.0, 0.0),
            after: After::Falls,
        },
    }
}

/// A song of these notes, `(key, frames held)`, a second apart.
fn song(notes: &[(u8, u64)], takes: u8, megabytes: u16) -> Library {
    let strip = Strip::new(RATE);
    let mut rehearsal = Rehearsal::new(RATE);
    for (i, (key, held)) in notes.iter().enumerate() {
        rehearsal.now = i as u64 * RATE as u64;
        rehearsal.event = Some(i as u32);
        let start = note(*key, false);
        rehearsal.start((0, &sound(takes)), 0, &start, &strip, (2, 0.03));
        rehearsal.now += held;
        rehearsal.release(0, *key, 1);
    }
    Library::new(rehearsal, RATE, megabytes)
}

fn cue(library: &mut Library, event: u32, key: u8) -> Cue {
    let under = Key::of(&sound(1), &note(key, false), &Strip::new(RATE));
    library.cue(event, under, &AS_EVER)
}

/// Sounds a note as a voice does, `held` frames and a tenth of a second more: a sine of 440 Hz,
/// and 20 dB less of it after its key.
fn sing(library: &mut Library, cue: Cue, held: usize) {
    let Cue::Keep(take) = cue else { return };
    for block in 0..(held + 4_800) / BLOCK {
        let from = block * BLOCK;
        let x: [f32; BLOCK] = std::array::from_fn(|i| wave(from + i, held));
        let closed = (from..from + BLOCK).contains(&held).then(|| held - from);
        if !library.keep(take, &x, &x, 0, closed) {
            return;
        }
        library.next_block();
    }
    library.kept(take, true);
}

fn wave(frame: usize, held: usize) -> f32 {
    let level = if frame < held { 0.5 } else { 0.05 };
    level * sine(frame)
}

fn sine(frame: usize) -> f32 {
    (frame as f32 * 440.0 / RATE * std::f32::consts::TAU).sin()
}

fn hear(library: &mut Library, cue: Cue, held: Option<usize>, ratio: f32) -> Vec<f32> {
    let Cue::Play(mut head) = cue else {
        panic!("{cue:?}")
    };
    let (gain, ratios) = ([1.0; BLOCK], [ratio; BLOCK]);
    let mut out = Vec::new();
    while !head.is_over() {
        let block = out.len()..out.len() + BLOCK;
        let lanes = TakeLanes {
            from: 0,
            closed: held
                .filter(|at| block.contains(at))
                .map(|at| at - block.start),
            gain: &gain,
            ratio: (ratio != 1.0).then_some(&ratios),
        };
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        library.play(&mut head, &lanes, &mut left, &mut right);
        assert_eq!(left, right);
        out.extend(left);
        library.next_block();
    }
    out
}

/// Plays one note after the other and says what each was: the take it made or played.
fn play_through(library: &mut Library, notes: &[(u8, u64)]) -> Vec<(char, u32)> {
    let mut became = Vec::new();
    for (i, (key, held)) in notes.iter().enumerate() {
        let cue = cue(library, i as u32, *key);
        became.push(match &cue {
            Cue::Live => ('l', 0),
            Cue::Keep(take) => ('k', *take),
            Cue::Play(head) => ('p', head.take),
        });
        sing(library, cue, *held as usize);
        for _ in 0..20 {
            library.next_block();
        }
    }
    became
}

#[test]
fn takes_of_a_sound_that_varies_come_in_turn() {
    let notes = [(60, 9_600); 40];
    let became = play_through(&mut song(&notes, 4, 4), &notes);
    // Two before the first is played, and four in the end.
    assert_eq!((became[0].0, became[1].0, became[2].0), ('k', 'k', 'p'));
    assert_eq!(became.iter().filter(|b| b.0 == 'k').count(), 4);
    assert!(became.iter().all(|b| b.0 != 'l'));
    for pair in became.windows(2) {
        assert_ne!(pair[0].1, pair[1].1, "the same take twice: {became:?}");
    }
    let last: std::collections::HashSet<u32> = became[30..].iter().map(|b| b.1).collect();
    assert_eq!(last.len(), 4, "all of them are heard");
}

#[test]
fn one_take_is_enough_for_a_sound_that_is_always_the_same() {
    let notes = [(60, 9_600); 5];
    let became = play_through(&mut song(&notes, 1, 4), &notes);
    let became: String = became.iter().map(|b| b.0).collect();
    assert_eq!(became, "kpppp");
}

/// Two channels that strike the same note together, five times, one a hundredth of a second
/// after the other.
#[test]
fn notes_struck_together_are_never_the_same_take() {
    let strip = Strip::new(RATE);
    let mut rehearsal = Rehearsal::new(RATE);
    for i in 0..5 {
        for channel in 0..2 {
            rehearsal.now = i * 48_000 + channel as u64 * 480;
            rehearsal.event = Some(i as u32 * 2 + channel as u32);
            let part = (channel, &sound(1));
            rehearsal.start(part, channel, &note(60, false), &strip, (2, 0.03));
        }
        rehearsal.now = i * 48_000 + 24_000;
        rehearsal.release(0, 60, 1);
        rehearsal.release(1, 60, 1);
    }
    let mut library = Library::new(rehearsal, RATE, 4);
    let mut became = Vec::new();
    for i in (0..10).step_by(2) {
        let first = cue(&mut library, i, 60);
        library.next_block();
        let second = cue(&mut library, i + 1, 60);
        for cue in [first, second] {
            became.push(match &cue {
                Cue::Live => ('l', 0),
                Cue::Keep(take) => ('k', *take),
                Cue::Play(head) => ('p', head.take),
            });
            sing(&mut library, cue, 24_000);
        }
        for _ in 0..20 {
            library.next_block();
        }
    }
    let how: String = became.iter().map(|b| b.0).collect();
    // Three takes: for the two of them and one more.
    assert_eq!(how, "kkppkppppp");
    for pair in became.chunks(2) {
        assert_ne!(pair[0].1, pair[1].1, "{became:?}");
    }
}

#[test]
fn a_note_that_does_not_come_again_is_not_kept_in_a_song_that_ends() {
    let notes = [(60, 9_600), (62, 9_600), (60, 9_600)];
    for (looped, expected) in [(false, "klp"), (true, "kkp")] {
        let mut library = song(&notes, 1, 4);
        library.set_looped(looped);
        let became: String = play_through(&mut library, &notes)
            .iter()
            .map(|b| b.0)
            .collect();
        assert_eq!(became, expected);
    }
}

#[test]
fn a_take_plays_shorter_notes_and_no_longer_ones() {
    // Longer than the first, then as long as the second, then shorter.
    let notes = [(60, 10_000), (60, 24_000), (60, 24_100), (60, 12_000)];
    let mut library = song(&notes, 1, 4);
    let became = play_through(&mut library, &notes[..3]);
    let became: String = became.iter().map(|b| b.0).collect();
    assert_eq!(became, "kkp", "the longer one takes the place");
    let short = cue(&mut library, 3, 60);
    let heard = hear(&mut library, short, Some(12_000), 1.0);
    // The take until its key comes up, then the take's own end, in step.
    for (i, x) in heard[..12_000].iter().enumerate() {
        assert!((x - wave(i, 24_000)).abs() < 1e-3, "{i}");
    }
    let end = &heard[12_000 + 400..];
    assert!(end.iter().fold(0.0f32, |a, x| a.max(x.abs())) < 0.51);
    assert!((heard.len() as i64 - (12_000 + 4_800)).abs() < 2 * BLOCK as i64);
    let step = heard.windows(2).map(|w| (w[1] - w[0]).abs());
    let own = 0.5 * 440.0 / RATE * std::f32::consts::TAU;
    assert!(step.fold(0.0, f32::max) < own * 1.1, "no click");
}

/// A held sound has not come to its level by then: the end of a long note is another one.
#[test]
fn a_very_short_note_is_not_cut_from_a_long_one() {
    let notes = [(60, 24_000), (60, 5_000), (60, 24_000), (60, 5_000)];
    let became = play_through(&mut song(&notes, 1, 4), &notes);
    let became: String = became.iter().map(|b| b.0).collect();
    assert_eq!(became, "kkpp");
}

#[test]
fn a_take_is_played_higher_when_the_pitch_is_moved_by_hand() {
    let notes = [(60, 24_000), (60, 24_000)];
    let mut library = song(&notes, 1, 4);
    play_through(&mut library, &notes[..1]);
    let again = cue(&mut library, 1, 60);
    let heard = hear(&mut library, again, None, 1.5);
    let mut worst = 0.0f32;
    for (i, x) in heard.iter().enumerate().take(15_000).skip(8) {
        let there = 0.5 * (i as f32 * 660.0 / RATE * std::f32::consts::TAU).sin();
        worst = worst.max((x - there).abs());
    }
    assert!(worst < 0.01, "{worst}");
}

#[test]
fn what_is_asked_for_more_often_makes_room_for_itself() {
    // Ninety notes that come twice, and one that comes thirty times, last.
    let mut notes: Vec<(u8, u64)> = (0..180).map(|i| (20 + (i % 90) as u8, 24_000)).collect();
    notes.extend([(110, 24_000); 30]);
    let mut library = song(&notes, 1, 1);
    for (i, (key, held)) in notes.iter().enumerate() {
        let cue = cue(&mut library, i as u32, *key);
        sing(&mut library, cue, *held as usize);
        for _ in 0..20 {
            library.next_block();
        }
        let status = library.status();
        assert!(status.used <= status.taken && status.taken <= 1_000_000);
    }
    let status = library.status();
    assert!(status.used > status.taken * 4 / 5, "{status:?}");
    // The last ones are all played but the first.
    let before = library.status().played;
    let again = cue(&mut library, 209, 110);
    assert!(matches!(again, Cue::Play(_)), "{again:?}");
    assert_eq!(library.status().played, before + 1);
}

/// What is heard of a note of half the length of its take, whose sound does `after` when its key
/// comes up, from 40 ms after that: the loudest it is.
fn shorter(after: After) -> f32 {
    let notes = [(60, 24_000), (60, 12_000)];
    let mut library = song(&notes, 1, 4);
    let under = Key::of(&sound(1), &note(60, false), &Strip::new(RATE));
    let strike = Strike { after, ..AS_EVER };
    let first = library.cue(0, under, &strike);
    // It dies away under its key, to a quarter by the time of the second one's end and to a
    // sixteenth by its own; then there is a tenth of that.
    let Cue::Keep(take) = first else {
        panic!("{first:?}")
    };
    for block in 0..28_800 / BLOCK {
        let x: [f32; BLOCK] = std::array::from_fn(|i| {
            let frame = block * BLOCK + i;
            let damped = if frame < 24_000 { 1.0 } else { 0.1 };
            0.25f32.powf(frame as f32 / 12_000.0) * damped * sine(frame)
        });
        let closed = (block * BLOCK..(block + 1) * BLOCK).contains(&24_000);
        let closed = closed.then_some(24_000 % BLOCK);
        assert!(library.keep(take, &x, &x, 0, closed));
        library.next_block();
    }
    library.kept(take, true);
    let second = library.cue(1, under, &strike);
    let heard = hear(&mut library, second, Some(12_000), 1.0);
    let loudest = |span: &[f32]| span.iter().fold(0.0f32, |top, x| top.max(x.abs()));
    assert!(loudest(&heard[11_800..11_990]) > 0.24);
    loudest(&heard[13_920..14_200])
}

#[test]
fn a_chip_whose_lfo_runs_on_between_the_notes_is_played_live() {
    let mut doc = cubed_dsp::patch_edit::PatchDoc::new("chip");
    let id = doc.add_node("opl").unwrap();
    let takes = |doc: &cubed_dsp::patch_edit::PatchDoc| Patch::of("chip", "chip", doc).takes;
    assert!(takes(&doc) > 0);
    let on = serde_json::json!(true);
    doc.set_param(&id, "op2_tremolo", &on).unwrap();
    assert_eq!(takes(&doc), 0);
}

#[test]
fn the_end_of_a_shorter_note_is_what_its_patch_does() {
    let near = |x: f32, y: f32| (x / y).ln().abs() < 0.25;
    // 0.25 at its key up, and 0.77 of what that leaves 40 ms later.
    let falls = shorter(After::Falls);
    assert!(near(falls, 0.25 * 0.1 * 0.8), "a tenth of itself: {falls}");
    let same = shorter(After::Same);
    assert!(near(same, 0.0625 * 0.1 * 0.8), "as in the take: {same}");
    let rings = shorter(After::Rings);
    assert!(near(rings, 0.25 * 0.8), "as if nothing were: {rings}");
}

#[test]
fn a_voice_that_was_cut_short_leaves_a_take_for_notes_that_end_sooner() {
    // Struck again after a second each time, so nobody hears more than that.
    let strip = Strip::new(RATE);
    let mut rehearsal = Rehearsal::new(RATE);
    for i in 0..4u32 {
        // The last one is not cut.
        rehearsal.now = i as u64 * 48_000;
        rehearsal.event = Some(i);
        rehearsal.start((0, &sound(1)), 0, &note(60, true), &strip, (1, 0.03));
    }
    let mut library = Library::new(rehearsal, RATE, 4);
    let Cue::Keep(take) = cue(&mut library, 0, 60) else {
        panic!()
    };
    for _ in 0..400 {
        library.keep(take, &[0.5; BLOCK], &[0.25; BLOCK], 0, None);
        library.next_block();
    }
    library.kept(take, false);
    library.next_block();
    library.next_block();
    assert!(matches!(cue(&mut library, 1, 60), Cue::Play(_)));
    library.next_block();
    library.next_block();
    // This one rings on: it is made anew, in the place of the other.
    assert!(matches!(cue(&mut library, 3, 60), Cue::Keep(_)));
    assert_eq!(library.status().takes, 1);
}

impl Library {
    /// The energy of the first blocks of every take, by its number.
    pub(crate) fn energies(&self, blocks: usize) -> Vec<Vec<f64>> {
        let takes = self.takes.iter().filter(|take| take.group != NONE);
        let energies = |take: &Take| {
            let mut slot = take.reel.start();
            let block = |n: usize| {
                if n >= take.frames as usize / BLOCK {
                    return 0.0;
                }
                let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
                self.store.read(slot, 0, &mut left, &mut right);
                slot = self.store.next_block(slot);
                let power = |x: &f32| (*x as f64).powi(2);
                left.iter().chain(&right).map(power).sum()
            };
            (0..blocks).map(block).collect()
        };
        takes.map(energies).collect()
    }
}

/// The table of laws, for the test that measures them.
pub(crate) struct Laws;

impl Laws {
    pub(crate) fn print(patch: &str) -> u32 {
        table::print(patch)
    }

    pub(crate) fn know(patch: &str) -> bool {
        let print = table::print(patch);
        laws::LAWS.binary_search_by_key(&print, |law| law.0).is_ok()
    }
}
