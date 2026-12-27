//! The `.cmod` ZIP container: one hand-written reader and one hand-written writer.
//!
//! A `.cmod` is a ZIP archive holding one entry, `song.json`, and behind it one
//! `audio/<id>.flac` for each recording the song plays. The another_synth
//! DAW writes it with JSZip (DEFLATE, level 6) and reads it with JSZip, which is
//! lenient: so is the reader here. It takes the central directory as the truth
//! about the entries (sizes and CRC there are right even when the entry uses a
//! data descriptor), finds the data through the LOCAL header's own name and
//! extra lengths (they can differ from the central directory's), reads STORED
//! and DEFLATE entries, and verifies the CRC-32.
//!
//! What it refuses, with a message that says what to do: zip64 archives,
//! encrypted entries, other compression methods, a damaged or cut-short
//! archive, a CRC mismatch, and an entry that unpacks to more than
//! [`MAX_UNPACKED`] (a song is megabytes; the cap keeps a 130 KB file that
//! unpacks to gigabytes from taking a browser tab down). An entry with a sound
//! that is refused is a sound the song has lost, not a song that does not open.
//!
//! The writer gives its entries a constant timestamp (1980-01-01 00:00:00,
//! DOS date `0x0021`), flags `0x0800` (the name is UTF-8), no data descriptor,
//! no zip64, no comment: the same song gives the same bytes, so a saved file
//! does not change when the song did not.

use miniz_oxide::deflate::compress_to_vec;
use miniz_oxide::inflate::decompress_to_vec_with_limit;

/// The most a ZIP entry may unpack to: 128 MiB (RECONCILED C14).
pub(crate) const MAX_UNPACKED: usize = 128 * 1024 * 1024;

/// The DOS date of 1980-01-01 (year 0, month 1, day 1). A date of 0 is not valid
/// for every reader (Python's `zipfile` refuses it).
const DOS_DATE_1980: u16 = 0x0021;
/// General purpose flag bit 11: the entry name is UTF-8.
const FLAG_UTF8: u16 = 0x0800;

const SIG_LOCAL: [u8; 4] = *b"PK\x03\x04";
const SIG_CENTRAL: [u8; 4] = *b"PK\x01\x02";
const SIG_EOCD: [u8; 4] = *b"PK\x05\x06";
const SIG_ZIP64_LOCATOR: [u8; 4] = *b"PK\x06\x07";

const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
};

/// The CRC-32 (IEEE, as ZIP and PNG have it) of `data`.
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c = CRC_TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    c ^ 0xFFFF_FFFF
}

/// The [`crc32`] of two pieces of data as one: `first` and `second` are those of the pieces,
/// `len` the bytes of the second. So a sum can be made of what comes last.
pub(crate) fn crc32_joined(first: u32, second: u32, len: usize) -> u32 {
    // The first piece's sum moves on by a factor x for every bit of the second, modulo the CRC's
    // polynomial. (The highest bit is the power 0.)
    const ONE: u32 = 1 << 31;
    let times = |a: u32, mut b: u32| {
        let mut product = 0;
        for power in (0..32).rev() {
            if a >> power & 1 != 0 {
                product ^= b;
            }
            b = if b & 1 != 0 {
                (b >> 1) ^ 0xEDB8_8320
            } else {
                b >> 1
            };
        }
        product
    };
    let (mut factor, mut square, mut left) = (ONE, ONE >> 8, len);
    while left > 0 {
        if left & 1 != 0 {
            factor = times(square, factor);
        }
        square = times(square, square);
        left >>= 1;
    }
    times(factor, first) ^ second
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// A central directory entry, as far as reading needs it.
struct CentralEntry {
    name: String,
    flags: u16,
    method: u16,
    crc: u32,
    compressed: u32,
    unpacked: u32,
    local_offset: u32,
    zip64_extra: bool,
}

impl CentralEntry {
    fn is_directory(&self) -> bool {
        self.name.ends_with('/') || self.name.ends_with('\\')
    }

    fn is_zip64(&self) -> bool {
        self.zip64_extra || self.compressed == 0xFFFF_FFFF || self.unpacked == 0xFFFF_FFFF
    }
}

fn damaged(what: &str) -> String {
    format!("Cannot read this .cmod: the ZIP archive is damaged ({what}).")
}

/// Whether an extra field block carries the zip64 header id (`0x0001`).
fn has_zip64_extra(extra: &[u8]) -> bool {
    let mut at = 0;
    while at + 4 <= extra.len() {
        let id = u16_at(extra, at);
        let len = u16_at(extra, at + 2) as usize;
        if id == 0x0001 {
            return true;
        }
        at += 4 + len;
    }
    false
}

/// The entries of an archive, as its central directory lists them.
pub(crate) struct Archive<'a> {
    bytes: &'a [u8],
    entries: Vec<CentralEntry>,
    /// What stopped the reading of the directory before its end.
    broken: Option<String>,
}

/// Reads the directory of an archive.
pub(crate) fn open(bytes: &[u8]) -> Result<Archive<'_>, String> {
    // End of central directory: the last `PK\5\6` that fits (a comment of up to
    // 64 KiB can follow it, and may even hold the signature).
    if bytes.len() < 22 {
        return Err(damaged(
            "no end of central directory; the file may be cut short",
        ));
    }
    let lowest = bytes.len().saturating_sub(22 + 65_535);
    // Prefer the record whose comment ends exactly at the end of the file; take
    // the last one that merely fits when none does (junk after the archive).
    let mut found = None;
    let mut fallback = None;
    let mut at = bytes.len() - 22;
    loop {
        if bytes[at..at + 4] == SIG_EOCD {
            let comment = u16_at(bytes, at + 20) as usize;
            let cd_size = u32_at(bytes, at + 12) as usize;
            let cd_offset = u32_at(bytes, at + 16) as usize;
            // A zip64 archive says so with all-ones fields; those are taken as the
            // directory (and refused below), anything else must put the central
            // directory before this record.
            let zip64_marker = u16_at(bytes, at + 10) == 0xFFFF
                || cd_size == 0xFFFF_FFFF
                || cd_offset == 0xFFFF_FFFF;
            let sane = at + 22 + comment <= bytes.len()
                && (zip64_marker || cd_offset.checked_add(cd_size).is_some_and(|end| end <= at));
            if sane && at + 22 + comment == bytes.len() {
                found = Some(at);
                break;
            }
            if sane && fallback.is_none() {
                fallback = Some(at);
            }
        }
        if at == lowest {
            break;
        }
        at -= 1;
    }
    let Some(eocd) = found.or(fallback) else {
        return Err(damaged(
            "no end of central directory; the file may be cut short",
        ));
    };

    let total = u16_at(bytes, eocd + 10) as usize;
    let cd_size = u32_at(bytes, eocd + 12);
    let cd_offset = u32_at(bytes, eocd + 16);
    let zip64 = total == 0xFFFF
        || cd_size == 0xFFFF_FFFF
        || cd_offset == 0xFFFF_FFFF
        || (eocd >= 20 && bytes[eocd - 20..eocd - 16] == SIG_ZIP64_LOCATOR);
    if zip64 {
        return Err(zip64_refusal());
    }
    if total == 0 {
        return Err(
            "Cannot read this .cmod: the ZIP archive holds no song (it has no entry).".into(),
        );
    }

    // The central directory.
    // (`sane` above put the whole directory before the end record, so these fit.)
    let mut at = cd_offset as usize;
    let cd_end = at + cd_size as usize;
    let mut archive = Archive {
        bytes,
        entries: Vec::new(),
        broken: None,
    };
    for _ in 0..total {
        if at + 46 > cd_end || bytes[at..at + 4] != SIG_CENTRAL {
            archive.broken = Some(damaged("the central directory is cut short or garbled"));
            break;
        }
        let name_len = u16_at(bytes, at + 28) as usize;
        let extra_len = u16_at(bytes, at + 30) as usize;
        let comment_len = u16_at(bytes, at + 32) as usize;
        let next = at + 46 + name_len + extra_len + comment_len;
        if next > cd_end {
            archive.broken = Some(damaged("an entry runs past the central directory"));
            break;
        }
        let name = String::from_utf8_lossy(&bytes[at + 46..at + 46 + name_len]).into_owned();
        let extra = &bytes[at + 46 + name_len..at + 46 + name_len + extra_len];
        let entry = CentralEntry {
            name,
            flags: u16_at(bytes, at + 8),
            method: u16_at(bytes, at + 10),
            crc: u32_at(bytes, at + 16),
            compressed: u32_at(bytes, at + 20),
            unpacked: u32_at(bytes, at + 24),
            local_offset: u32_at(bytes, at + 42),
            zip64_extra: has_zip64_extra(extra),
        };
        at = next;
        if !entry.is_directory() {
            archive.entries.push(entry);
        }
    }
    Ok(archive)
}

impl Archive<'_> {
    /// Unpacks the song: the first entry (in central directory order) whose lowercase name
    /// ends in `.json`, else the first entry that is not a directory (the rule JSZip's loader
    /// in the DAW follows).
    pub fn song(&self) -> Result<Vec<u8>, String> {
        let mut entries = self.entries.iter();
        let json = entries.find(|e| e.name.to_ascii_lowercase().ends_with(".json"));
        if let (None, Some(broken)) = (json, &self.broken) {
            return Err(broken.clone());
        }
        let Some(entry) = json.or(self.entries.first()) else {
            return Err(
                "Cannot read this .cmod: the ZIP archive holds no song (it has only folders)."
                    .into(),
            );
        };
        if entry.unpacked as usize > MAX_UNPACKED && !entry.is_zip64() {
            return Err(over_cap());
        }
        unpack(self.bytes, entry)
    }

    /// The bytes of the whole archive.
    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// The names of the entries that start with `folder`.
    pub fn names<'a>(&'a self, folder: &'a str) -> impl Iterator<Item = &'a str> {
        let all = self.entries.iter().map(|e| &e.name[..]);
        all.filter(move |name| name.starts_with(folder))
    }

    /// Unpacks an entry by its name, if there is one of at most `max` bytes that is not
    /// damaged.
    pub fn entry(&self, name: &str, max: usize) -> Option<Vec<u8>> {
        let entry = self.entries.iter().find(|e| e.name == name)?;
        if entry.unpacked as usize > max {
            return None;
        }
        unpack(self.bytes, entry).ok()
    }
}

/// The data of an entry. The caller has looked at how much it is.
fn unpack(bytes: &[u8], entry: &CentralEntry) -> Result<Vec<u8>, String> {
    if entry.is_zip64() {
        return Err(zip64_refusal());
    }
    if entry.flags & 0x0001 != 0 || entry.flags & 0x0040 != 0 {
        return Err("Cannot read this .cmod: the song in the ZIP archive is encrypted; save it again without a password.".into());
    }
    if entry.method != 0 && entry.method != 8 {
        return Err(format!(
            "Cannot read this .cmod: the song in the ZIP archive uses compression method {}; only stored (0) and deflate (8) are read.",
            entry.method
        ));
    }

    // The data starts after the LOCAL header, whose name and extra lengths can
    // differ from the central directory's.
    let local = entry.local_offset as usize;
    if local.checked_add(30).is_none_or(|end| end > bytes.len())
        || bytes[local..local + 4] != SIG_LOCAL
    {
        return Err(damaged("an entry's local header is missing"));
    }
    let local_name = u16_at(bytes, local + 26) as usize;
    let local_extra = u16_at(bytes, local + 28) as usize;
    let start = local + 30 + local_name + local_extra;
    let Some(packed) = start
        .checked_add(entry.compressed as usize)
        .and_then(|end| bytes.get(start..end))
    else {
        return Err(damaged(
            "the song runs past the end of the file; the file may be cut short",
        ));
    };

    let song = if entry.method == 0 {
        if entry.compressed != entry.unpacked {
            return Err(damaged("a stored entry's sizes differ"));
        }
        packed.to_vec()
    } else {
        // The limit is what the directory says it unpacks to: more than that is
        // a lie about the size (or a bomb), fewer is a damaged stream.
        match decompress_to_vec_with_limit(packed, entry.unpacked as usize) {
            Ok(out) => out,
            Err(e) => {
                return Err(damaged(&format!(
                    "the song does not inflate: {:?}",
                    e.status
                )));
            }
        }
    };
    if song.len() != entry.unpacked as usize {
        return Err(damaged(
            "the song unpacks to another size than the archive says",
        ));
    }
    if crc32(&song) != entry.crc {
        return Err(damaged("the song's CRC-32 does not match its data"));
    }
    Ok(song)
}

fn zip64_refusal() -> String {
    "Cannot read this .cmod: the ZIP archive uses zip64, which is not read here (a song is far smaller than 4 GiB); save the song again from the tracker.".into()
}

fn over_cap() -> String {
    format!(
        "Cannot read this .cmod: the song is larger than {} MiB once unpacked, which is more than this reader accepts.",
        MAX_UNPACKED / (1024 * 1024)
    )
}

/// How the writer packs an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Method {
    /// No compression (what a host takes on the game thread, where DEFLATE of
    /// megabytes is too slow).
    Stored,
    /// DEFLATE at a miniz_oxide level 1..=10; the `.cmod` writer uses 6, as JSZip does.
    Deflate(u8),
}

/// An entry to write behind the song: stored, as sound is packed already.
pub(crate) struct Stored<'a> {
    /// ASCII.
    pub name: String,
    pub data: &'a [u8],
    /// The [`crc32`] of the data.
    pub crc: u32,
}

/// A ZIP archive with the song's JSON as its first entry, `song.json`, and `others` behind it.
pub(crate) fn write(song: &[u8], method: Method, others: &[Stored]) -> Result<Vec<u8>, String> {
    if song.len() > MAX_UNPACKED {
        return Err(format!(
            "this song is {} MiB of JSON, more than the {} MiB a .cmod holds",
            song.len() / (1024 * 1024),
            MAX_UNPACKED / (1024 * 1024)
        ));
    }
    let deflated = match method {
        Method::Stored => None,
        Method::Deflate(level) => Some(compress_to_vec(song, level)),
    };
    let first = Entry {
        name: b"song.json",
        method: if deflated.is_some() { 8 } else { 0 },
        packed: deflated.as_deref().unwrap_or(song),
        unpacked: song.len(),
        crc: crc32(song),
    };
    let others = others.iter().map(|o| Entry {
        name: o.name.as_bytes(),
        method: 0,
        packed: o.data,
        unpacked: o.data.len(),
        crc: o.crc,
    });
    let entries: Vec<Entry> = std::iter::once(first).chain(others).collect();
    // (76 bytes of headers and twice the name for each, and the end.)
    let size = entries
        .iter()
        .map(|e| e.packed.len() as u64 + 2 * e.name.len() as u64 + 76)
        .sum::<u64>()
        + 22;
    if size >= u32::MAX as u64 || entries.len() >= u16::MAX as usize {
        return Err("this song is larger than the 4 GiB a .cmod holds".to_owned());
    }
    let mut out = Vec::with_capacity(size as usize);
    let mut offsets = Vec::with_capacity(entries.len());
    for e in &entries {
        offsets.push(out.len() as u32);
        out.extend_from_slice(&SIG_LOCAL);
        e.put_fields(&mut out);
        out.extend_from_slice(e.name);
        out.extend_from_slice(e.packed);
    }

    // Central directory.
    let cd_offset = out.len();
    for (e, offset) in entries.iter().zip(offsets) {
        out.extend_from_slice(&SIG_CENTRAL);
        out.extend_from_slice(&20u16.to_le_bytes()); // version made by (2.0, MS-DOS)
        e.put_fields(&mut out);
        out.extend_from_slice(&0u16.to_le_bytes()); // comment
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        out.extend_from_slice(&0u32.to_le_bytes()); // external attributes
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(e.name);
    }
    let cd_size = out.len() - cd_offset;

    // End of central directory.
    let count = entries.len() as u16;
    out.extend_from_slice(&SIG_EOCD);
    out.extend_from_slice(&0u16.to_le_bytes()); // this disk
    out.extend_from_slice(&0u16.to_le_bytes()); // the disk with the directory
    out.extend_from_slice(&count.to_le_bytes()); // entries on this disk
    out.extend_from_slice(&count.to_le_bytes()); // entries
    out.extend_from_slice(&(cd_size as u32).to_le_bytes());
    out.extend_from_slice(&(cd_offset as u32).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment length
    Ok(out)
}

/// An entry as its two headers describe it.
struct Entry<'a> {
    name: &'a [u8],
    method: u16,
    packed: &'a [u8],
    unpacked: usize,
    crc: u32,
}

impl Entry<'_> {
    /// The fields both headers have, in their order.
    fn put_fields(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&FLAG_UTF8.to_le_bytes());
        out.extend_from_slice(&self.method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // time 00:00:00
        out.extend_from_slice(&DOS_DATE_1980.to_le_bytes());
        out.extend_from_slice(&self.crc.to_le_bytes());
        out.extend_from_slice(&(self.packed.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.unpacked as u32).to_le_bytes());
        out.extend_from_slice(&(self.name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra length
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_is_the_ieee_checksum() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(
            crc32(b"The quick brown fox jumps over the lazy dog"),
            0x414F_A339
        );
    }

    #[test]
    fn sums_of_pieces_give_the_sum_of_all() {
        let data: Vec<u8> = (0..70_000u64).map(|i| ((i * i) >> 7) as u8).collect();
        for at in [0, 1, 2, 42, 255, 256, 65_535, 65_536, 69_999, 70_000] {
            let (a, b) = data.split_at(at);
            let joined = crc32_joined(crc32(a), crc32(b), b.len());
            assert_eq!(joined, crc32(&data), "{at}");
        }
    }

    #[test]
    fn a_written_entry_reads_back_stored_and_deflated() {
        let data = br#"{"version": 5}"#.repeat(100);
        for method in [Method::Stored, Method::Deflate(6)] {
            let zip = write(&data, method, &[]).unwrap();
            assert_eq!(&zip[..4], b"PK\x03\x04");
            assert_eq!(open(&zip).unwrap().song().unwrap(), data, "{method:?}");
        }
    }

    #[test]
    fn written_bytes_are_reproducible() {
        let data = b"{\"a\": [1, 2, 3, 4, 5, 6, 7, 8, 9]}".repeat(50);
        let a = write(&data, Method::Deflate(6), &[]).unwrap();
        let b = write(&data, Method::Deflate(6), &[]).unwrap();
        assert_eq!(a, b);
        // The DOS date is 1980-01-01 and the name is flagged UTF-8.
        assert_eq!(u16_at(&a, 10), 0x0000);
        assert_eq!(u16_at(&a, 12), 0x0021);
        assert_eq!(u16_at(&a, 6), 0x0800);
    }

    #[test]
    fn entries_behind_the_song_are_found_by_name() {
        let sound = [7u8; 1000];
        let entry = |name: &str, data| Stored {
            name: name.to_owned(),
            data,
            crc: crc32(data),
        };
        let others = [entry("audio/r1.flac", &sound), entry("audio/r2.flac", &[])];
        let zip = write(b"{}", Method::Deflate(6), &others).unwrap();
        let archive = open(&zip).unwrap();
        assert_eq!(archive.song().unwrap(), b"{}");
        let names: Vec<_> = archive.names("audio/").collect();
        assert_eq!(names, ["audio/r1.flac", "audio/r2.flac"]);
        assert_eq!(archive.entry("audio/r1.flac", 1000).unwrap(), sound);
        assert_eq!(archive.entry("audio/r2.flac", 0).unwrap(), b"");
        // Too large, not there, damaged.
        assert!(archive.entry("audio/r1.flac", 999).is_none());
        assert!(archive.entry("audio/r3.flac", 999).is_none());
        let mut bad = zip.clone();
        let at = zip.windows(1000).position(|w| w == sound).unwrap();
        bad[at + 500] ^= 1;
        let bad = open(&bad).unwrap();
        assert!(bad.entry("audio/r1.flac", 1000).is_none());
        assert_eq!(bad.song().unwrap(), b"{}");
    }
}
