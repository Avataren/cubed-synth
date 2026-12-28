//! What lengths the spaces between numbers mean.
//!
//! Somebody who types a tab gives a sixteenth so many columns, and mostly the same number in a
//! whole bar. So every way to part a bar evenly is tried, and the one is taken that the columns
//! fit best and that is the simplest music.

use crate::frac::Frac;

/// Notes of a bar that are looked at one by one; of more only the plainest parts are tried.
const MOST_NOTES: usize = 64;

/// What it costs that somebody has typed a column too many or too few.
const SLIPPED: f64 = 0.08;

/// A bar as its columns.
#[derive(Clone, Debug)]
pub(super) struct Columns {
    /// Where notes begin, from the bar's start, each more than the one before.
    pub at: Vec<usize>,
    pub width: usize,
    /// The same if every number took one column: many type as many dashes behind a `10` as behind
    /// a `9`, and all that is behind it moves on.
    pub thin: Option<(Vec<usize>, usize)>,
    /// The same if a bracket before a number is where it begins.
    pub early: Option<Vec<usize>>,
}

/// A metre that a tab can have, and how unlikely that is if nobody says so.
pub(super) const METERS: [((u16, u16), f64); 7] = [
    ((4, 4), 0.0),
    ((3, 4), 0.12),
    ((6, 8), 0.2),
    ((12, 8), 0.3),
    ((2, 4), 0.3),
    ((5, 4), 0.4),
    ((7, 8), 0.45),
];

/// What a bar's columns were read as.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Fit {
    /// Where the notes begin, in quarters from the bar's start.
    pub places: Vec<Frac>,
    /// The less the better.
    pub cost: f64,
    /// How much worse the next best reading is.
    pub apart: f64,
    /// Columns of a quarter.
    pub wide: f64,
}

/// What the other bars say.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Usual {
    /// Columns before the first note.
    pub lead: usize,
    /// Columns of a quarter, if that is known.
    pub wide: Option<f64>,
}

/// The parts of a quarter that are tried, with what they cost.
fn grids(meter: (u16, u16)) -> &'static [(i64, f64)] {
    match meter.1 {
        // Of a dotted quarter, whose eighths are its beats.
        8 => &[(2, 0.0), (4, 0.05), (8, 0.3)],
        _ => &[
            (1, 0.0),
            (2, 0.0),
            (4, 0.05),
            (3, 0.12),
            (8, 0.3),
            (6, 0.35),
            (12, 0.5),
        ],
    }
}

/// How odd it is that a note begins at a place.
fn odd(place: Frac, meter: (u16, u16)) -> f64 {
    let quarter = place.numerator().rem_euclid(place.denominator());
    match (place.denominator(), meter.1) {
        (1, _) => 0.0,
        (2, 8) => 0.0,
        (2, _) => 0.04,
        (4, _) if quarter % 2 == 1 => 0.1,
        (3, _) => 0.16,
        (6, _) => 0.3,
        _ => 0.35,
    }
}

/// The same for all notes of a bar. One off the eighths with no sixteenth beside it is odder, and
/// so is one among triplets with no triplet's eighth.
fn oddness(places: &[Frac], meter: (u16, u16)) -> f64 {
    let half = Frac::new(1, 2);
    let near = |a: Option<&Frac>, b: Option<&Frac>| match (a, b) {
        (Some(a), Some(b)) => *b - *a < half,
        _ => false,
    };
    let each = places.iter().enumerate().map(|(i, place)| {
        let before = i.checked_sub(1).and_then(|i| places.get(i));
        let alone = matches!(place.denominator(), 3 | 4)
            && !near(before, Some(place))
            && !near(Some(place), places.get(i + 1));
        odd(*place, meter) + if alone { 0.15 } else { 0.0 }
    });
    each.sum::<f64>() / places.len().max(1) as f64
}

/// Reads a bar in a metre. None: it has more notes than the metre has places.
pub(super) fn fit(bar: &Columns, meter: (u16, u16), usual: Usual) -> Option<Fit> {
    if bar.at.is_empty() {
        return Some(Fit {
            places: Vec::new(),
            cost: 0.0,
            apart: 1.0,
            wide: 0.0,
        });
    }
    let mut found: Vec<Fit> = Vec::new();
    try_all(&bar.at, bar.width, 0.0, meter, usual, &mut found);
    if let Some((at, width)) = &bar.thin {
        try_all(at, *width, 0.03, meter, usual, &mut found);
    }
    if let Some(at) = &bar.early {
        try_all(at, bar.width, 0.01, meter, usual, &mut found);
    }
    let best = (0..found.len()).min_by(|a, b| found[*a].cost.total_cmp(&found[*b].cost))?;
    let mut best = found.swap_remove(best);
    let next = found.iter().map(|f| f.cost).min_by(f64::total_cmp);
    best.apart = next.map_or(1.0, |n| n - best.cost);
    Some(best)
}

/// What it costs that a bar begins with a rest up to a place: a short one is rare, and rather a
/// first note that stands a little in.
fn rest(place: Frac) -> f64 {
    match place.to_f64() {
        0.0 => 0.0,
        x if x < 0.45 => 0.3,
        x if x < 0.95 => 0.12,
        _ => 0.06,
    }
}

/// Tries every even part of a bar, from every first column.
fn try_all(
    at: &[usize],
    width: usize,
    more: f64,
    meter: (u16, u16),
    usual: Usual,
    found: &mut Vec<Fit>,
) {
    let (first, count) = (at[0], at.len());
    let quarters = Frac::new(4 * meter.0 as i64, meter.1.max(1) as i64);
    let width = width as f64;
    // (With so many notes there is little to choose.)
    let many = count > MOST_NOTES;
    let leads: Vec<usize> = match many {
        true => vec![first],
        false => (0..=3.min(first))
            .chain((first > 3).then_some(first))
            .collect(),
    };
    for (parts, plain) in grids(meter) {
        let slots = quarters * Frac::whole(*parts);
        if slots.denominator() != 1 || (slots.numerator() as usize) < count {
            continue;
        }
        let slots = slots.numerator();
        for lead in &leads {
            let room = width - *lead as f64;
            let even = room / slots as f64;
            let whole = [even.floor(), even.ceil(), even.floor() + 0.5];
            for (i, wide) in [even].into_iter().chain(whole).enumerate() {
                let same = i > 0 && (wide - even).abs() < 1e-9;
                if wide < 0.99 || same || (many && i > 0) {
                    continue;
                }
                let beat = wide * *parts as f64;
                let end = 0.5 * (room - wide * slots as f64).abs() / beat;
                let whole = place(at, *lead, wide, slots).map(|(p, off)| (p, 3.0 * off + end));
                // (A column too many somewhere moves all behind it.)
                let steps = match i > 0 && !many {
                    true => step(at, *lead, wide, slots, width),
                    false => None,
                };
                let steps = steps.map(|(p, off)| (p, 3.0 * off + SLIPPED));
                for (places, off) in whole.into_iter().chain(steps) {
                    let places = places.iter().map(|p| Frac::new(*p, *parts));
                    let places: Vec<Frac> = places.collect();
                    let odd = oddness(&places, meter);
                    let begins = lead.abs_diff(usual.lead) as f64 * 0.04 + rest(places[0]);
                    let other = usual.wide.map_or(0.0, |w| 0.25 * (beat / w).log2().abs());
                    let cost = more + plain + off + odd + begins + other;
                    match found.iter_mut().find(|f| f.places == places) {
                        Some(f) if f.cost <= cost => {}
                        Some(f) => (f.cost, f.wide) = (cost, beat),
                        None => found.push(Fit {
                            places,
                            cost,
                            apart: 1.0,
                            wide: beat,
                        }),
                    }
                }
            }
        }
    }
}

/// The slots of the columns, and how far they are off them in parts of a slot. None: two would
/// be in one, or one past the last.
fn place(at: &[usize], lead: usize, wide: f64, slots: i64) -> Option<(Vec<i64>, f64)> {
    let mut out: Vec<i64> = Vec::with_capacity(at.len());
    let mut off = 0.0;
    for column in at {
        let there = (*column as f64 - lead as f64) / wide;
        let slot = there.round();
        off += (there - slot).abs();
        let slot = slot as i64;
        if slot < 0 || slot >= slots || out.last().is_some_and(|l| *l >= slot) {
            return None;
        }
        out.push(slot);
    }
    Some((out, off / at.len() as f64))
}

/// The same by the steps from each to the next, with how far they and the end are off, in parts
/// of a slot for each note.
fn step(at: &[usize], lead: usize, wide: f64, slots: i64, width: f64) -> Option<(Vec<i64>, f64)> {
    let mut out: Vec<i64> = Vec::with_capacity(at.len());
    let mut off = 0.0;
    let (mut slot, mut from) = (0i64, lead as f64);
    let ends = at.iter().map(|at| *at as f64).chain([width]);
    for (i, to) in ends.enumerate() {
        let there = (to - from) / wide;
        // (Only the first may stand where the bar begins.)
        let steps = there.round().max(if i == 0 { 0.0 } else { 1.0 });
        off += (there - steps).abs();
        slot += steps as i64;
        from = to;
        out.push(slot);
    }
    let end = out.pop()?;
    (end == slots).then_some((out, off / at.len() as f64))
}

/// Notes that no reading fits: each as long as the others.
pub(super) fn evenly(count: usize, quarters: Frac) -> Vec<Frac> {
    let quarter = [1i64, 2, 3, 4, 6, 8, 12, 16, 24, 32].into_iter();
    let mut grids = quarter.map(|parts| (parts, quarters * Frac::whole(parts)));
    let fits =
        grids.find(|(_, slots)| slots.denominator() == 1 && slots.numerator() >= count as i64);
    match fits {
        Some((parts, _)) => (0..count as i64).map(|i| Frac::new(i, parts)).collect(),
        None => (0..count as i64)
            .map(|i| quarters * Frac::new(i, count.max(1) as i64))
            .collect(),
    }
}

/// What it says of a metre that its quarters are so wide: most who type tabs give a sixteenth one
/// column, two or four, some three, and an eighth three.
pub(super) fn unusual(wide: f64) -> f64 {
    const KNOWN: [(f64, f64); 6] = [
        (4.0, 0.0),
        (8.0, 0.0),
        (16.0, 0.0),
        (12.0, 0.04),
        (6.0, 0.1),
        (32.0, 0.04),
    ];
    let far = |(known, cost): (f64, f64)| cost + 0.4 * (wide.max(1.0) / known).log2().abs();
    KNOWN.map(far).into_iter().fold(0.15, f64::min)
}

/// What most bars have before their first note.
pub(super) fn usual_lead(bars: &[Columns]) -> usize {
    let mut counts = [0usize; 4];
    for bar in bars {
        if let Some(count) = bar.at.first().and_then(|first| counts.get_mut(*first)) {
            *count += 1;
        }
    }
    let most = (0..counts.len()).max_by_key(|i| (counts[*i], std::cmp::Reverse(*i)));
    most.filter(|i| counts[*i] > 0).unwrap_or(1)
}

/// The columns that most bars give a quarter, of those that are read well.
pub(super) fn usual_width(fits: &[Option<Fit>]) -> Option<f64> {
    let good = fits
        .iter()
        .flatten()
        .filter(|f| f.places.len() > 1 && f.cost < 0.3);
    let mut wide: Vec<f64> = good.map(|f| f.wide).collect();
    if wide.len() < 2 {
        return None;
    }
    wide.sort_by(f64::total_cmp);
    Some(wide[wide.len() / 2])
}

/// How sure a reading is, 0-1.
pub(super) fn sure(fit: &Fit) -> f32 {
    if fit.places.is_empty() {
        return 1.0;
    }
    let near = (-1.6 * fit.cost).exp();
    let apart = (fit.apart * 8.0).clamp(0.0, 1.0);
    (near * (0.55 + 0.4 * apart)).clamp(0.05, 0.95) as f32
}
