//! The MD5 of the samples, which a FLAC file carries so that a program can tell whether the
//! sound came out as it went in.

const TURNS: [[u32; 4]; 4] = [
    [7, 12, 17, 22],
    [5, 9, 14, 20],
    [4, 11, 16, 23],
    [6, 10, 15, 21],
];

/// `floor(2^32 * abs(sin(i + 1)))`.
#[rustfmt::skip]
const SINES: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

fn block(state: &mut [u32; 4], bytes: &[u8; 64]) {
    let mut words = [0u32; 16];
    for (word, b) in words.iter_mut().zip(bytes.as_chunks().0) {
        *word = u32::from_le_bytes(*b);
    }
    let [mut a, mut b, mut c, mut d] = *state;
    for i in 0..64 {
        let (f, word) = match i / 16 {
            0 => ((b & c) | (!b & d), i),
            1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
            2 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | !d), 7 * i % 16),
        };
        let sum = a
            .wrapping_add(f)
            .wrapping_add(SINES[i])
            .wrapping_add(words[word]);
        (a, d, c) = (d, c, b);
        b = b.wrapping_add(sum.rotate_left(TURNS[i / 16][i % 4]));
    }
    for (s, v) in state.iter_mut().zip([a, b, c, d]) {
        *s = s.wrapping_add(v);
    }
}

/// The MD5 of samples as bytes, the lower first, made as they come.
pub struct Md5 {
    state: [u32; 4],
    samples: u64,
}

/// The bytes of up to 32 samples, and zeros.
fn bytes_of(samples: &[i16]) -> [u8; 64] {
    let mut bytes = [0; 64];
    for (b, s) in bytes.as_chunks_mut().0.iter_mut().zip(samples) {
        *b = s.to_le_bytes();
    }
    bytes
}

impl Md5 {
    pub fn new() -> Md5 {
        Md5 {
            state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476],
            samples: 0,
        }
    }

    /// Takes the next samples: thirty-twos of them, and what is left over for [`Self::finish`].
    pub fn add<'a>(&mut self, samples: &'a [i16]) -> &'a [i16] {
        let (whole, rest) = samples.as_chunks::<32>();
        for chunk in whole {
            block(&mut self.state, &bytes_of(chunk));
        }
        self.samples += 32 * whole.len() as u64;
        rest
    }

    /// Takes the last samples.
    pub fn finish(mut self, samples: &[i16]) -> [u8; 16] {
        let rest = self.add(samples);
        let mut last = bytes_of(rest);
        last[2 * rest.len()] = 0x80;
        if rest.len() >= 28 {
            block(&mut self.state, &last);
            last = [0; 64];
        }
        let bits = (self.samples + rest.len() as u64) * 16;
        last[56..].copy_from_slice(&bits.to_le_bytes());
        block(&mut self.state, &last);
        let mut out = [0; 16];
        for (o, s) in out.as_chunks_mut().0.iter_mut().zip(self.state) {
            *o = s.to_le_bytes();
        }
        out
    }
}
