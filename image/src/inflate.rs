//! Streaming DEFLATE (RFC 1951): stored, fixed and dynamic Huffman blocks.
//! Codes are decoded canonically, one bit at a time, from per-length counts;
//! back-references read a 32 KiB ring of the bytes already produced.
use crate::Error;

pub(crate) trait Input {
    fn byte(&mut self) -> Result<u8, Error>;
}
pub(crate) trait Output {
    fn byte(&mut self, value: u8) -> Result<(), Error>;
}

const WINDOW: usize = 32 * 1024;
const MAX_BITS: usize = 15;
const LITERALS: usize = 288;
const DISTANCES: usize = 30;

struct Huffman {
    /// Number of codes of each length, 0 to 15.
    count: [u16; MAX_BITS + 1],
    /// Symbols ordered by code.
    symbol: [u16; LITERALS],
}
impl Huffman {
    const EMPTY: Self = Self {
        count: [0; MAX_BITS + 1],
        symbol: [0; LITERALS],
    };
    /// Returns how many codes are left unused: negative is over-subscribed.
    fn build(&mut self, lengths: &[u8]) -> i32 {
        self.count = [0; MAX_BITS + 1];
        for &length in lengths {
            self.count[usize::from(length)] += 1;
        }
        if usize::from(self.count[0]) == lengths.len() {
            return 0;
        }
        let mut left = 1i32;
        for length in 1..=MAX_BITS {
            left = (left << 1) - i32::from(self.count[length]);
            if left < 0 {
                return left;
            }
        }
        let mut offsets = [0u16; MAX_BITS + 1];
        for length in 1..MAX_BITS {
            offsets[length + 1] = offsets[length] + self.count[length];
        }
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                self.symbol[usize::from(offsets[usize::from(length)])] = symbol as u16;
                offsets[usize::from(length)] += 1;
            }
        }
        left
    }
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; DISTANCES] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; DISTANCES] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// The order code-length code lengths are stored in.
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

pub(crate) struct Inflate {
    window: [u8; WINDOW],
    position: usize,
    /// Bytes produced so far, saturating at the window size.
    produced: usize,
    bits: u32,
    count: u32,
    literals: Huffman,
    distances: Huffman,
    lengths: [u8; LITERALS + DISTANCES],
}

impl Inflate {
    pub(crate) const EMPTY: Self = Self {
        window: [0; WINDOW],
        position: 0,
        produced: 0,
        bits: 0,
        count: 0,
        literals: Huffman::EMPTY,
        distances: Huffman::EMPTY,
        lengths: [0; LITERALS + DISTANCES],
    };

    /// Inflate one complete DEFLATE stream.
    pub(crate) fn run(
        &mut self,
        input: &mut impl Input,
        output: &mut impl Output,
    ) -> Result<(), Error> {
        self.position = 0;
        self.produced = 0;
        self.bits = 0;
        self.count = 0;
        loop {
            let last = self.need(input, 1)?;
            match self.need(input, 2)? {
                0 => self.stored(input, output)?,
                1 => {
                    self.fixed();
                    self.codes(input, output)?;
                }
                2 => {
                    self.dynamic(input)?;
                    self.codes(input, output)?;
                }
                _ => return Err(Error::Format),
            }
            if last == 1 {
                return Ok(());
            }
        }
    }

    fn need(&mut self, input: &mut impl Input, bits: u32) -> Result<u32, Error> {
        let mut value = self.bits;
        while self.count < bits {
            value |= u32::from(input.byte()?) << self.count;
            self.count += 8;
        }
        self.bits = value >> bits;
        self.count -= bits;
        Ok(value & ((1 << bits) - 1))
    }

    fn emit(&mut self, output: &mut impl Output, value: u8) -> Result<(), Error> {
        self.window[self.position] = value;
        self.position = (self.position + 1) % WINDOW;
        self.produced = (self.produced + 1).min(WINDOW);
        output.byte(value)
    }

    fn stored(&mut self, input: &mut impl Input, output: &mut impl Output) -> Result<(), Error> {
        // A stored block starts on a byte boundary.
        self.bits = 0;
        self.count = 0;
        let length = u16::from_le_bytes([input.byte()?, input.byte()?]);
        let complement = u16::from_le_bytes([input.byte()?, input.byte()?]);
        if length != !complement {
            return Err(Error::Format);
        }
        for _ in 0..length {
            let value = input.byte()?;
            self.emit(output, value)?;
        }
        Ok(())
    }

    fn decode(&mut self, input: &mut impl Input, literals: bool) -> Result<u16, Error> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for length in 1..=MAX_BITS {
            code |= self.need(input, 1)? as i32;
            let table = if literals {
                &self.literals
            } else {
                &self.distances
            };
            let count = i32::from(table.count[length]);
            if code - count < first {
                return Ok(table.symbol[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(Error::Format)
    }

    fn fixed(&mut self) {
        let lengths = &mut self.lengths;
        lengths[..144].fill(8);
        lengths[144..256].fill(9);
        lengths[256..280].fill(7);
        lengths[280..LITERALS].fill(8);
        self.literals.build(&lengths[..LITERALS]);
        lengths[..DISTANCES].fill(5);
        self.distances.build(&lengths[..DISTANCES]);
    }

    fn dynamic(&mut self, input: &mut impl Input) -> Result<(), Error> {
        let literals = self.need(input, 5)? as usize + 257;
        let distances = self.need(input, 5)? as usize + 1;
        let codes = self.need(input, 4)? as usize + 4;
        if literals > 286 || distances > DISTANCES {
            return Err(Error::Format);
        }
        self.lengths[..19].fill(0);
        for &at in &ORDER[..codes] {
            self.lengths[at] = self.need(input, 3)? as u8;
        }
        // The code-length code must be complete.
        if self.literals.build(&self.lengths[..19]) != 0 {
            return Err(Error::Format);
        }
        let total = literals + distances;
        let mut at = 0;
        while at < total {
            let symbol = self.decode(input, true)?;
            if symbol < 16 {
                self.lengths[at] = symbol as u8;
                at += 1;
                continue;
            }
            let (value, repeat) = match symbol {
                16 => {
                    let previous = *self.lengths[..at].last().ok_or(Error::Format)?;
                    (previous, 3 + self.need(input, 2)? as usize)
                }
                17 => (0, 3 + self.need(input, 3)? as usize),
                _ => (0, 11 + self.need(input, 7)? as usize),
            };
            if at + repeat > total {
                return Err(Error::Format);
            }
            self.lengths[at..at + repeat].fill(value);
            at += repeat;
        }
        if self.lengths[256] == 0 {
            return Err(Error::Format);
        }
        // An incomplete code is accepted only as a single one-bit code.
        let left = self.literals.build(&self.lengths[..literals]);
        if left < 0
            || (left > 0
                && literals - usize::from(self.literals.count[0])
                    != usize::from(self.literals.count[1]))
        {
            return Err(Error::Format);
        }
        let lengths = &self.lengths[literals..total];
        let left = self.distances.build(lengths);
        if left < 0
            || (left > 0
                && distances - usize::from(self.distances.count[0])
                    != usize::from(self.distances.count[1]))
        {
            return Err(Error::Format);
        }
        Ok(())
    }

    fn codes(&mut self, input: &mut impl Input, output: &mut impl Output) -> Result<(), Error> {
        loop {
            let symbol = self.decode(input, true)?;
            if symbol < 256 {
                self.emit(output, symbol as u8)?;
                continue;
            }
            if symbol == 256 {
                return Ok(());
            }
            let index = usize::from(symbol - 257);
            if index >= LENGTH_BASE.len() {
                return Err(Error::Format);
            }
            let length = usize::from(LENGTH_BASE[index])
                + self.need(input, u32::from(LENGTH_EXTRA[index]))? as usize;
            let index = usize::from(self.decode(input, false)?);
            if index >= DISTANCES {
                return Err(Error::Format);
            }
            let distance = usize::from(DISTANCE_BASE[index])
                + self.need(input, u32::from(DISTANCE_EXTRA[index]))? as usize;
            if distance > self.produced {
                return Err(Error::Format);
            }
            for _ in 0..length {
                let value = self.window[(self.position + WINDOW - distance) % WINDOW];
                self.emit(output, value)?;
            }
        }
    }
}
