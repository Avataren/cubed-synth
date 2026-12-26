//! Where the sound of recordings is kept: sixteen bits a sample and a scale for each block,
//! in pages that are taken once and handed round.
//!
//! A block of a sound whose sides are equal takes one [`Slot`], any other two. The rounding
//! error lies 98 dB under the peak of its own block, so a tail that dies away is kept as
//! exactly as the stroke before it.

use crate::midi::BLOCK;

/// Slots of a page. A recording wastes half a page on average, 2 KB.
pub(super) const PAGE: usize = 16;
/// No page, slot or take.
pub(super) const NONE: u32 = u32::MAX;
/// What a page costs, its links included.
pub(super) const PAGE_BYTES: usize = PAGE * size_of::<Slot>() + size_of::<Links>();
/// The largest sample a slot holds, before its scale.
const FULL: f32 = 32767.0;
/// The levels a loop of peaks keeps apart, so that it becomes vector code.
const LANES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Both,
    /// The right side is in the next slot.
    Left,
    Right,
}

#[derive(Clone, Debug)]
struct Slot {
    scale: f32,
    side: Side,
    x: [i16; BLOCK],
}

#[derive(Clone, Copy, Debug)]
struct Links {
    next: u32,
    before: u32,
}

/// The slots of one recording.
#[derive(Clone, Copy, Debug)]
pub(super) struct Reel {
    first: u32,
    last: u32,
    /// Slots used of the last page.
    used: u32,
    pub pages: u32,
}

impl Reel {
    pub(super) const EMPTY: Reel = Reel {
        first: NONE,
        last: NONE,
        used: PAGE as u32,
        pages: 0,
    };

    /// The slot of the first block.
    pub(super) fn start(&self) -> u32 {
        match self.first {
            NONE => NONE,
            page => page * PAGE as u32,
        }
    }
}

/// Why a block was not kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refused {
    /// There is no free page.
    Full,
    /// It holds something that is not a number.
    Broken,
}

pub(super) struct Store {
    slots: Vec<Slot>,
    links: Vec<Links>,
    free: u32,
    free_pages: usize,
}

impl Store {
    /// Takes the memory and writes to all of it, so that no page of it is first touched while
    /// a song plays. Allocates: off the audio thread.
    pub(super) fn new(pages: usize) -> Store {
        let slot = Slot {
            // Not zeros: those the system would hand out untouched.
            scale: 1.0,
            side: Side::Both,
            x: [0; BLOCK],
        };
        let link = |page: usize| Links {
            next: if page + 1 < pages {
                page as u32 + 1
            } else {
                NONE
            },
            before: NONE,
        };
        Store {
            slots: vec![slot; pages * PAGE],
            links: (0..pages).map(link).collect(),
            free: if pages > 0 { 0 } else { NONE },
            free_pages: pages,
        }
    }

    pub(super) fn free_pages(&self) -> usize {
        self.free_pages
    }

    fn page(&mut self, reel: &mut Reel) -> bool {
        let page = self.free;
        if page == NONE {
            return false;
        }
        self.free = self.links[page as usize].next;
        self.free_pages -= 1;
        self.links[page as usize] = Links {
            next: NONE,
            before: reel.last,
        };
        match reel.last {
            NONE => reel.first = page,
            last => self.links[last as usize].next = page,
        }
        reel.last = page;
        reel.used = 0;
        reel.pages += 1;
        true
    }

    fn put(&mut self, reel: &mut Reel, side: Side, x: &[f32], top: f32) -> u32 {
        let at = reel.last * PAGE as u32 + reel.used;
        reel.used += 1;
        let slot = &mut self.slots[at as usize];
        slot.side = side;
        slot.scale = top / FULL;
        let louder = if top > 0.0 { FULL / top } else { 0.0 };
        for (to, x) in slot.x.iter_mut().zip(x) {
            // Adding this leaves the nearest whole number in the low bits, without the
            // conversion that a processor has to check for numbers too large.
            const SHIFT: f32 = 12_582_912.0;
            *to = (x * louder + SHIFT).to_bits().wrapping_sub(SHIFT.to_bits()) as i16;
        }
        at
    }

    /// Adds a block to a recording: the slot it is in, and its peak.
    pub(super) fn push(
        &mut self,
        reel: &mut Reel,
        left: &[f32; BLOCK],
        right: &[f32; BLOCK],
    ) -> Result<(u32, f32), Refused> {
        let (a, b, equal) = look(left, right);
        // (Not a number is not under it either.)
        if !(a < 1e6 && b < 1e6) {
            return Err(Refused::Broken);
        }
        let room = PAGE - reel.used as usize;
        let wanted = if equal { 1 } else { 2 };
        if room < wanted && self.free_pages == 0 {
            return Err(Refused::Full);
        }
        if room == 0 {
            self.page(reel);
        }
        if equal {
            return Ok((self.put(reel, Side::Both, left, a), a));
        }
        let at = self.put(reel, Side::Left, left, a);
        if reel.used as usize == PAGE {
            self.page(reel);
        }
        self.put(reel, Side::Right, right, b);
        Ok((at, if a > b { a } else { b }))
    }

    /// Gives a recording's pages back.
    pub(super) fn clear(&mut self, reel: &mut Reel) {
        if reel.first != NONE {
            self.links[reel.last as usize].next = self.free;
            self.free = reel.first;
            self.free_pages += reel.pages as usize;
        }
        *reel = Reel::EMPTY;
    }

    /// Makes a recording as short as it was, and gives back the pages it has had since.
    pub(super) fn cut(&mut self, reel: &mut Reel, was: &Reel) {
        if reel.last != was.last {
            let more = std::mem::replace(&mut self.links[was.last as usize].next, NONE);
            self.links[reel.last as usize].next = std::mem::replace(&mut self.free, more);
            self.free_pages += (reel.pages - was.pages) as usize;
        }
        *reel = *was;
    }

    fn after(&self, slot: u32) -> u32 {
        let next = slot + 1;
        if !next.is_multiple_of(PAGE as u32) {
            return next;
        }
        match self.links[(slot / PAGE as u32) as usize].next {
            NONE => NONE,
            page => page * PAGE as u32,
        }
    }

    fn before(&self, slot: u32) -> u32 {
        if !slot.is_multiple_of(PAGE as u32) {
            return slot - 1;
        }
        match self.links[(slot / PAGE as u32) as usize].before {
            NONE => NONE,
            page => page * PAGE as u32 + PAGE as u32 - 1,
        }
    }

    /// The slot of the block after; one past the last is another recording's or none, so the
    /// caller counts.
    pub(super) fn next_block(&self, slot: u32) -> u32 {
        match self.slots[slot as usize].side {
            Side::Left => match self.after(slot) {
                NONE => NONE,
                right => self.after(right),
            },
            _ => self.after(slot),
        }
    }

    pub(super) fn block_before(&self, slot: u32) -> u32 {
        match self.before(slot) {
            NONE => NONE,
            left if self.slots[left as usize].side == Side::Right => self.before(left),
            before => before,
        }
    }

    /// The slot of a recording's last block.
    pub(super) fn end(&self, reel: &Reel) -> u32 {
        let last = reel.last * PAGE as u32 + reel.used - 1;
        match self.slots[last as usize].side {
            Side::Right => self.before(last),
            _ => last,
        }
    }

    /// The peak of a block.
    pub(super) fn peak(&self, slot: u32) -> f32 {
        let left = &self.slots[slot as usize];
        let right = match left.side {
            Side::Left => self.slots[self.after(slot) as usize].scale,
            _ => 0.0,
        };
        (if left.scale > right {
            left.scale
        } else {
            right
        }) * FULL
    }

    /// Adds samples of a block from `from` on, each times its gain and all of them times `by`;
    /// returns their peak.
    pub(super) fn add(
        &self,
        slot: u32,
        from: usize,
        (gain, by): (&[f32], f32),
        left: &mut [f32],
        right: &mut [f32],
    ) -> f32 {
        let one = &self.slots[slot as usize];
        match one.side {
            Side::Left => {
                let two = &self.slots[self.after(slot) as usize];
                let a = add(&one.x[from..], one.scale * by, gain, left);
                let b = add(&two.x[from..], two.scale * by, gain, right);
                if a > b {
                    a
                } else {
                    b
                }
            }
            _ => add_both(&one.x[from..], one.scale * by, gain, left, right),
        }
    }

    /// Writes the samples of a block from `from` on.
    pub(super) fn read(&self, slot: u32, from: usize, left: &mut [f32], right: &mut [f32]) {
        let one = &self.slots[slot as usize];
        let read = |slot: &Slot, out: &mut [f32]| {
            for (out, x) in out.iter_mut().zip(&slot.x[from..]) {
                *out = *x as f32 * slot.scale;
            }
        };
        read(one, left);
        match one.side {
            Side::Left => read(&self.slots[self.after(slot) as usize], right),
            _ => right.copy_from_slice(left),
        }
    }
}

/// The peaks of the sides, and whether they are the same.
fn look(left: &[f32; BLOCK], right: &[f32; BLOCK]) -> (f32, f32, bool) {
    let (mut a, mut b) = ([0.0f32; LANES], [0.0f32; LANES]);
    let mut apart = 0u32;
    let mut broken = 0.0f32;
    let (lefts, rights) = (left.as_chunks::<LANES>().0, right.as_chunks::<LANES>().0);
    for (l, r) in lefts.iter().zip(rights) {
        for i in 0..LANES {
            a[i] = if l[i].abs() > a[i] { l[i].abs() } else { a[i] };
            b[i] = if r[i].abs() > b[i] { r[i].abs() } else { b[i] };
            apart |= l[i].to_bits() ^ r[i].to_bits();
        }
        // A comparison passes over what is no number; a product does not.
        broken += (l[0] + l[1] + l[2] + l[3] + l[4] + l[5] + l[6] + l[7]) * 0.0;
        broken += (r[0] + r[1] + r[2] + r[3] + r[4] + r[5] + r[6] + r[7]) * 0.0;
    }
    let top = |x: [f32; LANES]| x.into_iter().fold(broken, |a, b| if b > a { b } else { a });
    if broken != 0.0 {
        return (f32::NAN, f32::NAN, false);
    }
    (top(a), top(b), apart == 0)
}

fn add(x: &[i16], scale: f32, gain: &[f32], out: &mut [f32]) -> f32 {
    let n = gain.len().min(out.len()).min(x.len());
    let (xs, x) = x[..n].as_chunks::<LANES>();
    let (gains, gain) = gain[..n].as_chunks::<LANES>();
    let (outs, out) = out[..n].as_chunks_mut::<LANES>();
    let mut top = [0.0f32; LANES];
    for ((out, x), gain) in outs.iter_mut().zip(xs).zip(gains) {
        for i in 0..LANES {
            let y = x[i] as f32 * scale * gain[i];
            out[i] += y;
            top[i] = if y.abs() > top[i] { y.abs() } else { top[i] };
        }
    }
    for ((out, x), gain) in out.iter_mut().zip(x).zip(gain) {
        let y = *x as f32 * scale * gain;
        *out += y;
        top[0] = if y.abs() > top[0] { y.abs() } else { top[0] };
    }
    top.into_iter().fold(0.0, |a, b| if b > a { b } else { a })
}

fn add_both(x: &[i16], scale: f32, gain: &[f32], left: &mut [f32], right: &mut [f32]) -> f32 {
    let n = gain.len().min(left.len()).min(right.len()).min(x.len());
    let (xs, x) = x[..n].as_chunks::<LANES>();
    let (gains, gain) = gain[..n].as_chunks::<LANES>();
    let (ls, left) = left[..n].as_chunks_mut::<LANES>();
    let (rs, right) = right[..n].as_chunks_mut::<LANES>();
    let mut top = [0.0f32; LANES];
    for (((l, r), x), gain) in ls.iter_mut().zip(rs).zip(xs).zip(gains) {
        for i in 0..LANES {
            let y = x[i] as f32 * scale * gain[i];
            l[i] += y;
            r[i] += y;
            top[i] = if y.abs() > top[i] { y.abs() } else { top[i] };
        }
    }
    for (((l, r), x), gain) in left.iter_mut().zip(right).zip(x).zip(gain) {
        let y = *x as f32 * scale * gain;
        *l += y;
        *r += y;
        top[0] = if y.abs() > top[0] { y.abs() } else { top[0] };
    }
    top.into_iter().fold(0.0, |a, b| if b > a { b } else { a })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(seed: usize, scale: f32) -> [f32; BLOCK] {
        std::array::from_fn(|i| ((i * 7 + seed * 13) as f32 * 0.37).sin() * scale)
    }

    #[test]
    fn a_block_comes_back_to_a_ten_thousandth_of_its_peak() {
        let mut store = Store::new(8);
        let mut reel = Reel::EMPTY;
        let mut slots = Vec::new();
        let mut was = Vec::new();
        // Equal sides and others in turn, louder and quieter.
        let sides = |n: usize| {
            let left = block(n, 0.8f32.powi(n as i32 * 3));
            let right = if n.is_multiple_of(3) {
                left
            } else {
                block(n + 50, 0.1)
            };
            (left, right)
        };
        for n in 0..60 {
            let (left, right) = sides(n);
            slots.push(store.push(&mut reel, &left, &right).unwrap().0);
            was.push(reel);
        }
        assert_eq!(reel.pages, 7, "20 blocks of one slot and 40 of two");
        assert_eq!(store.free_pages(), 1);
        let mut slot = reel.start();
        for (n, at) in slots.iter().enumerate() {
            assert_eq!(slot, *at);
            let (left, right) = sides(n);
            let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
            store.read(slot, 0, &mut l, &mut r);
            let (mut l2, mut r2) = ([0.0; BLOCK], [0.0; BLOCK]);
            let top = store.add(
                slot,
                3,
                (&[0.25; BLOCK - 3], 2.0),
                &mut l2[3..],
                &mut r2[3..],
            );
            assert!(top <= store.peak(slot) * 0.5001 && top > store.peak(slot) * 0.4);
            for (out, half, x) in [(l, l2, left), (r, r2, right)] {
                let peak = x.iter().fold(0.0f32, |a, b| a.max(b.abs()));
                for i in 0..BLOCK {
                    assert!(
                        (out[i] - x[i]).abs() <= peak * 2e-5,
                        "{n}: {} {}",
                        out[i],
                        x[i]
                    );
                    let half = if i < 3 { x[i] * 0.5 } else { half[i] };
                    assert!((half - x[i] * 0.5).abs() <= peak * 2e-5);
                }
            }
            if n > 0 {
                assert_eq!(store.block_before(slot), slots[n - 1]);
            }
            slot = store.next_block(slot);
        }
        store.cut(&mut reel, &was[59]);
        assert_eq!((reel.pages, store.free_pages()), (7, 1));
        store.cut(&mut reel, &was[20]);
        assert_eq!(reel.pages as usize + store.free_pages(), 8);
        assert_eq!(store.end(&reel), slots[20]);
        let again = store
            .push(&mut reel, &block(1, 1.0), &block(2, 1.0))
            .unwrap();
        assert_eq!(store.next_block(slots[20]), again.0);
        assert_eq!(store.block_before(again.0), slots[20]);
        store.clear(&mut reel);
        assert_eq!(store.free_pages(), 8);
        // All of them are to be had again.
        for n in 0..8 * PAGE {
            let x = block(n, 1.0);
            store.push(&mut reel, &x, &x).unwrap();
        }
        assert_eq!((reel.pages, store.free_pages()), (8, 0));
    }

    #[test]
    fn a_full_store_refuses_and_so_does_one_offered_no_number() {
        let mut store = Store::new(1);
        let mut reel = Reel::EMPTY;
        let x = block(0, 1.0);
        for _ in 0..PAGE {
            store.push(&mut reel, &x, &x).unwrap();
        }
        assert_eq!(store.push(&mut reel, &x, &x), Err(Refused::Full));
        store.clear(&mut reel);
        for odd in [f32::NAN, f32::INFINITY, 1e9] {
            let mut y = x;
            y[77] = odd;
            assert_eq!(store.push(&mut reel, &x, &y), Err(Refused::Broken));
            assert_eq!(store.push(&mut reel, &y, &y), Err(Refused::Broken));
        }
        assert_eq!(store.free_pages(), 1);
        let silence = [0.0; BLOCK];
        let (slot, top) = store.push(&mut reel, &silence, &silence).unwrap();
        assert_eq!((top, store.peak(slot)), (0.0, 0.0));
    }
}
