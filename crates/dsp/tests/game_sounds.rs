//! The game sounds: every patch loads, plays at a sensible level, ends when it
//! should, answers the velocity and its macros, and is what the example writes.
#![cfg(feature = "native-host")]

#[path = "../examples/game_sounds/patch.rs"]
mod patch;
#[path = "../examples/game_sounds/patches/mod.rs"]
mod patches;
#[path = "../examples/game_sounds/player.rs"]
mod player;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use cubed_dsp::game_sounds::{self, GameSound, GAME_SOUNDS};
use cubed_dsp::patch_edit::PatchDoc;
use player::{Hit, Player, BLOCK, RATE};
use rustfft::{num_complex::Complex, FftPlanner};

type Sound = Vec<[f32; 2]>;

// ---------------------------------------------------------------------------
// The ruler

/// BS.1770's weighting of what the ear hears, at 48 kHz: two filters in a row.
fn weighted(x: impl Iterator<Item = f32>) -> Vec<f64> {
    const STAGES: [[f64; 5]; 2] = [
        [
            1.535_124_86,
            -2.691_696_19,
            1.198_392_81,
            -1.690_659_29,
            0.732_480_77,
        ],
        [1.0, -2.0, 1.0, -1.990_047_45, 0.990_072_25],
    ];
    let mut state = [[0.0f64; 2]; 2];
    let mut run = |x: f32| {
        let mut x = x as f64;
        for ([b0, b1, b2, a1, a2], z) in STAGES.iter().zip(&mut state) {
            let y = b0 * x + z[0];
            z[0] = b1 * x - a1 * y + z[1];
            z[1] = b2 * x - a2 * y;
            x = y;
        }
        x
    };
    x.map(&mut run).collect()
}

fn db(power: f64) -> f64 {
    10.0 * (power + 1e-14).log10()
}

/// The loudest `window` seconds, both sides together, in LUFS.
fn loudness(sound: &[[f32; 2]], window: f32) -> f64 {
    let n = (window * RATE) as usize;
    let sides = [0, 1].map(|side| weighted(sound.iter().map(|x| x[side])));
    let power = sides[0].iter().zip(&sides[1]).map(|(l, r)| l * l + r * r);
    let mut sums = vec![0.0];
    for p in power {
        sums.push(sums[sums.len() - 1] + p);
    }
    let last = sums.len() - 1;
    let windows = (0..=last.saturating_sub(n)).map(|i| sums[(i + n).min(last)] - sums[i]);
    db(windows.fold(0.0, f64::max) / n as f64) - 0.691
}

fn peak(sound: &[[f32; 2]]) -> f32 {
    sound.iter().flatten().fold(0.0, |m, x| m.max(x.abs()))
}

fn mono(sound: &[[f32; 2]]) -> Vec<f32> {
    sound.iter().map(|x| 0.5 * (x[0] + x[1])).collect()
}

/// The levels of nine octaves, 63 Hz to 16 kHz, in dB.
fn octaves(sound: &[[f32; 2]]) -> [f64; 9] {
    const N: usize = 4096;
    let fft = FftPlanner::new().plan_fft_forward(N);
    let x = mono(sound);
    let mut power = [0.0f64; 9];
    for start in (0..x.len().saturating_sub(N / 2)).step_by(N / 2) {
        let hann = |i: usize| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos();
        let at = |i: usize| x.get(start + i).map_or(0.0, |x| x * hann(i));
        let mut bins: Vec<_> = (0..N).map(|i| Complex::new(at(i), 0.0)).collect();
        fft.process(&mut bins);
        for (i, bin) in bins.iter().enumerate().take(N / 2).skip(3) {
            let octave = (i as f32 * RATE / N as f32 / 44.2).log2() as usize;
            power[octave.min(8)] += bin.norm_sqr() as f64;
        }
    }
    let frames = (x.len() / (N / 2)).max(1) as f64;
    power.map(|p| db(p / frames / (N * N / 8) as f64))
}

/// How far two lists of octaves are apart, in dB, among those that are heard: as
/// they are, or in their colour alone.
fn apart(a: &[f64; 9], b: &[f64; 9], colour: bool) -> f64 {
    let top = |x: &[f64; 9]| x.iter().fold(-200.0f64, |m, x| m.max(*x));
    let (floor_a, floor_b) = (top(a) - 40.0, top(b) - 40.0);
    let pairs = a
        .iter()
        .zip(b)
        .filter(|(a, b)| **a > floor_a || **b > floor_b);
    let steps: Vec<f64> = pairs.map(|(a, b)| a - b).collect();
    let n = steps.len().max(1) as f64;
    let mean = steps.iter().sum::<f64>() / n;
    let level = if colour { mean } else { 0.0 };
    (steps.iter().map(|d| (d - level).powi(2)).sum::<f64>() / n).sqrt()
}

// ---------------------------------------------------------------------------
// The player

fn at_rest(sound: &GameSound) -> [f32; 4] {
    PatchDoc::from_json(sound.patch)
        .expect(sound.name)
        .macro_values()
}

/// One note from the start of a fresh synth, always with the same luck.
fn strike(sound: &GameSound, velocity: f32, held: f32, seconds: f32, macros: [f32; 4]) -> Sound {
    let mut player = Player::new(sound.patch, 7).expect(sound.name);
    for (i, x) in macros.iter().enumerate() {
        player.set_macro(i, *x);
    }
    let hit = Hit {
        at: 0.0,
        held,
        velocity,
        note: sound.note,
    };
    player.play(seconds, &[hit], &[])
}

fn macros_of(sound: &GameSound) -> Vec<usize> {
    let named = |m: &usize| !sound.macros[*m].is_empty();
    (0..4).filter(named).collect()
}

/// The macros where the patch has them, but for one.
fn with(sound: &GameSound, index: usize, value: f32) -> [f32; 4] {
    let mut macros = at_rest(sound);
    macros[index] = value;
    macros
}

/// How long to listen to a note, and how long to hold it.
fn listen(sound: &GameSound) -> (f32, f32) {
    match sound.held {
        // A wave takes seven seconds.
        true if sound.name == "sea" => (8.0, 8.0),
        true => (3.0, 3.0),
        false => (sound.seconds.min(3.0), 0.1),
    }
}

// ---------------------------------------------------------------------------
// What is asked of a sound

/// The highest peak and the loudest tenth of a second (what the ear adds up, so that
/// a click and a siren can be compared) as the patch comes, at both ends of every
/// macro and in every corner of them all, and the highest three again with other luck,
/// one hit after the other.
fn levels(sound: &GameSound) -> (f32, f64) {
    let (seconds, held) = listen(sound);
    let used = macros_of(sound);
    let mut settings = vec![at_rest(sound)];
    for m in &used {
        settings.extend([with(sound, *m, 0.0), with(sound, *m, 1.0)]);
    }
    for corner in 0..1usize << used.len() {
        let mut macros = at_rest(sound);
        for (bit, m) in used.iter().enumerate() {
            macros[*m] = (corner >> bit & 1) as f32;
        }
        if !settings.contains(&macros) {
            settings.push(macros);
        }
    }
    let mut heard: Vec<(f32, f64, [f32; 4])> = Vec::new();
    let mut hear = |x: Sound, macros| {
        let finite = x.iter().flatten().all(|x| x.is_finite());
        assert!(finite, "{}: a sample that is no number", sound.name);
        heard.push((peak(&x), loudness(&x, 0.1), macros));
        heard.sort_by(|a, b| b.0.total_cmp(&a.0));
        [
            heard[0].2,
            heard[heard.len().min(2) - 1].2,
            heard[heard.len().min(3) - 1].2,
        ]
    };
    let mut highest = [at_rest(sound); 3];
    for macros in settings {
        highest = hear(strike(sound, 1.0, held, seconds, macros), macros);
    }
    // In a row: a game's voices have played before.
    let gap = if sound.held { held } else { 1.0 } + 0.5;
    let row: Vec<Hit> = (0..if sound.held { 2 } else { 10 })
        .map(|i| Hit {
            at: i as f32 * gap,
            held,
            velocity: 1.0,
            note: sound.note,
        })
        .collect();
    for (seed, macros) in (100..).zip(highest) {
        let mut player = Player::new(sound.patch, seed).expect(sound.name);
        for (i, x) in macros.iter().enumerate() {
            player.set_macro(i, *x);
        }
        hear(player.play(row.len() as f32 * gap, &row, &[]), macros);
    }
    let loudest = heard.iter().map(|x| x.1).fold(-200.0, f64::max);
    (heard[0].0, loudest)
}

/// Whether it stops in time: a one-shot by itself, a held sound once it is let go,
/// and not before.
fn ends(sound: &GameSound, macros: [f32; 4]) -> Result<(), String> {
    const HOLD: f32 = 8.0;
    let mut player = Player::new(sound.patch, 3)?;
    for (i, x) in macros.iter().enumerate() {
        player.set_macro(i, *x);
    }
    let held = if sound.held { HOLD } else { 0.1 };
    let hit = Hit {
        at: 0.0,
        held,
        velocity: 1.0,
        note: sound.note,
    };
    if sound.held {
        let heard = player.play(HOLD, &[hit], &[]);
        let at = |t: f32| (t * RATE) as usize;
        let early = loudness(&heard[at(2.0)..at(5.0)], 3.0);
        let late = loudness(&heard[at(5.0)..at(8.0)], 3.0);
        if (late - early).abs() > 10.0 {
            return Err(format!("held, it goes from {early:.0} to {late:.0} LUFS"));
        }
        player.play(HOLD + sound.seconds, &[], &[]);
    } else {
        player.play(0.02, &[hit], &[]);
        if !player.is_sounding() {
            return Err("it does not start".into());
        }
        while player.is_sounding() && player.now() < sound.seconds {
            player.play(player.now() + 0.1, &[], &[]);
        }
    }
    match player.is_sounding() {
        true => Err(format!("it still sounds after {} s", sound.seconds)),
        false => Ok(()),
    }
}

/// How much a macro does from one end to the other, in dB: the same note with the
/// same luck, octave by octave. What a macro does to time is looked for there.
fn effect(sound: &GameSound, m: usize) -> f64 {
    let (seconds, held) = listen(sound);
    let ends = [0.0, 1.0].map(|end| with(sound, m, end));
    match sound.macros[m] {
        // Heard when the throttle shuts.
        "Overrun pops" => {
            let [a, b] = [0.0, 1.0].map(|pops| {
                let shut = |from: f32| vec![(0.0, from), (1.0, from), (1.1, 0.0)];
                let courses = [shut(1.0), shut(1.0), vec![], vec![(0.0, pops)]];
                let hit = Hit {
                    at: 0.0,
                    held: 9.0,
                    velocity: 1.0,
                    note: sound.note,
                };
                let mut player = Player::new(sound.patch, 7).expect(sound.name);
                octaves(&player.play(2.5, &[hit], &courses)[(1.1 * RATE) as usize..])
            });
            apart(&a, &b, false)
        }
        // The same wind on the whole, but not from one moment to the next.
        "Gusts" => {
            let [a, b] = ends.map(|macros| {
                let heard = strike(sound, 1.0, 40.0, 40.0, macros);
                let parts = heard[2 * RATE as usize..].chunks(RATE as usize / 2);
                let levels: Vec<f64> = parts.map(|x| loudness(x, 0.5)).collect();
                let mean = levels.iter().sum::<f64>() / levels.len() as f64;
                let square = levels.iter().map(|x| (x - mean).powi(2)).sum::<f64>();
                (square / levels.len() as f64).sqrt()
            });
            b - a
        }
        // Back after half a second, or not before two.
        "Range of the echo" => {
            let [a, b] = ends.map(|macros| {
                let heard = strike(sound, 1.0, 0.1, 1.0, macros);
                octaves(&heard[(0.5 * RATE) as usize..])
            });
            apart(&a, &b, false)
        }
        _ => {
            let [a, b] = ends.map(|macros| octaves(&strike(sound, 1.0, held, seconds, macros)));
            apart(&a, &b, false)
        }
    }
}

/// Which of two values a macro has in a block: ten changes a second, on the game's
/// ticks of 60 Hz.
fn is_up(block: usize) -> bool {
    let tick = ((block * BLOCK) as f32 / RATE * 60.0) as usize;
    tick / 6 % 2 == 1
}

/// How far the highs of the blocks where [`is_up`] changes stand out over the louder
/// of their neighbours, before and after, in dB. A click is there, a glide is not.
fn jumps_heard(sound: &[[f32; 2]]) -> f64 {
    // Clicks below -70 dB do not count.
    const FLOOR: f64 = 1e-6;
    let mean = |x: &[f64]| x.iter().sum::<f64>() / x.len() as f64;
    let mono = mono(sound);
    let highs = mono.chunks(BLOCK).map(|x| {
        let third = x
            .windows(4)
            .map(|w| (w[3] - 3.0 * w[2] + 3.0 * w[1] - w[0]) as f64);
        db(FLOOR + third.map(|x| x * x).sum::<f64>())
    });
    let highs: Vec<f64> = highs.collect();
    let jumps = (RATE as usize / BLOCK..highs.len() - 15).filter(|b| is_up(*b) != is_up(b - 1));
    let over = jumps.map(|b| {
        let around = mean(&highs[b - 10..b]).max(mean(&highs[b + 5..b + 15]));
        mean(&highs[b..b + 2]) - around
    });
    mean(&over.collect::<Vec<f64>>())
}

/// Five seconds in which a macro, if any, jumps over half its range: harder than what
/// a game's steps do, which a noisy sound would hide in any case. The noisiest (the
/// engines, the rain) hide even a hard cut; of them this says that nothing stands out.
fn jumping(sound: &GameSound, m: Option<usize>, seed: u64) -> Sound {
    const SECONDS: f32 = 5.0;
    let note = |at, held| Hit {
        at,
        held,
        velocity: 1.0,
        note: sound.note,
    };
    let hits: Vec<Hit> = match sound.held {
        true => vec![note(0.0, 9.0)],
        // Between the jumps.
        false => (0..12).map(|i| note(0.4 * i as f32 + 0.05, 0.1)).collect(),
    };
    let mut player = Player::new(sound.patch, seed).expect(sound.name);
    let mut out = Vec::new();
    for block in 0..(SECONDS * RATE) as usize / BLOCK {
        if let Some(m) = m {
            player.set_macro(m, if is_up(block) { 0.75 } else { 0.25 });
        }
        player.block(&hits, &mut out);
    }
    out
}

/// How much of a second of a held sound comes again within the next quarter of a
/// minute, 0 to 1.
fn repeats(sound: &[[f32; 2]]) -> f64 {
    const SECOND: usize = RATE as usize;
    // The highs: a drone is always like itself.
    let x: Vec<f32> = mono(sound)
        .windows(4)
        .map(|w| w[3] - 3.0 * w[2] + 3.0 * w[1] - w[0])
        .collect();
    let n = (x.len() + SECOND).next_power_of_two();
    let mut planner = FftPlanner::new();
    let forward = planner.plan_fft_forward(n);
    let spectrum = |part: &[f32]| {
        let mut bins: Vec<Complex<f64>> = vec![Complex::default(); n];
        for (bin, x) in bins.iter_mut().zip(part) {
            bin.re = *x as f64;
        }
        forward.process(&mut bins);
        bins
    };
    let (part, rest) = x.split_at(SECOND);
    let (a, b) = (spectrum(part), spectrum(rest));
    let mut both: Vec<_> = a.iter().zip(&b).map(|(a, b)| a.conj() * b).collect();
    planner.plan_fft_inverse(n).process(&mut both);
    let mut sums = vec![0.0f64];
    for x in rest {
        sums.push(sums[sums.len() - 1] + (*x as f64).powi(2));
    }
    let own: f64 = part.iter().map(|x| (*x as f64).powi(2)).sum();
    (0..rest.len() - SECOND)
        .map(|at| {
            let there = sums[at + SECOND] - sums[at];
            both[at].re.abs() / n as f64 / (own * there + 1e-20).sqrt()
        })
        .fold(0.0, f64::max)
}

/// How alike two hits in a row are, 0 to 1, wherever the second one lies best.
fn alike(sound: &GameSound) -> f64 {
    const N: usize = 1 << 15;
    let gap = 1.0;
    let hit = |at| Hit {
        at,
        held: 0.1,
        velocity: 1.0,
        note: sound.note,
    };
    let mut player = Player::new(sound.patch, 5).expect(sound.name);
    let x = mono(&player.play(2.0 * gap, &[hit(0.0), hit(gap)], &[]));
    let mut planner = FftPlanner::new();
    let spectrum = |from: usize| {
        let part = &x[from..from + N / 4];
        let power: f64 = part.iter().map(|x| (*x as f64).powi(2)).sum();
        let mut bins: Vec<Complex<f64>> = vec![Complex::default(); N];
        for (bin, x) in bins.iter_mut().zip(part) {
            bin.re = *x as f64 / (power + 1e-20).sqrt();
        }
        FftPlanner::new().plan_fft_forward(N).process(&mut bins);
        bins
    };
    let (a, b) = (spectrum(0), spectrum((gap * RATE) as usize / BLOCK * BLOCK));
    let mut both: Vec<_> = a.iter().zip(&b).map(|(a, b)| a * b.conj()).collect();
    planner.plan_fft_inverse(N).process(&mut both);
    both.iter().map(|x| x.re.abs()).fold(0.0, f64::max) / N as f64
}

/// All that is wrong with a sound, and how loud it gets.
fn look_at(sound: &GameSound) -> (Vec<String>, f64) {
    let mut faults = Vec::new();
    let mut expect = |ok: bool, what: String| {
        if !ok {
            faults.push(format!("{}: {what}", sound.name));
        }
    };
    let (highest, loudest) = levels(sound);
    expect(
        (0.25..=0.95).contains(&highest),
        format!("a peak of {highest:.2}"),
    );

    for macros in [at_rest(sound), [0.0; 4], [1.0; 4]] {
        let end = ends(sound, macros);
        expect(
            end.is_ok(),
            format!("{end:?} with its macros at {macros:?}"),
        );
    }

    let (seconds, held) = listen(sound);
    let [hard, soft] = [1.0, 0.3].map(|v| strike(sound, v, held, seconds, at_rest(sound)));
    let quieter = loudness(&hard, 0.4) - loudness(&soft, 0.4);
    let duller = apart(&octaves(&hard), &octaves(&soft), true);
    expect(
        quieter > 5.0,
        format!("a soft note is {quieter:.1} dB quieter"),
    );
    expect(
        duller > 0.9,
        format!("a soft note's octaves are {duller:.1} dB apart"),
    );

    let clicks = |m: usize, seed: u64| {
        jumps_heard(&jumping(sound, Some(m), seed)) - jumps_heard(&jumping(sound, None, seed))
    };
    for m in macros_of(sound) {
        let label = sound.macros[m];
        let effect = effect(sound, m);
        expect(effect > 1.5, format!("{label} does {effect:.1} dB"));
        let mut click = clicks(m, 7);
        if click >= 2.0 {
            // A rough voice is chaos: one take of a roar is 1.5 dB off by chance, either way. A
            // click is there in all of them.
            click = (11..19).map(|seed| clicks(m, seed)).sum::<f64>() / 8.0;
        }
        expect(click < 2.0, format!("{label} clicks by {click:.1} dB"));
    }

    // A menu and a sonar are machines, and may repeat themselves.
    if !sound.held && !["interface", "signals"].contains(&sound.group) {
        let alike = alike(sound);
        expect(alike < 0.95, format!("two hits are {alike:.2} the same"));
    }
    // What turns may come round again; what is only noise and chance may not.
    let turns = ["vehicles", "signals"].contains(&sound.group);
    let turns = turns || ["machine_gun", "plasma_cannon", "force_field"].contains(&sound.name);
    if sound.held && (!turns || ["jet_turbine", "rocket"].contains(&sound.name)) {
        let repeats = repeats(&strike(sound, 1.0, 16.0, 16.0, at_rest(sound))[RATE as usize..]);
        expect(
            repeats < 0.6,
            format!("{repeats:.2} of a second comes again"),
        );
    }
    (faults, loudest)
}

#[test]
fn every_sound_does_what_its_row_says() {
    let next = AtomicUsize::new(0);
    let seen = Mutex::new(Vec::new());
    let work = || {
        while let Some(sound) = GAME_SOUNDS.get(next.fetch_add(1, Ordering::Relaxed)) {
            let (faults, loudest) = look_at(sound);
            seen.lock().unwrap().push((sound, faults, loudest));
        }
    };
    // (Half the machine: each of them is on its own.)
    let cores = std::thread::available_parallelism().map_or(6, |n| n.get());
    std::thread::scope(|scope| {
        for _ in 0..(cores / 2).clamp(2, 16) {
            scope.spawn(work);
        }
    });
    let seen = seen.into_inner().unwrap();
    assert_eq!(seen.len(), GAME_SOUNDS.len());
    let mut faults: Vec<String> = seen.iter().flat_map(|x| x.1.clone()).collect();
    for (sound, _, loudest) in &seen {
        let others = seen.iter().filter(|x| x.0.group == sound.group);
        let most = others.map(|x| x.2).fold(-200.0, f64::max);
        if most - loudest > 8.0 {
            let much = most - loudest;
            faults.push(format!("{}: {much:.1} dB under its group", sound.name));
        }
    }
    faults.sort();
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// Full throttle and off it, where the fuel left in the pipe goes off: every time there is
/// something to hear, and none of it is too much.
#[test]
fn an_overrun_pops_and_does_not_clip() {
    for name in ["v8_muscle", "motorbike_vtwin"] {
        let sound = game_sounds::find(name).unwrap();
        for seed in 1..9 {
            let lift = |pops: f32| {
                let revs = vec![(0.0, 1.0), (1.0, 1.0), (2.3, 0.0)];
                let foot = vec![(0.0, 1.0), (1.0, 1.0), (1.1, 0.0)];
                let courses = [revs, foot, vec![], vec![(0.0, pops)]];
                let hit = Hit {
                    at: 0.0,
                    held: 9.0,
                    velocity: 1.0,
                    note: sound.note,
                };
                let mut player = Player::new(sound.patch, seed).expect(name);
                player.play(2.5, &[hit], &courses)[(1.1 * RATE) as usize..].to_vec()
            };
            let (none, all) = (lift(0.0), lift(1.0));
            // From 1.4 kHz on, as the motor itself is below, and once its last strong strokes
            // are over.
            let highs = |x: &Sound| {
                let power = octaves(&x[(0.15 * RATE) as usize..]);
                db(power[5..].iter().map(|x| 10f64.powf(0.1 * x)).sum::<f64>())
            };
            let more = highs(&all) - highs(&none);
            assert!(more > 3.0, "{name}, {seed}: its pops do {more:.1} dB");
            assert!(peak(&all) < 1.0, "{name}, {seed}: {:.2}", peak(&all));
        }
    }
}

/// What is over so many Hz of a sound.
fn over(x: &Sound, hz: f32) -> Vec<f32> {
    let fall = (-(std::f32::consts::TAU) * hz / RATE).exp();
    let mut low = [0.0f32; 3];
    let high = |mut x: f32| {
        for low in &mut low {
            *low += (1.0 - fall) * (x - *low);
            x -= *low;
        }
        x
    };
    mono(x).into_iter().map(high).collect()
}

/// How far the highs stand out of their own mean within 20 ms, in dB. Roars on a tape have 11
/// to 14 of it. More is one hard stroke among weak ones, which is heard as clipping.
fn needles(x: &Sound) -> f64 {
    let (mut both, mut all) = (0.0, 0.0);
    for x in over(x, 4_000.0).chunks_exact(960) {
        let power = x.iter().map(|x| (x * x) as f64).sum::<f64>();
        let most = x.iter().fold(0.0f32, |a, x| a.max(x.abs())) as f64;
        both += power * db((most * most * x.len() as f64 / power.max(1e-12)).max(1e-12));
        all += power;
    }
    both / all.max(1e-12)
}

/// How much of a sound over 1.4 kHz is there again within 30 ms, 1 all of it: a voice or an
/// engine's strokes. Noise has 0.15 of it by chance.
fn own_highs(x: &Sound) -> f64 {
    let highs = over(x, 1_400.0);
    const N: usize = 1_800;
    const LAG: usize = 1_440;
    let (mut both, mut all) = (0.0, 0.0);
    for x in highs.chunks_exact(N + LAG).step_by(4) {
        let power = |x: &[f32]| x.iter().map(|x| (x * x) as f64).sum::<f64>();
        let own = power(&x[..N]);
        let like = |lag: usize| {
            let other = &x[lag..lag + N];
            let sum: f32 = x[..N].iter().zip(other).map(|(a, b)| a * b).sum();
            sum as f64 / (own * power(other)).sqrt().max(1e-12)
        };
        // (From 4 ms on: what is nearer is only how dull it is.)
        both += own * (192..LAG).map(like).fold(0.0, f64::max);
        all += own;
    }
    both / all.max(1e-12)
}

/// A big beast and an engine have weight, a middle and highs, and the highs are their own: no
/// hiss that lies over them, and no box that they come out of.
#[test]
fn roars_and_engines_are_neither_hissy_nor_dull() {
    let mut wrong = String::new();
    // At least so much under 180 Hz, from 700 Hz, and from 2.8 kHz; at most so much from
    // 11 kHz, all in dB of the whole; and at least so much of the highs its own.
    for (name, [low, middle, high, top, own]) in [
        ("dragon_roar", [-13.0, -7.0, -14.0, -22.0, 0.48]),
        ("lion_roar", [-13.0, -7.0, -15.0, -22.0, 0.42]),
        ("bear_growl", [-13.0, -8.0, -15.0, -22.0, 0.44]),
        ("ogre_grunt", [-13.0, -9.0, -15.0, -22.0, 0.34]),
        ("zombie_moan", [-10.0, -12.0, -15.0, -22.0, 0.36]),
        ("giant_asleep", [-10.0, -16.0, -23.0, -30.0, 0.3]),
        ("v8_muscle", [-10.0, -9.0, -19.0, -22.0, 0.22]),
        ("motorbike_vtwin", [-6.0, -13.0, -19.0, -22.0, 0.12]),
        ("diesel_truck", [-6.0, -15.0, -20.0, -22.0, 0.18]),
    ] {
        let sound = game_sounds::find(name).unwrap();
        let (seconds, held) = listen(sound);
        let sound = strike(sound, 1.0, held, seconds, at_rest(sound));
        let power = octaves(&sound);
        let sum = |x: &[f64]| db(x.iter().map(|x| 10f64.powf(0.1 * x)).sum::<f64>());
        let part = |x: &[f64]| sum(x) - sum(&power);
        // (The octaves begin at 44 Hz.)
        for (what, is, least) in [
            ("weight", part(&power[..2]), low),
            ("middle", part(&power[4..6]), middle),
            ("highs", part(&power[6..8]), high),
        ] {
            if is < least {
                wrong += &format!("{name} has no {what}: {is:.1} dB\n");
            }
        }
        // What is cut off at every stroke crackles all the time.
        let both = mono(&sound);
        let loudest = both.chunks_exact(2_400).map(|x| {
            let power = x.iter().map(|x| (x * x) as f64).sum::<f64>();
            power / x.len() as f64
        });
        let crest = 2.0 * db(peak(&sound) as f64) - db(loudest.fold(0.0, f64::max));
        if crest < 10.0 {
            wrong += &format!("{name} is clipped: its peaks are {crest:.1} dB over it\n");
        }
        let needle = needles(&sound);
        if needle > 17.6 {
            wrong += &format!("{name} crackles: its highs have needles of {needle:.1} dB\n");
        }
        let (hiss, voice) = (part(&power[8..]), own_highs(&sound));
        if hiss > top || voice < own {
            wrong += &format!("{name} hisses: {hiss:.1} dB, {voice:.2} its own\n");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// The rulers themselves: a level cut by a tenth from one sample to the next, and a
/// noise that comes round, are found out.
#[test]
fn clicks_and_loops_are_found() {
    for name in ["force_field", "ship_horn", "menu_confirm", "artillery"] {
        let mut heard = jumping(game_sounds::find(name).unwrap(), None, 7);
        let alone = jumps_heard(&heard);
        for (block, frames) in heard.chunks_mut(BLOCK).enumerate() {
            let cut = |up: bool| if up { 0.9 } else { 1.0 };
            let (before, after) = frames.split_at_mut(BLOCK / 2);
            let last = cut(is_up(block.max(1) - 1));
            before.iter_mut().flatten().for_each(|x| *x *= last);
            let next = cut(is_up(block));
            after.iter_mut().flatten().for_each(|x| *x *= next);
        }
        let click = jumps_heard(&heard) - alone;
        assert!(click > 2.0, "{name}: {click:.1} dB");
    }
    let rain = game_sounds::find("rain").unwrap();
    let mut heard = strike(rain, 1.0, 9.0, 9.0, at_rest(rain));
    let second = RATE as usize;
    heard.copy_within(second..2 * second, 6 * second + 100);
    assert!(repeats(&heard[second..]) > 0.95);
}

#[test]
fn the_table_is_in_order() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/game_sounds");
    let files = std::fs::read_dir(folder).unwrap();
    let mut files: Vec<String> = files
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    let mut names: Vec<String> = GAME_SOUNDS
        .iter()
        .map(|s| format!("{}.json", s.name))
        .collect();
    names.sort();
    assert_eq!(files, names);
    for sound in GAME_SOUNDS {
        let name = sound.name;
        assert!(
            name.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "{name}"
        );
        assert_eq!(game_sounds::find(name), Some(sound));
        let doc = PatchDoc::from_json(sound.patch).expect(name);
        assert_eq!(doc.name(), sound.title);
        assert!(doc.validate().is_empty(), "{name}: {:?}", doc.validate());
        // What is named is wired, and what is wired is named.
        let value = doc.value();
        let routes = value["synthState"]["macros"]["routes"].as_array();
        let mut wired: Vec<usize> = (routes.into_iter().flatten())
            .map(|route| route["macroIndex"].as_u64().expect(name) as usize)
            .collect();
        wired.sort();
        wired.dedup();
        assert_eq!(wired, macros_of(sound), "{name}");
    }
    assert_eq!(game_sounds::find("silence"), None);
}

#[test]
fn the_patches_are_what_the_example_writes() {
    for (name, json) in patches::all() {
        let sound = game_sounds::find(name).unwrap();
        let same = sound.patch == json;
        assert!(
            same,
            "{name}: cargo run --release -p cubed-dsp --example game_sounds -- patches"
        );
    }
}
