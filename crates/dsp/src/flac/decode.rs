//! Reading a FLAC file.

use super::bits::{crc16, crc8, Reader, Short};
use super::{Sound, MAX_BLOCK};

/// The most coefficients of a predictor.
const MAX_ORDER: usize = 32;

fn damaged(what: &str) -> String {
    format!("the FLAC file is damaged ({what})")
}

impl From<Short> for String {
    fn from(_: Short) -> String {
        damaged("it is cut short")
    }
}

/// What the start of a file says of the sound.
struct Info {
    channels: u8,
    rate: u32,
    /// 0: it does not say.
    frames: u64,
}

/// Reads the blocks before the sound. Returns what they say and where the sound begins.
fn read_info(bytes: &[u8]) -> Result<(Info, usize), String> {
    if !bytes.starts_with(b"fLaC") {
        return Err("this is no FLAC file".to_owned());
    }
    let mut info = None;
    let mut at = 4;
    loop {
        let head = bytes.get(at..at + 4).ok_or(Short)?;
        let length = u32::from_be_bytes([0, head[1], head[2], head[3]]) as usize;
        let body = bytes.get(at + 4..at + 4 + length).ok_or(Short)?;
        if head[0] & 0x7F == 0 && info.is_none() {
            info = Some(read_stream(body)?);
        }
        at += 4 + length;
        if head[0] & 0x80 != 0 {
            break;
        }
    }
    let info = info.ok_or_else(|| damaged("it does not say what it holds"))?;
    Ok((info, at))
}

fn read_stream(body: &[u8]) -> Result<Info, String> {
    let mut r = Reader::new(body);
    // (The sizes of blocks and frames: every one of them says its own.)
    for n in [16, 16, 24, 24] {
        r.get(n)?;
    }
    let rate = r.get(20)?;
    let channels = r.get(3)? as u8 + 1;
    let bits = r.get(5)? + 1;
    let frames = ((r.get(4)? as u64) << 32) | r.get(32)? as u64;
    if channels > 2 {
        return Err(format!(
            "the FLAC file has {channels} channels; 1 or 2 are read here"
        ));
    }
    if bits != 16 {
        return Err(format!(
            "the FLAC file has {bits} bits a sample; 16 are read here"
        ));
    }
    Ok(Info {
        channels,
        rate,
        frames,
    })
}

/// How the two channels of a frame are coded.
#[derive(Clone, Copy, PartialEq)]
enum Pair {
    AsTheyAre,
    LeftSide,
    SideRight,
    MidSide,
}

/// What a frame's header says: its frames, and how its channels are coded.
fn read_head(r: &mut Reader, bytes: &[u8], channels: u8) -> Result<(usize, Pair), String> {
    let bad = || damaged("a frame does not start where it should");
    // (The bit after the sync code must be 0, the next says how blocks are numbered.)
    if r.get(15)? != 0b111_1111_1111_1100 {
        return Err(bad());
    }
    r.get(1)?;
    let (size, rate) = (r.get(4)?, r.get(4)?);
    let (layout, bits, reserved) = (r.get(4)?, r.get(3)?, r.get(1)?);
    // The number of the frame, or of its first sample, in the way of UTF-8.
    let first = r.get(8)?;
    let more = match first {
        0..=0x7F => 0,
        0xC0..=0xFE => (first as u8).leading_ones() - 1,
        _ => return Err(bad()),
    };
    for _ in 0..more {
        if r.get(8)? >> 6 != 0b10 {
            return Err(bad());
        }
    }
    let size = match size {
        0 => return Err(bad()),
        1 => 192,
        2..=5 => 576 << (size - 2),
        6 => r.get(8)? as usize + 1,
        7 => r.get(16)? as usize + 1,
        _ => 256 << (size - 8),
    };
    match rate {
        12 => r.get(8)?,
        13 | 14 => r.get(16)?,
        15 => return Err(bad()),
        _ => 0,
    };
    let end = r.place();
    if r.get(8)? != crc8(&bytes[..end]) as u32 {
        return Err(damaged("the checksum of a frame's header"));
    }
    let (count, pair) = match layout {
        0..=7 => (layout + 1, Pair::AsTheyAre),
        8 => (2, Pair::LeftSide),
        9 => (2, Pair::SideRight),
        10 => (2, Pair::MidSide),
        _ => (0, Pair::AsTheyAre),
    };
    if reserved != 0 || count != channels as u32 || !matches!(bits, 0 | 4) {
        return Err(damaged("a frame is of another kind than the file"));
    }
    Ok((size, pair))
}

/// What prediction left over of the samples from `order` on.
fn read_residual(r: &mut Reader, order: usize, out: &mut [i32]) -> Result<(), String> {
    let width = match r.get(2)? {
        0 => 4,
        1 => 5,
        _ => return Err(damaged("a code that does not exist")),
    };
    let parts = 1usize << r.get(4)?;
    let each = out.len() / parts;
    if each * parts != out.len() || each < order {
        return Err(damaged("the parts of a block do not add up"));
    }
    for part in 0..parts {
        let from = if part == 0 { order } else { part * each };
        let k = r.get(width)?;
        let out = &mut out[from..(part + 1) * each];
        if k == (1 << width) - 1 {
            // As they are, in so many bits.
            let bits = r.get(5)?;
            for v in out {
                *v = r.get_signed(bits)?;
            }
        } else {
            for v in out {
                let u = r.rice(k)?;
                *v = (u >> 1) as i32 ^ -((u & 1) as i32);
            }
        }
    }
    Ok(())
}

/// Adds to every sample from the `N`th on what `predict` makes of the `N` before it, the
/// farthest first.
#[inline(always)]
fn undo<const N: usize>(x: &mut [i32], predict: impl Fn(&[i32; N]) -> i32) {
    let mut past = [0; N];
    let start = N.min(x.len());
    past[..start].copy_from_slice(&x[..start]);
    for v in &mut x[start..] {
        *v = v.wrapping_add(predict(&past));
        past.copy_within(1.., 0);
        past[N - 1] = *v;
    }
}

/// Puts back what a polynomial predicts.
fn undo_fixed(order: usize, x: &mut [i32]) {
    let times = i32::wrapping_mul;
    match order {
        1 => undo::<1>(x, |p| p[0]),
        2 => undo::<2>(x, |p| times(2, p[1]).wrapping_sub(p[0])),
        3 => undo::<3>(x, |p| times(3, p[2].wrapping_sub(p[1])).wrapping_add(p[0])),
        4 => undo::<4>(x, |p| {
            let near = times(4, p[3].wrapping_add(p[1]));
            near.wrapping_sub(times(6, p[2])).wrapping_sub(p[0])
        }),
        _ => {}
    }
}

/// Puts back what coefficients predict, those of the farthest sample first. The sums fit in 32
/// bits.
fn undo_short<const N: usize>(q: &[i32], shift: u32, x: &mut [i32]) {
    let Ok(q) = <&[i32; N]>::try_from(q) else {
        return;
    };
    for i in N..x.len() {
        let (past, now) = x.split_at_mut(i);
        let sum = q
            .iter()
            .zip(&past[i - N..])
            .fold(0i32, |sum, (q, p)| sum.wrapping_add(q.wrapping_mul(*p)));
        now[0] = now[0].wrapping_add(sum >> shift);
    }
}

/// As [`undo_short`], for any number of coefficients and samples of `bits` bits.
fn undo_lpc(q: &[i32], shift: u32, bits: u32, x: &mut [i32]) {
    let order = q.len();
    let most = q.iter().map(|q| q.unsigned_abs() as u64).sum::<u64>() << (bits - 1);
    if most <= i32::MAX as u64 {
        macro_rules! by_order {
            ($($n:literal)*) => {
                match order {
                    $($n => return undo_short::<$n>(q, shift, x),)*
                    _ => {}
                }
            };
        }
        by_order!(1 2 3 4 5 6 7 8 9 10 11 12);
    }
    for i in order..x.len() {
        let past = &x[i - order..i];
        let sum: i64 = q.iter().zip(past).map(|(q, p)| *q as i64 * *p as i64).sum();
        x[i] = x[i].wrapping_add((sum >> shift) as i32);
    }
}

/// One channel of a frame, `bits` a sample.
fn read_channel(r: &mut Reader, bits: u32, x: &mut [i32]) -> Result<(), String> {
    let unknown = || damaged("a channel of no kind that exists");
    let kind = r.get(8)?;
    let wasted = if kind & 1 != 0 {
        r.zeros()?.saturating_add(1)
    } else {
        0
    };
    if kind >> 7 != 0 || wasted >= bits {
        return Err(unknown());
    }
    let bits = bits - wasted;
    let start = |r: &mut Reader, order: usize, x: &mut [i32]| -> Result<(), String> {
        let first = x
            .get_mut(..order)
            .ok_or_else(|| damaged("a block is shorter than its start"))?;
        for v in first {
            *v = r.get_signed(bits)?;
        }
        Ok(())
    };
    match (kind >> 1) as usize {
        0 => {
            let value = r.get_signed(bits)?;
            x.fill(value);
        }
        1 => start(r, x.len(), x)?,
        kind @ 8..=12 => {
            let order = kind - 8;
            start(r, order, x)?;
            read_residual(r, order, x)?;
            undo_fixed(order, x);
        }
        kind @ 32..=63 => {
            let order = kind - 31;
            start(r, order, x)?;
            let precision = r.get(4)? + 1;
            let shift = r.get_signed(5)?;
            if precision == 16 || shift < 0 {
                return Err(damaged("a predictor that does not exist"));
            }
            let mut q = [0i32; MAX_ORDER];
            for q in q[..order].iter_mut().rev() {
                *q = r.get_signed(precision)?;
            }
            read_residual(r, order, x)?;
            undo_lpc(&q[..order], shift as u32, bits, x);
        }
        _ => return Err(unknown()),
    }
    if wasted > 0 {
        x.iter_mut().for_each(|v| *v = v.wrapping_shl(wasted));
    }
    Ok(())
}

/// Undoes the coding of the channels of a frame and puts its samples behind the others.
fn join(planes: &[Vec<i32>], pair: Pair, out: &mut Vec<i16>) -> Result<(), String> {
    let mut wide = 0;
    let mut fit = |v: i32| {
        wide |= v ^ v as i16 as i32;
        v as i16
    };
    match planes {
        [a, b] => out.extend(a.iter().zip(b).flat_map(|(&a, &b)| {
            let (left, right) = match pair {
                Pair::AsTheyAre => (a, b),
                Pair::LeftSide => (a, a.wrapping_sub(b)),
                Pair::SideRight => (a.wrapping_add(b), b),
                Pair::MidSide => {
                    let sum = a.wrapping_shl(1) | (b & 1);
                    (sum.wrapping_add(b) >> 1, sum.wrapping_sub(b) >> 1)
                }
            };
            [fit(left), fit(right)]
        })),
        _ => out.extend(planes.iter().flatten().map(|&v| fit(v))),
    }
    if wide != 0 {
        return Err(damaged("a sample of more than 16 bits"));
    }
    Ok(())
}

/// Reads a FLAC file of 16 bits a sample and 1 or 2 channels, up to `max_frames` frames: more
/// are an error, before they are read.
pub fn decode(bytes: &[u8], max_frames: usize) -> Result<Sound, String> {
    let (info, start) = read_info(bytes)?;
    let too_long = || format!("the FLAC file is longer than {max_frames} frames");
    if info.frames > max_frames as u64 {
        return Err(too_long());
    }
    // More than it says are as wrong as fewer.
    let most = match info.frames {
        0 => max_frames,
        n => n as usize,
    };
    let count = info.channels as usize;
    // (What it says is no reason to take the memory at once: real sound has a byte for every
    // four samples or more, silence comes to more as it is read.)
    let likely = most.min((bytes.len() - start).saturating_mul(4) / count + MAX_BLOCK);
    let mut samples: Vec<i16> = Vec::with_capacity(likely * count);
    let mut planes = vec![Vec::new(); count];
    let mut at = start;
    while at < bytes.len() {
        // (What follows the last frame, a tag of another program, is no sound.)
        if info.frames != 0 && samples.len() == most * count {
            break;
        }
        let frame = &bytes[at..];
        let mut r = Reader::new(frame);
        let (size, pair) = read_head(&mut r, frame, info.channels)?;
        if size > most - samples.len() / count {
            return Err(match info.frames {
                0 => too_long(),
                _ => damaged("it is longer than it says"),
            });
        }
        for (c, plane) in planes.iter_mut().enumerate() {
            plane.resize(size, 0);
            let side = matches!(
                (pair, c),
                (Pair::LeftSide | Pair::MidSide, 1) | (Pair::SideRight, 0)
            );
            read_channel(&mut r, 16 + side as u32, plane)?;
        }
        r.align();
        let end = r.place();
        if r.get(16)? != crc16(&frame[..end]) as u32 {
            return Err(damaged("the checksum of a frame"));
        }
        at += end + 2;
        join(&planes, pair, &mut samples)?;
    }
    if info.frames != 0 && samples.len() != most * count {
        return Err(Short.into());
    }
    Ok(Sound {
        samples,
        channels: info.channels,
        rate: info.rate,
    })
}
