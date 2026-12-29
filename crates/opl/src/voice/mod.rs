//! One voice of the chip by itself: two or four operators, two voices of two side by side, or one
//! of the drums, for a synthesizer that gives every note a chip of its own.
//!
//! What is heard is what [`Chip`](crate::Chip) makes of the same registers, to the bit (the tests
//! play both). The difference is the work: only the operators of the voice run, and an envelope is
//! looked at only where it moves. It stands still between two steps, mostly for tens or hundreds of
//! samples, and over such a stretch an operator is a phase, a waveform and a shift.
//!
//! A voice has no register addresses. [`Registers`] holds the bytes a player would write, and
//! [`Voice::set`] writes those that changed.
//!
//! An OPL2 differs from the OPL3 in more than its four waveforms ([`Model::Opl2`]): the second
//! operator hears the first one a sample late, and what leaves the chip goes through a converter
//! that keeps ten bits of a number and where they are (YM3014). Both as ymfm has them.

#[cfg(test)]
mod tests;

use std::sync::OnceLock;

use crate::chip::{cymbal_phase, hihat_phase, phase_select, snare_phase};
use crate::lfo::{self, Noise};
use crate::operator::{tone, OpRegs, Operator};
use crate::tables::{build_waveforms, WAVEFORM_LENGTH};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Model {
    #[default]
    Opl3,
    /// Four waveforms, and nothing with four operators: it plays the first two.
    Opl2,
}

/// What the chip plays in its percussion mode, on the channels 6 to 8 of an OPL2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drum {
    /// Operators 1 and 2, as a voice of two; with "both are heard" the first is not.
    Bass,
    /// Operator 1 is heard, at a phase that noise and operator 2 make: that one is the hi-hat's of
    /// the same channel, whose own sound is another drum.
    Snare,
    /// Operator 1 alone.
    Tom,
    /// Operator 1 is heard, at a phase that both make: 2 is the hi-hat's, on the other channel.
    Cymbal,
    /// Operator 1 is heard, at a phase that noise and both make: 2 is the cymbal's, on the other
    /// channel.
    HiHat,
}

/// Which of the operators there are, and what they do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    /// Operators 1 and 2.
    #[default]
    Two,
    /// All of them as one voice, in one of four ways: the connections of both channels.
    Four,
    /// 1 and 2 on one channel, 3 and 4 on another.
    Twice,
    Drum(Drum),
}

/// The bytes that a player writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registers {
    pub model: Model,
    pub shape: Shape,
    /// Each operator's registers 0x20, 0x40, 0x60, 0x80 and 0xE0.
    pub ops: [[u8; 5]; 4],
    /// Register 0xC0 of the channel of operators 1 and 2, and of that of 3 and 4: feedback in the
    /// bits 1 to 3, the connection in bit 0.
    pub channels: [u8; 2],
    /// F-number in the bits 0 to 9 and block above them, of the two channels (the registers 0xA0
    /// and 0xB0). One voice of four takes the first one's.
    pub pitch: [u16; 2],
    /// Register 0xBD: bit 7 for a deep tremolo, bit 6 for a deep vibrato.
    pub depth: u8,
    /// Register 0x08, bit 6: which bit of the F-number the envelopes go by.
    pub note_select: bool,
}

/// Which operators, by their number from 0.
type Set = u8;

impl Registers {
    /// The shape that is played: an OPL2 has no voices of four.
    pub fn plays(&self) -> Shape {
        match (self.model, self.shape) {
            (Model::Opl2, Shape::Four) => Shape::Two,
            (_, shape) => shape,
        }
    }

    /// Whether operator `op` runs.
    pub fn uses(&self, op: usize) -> bool {
        self.used() & (1 << op) != 0
    }

    /// Whether operator `op` is heard itself, and does not only bend another.
    pub fn hears(&self, op: usize) -> bool {
        self.heard() & (1 << op) != 0
    }

    fn used(&self) -> Set {
        match self.plays() {
            Shape::Two | Shape::Drum(_) => 0b0011,
            Shape::Four | Shape::Twice => 0b1111,
        }
    }

    fn heard(&self) -> Set {
        let both = |channel: usize| self.channels[channel] & 1;
        match self.plays() {
            Shape::Two => 0b0010 | both(0),
            Shape::Twice => 0b1010 | both(0) | both(1) << 2,
            Shape::Four => [0b1000, 0b1001, 0b1010, 0b1101][self.way()],
            Shape::Drum(Drum::Bass) => 0b0010,
            Shape::Drum(_) => 0b0001,
        }
    }

    /// Those that a key starts: the second one of a drum that needs its phase is another drum's.
    fn keyed(&self) -> Set {
        match self.plays() {
            Shape::Drum(Drum::Bass) => 0b0011,
            Shape::Drum(_) => 0b0001,
            _ => self.used(),
        }
    }

    /// Which of the four ways to connect four operators.
    fn way(&self) -> usize {
        ((self.channels[0] & 1) | (self.channels[1] & 1) << 1) as usize
    }

    fn channel_of(&self, op: usize) -> usize {
        match self.plays() {
            Shape::Twice => op / 2,
            Shape::Drum(Drum::Cymbal | Drum::HiHat) => op & 1,
            _ => 0,
        }
    }

    fn operator(&self, op: usize) -> OpRegs {
        let [r20, r40, r60, r80, re0] = self.ops[op];
        OpRegs {
            r20,
            r40,
            r60,
            r80,
            re0,
            block_freq: self.pitch[self.channel_of(op)] as u32 & 0x1fff,
            note_select: self.note_select as u32,
            waveform_bits: if self.model == Model::Opl3 { 3 } else { 2 },
        }
    }
}

/// The last two samples of an operator that bends itself, the older one first.
#[derive(Clone, Copy, Debug, Default)]
struct Past([i32; 2]);

impl Past {
    /// How far it bends itself by them, at the feedback of register 0xC0.
    #[inline(always)]
    fn bend(&self, back: &Feedback) -> i32 {
        ((self.0[0] + self.0[1]) >> back.shift) & back.mask
    }

    /// The sample before, for an operator that hears this one late.
    #[inline(always)]
    fn push(&mut self, made: i32) -> i32 {
        self.0 = [self.0[1], made];
        self.0[0]
    }
}

struct Feedback {
    shift: u32,
    mask: i32,
}

impl Feedback {
    fn of(channel: u8) -> Feedback {
        let amount = (channel as u32 >> 1) & 7;
        Feedback {
            shift: 10 - amount,
            mask: -((amount != 0) as i32),
        }
    }
}

/// An operator over a stretch in which its envelope and the LFOs stand.
#[derive(Clone, Copy)]
struct Run {
    waveform: &'static [u16; WAVEFORM_LENGTH],
    phase: u32,
    step: u32,
    attenuation: u32,
}

impl Run {
    /// Its next sample, `bent` steps of the phase away from where it is.
    #[inline(always)]
    fn next(&mut self, bent: i32) -> i32 {
        self.pass();
        let phase = (self.phase >> 10).wrapping_add(bent as u32);
        tone(self.waveform, phase, self.attenuation)
    }

    /// Its phase goes on.
    #[inline(always)]
    fn pass(&mut self) -> u32 {
        self.phase = self.phase.wrapping_add(self.step);
        self.phase >> 10
    }

    /// What it is at a phase that is not its own.
    #[inline(always)]
    fn at(&self, phase: u32) -> i32 {
        tone(self.waveform, phase, self.attenuation)
    }
}

/// See the module's docs.
#[derive(Clone)]
pub struct Voice {
    registers: Registers,
    ops: [Operator; 4],
    past: [Past; 2],
    waveforms: &'static [[u16; WAVEFORM_LENGTH]; 8],
    /// The key is down.
    key: bool,
    /// What the envelopes count by, and where the LFOs are in their rounds.
    counter: u32,
    tremolo: u32,
    vibrato: u32,
    noise: Noise,
}

impl Default for Voice {
    fn default() -> Voice {
        Voice::new()
    }
}

/// The YM3014's way with a number: ten bits of it, from the first that says something.
#[inline]
pub fn converted(x: i16) -> i16 {
    let size = (x ^ (x >> 15)) as u32;
    let bits = 32 - (size | 0x1ff).leading_zeros();
    x & (-1i16 << (bits - 9))
}

impl Voice {
    /// A chip that was just switched on. (The waveforms are worked out once for all.)
    pub fn new() -> Voice {
        static WAVEFORMS: OnceLock<Box<[[u16; WAVEFORM_LENGTH]; 8]>> = OnceLock::new();
        let mut voice = Voice {
            registers: Registers::default(),
            ops: Default::default(),
            past: Default::default(),
            waveforms: WAVEFORMS.get_or_init(build_waveforms),
            key: false,
            counter: 0,
            tremolo: 0,
            vibrato: 0,
            noise: Noise::default(),
        };
        voice.cache(0b1111);
        voice
    }

    /// The noise begins at a place of its round.
    pub fn set_noise(&mut self, place: u32) {
        self.noise = Noise::at(place);
    }

    pub fn registers(&self) -> &Registers {
        &self.registers
    }

    /// Writes the registers that are not what they were. Operators that a new shape no longer has
    /// are silent when it has them again.
    pub fn set(&mut self, to: &Registers) {
        let was = std::mem::replace(&mut self.registers, *to);
        if was == *to {
            return;
        }
        let general = |r: &Registers| (r.model, r.plays(), r.note_select);
        let pitched = |r: &Registers, op: usize| r.pitch[r.channel_of(op)];
        let all = general(&was) != general(to);
        let changed = |op: usize| {
            let same = !all && was.ops[op] == to.ops[op] && pitched(&was, op) == pitched(to, op);
            (!same as Set) << op
        };
        self.cache((0..4).map(changed).sum());
        if was.keyed() != to.keyed() {
            for op in 0..4 {
                let key = self.key && to.keyed() & (1 << op) != 0;
                if key && was.keyed() & (1 << op) == 0 {
                    self.ops[op] = Operator::default();
                    self.cache(1 << op);
                }
                self.ops[op].clock_keystate(key as u32);
            }
        }
    }

    fn cache(&mut self, ops: Set) {
        for (i, op) in self.ops.iter_mut().enumerate() {
            if ops & (1 << i) != 0 {
                op.cache_registers(&self.registers.operator(i));
            }
        }
    }

    /// The key goes down, on what is set. If it is down it comes up first: the envelopes rise from
    /// where they are, as on the chip, and the waves begin anew.
    pub fn key_on(&mut self) {
        self.key = true;
        let keyed = self.registers.keyed();
        for (i, op) in self.ops.iter_mut().enumerate() {
            if keyed & (1 << i) != 0 {
                op.clock_keystate(0);
                op.clock_keystate(1);
            }
        }
    }

    pub fn key_off(&mut self) {
        self.key = false;
        self.ops.iter_mut().for_each(|op| op.clock_keystate(0));
    }

    pub fn is_on(&self) -> bool {
        self.key
    }

    /// Whether nothing is heard any more until the next key.
    pub fn is_silent(&self) -> bool {
        let heard = self.registers.heard();
        self.ops.iter().enumerate().all(|(i, op)| {
            // (While the key is down somebody may yet turn it up.)
            let below = if self.key { 0 } else { op.cache.total_level };
            heard & (1 << i) == 0 || op.is_over(below)
        })
    }

    /// Silence at once. The LFOs, the noise and what the envelopes count by stay where they are.
    pub fn silence(&mut self) {
        self.key = false;
        self.ops = Default::default();
        self.past = Default::default();
        self.cache(0b1111);
    }

    /// The chip was switched on so many samples ago: where that has the LFOs and what the envelopes
    /// count by. (The noise and the phase of a drum's second operator go on from where they were
    /// last heard.)
    pub fn set_clock(&mut self, samples: u64) {
        self.counter = samples as u32;
        self.tremolo = (samples % lfo::TREMOLO as u64) as u32;
        self.vibrato = samples as u32;
    }

    /// The next samples at the chip's own rate, one operator's full swing being 8168: four of them
    /// still fit in 16 bits. With `beside` a second voice of two goes there, and else they are one.
    pub fn render(&mut self, out: &mut [i16], mut beside: Option<&mut [i16]>) {
        let shape = self.registers.plays();
        let deep = [0x80, 0x40].map(|bit| self.registers.depth & bit != 0);
        let used = match shape {
            Shape::Two | Shape::Drum(_) => 2,
            _ => 4,
        };
        let ops = &self.ops[..used];
        let (trembles, vibrates) = (ops.iter().any(|op| op.am), ops.iter().any(|op| op.pm));
        let mut at = 0;
        while at < out.len() {
            // One sample at which something may move, and those after it in which nothing does.
            self.counter = self.counter.wrapping_add(1);
            let mut same = (out.len() - at - 1) as u32;
            for op in &mut self.ops[..used] {
                op.clock_envelope(self.counter);
                same = same.min(op.stands(self.counter));
            }
            if trembles {
                same = same.min(lfo::tremolo_stands(self.tremolo, deep[0]));
            }
            if vibrates {
                same = same.min(lfo::vibrato_stands(self.vibrato));
            }
            let am = lfo::tremolo(self.tremolo, deep[0]);
            let pm = lfo::vibrato(self.vibrato, deep[1]);
            let mut runs = self.ops.each_ref().map(|op| Run {
                waveform: &self.waveforms[op.cache.waveform & 7],
                phase: op.phase,
                step: op.step(pm),
                attenuation: op.envelope_attenuation(am),
            });
            let to = at + 1 + same as usize;
            let stretch = &mut out[at..to];
            let beside = beside.as_deref_mut().and_then(|b| b.get_mut(at..to));
            if self.registers.model == Model::Opl2 {
                self.stretch::<true>(shape, &mut runs, stretch, beside);
            } else {
                self.stretch::<false>(shape, &mut runs, stretch, beside);
            }
            for (op, run) in self.ops[..used].iter_mut().zip(runs) {
                op.phase = run.phase;
            }
            self.counter = self.counter.wrapping_add(same);
            self.tremolo += same + 1;
            if self.tremolo >= lfo::TREMOLO {
                self.tremolo %= lfo::TREMOLO;
            }
            self.vibrato = self.vibrato.wrapping_add(same + 1);
            at = to;
        }
        if self.registers.model == Model::Opl2 {
            // (It was worked out at half its size, as that chip does.)
            for x in out.iter_mut().chain(beside.into_iter().flatten()) {
                *x = converted(*x).saturating_mul(2);
            }
        }
    }

    /// A stretch in which nothing moves but the waves.
    fn stretch<const OPL2: bool>(
        &mut self,
        shape: Shape,
        runs: &mut [Run; 4],
        out: &mut [i16],
        beside: Option<&mut [i16]>,
    ) {
        let [one, two, three, four] = runs;
        let [channel, other] = self.registers.channels;
        let [past, past_other] = &mut self.past;
        match shape {
            Shape::Two => pair::<OPL2, false>(channel, [one, two], past, out),
            Shape::Twice => {
                pair::<OPL2, false>(channel, [one, two], past, out);
                let second = [three, four];
                match beside {
                    Some(beside) => pair::<OPL2, false>(other, second, past_other, beside),
                    None => pair::<OPL2, true>(other, second, past_other, out),
                }
            }
            Shape::Four => four_of_them(self.registers.way(), channel, runs, past, out),
            Shape::Drum(drum) => {
                // (Half the size, or doubled as every drum is.)
                let sized = |x: i32| ((x >> OPL2 as u32) * 2) as i16;
                match drum {
                    // (It leaves the first one out where a voice would add it.)
                    Drum::Bass => {
                        let back = Feedback::of(channel);
                        let bends = -((channel & 1 == 0) as i32);
                        for x in out {
                            let first = one.next(past.bend(&back));
                            past.push(first);
                            *x = sized(two.next((first >> 1) & bends));
                        }
                    }
                    Drum::Tom => {
                        for x in out {
                            *x = sized(one.next(0));
                        }
                    }
                    Drum::Snare => {
                        for x in out {
                            self.noise.clock();
                            let phase = snare_phase(two.pass(), self.noise.bit());
                            *x = sized(one.at(phase));
                        }
                    }
                    Drum::HiHat => {
                        for x in out {
                            self.noise.clock();
                            let select = phase_select(one.pass(), two.pass());
                            *x = sized(one.at(hihat_phase(select, self.noise.bit())));
                        }
                    }
                    Drum::Cymbal => {
                        for x in out {
                            self.noise.clock();
                            let select = phase_select(two.pass(), one.pass());
                            *x = sized(one.at(cymbal_phase(select)));
                        }
                    }
                }
            }
        }
    }
}

/// A voice of two operators, by its channel's register 0xC0: into `out`, or on top of what is there.
fn pair<const OPL2: bool, const ADD: bool>(
    channel: u8,
    runs: [&mut Run; 2],
    past: &mut Past,
    out: &mut [i16],
) {
    if channel & 1 != 0 {
        pair_of::<OPL2, ADD, true>(channel, runs, past, out);
    } else {
        pair_of::<OPL2, ADD, false>(channel, runs, past, out);
    }
}

/// [`pair`], in which both are heard or one bends the other. (By itself, so that all it needs stays
/// in registers.)
#[inline(never)]
fn pair_of<const OPL2: bool, const ADD: bool, const BOTH: bool>(
    channel: u8,
    [first, second]: [&mut Run; 2],
    past: &mut Past,
    out: &mut [i16],
) {
    let back = Feedback::of(channel);
    let (mut one, mut two, mut before) = (*first, *second, *past);
    let half = OPL2 as u32;
    for x in out {
        let now = one.next(before.bend(&back));
        let late = before.push(now);
        let heard = if OPL2 { late } else { now };
        let made = if BOTH {
            (heard >> half) + (two.next(0) >> half)
        } else {
            two.next(heard >> 1) >> half
        };
        *x = if ADD { *x } else { 0 } + made as i16;
    }
    (*first, *second, *past) = (one, two, before);
}

/// A voice of four, connected in one of the four ways.
#[inline(never)]
fn four_of_them(way: usize, channel: u8, runs: &mut [Run; 4], past: &mut Past, out: &mut [i16]) {
    let back = Feedback::of(channel);
    let ([mut one, mut two, mut three, mut four], mut before) = (*runs, *past);
    let mut first = || {
        let now = one.next(before.bend(&back));
        before.push(now);
        now
    };
    match way {
        0 => {
            for x in out {
                let bent = two.next(first() >> 1);
                *x = four.next(three.next(bent >> 1) >> 1) as i16;
            }
        }
        1 => {
            for x in out {
                let first = first();
                let bent = two.next(0);
                *x = (four.next(three.next(bent >> 1) >> 1) + first) as i16;
            }
        }
        2 => {
            for x in out {
                let pair = two.next(first() >> 1);
                *x = (four.next(three.next(0) >> 1) + pair) as i16;
            }
        }
        _ => {
            for x in out {
                let first = first();
                let pair = three.next(two.next(0) >> 1);
                *x = (four.next(0) + first + pair) as i16;
            }
        }
    }
    (*runs, *past) = ([one, two, three, four], before);
}
