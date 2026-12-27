//! Bits of a stream, highest first, and the two checksums of a frame.

const fn crc8_table() -> [u8; 256] {
    let mut table = [0; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u8;
        let mut k = 0;
        while k < 8 {
            c = if c & 0x80 != 0 {
                (c << 1) ^ 0x07
            } else {
                c << 1
            };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
}

const fn crc16_table() -> [u16; 256] {
    let mut table = [0; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = (n as u16) << 8;
        let mut k = 0;
        while k < 8 {
            c = if c & 0x8000 != 0 {
                (c << 1) ^ 0x8005
            } else {
                c << 1
            };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
}

static CRC8: [u8; 256] = crc8_table();
static CRC16: [u16; 256] = crc16_table();

/// The checksum of a frame's header.
pub fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0, |c, &b| CRC8[(c ^ b) as usize])
}

/// The checksum of a whole frame.
pub fn crc16(bytes: &[u8]) -> u16 {
    bytes
        .iter()
        .fold(0, |c, &b| (c << 8) ^ CRC16[((c >> 8) as u8 ^ b) as usize])
}

/// Writes bits behind the bytes that are there.
pub struct Writer<'a> {
    out: &'a mut Vec<u8>,
    held: u64,
    count: u32,
}

impl<'a> Writer<'a> {
    pub fn new(out: &'a mut Vec<u8>) -> Writer<'a> {
        Writer {
            out,
            held: 0,
            count: 0,
        }
    }

    /// The lowest `n` bits of `value` (at most 32; those above must be 0).
    #[inline]
    pub fn put(&mut self, value: u32, n: u32) {
        debug_assert!(n == 32 || value >> n == 0);
        self.held = (self.held << n) | value as u64;
        self.count += n;
        if self.count >= 32 {
            self.count -= 32;
            let word = (self.held >> self.count) as u32;
            self.out.extend_from_slice(&word.to_be_bytes());
        }
    }

    /// A signed number in `n` bits (1 to 32).
    #[inline]
    pub fn put_signed(&mut self, value: i32, n: u32) {
        self.put(value as u32 & (u32::MAX >> (32 - n)), n);
    }

    /// So many zeros and a one.
    #[inline]
    pub fn zeros(&mut self, mut n: u32) {
        while n >= 32 {
            self.put(0, 32);
            n -= 32;
        }
        self.put(1, n + 1);
    }

    /// A number in Rice code: `value >> k` zeros, a one, and the lowest `k` bits.
    #[inline]
    pub fn rice(&mut self, value: u32, k: u32) {
        let zeros = value >> k;
        let low = value & ((1 << k) - 1);
        if zeros + k < 32 {
            self.put((1 << k) | low, zeros + k + 1);
        } else {
            self.zeros(zeros);
            self.put(low, k);
        }
    }

    /// Fills the last byte with zeros.
    pub fn finish(mut self) {
        self.put(0, self.count.wrapping_neg() % 8);
        while self.count > 0 {
            self.count -= 8;
            self.out.push((self.held >> self.count) as u8);
        }
    }
}

/// The file ends inside of something.
#[derive(Debug)]
pub struct Short;

/// Reads bits.
pub struct Reader<'a> {
    bytes: &'a [u8],
    /// The next byte to take into `held`.
    next: usize,
    /// The bits taken and not yet read, from the highest on; below them zeros.
    held: u64,
    count: u32,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader {
            bytes,
            next: 0,
            held: 0,
            count: 0,
        }
    }

    /// Takes in bytes until there are more than 56 bits, or no more bytes.
    #[inline]
    fn fill(&mut self) {
        let room = (64 - self.count) / 8;
        if room == 0 {
            return;
        }
        if let Some(Ok(word)) = self
            .bytes
            .get(self.next..self.next + 8)
            .map(TryInto::try_into)
        {
            let unused = 64 - 8 * room;
            let word = u64::from_be_bytes(word) >> unused << unused;
            self.held |= word >> self.count;
            self.next += room as usize;
            self.count += 8 * room;
            return;
        }
        while self.count <= 56 {
            let Some(&byte) = self.bytes.get(self.next) else {
                return;
            };
            self.held |= (byte as u64) << (56 - self.count);
            self.next += 1;
            self.count += 8;
        }
    }

    #[inline]
    fn skip(&mut self, n: u32) {
        self.held = self.held.checked_shl(n).unwrap_or(0);
        self.count -= n;
    }

    /// The next `n` bits (at most 32).
    #[inline]
    pub fn get(&mut self, n: u32) -> Result<u32, Short> {
        if self.count < n {
            self.fill();
            if self.count < n {
                return Err(Short);
            }
        }
        // (In two steps, as `n` may be 0.)
        let value = (self.held >> 32 >> (32 - n)) as u32;
        self.skip(n);
        Ok(value)
    }

    /// The next `n` bits (at most 32) as a signed number.
    #[inline]
    pub fn get_signed(&mut self, n: u32) -> Result<i32, Short> {
        if n == 0 {
            return Ok(0);
        }
        Ok((self.get(n)? << (32 - n)) as i32 >> (32 - n))
    }

    /// How many zeros come before the next one, which is read too.
    #[inline]
    pub fn zeros(&mut self) -> Result<u32, Short> {
        let mut zeros = 0u32;
        loop {
            if self.held != 0 {
                let n = self.held.leading_zeros();
                self.skip(n + 1);
                return Ok(zeros.saturating_add(n));
            }
            zeros = zeros.saturating_add(self.count);
            self.count = 0;
            self.fill();
            if self.count == 0 {
                return Err(Short);
            }
        }
    }

    /// A number in Rice code; one that does not fit counts as the end of the file.
    #[inline]
    pub fn rice(&mut self, k: u32) -> Result<u32, Short> {
        let high = self.zeros()?;
        let low = self.get(k)?;
        if high > u32::MAX >> k {
            return Err(Short);
        }
        Ok((high << k) | low)
    }

    /// Goes on at the next whole byte.
    pub fn align(&mut self) {
        self.skip(self.count % 8);
    }

    /// The place in the bytes, once aligned.
    pub fn place(&self) -> usize {
        self.next - (self.count / 8) as usize
    }
}
