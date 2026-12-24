//! The system exclusives a module acts on: resets, master settings, and which
//! channels are drums.

use super::{Channels, System, CHANNELS};

/// What a system exclusive did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SysExEffect {
    /// Nothing: it is for something this crate does not have, or damaged.
    None,
    /// A setting changed.
    Changed,
    /// Everything went back to the start, so no note goes on.
    Reset,
}

/// Three bytes of address as one number.
const fn address(high: u8, middle: u8, low: u8) -> u32 {
    (high as u32) << 16 | (middle as u32) << 8 | low as u32
}

/// A master tuning as GS and XG send it: four bytes of four bits each, in
/// tenths of a cent, 1024 for none.
fn tuning(nibbles: &[u8]) -> f32 {
    let value = nibbles
        .iter()
        .fold(0, |sum, n| sum << 4 | (*n & 0x0F) as i32);
    (value - 1024) as f32 / 10.0
}

/// A key shift as GS and XG send it: 64 for none, 24 semitones at most.
fn shift(value: u8) -> i8 {
    (value as i8 - 64).clamp(-24, 24)
}

impl Channels {
    /// Takes a system exclusive, given without its `F0` and `F7` (with them is
    /// fine too). It is taken whatever device number it is for: this is the
    /// only device there is.
    pub fn sysex(&mut self, data: &[u8]) -> SysExEffect {
        let data = data.strip_prefix(&[0xF0]).unwrap_or(data);
        let data = data.strip_suffix(&[0xF7]).unwrap_or(data);
        if data.iter().any(|b| *b >= 0x80) {
            return SysExEffect::None;
        }
        match data {
            // General MIDI 1 on and General MIDI 2 on. (Between the two is
            // "General MIDI off", back to a mode of the maker's own: there is
            // none here.)
            [0x7E, _, 0x09, 0x01] => self.start(System::Gm),
            [0x7E, _, 0x09, 0x03] => self.start(System::Gm2),
            // Device control: volume, fine tuning, coarse tuning. The low byte
            // of a volume is ignored, as on the real modules.
            [0x7F, _, 0x04, 0x01, _, high] => {
                self.master.volume = *high;
                SysExEffect::Changed
            }
            [0x7F, _, 0x04, 0x03, low, high] => {
                let value = (*high as i32) << 7 | *low as i32;
                self.master.tune_cents = (value - 8192) as f32 / 81.92;
                SysExEffect::Changed
            }
            [0x7F, _, 0x04, 0x04, _, high] => {
                self.master.transpose = *high as i8 - 64;
                SysExEffect::Changed
            }
            // Roland GS: "data set", an address, data and a checksum.
            [0x41, _, 0x42, 0x12, body @ ..] => self.roland(body),
            // Yamaha XG: "parameter change", an address and data.
            [0x43, device, 0x4C, high, middle, low, data @ ..] if device & 0x70 == 0x10 => {
                self.yamaha(address(*high, *middle, *low), data)
            }
            _ => SysExEffect::None,
        }
    }

    fn start(&mut self, system: System) -> SysExEffect {
        *self = Channels::reset(system);
        SysExEffect::Reset
    }

    fn roland(&mut self, body: &[u8]) -> SysExEffect {
        // The checksum makes the sum of all bytes a multiple of 128. A module
        // ignores a message where it does not, so nobody has heard those.
        let sum: u32 = body.iter().map(|b| *b as u32).sum();
        let [high, middle, low, data @ .., _checksum] = body else {
            return SysExEffect::None;
        };
        if sum & 0x7F != 0 {
            return SysExEffect::None;
        }
        self.write(address(*high, *middle, *low), data, |channels, at, data| {
            const GS_RESET: u32 = address(0x40, 0x00, 0x7F);
            // The SC-88's "system mode set", which resets as well.
            const MODE_SET: u32 = address(0x00, 0x00, 0x7F);
            const TUNE: u32 = address(0x40, 0x00, 0x00);
            const VOLUME: u32 = address(0x40, 0x00, 0x04);
            const KEY_SHIFT: u32 = address(0x40, 0x00, 0x05);
            match (at, data) {
                (GS_RESET, [0, ..]) | (MODE_SET, [0 | 1, ..]) => channels.start(System::Gs),
                (TUNE, [a, b, c, d, ..]) => {
                    channels.master.tune_cents = tuning(&[*a, *b, *c, *d]);
                    SysExEffect::Changed
                }
                (VOLUME, [volume, ..]) => {
                    channels.master.volume = *volume;
                    SysExEffect::Changed
                }
                (KEY_SHIFT, [value, ..]) => {
                    channels.master.transpose = shift(*value);
                    SysExEffect::Changed
                }
                // "Use for rhythm part", 40 1x 15: off, or drum map 1 or 2.
                (_, [map, ..]) if at & 0xFF_F0FF == address(0x40, 0x10, 0x15) => {
                    // Block 0 is part 10; 1 to 9 are parts 1 to 9.
                    let block = (at >> 8 & 0x0F) as u8;
                    let channel = match block {
                        0 => 9,
                        1..=9 => block - 1,
                        _ => block,
                    };
                    channels.at(channel).drums = *map != 0;
                    SysExEffect::Changed
                }
                _ => SysExEffect::None,
            }
        })
    }

    fn yamaha(&mut self, at: u32, data: &[u8]) -> SysExEffect {
        self.write(at, data, |channels, at, data| {
            const TUNE: u32 = address(0x00, 0x00, 0x00);
            const VOLUME: u32 = address(0x00, 0x00, 0x04);
            const TRANSPOSE: u32 = address(0x00, 0x00, 0x06);
            const XG_ON: u32 = address(0x00, 0x00, 0x7E);
            const RESET: u32 = address(0x00, 0x00, 0x7F);
            match (at, data) {
                (XG_ON | RESET, [0, ..]) => channels.start(System::Xg),
                (TUNE, [a, b, c, d, ..]) => {
                    channels.master.tune_cents = tuning(&[*a, *b, *c, *d]);
                    SysExEffect::Changed
                }
                (VOLUME, [volume, ..]) => {
                    channels.master.volume = *volume;
                    SysExEffect::Changed
                }
                (TRANSPOSE, [value, ..]) => {
                    channels.master.transpose = shift(*value);
                    SysExEffect::Changed
                }
                // A part's "part mode", 08 pp 07: normal, or a drum setup.
                (_, [mode, ..]) if at & 0xFF_00FF == address(0x08, 0x00, 0x07) => {
                    let part = (at >> 8 & 0x7F) as usize;
                    let Some(channel) = channels.channels.get_mut(part) else {
                        // Parts past 16 are on the module's second port.
                        return SysExEffect::None;
                    };
                    channel.drums = *mode != 0;
                    SysExEffect::Changed
                }
                _ => SysExEffect::None,
            }
        })
    }

    /// Hands `set` each address the data covers, with the data from there on:
    /// one message can set several parameters in a row.
    fn write(
        &mut self,
        at: u32,
        data: &[u8],
        set: impl Fn(&mut Channels, u32, &[u8]) -> SysExEffect,
    ) -> SysExEffect {
        let mut effect = SysExEffect::None;
        for offset in 0..data.len() {
            // Addresses count in 7-bit bytes; no parameter here needs a carry.
            let low = (at & 0x7F) + offset as u32;
            if low > 0x7F {
                break;
            }
            match set(self, (at & 0xFF_FF00) | low, &data[offset..]) {
                SysExEffect::None => {}
                SysExEffect::Reset => effect = SysExEffect::Reset,
                SysExEffect::Changed if effect == SysExEffect::None => {
                    effect = SysExEffect::Changed;
                }
                SysExEffect::Changed => {}
            }
        }
        effect
    }
}

const _: () = assert!(CHANNELS == 16);
