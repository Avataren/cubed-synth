//! The bytes of a Guitar Pro 3 to 5 file, read one after another.

/// The file ends before something it has to have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cut;

pub(super) type Read<T> = Result<T, Cut>;

pub(super) struct Bytes<'a> {
    all: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    pub fn new(all: &'a [u8]) -> Bytes<'a> {
        Bytes { all, at: 0 }
    }

    pub fn left(&self) -> usize {
        self.all.len() - self.at
    }

    pub fn take(&mut self, count: usize) -> Read<&'a [u8]> {
        let end = self.at.checked_add(count).ok_or(Cut)?;
        let out = self.all.get(self.at..end).ok_or(Cut)?;
        self.at = end;
        Ok(out)
    }

    pub fn skip(&mut self, count: usize) -> Read<()> {
        self.take(count).map(|_| ())
    }

    fn array<const N: usize>(&mut self) -> Read<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| Cut)
    }

    pub fn u8(&mut self) -> Read<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn i8(&mut self) -> Read<i8> {
        Ok(self.u8()? as i8)
    }

    pub fn i16(&mut self) -> Read<i16> {
        self.array().map(i16::from_le_bytes)
    }

    pub fn i32(&mut self) -> Read<i32> {
        self.array().map(i32::from_le_bytes)
    }

    pub fn f64(&mut self) -> Read<f64> {
        self.array().map(f64::from_le_bytes)
    }

    /// A byte with the length, then a field of so many bytes.
    pub fn text_in(&mut self, field: usize) -> Read<String> {
        let len = self.u8()? as usize;
        let field = self.take(field)?;
        Ok(decode(&field[..len.min(field.len())]))
    }

    /// The size of a field in an int, and in the field a byte with the length and the text.
    pub fn text(&mut self) -> Read<String> {
        let size = self.i32()?;
        // (Some files have an int of 0 before an empty text of its own byte.)
        self.text_in((size.max(1) - 1) as usize)
    }

    /// The length in an int, then the text.
    pub fn long_text(&mut self) -> Read<String> {
        let len = self.i32()?;
        Ok(decode(self.take(len.max(0) as usize)?))
    }
}

/// A text as Windows wrote it (code page 1252), or UTF-8 where it is that.
pub(super) fn decode(bytes: &[u8]) -> String {
    /// 0x80 to 0x9F.
    const HIGH: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => {
            let letter = |b: &u8| match b {
                0x80..=0x9F => HIGH.chars().nth(*b as usize - 0x80).unwrap_or(' '),
                b => *b as char,
            };
            bytes.iter().map(letter).collect()
        }
    };
    text.trim_matches(['\0', ' ', '\r', '\n', '\t']).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_read_in_its_field() {
        let mut b = Bytes::new(b"\x03abcde\x06\0\0\0\x02hi...\x02\0\0\0ok\xFF\xFF\xFF\x7F");
        assert_eq!(b.text_in(5).unwrap(), "abc");
        assert_eq!(b.text().unwrap(), "hi");
        assert_eq!(b.long_text().unwrap(), "ok");
        assert_eq!(b.long_text(), Err(Cut));
        assert_eq!(decode(b"Fr\xFCher\x85"), "Früher…");
        assert_eq!(decode("Søndag".as_bytes()), "Søndag");
    }
}
