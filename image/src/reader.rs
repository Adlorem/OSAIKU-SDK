//! A forward-only, buffered view of a [`Source`].
use crate::{Error, Source};

const BYTES: usize = 4096;

pub(crate) struct Buffer {
    bytes: [u8; BYTES],
    start: usize,
    end: usize,
}
impl Buffer {
    pub(crate) const EMPTY: Self = Self {
        bytes: [0; BYTES],
        start: 0,
        end: 0,
    };
}

pub(crate) struct Reader<'a, S: Source> {
    source: &'a mut S,
    buffer: &'a mut Buffer,
}

impl<'a, S: Source> Reader<'a, S> {
    pub(crate) fn new(source: &'a mut S, buffer: &'a mut Buffer) -> Self {
        buffer.start = 0;
        buffer.end = 0;
        Self { source, buffer }
    }
    /// Make `wanted` bytes available, or fewer only at the end of the file.
    fn fill(&mut self, wanted: usize) -> Result<usize, Error> {
        let b = &mut *self.buffer;
        if b.end - b.start >= wanted {
            return Ok(wanted);
        }
        b.bytes.copy_within(b.start..b.end, 0);
        b.end -= b.start;
        b.start = 0;
        while b.end < wanted {
            let read = self.source.read(&mut b.bytes[b.end..])?;
            if read == 0 {
                break;
            }
            b.end += read;
        }
        Ok(b.end.min(wanted))
    }
    /// The next `count` bytes without consuming them (fewer at end of file).
    pub(crate) fn peek(&mut self, count: usize) -> Result<&[u8], Error> {
        let available = self.fill(count.min(BYTES))?;
        Ok(&self.buffer.bytes[self.buffer.start..self.buffer.start + available])
    }
    pub(crate) fn byte(&mut self) -> Result<u8, Error> {
        if self.fill(1)? == 0 {
            return Err(Error::Read);
        }
        let byte = self.buffer.bytes[self.buffer.start];
        self.buffer.start += 1;
        Ok(byte)
    }
    pub(crate) fn bytes(&mut self, out: &mut [u8]) -> Result<(), Error> {
        let mut done = 0;
        while done < out.len() {
            let available = self.fill((out.len() - done).min(BYTES))?;
            if available == 0 {
                return Err(Error::Read);
            }
            let start = self.buffer.start;
            out[done..done + available]
                .copy_from_slice(&self.buffer.bytes[start..start + available]);
            self.buffer.start += available;
            done += available;
        }
        Ok(())
    }
    pub(crate) fn skip(&mut self, mut count: u64) -> Result<(), Error> {
        while count != 0 {
            let available = self.fill(count.min(BYTES as u64) as usize)?;
            if available == 0 {
                return Err(Error::Read);
            }
            self.buffer.start += available;
            count -= available as u64;
        }
        Ok(())
    }
    pub(crate) fn u16_be(&mut self) -> Result<u16, Error> {
        Ok(u16::from_be_bytes([self.byte()?, self.byte()?]))
    }
    pub(crate) fn u32_be(&mut self) -> Result<u32, Error> {
        let mut bytes = [0; 4];
        self.bytes(&mut bytes)?;
        Ok(u32::from_be_bytes(bytes))
    }
    pub(crate) fn u16_le(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes([self.byte()?, self.byte()?]))
    }
    pub(crate) fn u32_le(&mut self) -> Result<u32, Error> {
        let mut bytes = [0; 4];
        self.bytes(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }
}
