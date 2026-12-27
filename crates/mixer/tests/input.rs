//! Live sound between two sound cards that never agree on what a second is: their threads are
//! simulated, with lumps, late wake-ups, two rates and pauses, and what comes out is measured.
//!
//! The input carries a slow turn (a sine on the left, its cosine on the right): its angle says
//! for every frame that is heard when it was at the input, and its length whether it is whole.
//! `cargo test -p cubed-mixer --features native --test input -- --nocapture` prints the delays.
#![cfg(feature = "native")]

use cubed_mixer::input::{input_line, InputReader, InputWriter};

/// Turns a second: one takes longer than any delay here.
const TURNS: f64 = 4.0;
const BLOCK: usize = 128;

/// How a device's thread is woken: `size` frames of its clock at a time, up to `late` seconds
/// after it should be.
#[derive(Clone, Copy)]
struct Card {
    /// Its real frames a second, and what it says.
    rate: f64,
    said: f64,
    size: usize,
    late: f64,
    /// When it starts.
    from: f64,
    /// It stands still from here for so long; whether what it would have done comes after it.
    pause: Option<(f64, f64, bool)>,
}

fn card(rate: f64, size: usize) -> Card {
    Card {
        rate,
        said: if rate < 46_000.0 { 44_100.0 } else { 48_000.0 },
        size,
        late: 0.0003,
        from: 0.0,
        pause: None,
    }
}

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 = (u64::from(self.0) * 48_271 % 0x7fff_ffff) as u32;
        f64::from(self.0) / f64::from(0x7fff_ffff)
    }
}

/// The wake-ups of a card for `seconds`: when, and the numbers of its frames on its own clock.
fn wakes(card: &Card, seconds: f64, noise: &mut Noise) -> Vec<(f64, u64, usize)> {
    let mut list = Vec::new();
    let mut last = 0.0f64;
    let mut frame = 0u64;
    loop {
        let end = frame + card.size as u64;
        let due = card.from + end as f64 / card.rate;
        if due > seconds {
            return list;
        }
        // Most are nearly in time, a few are not.
        let mut at = due + card.late * noise.next().powi(3);
        let mut lost = false;
        if let Some((from, long, kept)) = card.pause {
            if (from..from + long).contains(&due) {
                lost = !kept;
                at = from + long;
            }
        }
        at = at.max(last);
        last = at;
        if !lost {
            list.push((at, frame, card.size));
        }
        frame = end;
    }
}

struct Heard {
    /// Of every frame: when it was played, the seconds since it was at the input (0 where there
    /// is nothing) and how loud it is (1: whole).
    frames: Vec<(f64, f64, f64)>,
    /// What the reader said the delay is, after every callback.
    told: Vec<(f64, f64)>,
    /// The largest step between two frames.
    step: f64,
    gaps: u32,
}

impl Heard {
    fn after(&self, from: f64) -> impl Iterator<Item = &(f64, f64, f64)> {
        self.frames.iter().filter(move |f| f.0 >= from)
    }

    /// The least and the most delay from a time on, in ms.
    fn delay(&self, from: f64) -> (f64, f64) {
        let whole = self.after(from).filter(|f| f.2 > 0.99);
        let all = whole.map(|f| f.1 * 1e3);
        all.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)))
    }

    /// Seconds in which not all of it was there, from a time on.
    fn missing(&self, from: f64) -> f64 {
        self.after(from).filter(|f| f.2 < 0.999).count() as f64 / 48_000.0
    }

    /// The most the pitch is off over 50 ms, in cents.
    fn bend(&self, from: f64) -> f64 {
        let whole: Vec<_> = self.after(from).collect();
        let cents = whole.windows(2_400).step_by(240).map(|w| {
            let (a, b) = (w[0], w[w.len() - 1]);
            if w.iter().any(|f| f.2 < 0.999) {
                return 0.0;
            }
            1_731.0 * ((b.1 - a.1) / (b.0 - a.0)).abs()
        });
        cents.fold(0.0, f64::max)
    }
}

fn play(input: Card, output: Card, seconds: f64) -> Heard {
    play_with(input, output, seconds, |_, _, _| {})
}

fn play_with(
    input: Card,
    output: Card,
    seconds: f64,
    mut also: impl FnMut(f64, &mut InputWriter, &mut InputReader),
) -> Heard {
    let mut noise = Noise(7);
    let (mut writer, mut reader) = input_line(input.said, 2, output.said);
    let came = wakes(&input, seconds, &mut noise);
    // A block is asked for before its time and not after it.
    let mut went = wakes(&output, seconds, &mut noise);
    let mut played = 0;
    let turn = std::f64::consts::TAU * TURNS;
    let mut out = Heard {
        frames: Vec::new(),
        told: Vec::new(),
        step: 0.0,
        gaps: 0,
    };
    let mut lumps = came.into_iter().peekable();
    let mut last = [0.0f32; 2];
    for (at, first, size) in went.drain(..) {
        while let Some((when, first, size)) = lumps.next_if(|lump| lump.0 <= at) {
            let sound = (first..first + size as u64).flat_map(|i| {
                let angle = turn * (input.from + i as f64 / input.rate);
                [angle.sin() as f32, angle.cos() as f32]
            });
            // (There is room for half a second.)
            writer.push_at(size, sound, when);
        }
        also(at, &mut writer, &mut reader);
        reader.begin_at(size, at);
        let (mut left, mut right) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let mut done = 0;
        while done < size {
            let n = (size - done).min(BLOCK);
            reader.read(&mut left[..n], &mut right[..n]);
            for i in 0..n {
                let now = [left[i], right[i]];
                let step = f64::from(now[0] - last[0]).hypot(f64::from(now[1] - last[1]));
                if step > out.step.max(STEP) {
                    println!("  a step of {step:.4} at {at:.4}, frame {}", done + i);
                }
                out.step = out.step.max(step);
                last = now;
                // The callback for these frames was due when the ones before it were played.
                let frame = first + (done + i) as u64;
                let due = output.from + (frame + output.size as u64) as f64 / output.rate;
                let angle = f64::from(now[0]).atan2(f64::from(now[1])) / std::f64::consts::TAU;
                let loud = f64::from(now[0]).hypot(f64::from(now[1]));
                let late = (due * TURNS - angle).rem_euclid(1.0) / TURNS;
                out.frames
                    .push((due, if loud > 0.01 { late } else { 0.0 }, loud));
            }
            done += n;
        }
        played += size as u64;
        if reader.gaps() > out.gaps {
            println!("  a gap at {at:.2}");
            out.gaps = reader.gaps();
        }
        if let Some(delay) = reader.delay() {
            out.told.push((at, delay));
        }
    }
    assert!(played > 0);
    out.gaps = reader.gaps();
    out
}

/// A step between two frames of the whole turn, and what a fade out in 4 ms and one in in 10 ms at the
/// same time add to it.
const STEP: f64 = 0.0006 + 0.0053 + 0.0022;

/// The delay the reader tells is the one there is.
fn told_right(heard: &Heard, from: f64) {
    let mut frames = heard.after(from).peekable();
    for (at, told) in heard.told.iter().filter(|(at, _)| *at > from + 0.1) {
        while frames.next_if(|f| f.0 < *at).is_some() {}
        if let Some(frame) = frames.peek().filter(|f| f.2 > 0.999) {
            assert!(
                (frame.1 - told).abs() < 0.0006,
                "at {at}: {told}, but {}",
                frame.1
            );
        }
    }
}

#[test]
fn one_sound_card_needs_a_block_and_what_lies_between() {
    println!("one clock: frames in a lump and a block, delay in ms");
    for size in [64, 128, 256, 512, 1024] {
        // The lump comes a third of a block before the block is asked for, or just after it.
        for part in [0.35, 0.98] {
            let output = Card {
                from: size as f64 * part / 48_000.0,
                ..card(48_000.0, size)
            };
            let heard = play(card(48_000.0, size), output, 40.0);
            let (least, most) = heard.delay(1.0);
            println!("{size:5} {part:4} {least:6.2} to {most:6.2}");
            assert_eq!(heard.gaps, 0);
            assert_eq!(heard.missing(1.0), 0.0);
            assert!(heard.step < STEP, "{}", heard.step);
            assert!(heard.bend(1.0) < 2.0, "{}", heard.bend(1.0));
            // (A lump that comes less than a millisecond and a bit before a block may be late.)
            let block = size as f64 / 48.0;
            let before = block * part;
            let safe = block + if before < 1.4 { block + 1.0 } else { before };
            assert!(most < safe + 1.0, "{size} {part}: {most}");
            told_right(&heard, 1.0);
        }
    }
}

#[test]
fn two_clocks_need_a_block_and_a_lump() {
    println!("two clocks: lump, block, delay in ms");
    for (lump, block) in [
        (64, 64),
        (128, 128),
        (256, 256),
        (512, 512),
        (1024, 1024),
        (256, 1024),
        (1024, 256),
    ] {
        let heard = play(card(48_000.7, lump), card(47_999.1, block), 240.0);
        let (least, most) = heard.delay(20.0);
        println!("{lump:5} {block:5} {least:6.2} to {most:6.2}");
        assert_eq!((heard.gaps, heard.missing(1.0)), (0, 0.0), "{lump} {block}");
        assert!(heard.step < STEP, "{}", heard.step);
        assert!(heard.bend(1.0) < 2.0, "{}", heard.bend(1.0));
        assert!(most < (lump + block) as f64 / 48.0 + 2.5, "{most}");
        told_right(&heard, 1.0);
    }
}

#[test]
fn other_rates_and_odd_lumps_are_whole_too() {
    println!("lump at its rate, block at 48 kHz, delay in ms");
    // A card at 44.1 kHz; a thread that hands over 25 ms at a time; clocks that are far apart
    // (a browser's or a wireless one's), each way; threads that are 2 ms late now and then.
    let late = |card: Card| Card {
        late: 0.002,
        ..card
    };
    let cases = [
        (card(44_101.0, 441), card(48_000.0, 256), 30.0),
        (card(44_100.0, 128), card(47_999.0, 480), 30.0),
        (card(47_998.0, 1_200), card(48_000.0, 256), 60.0),
        (card(48_014.0, 256), card(48_000.0, 256), 60.0),
        (card(47_986.0, 256), card(48_000.0, 256), 60.0),
        (card(48_014.0, 1_024), card(48_000.0, 512), 60.0),
        (late(card(48_000.5, 256)), late(card(48_000.0, 256)), 60.0),
    ];
    for (input, output, seconds) in cases {
        let heard = play(input, output, seconds);
        let (least, most) = heard.delay(20.0);
        println!(
            "{} at {}, {}: {least:.2} to {most:.2}",
            input.size, input.rate, output.size
        );
        let missing = heard.missing(1.0);
        assert!(
            heard.gaps == 0 && missing == 0.0,
            "{} gaps, {missing} s",
            heard.gaps
        );
        assert!(heard.step < STEP, "{}", heard.step);
        assert!(heard.bend(3.0) < 2.5, "{}", heard.bend(3.0));
        let safe = (input.size as f64 / input.rate + output.size as f64 / output.rate) * 1e3;
        assert!(most < safe + 2.5 + input.late * 1e3, "{most} of {safe}");
        told_right(&heard, 3.0);
    }
}

#[test]
fn after_a_pause_it_goes_on_with_a_fade_and_the_same_delay() {
    // The input stands still for 120 ms, and what came meanwhile is lost, or comes after it; the
    // output does; both for longer than there is room for.
    for (long, kept) in [(0.12, false), (0.12, true), (1.3, false), (1.3, true)] {
        let pause = Some((10.0, long, kept));
        let two = (card(48_000.7, 256), card(47_999.1, 256));
        for (input, output) in [
            (Card { pause, ..two.0 }, two.1),
            (two.0, Card { pause, ..two.1 }),
        ] {
            let at_input = input.pause.is_some();
            if !at_input && kept && long > 0.5 {
                // (A second of blocks asked for at once: no device does that.)
                continue;
            }
            let heard = play(input, output, 60.0);
            let missing = heard.missing(1.0);
            let back = heard
                .after(10.0)
                .filter(|f| f.2 > 0.999)
                .find(|f| f.0 > 10.03 + long);
            let back = back.map_or(99.0, |f| f.0 - 10.0 - long);
            let (_, before) = heard.delay(1.0);
            let (_, after) = heard.delay(40.0);
            println!("input {at_input}, {long} s, kept {kept}: {missing:.3} s missing, back after {back:.3}, {before:.1} then {after:.1} ms");
            assert!(heard.step < STEP, "{}", heard.step);
            let most = if at_input { long + 0.1 } else { 0.1 };
            assert!(missing < most && back < 0.1, "{missing} {back}");
            assert!(after < 13.5, "{after}");
        }
    }
}

#[test]
fn a_thread_that_comes_later_than_ever_is_a_gap_once() {
    // Lumps of 256 frames, but every two seconds one is 7 ms late.
    let mut heard = Vec::new();
    for size in [256, 128] {
        let input = card(48_000.0, size);
        let (mut writer, mut reader) = input_line(48_000.0, 1, 48_000.0);
        let mut gaps = Vec::new();
        let (mut left, mut right) = ([0.0f32; 1024], [0.0f32; 1024]);
        let (mut waits, mut kept) = (None::<f64>, 0);
        for k in 1..(40 * 48_000 / size as u64) {
            let at = k as f64 * size as f64 / input.rate;
            if k % (96_000 / size as u64) == 0 {
                waits = Some(at + 0.007);
            }
            // The lumps come 1.5 ms before the blocks.
            kept += 1;
            if waits.is_none_or(|until| at - 0.0015 >= until) {
                for _ in 1..std::mem::take(&mut kept) {
                    writer.push_at(size, std::iter::repeat_n(0.5, size), waits.unwrap());
                }
                waits = None;
                writer.push_at(size, std::iter::repeat_n(0.5, size), at - 0.0015);
            }
            reader.begin_at(size, at);
            reader.read(&mut left[..size], &mut right[..size]);
            assert_eq!(left, right, "one channel is heard on both sides");
            if gaps.last().is_none_or(|(n, _)| *n < reader.gaps()) && reader.gaps() > 0 {
                gaps.push((reader.gaps(), at));
            }
        }
        println!(
            "{size}: gaps {gaps:?}, delay {:.1} ms",
            reader.delay().unwrap() * 1e3
        );
        assert!(gaps.len() <= 2, "{gaps:?}");
        heard.push(reader.delay().unwrap());
    }
    assert!(heard.iter().all(|delay| *delay < 0.022), "{heard:?}");
}

#[test]
fn another_size_of_lump_or_block_is_followed() {
    // A sound server that goes from 256 to 1,024 frames, as another program wants it so.
    let mut noise = Noise(11);
    let (mut writer, mut reader) = input_line(48_000.0, 2, 48_000.0);
    let (mut left, mut right) = ([0.0f32; 1024], [0.0f32; 1024]);
    let mut frame = 0u64;
    let mut last = 0.0f32;
    let mut delays = Vec::new();
    for (size, seconds) in [(256usize, 40), (1024, 40), (256, 120)] {
        let from = frame;
        while frame < from + seconds * 48_000 {
            frame += size as u64;
            let at = frame as f64 / 48_000.0;
            let ones = std::iter::repeat_n(1.0, size * 2);
            writer.push_at(size, ones, at + 0.0002 * noise.next());
            reader.begin_at(size, at + 0.002 + 0.0002 * noise.next());
            reader.read(&mut left[..size], &mut right[..size]);
            for x in &left[..size] {
                assert!((x - last).abs() < 0.006, "a click at {at}: {last} {x}");
                last = *x;
            }
        }
        assert!(last > 0.999, "it plays");
        delays.push(reader.delay().unwrap() * 1e3);
    }
    println!("256, 1024, 256: {delays:.1?} ms, {} gaps", reader.gaps());
    assert!(reader.gaps() <= 1);
    assert!(
        delays[0] < 9.0 && delays[1] < 48.0 && delays[2] < 13.0,
        "{delays:?}"
    );
}

#[test]
fn it_ends_with_a_fade_and_says_when_nobody_reads() {
    let (mut writer, mut reader) = input_line(48_000.0, 1, 48_000.0);
    let (mut left, mut right) = ([0.0f32; 128], [0.0f32; 128]);
    let mut last = 0.0f32;
    let mut run = |reader: &mut InputReader, writer: &mut InputWriter, from: usize, to: usize| {
        let mut heard = false;
        for k in from..to {
            let at = k as f64 * 128.0 / 48_000.0;
            writer.push_at(128, std::iter::repeat_n(1.0, 128), at);
            reader.begin_at(128, at + 0.001);
            heard = reader.read(&mut left, &mut right);
            for x in left {
                assert!((x - last).abs() < 0.006, "{last} {x}");
                last = x;
            }
        }
        (heard, last)
    };
    assert_eq!(run(&mut reader, &mut writer, 1, 400), (true, 1.0));
    reader.close();
    assert!(!reader.is_over());
    assert_eq!(run(&mut reader, &mut writer, 400, 404), (false, 0.0));
    assert!(reader.is_over() && reader.delay().is_none());
    assert!(!writer.is_abandoned());
    drop(reader);
    assert!(writer.is_abandoned());
    // There is room for half a second, then frames are lost, and counted.
    let room = writer.push(&[0.5; 48_000]);
    assert!(room < 24_001);
    assert_eq!(writer.lost(), 48_000 - room as u64);
}
