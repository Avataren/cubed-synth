//! The container of Guitar Pro 6, a small file system in sectors (`BCFS`), nearly always packed
//! (`BCFZ`); and that of 7 and 8, a ZIP archive. In both is a `score.gpif`.

/// The most a score may unpack to. (The largest real ones have some ten million characters.)
const MOST: usize = 96 << 20;
const SECTOR: usize = 0x1000;

pub(super) fn is_gpx(bytes: &[u8]) -> bool {
    bytes.starts_with(b"BCFZ") || bytes.starts_with(b"BCFS")
}

pub(super) fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

/// The text of the score in either container.
pub(super) fn score(bytes: &[u8]) -> Result<String, String> {
    let gpif = if is_zip(bytes) {
        cubed_tracker::native::zip_entry(bytes, "Content/score.gpif", MOST)
    } else if bytes.starts_with(b"BCFZ") {
        file(&unpack(&bytes[4..])?, "score.gpif")
    } else {
        file(bytes, "score.gpif")
    };
    let gpif = gpif.ok_or(
        "there is no score in this Guitar Pro file that can be read: it is damaged, or locked \
         with a password",
    )?;
    if gpif.len() > MOST {
        return Err("the score in this file is too large".to_owned());
    }
    Ok(String::from_utf8_lossy(&gpif).into_owned())
}

/// A bit after another, the highest of a byte first.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<usize> {
        let byte = *self.bytes.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit as usize)
    }

    /// A number with its highest bit first.
    fn number(&mut self, bits: usize) -> Option<usize> {
        (0..bits).try_fold(0, |n, _| Some(n << 1 | self.bit()?))
    }

    /// A number with its lowest bit first.
    fn turned(&mut self, bits: usize) -> Option<usize> {
        (0..bits).try_fold(0, |n, i| Some(n | self.bit()? << i))
    }
}

/// Unpacks what follows a `BCFZ`: the size, and then pieces, each some bytes as they are or a
/// part of what came before.
fn unpack(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let size = bytes.first_chunk().map_or(0, |b| u32::from_le_bytes(*b)) as usize;
    if size > MOST {
        return Err("the score in this file is too large".to_owned());
    }
    let mut out = Vec::new();
    let mut bits = Bits { bytes, at: 32 };
    // (A file that is cut short gives what is there.)
    while out.len() < size {
        let Some(()) = piece(&mut bits, &mut out) else {
            break;
        };
    }
    Ok(out)
}

fn piece(bits: &mut Bits, out: &mut Vec<u8>) -> Option<()> {
    if bits.bit()? == 0 {
        for _ in 0..bits.turned(2)? {
            out.push(bits.number(8)? as u8);
        }
        return Some(());
    }
    let word = bits.number(4)?;
    let (back, len) = (bits.turned(word)?, bits.turned(word)?);
    let start = out.len().checked_sub(back)?;
    out.extend_from_within(start..start + len.min(back));
    Some(())
}

/// A file of a `BCFS`, whose first sector is empty and begins with those four letters.
fn file(bytes: &[u8], name: &str) -> Option<Vec<u8>> {
    let bytes = bytes.get(4..)?;
    let int = |at: usize| {
        let four = bytes.get(at..at + 4)?;
        Some(u32::from_le_bytes(four.try_into().ok()?) as usize)
    };
    let mut at = SECTOR;
    while let Some(kind) = int(at) {
        // 2: a file's name, its size, and the sectors it is in up to a 0.
        let field = bytes.get(at + 4..at + 4 + 127);
        let is = field.is_some_and(|f| {
            let end = f.iter().position(|b| *b == 0).unwrap_or(f.len());
            &f[..end] == name.as_bytes()
        });
        if kind != 2 || !is {
            at += SECTOR;
            continue;
        }
        let size = int(at + 0x8C)?.min(bytes.len());
        let mut out = Vec::with_capacity(size);
        let mut list = at + 0x94;
        while out.len() < size {
            let sector = int(list).filter(|s| *s != 0)?;
            let start = sector.checked_mul(SECTOR)?;
            let end = start.checked_add(SECTOR)?.min(bytes.len());
            let part = bytes.get(start..end).filter(|p| !p.is_empty())?;
            out.extend_from_slice(&part[..part.len().min(size - out.len())]);
            list += 4;
        }
        return Some(out);
    }
    None
}

/// Makes a packed container, for tests.
#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A `BCFS` with one file.
    pub fn filed(name: &str, data: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF; SECTOR];
        let mut head = vec![0; SECTOR];
        head[0] = 2;
        head[4..4 + name.len()].copy_from_slice(name.as_bytes());
        head[0x8C..0x90].copy_from_slice(&(data.len() as u32).to_le_bytes());
        for i in 0..data.len().div_ceil(SECTOR) {
            let at = 0x94 + 4 * i;
            head[at..at + 4].copy_from_slice(&(i as u32 + 2).to_le_bytes());
        }
        out.extend(head);
        out.extend(data);
        out.resize(out.len().next_multiple_of(SECTOR), 0);
        [b"BCFS".to_vec(), out].concat()
    }

    /// Packs bytes: what came at most 255 bytes before is said again.
    pub fn packed(data: &[u8]) -> Vec<u8> {
        let mut bits: Vec<u8> = Vec::new();
        let turned = |bits: &mut Vec<u8>, n: usize, count: usize| {
            bits.extend((0..count).map(|i| (n >> i & 1) as u8));
        };
        let mut at = 0;
        while at < data.len() {
            let same = |back: &usize| {
                let old = &data[at - back..at];
                let new = data[at..].iter();
                (
                    old.iter().zip(new).take_while(|(a, b)| a == b).count(),
                    *back,
                )
            };
            let (len, back) = (1..=at.min(255)).map(|b| same(&b)).max().unwrap_or((0, 0));
            if len > 3 {
                bits.extend([1, 1, 0, 0, 0]);
                turned(&mut bits, back, 8);
                turned(&mut bits, len, 8);
                at += len;
            } else {
                bits.push(0);
                turned(&mut bits, 1, 2);
                bits.extend((0..8).map(|i| data[at] >> (7 - i) & 1));
                at += 1;
            }
        }
        let mut out = b"BCFZ".to_vec();
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(bits.chunks(8).map(|c| {
            let byte = c.iter().fold(0, |n, b| n << 1 | b);
            byte << (8 - c.len())
        }));
        out
    }

    #[test]
    fn a_packed_file_comes_back() {
        let text = "<GPIF><Score>la la la la la</Score></GPIF>".repeat(300);
        let plain = filed("score.gpif", text.as_bytes());
        let packed = packed(&plain);
        assert!(packed.len() < plain.len() / 2);
        for bytes in [&plain, &packed] {
            assert!(is_gpx(bytes));
            assert!(score(bytes).unwrap() == text);
        }
        assert!(score(&filed("other", b"x")).is_err());
        // Every sector the same one, a size beyond all, and nothing behind it.
        let mut bad = plain.clone();
        bad[4 + SECTOR + 0x8C..][..4].copy_from_slice(&[0xFF; 4]);
        assert!(score(&bad).is_err());
        assert!(score(b"BCFZ\xFF\xFF\xFF\xFF").is_err());
        for cut in (0..packed.len()).step_by(97) {
            let _ = score(&packed[..cut]);
        }
    }
}
