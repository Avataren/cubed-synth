//! FLAC files of 16 bits a sample and one or two channels: sound without loss in about half
//! the room, for the recordings a song carries.
//!
//! [`encode`] and [`decode`] work on whole files in memory; an [`Encoder`] takes the sound in
//! parts. What is written is a plain FLAC
//! file every program reads: blocks of 4096 frames, each channel predicted by a polynomial or
//! by up to twelve coefficients of its own, what is left in Rice codes, and for two channels
//! their middle and their difference where that is smaller. The same sound gives the same
//! bytes, on every machine.
//!
//! What is read is every kind of block a FLAC file of 16 bits may hold, those of the `flac`
//! program at any of its settings among them. The checksums are checked; a damaged file is an
//! error, never a panic, and never takes more memory than the caller allows.

mod bits;
mod decode;
mod encode;
mod md5;
#[cfg(test)]
mod tests;

pub use decode::decode;
pub use encode::{encode, Encoder};

/// The most frames of a block.
const MAX_BLOCK: usize = 65_536;

/// A decoded file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sound {
    /// Interleaved.
    pub samples: Vec<i16>,
    /// 1 or 2.
    pub channels: u8,
    /// Frames a second.
    pub rate: u32,
}

impl Sound {
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels.max(1) as usize
    }
}
