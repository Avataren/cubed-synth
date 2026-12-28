//! The files of Guitar Pro, read from what is known of them: nobody has published what they are,
//! so what is here is what readers of many years agree on, and what their test files say.

mod binary;
mod bytes;
mod gpif;
mod packed;
pub(crate) mod shape;
mod xml;

#[cfg(test)]
mod tests;

use crate::score::Score;

/// Reads a Guitar Pro file of any version from 3 on. The error is for a person.
pub fn read(bytes: &[u8]) -> Result<Score, String> {
    if binary::is_it(bytes) {
        return binary::read(bytes);
    }
    if packed::is_gpx(bytes) || packed::is_zip(bytes) {
        return gpif::read(&packed::score(bytes)?, packed::is_gpx(bytes));
    }
    Err("this is not a Guitar Pro file".to_owned())
}

/// The score inside a file of Guitar Pro 6 or later as the XML it is, to look at.
pub fn gpif(bytes: &[u8]) -> Result<String, String> {
    packed::score(bytes)
}

/// Whether the bytes begin as a Guitar Pro file does. (A ZIP archive may be something else.)
pub fn is_it(bytes: &[u8]) -> bool {
    binary::is_it(bytes) || packed::is_gpx(bytes) || packed::is_zip(bytes)
}
