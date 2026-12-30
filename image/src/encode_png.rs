//! Streaming, lossless RGB/RGBA rows and pitched XRGB8888 screenshots.
use crate::{check_size, png::crc, Error};

pub struct Screenshot<'a> {
    stride: usize,
    pixels: &'a [u8],
    encoder: Encoder<'a>,
}

impl<'a> Screenshot<'a> {
    pub fn new(
        width: u32,
        height: u32,
        stride: usize,
        pixels: &'a [u8],
        scratch: &'a mut [u8],
    ) -> Result<Self, Error> {
        let encoder = Encoder::new(width, height, false, scratch)?;
        let visible = width as usize * 4;
        let len = stride.checked_mul(height as usize).ok_or(Error::Size)?;
        if stride < visible || pixels.len() < len {
            return Err(Error::Size);
        }
        Ok(Self {
            stride,
            pixels: &pixels[..len],
            encoder,
        })
    }

    pub fn file_len(&self) -> u64 {
        self.encoder.file_len()
    }

    pub fn write<E>(&mut self, emit: impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        self.encoder.write(
            |y, row| {
                let source = &self.pixels[y * self.stride..][..self.stride];
                for (xrgb, rgb) in source.chunks_exact(4).zip(row.chunks_exact_mut(3)) {
                    rgb.copy_from_slice(&[xrgb[2], xrgb[1], xrgb[0]]);
                }
            },
            emit,
        )
    }
}

/// One stored DEFLATE block per row. The file size is known before writing.
pub struct Encoder<'a> {
    width: u32,
    height: u32,
    alpha: bool,
    row: &'a mut [u8],
}

impl<'a> Encoder<'a> {
    /// Scratch must hold six bytes plus three (RGB) or four (RGBA) per pixel.
    pub fn new(width: u32, height: u32, alpha: bool, scratch: &'a mut [u8]) -> Result<Self, Error> {
        check_size(width, height)?;
        let channels = if alpha { 4 } else { 3 };
        let row = scratch
            .get_mut(..6 + width as usize * channels)
            .ok_or(Error::Size)?;
        Ok(Self {
            width,
            height,
            alpha,
            row,
        })
    }

    pub fn file_len(&self) -> u64 {
        63 + self.row.len() as u64 * u64::from(self.height)
    }

    /// Fill each row, top to bottom, with packed RGB or straight RGBA bytes.
    pub fn write<E>(
        &mut self,
        mut fill: impl FnMut(usize, &mut [u8]),
        mut emit: impl FnMut(&[u8]) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut header = *b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\0\0\0\0\0\x08\x02\0\0\0\0\0\0\0\0\0\0\0IDAT\x78\x01";
        header[16..20].copy_from_slice(&self.width.to_be_bytes());
        header[20..24].copy_from_slice(&self.height.to_be_bytes());
        header[25] = if self.alpha { 6 } else { 2 };
        let ihdr_crc = !crc(!0, &header[12..29]);
        header[29..33].copy_from_slice(&ihdr_crc.to_be_bytes());
        let data_len = 6 + self.height * self.row.len() as u32;
        header[33..37].copy_from_slice(&data_len.to_be_bytes());
        emit(&header)?;
        let mut data_crc = crc(!0, &header[37..]);
        let (mut a, mut b) = (1u32, 0u32);
        // One byte-aligned DEFLATE stored block per row. The dimension bound
        // keeps its length representable in 16 bits. Zero is PNG's None filter.
        let len = (self.row.len() - 5) as u16;
        self.row[1..3].copy_from_slice(&len.to_le_bytes());
        self.row[3..5].copy_from_slice(&(!len).to_le_bytes());
        self.row[5] = 0;
        for y in 0..self.height as usize {
            self.row[0] = u8::from(y + 1 == self.height as usize);
            fill(y, &mut self.row[6..]);
            for block in self.row[5..].chunks(5552) {
                for &v in block {
                    a += u32::from(v);
                    b += a;
                }
                a %= 65521;
                b %= 65521;
            }
            data_crc = crc(data_crc, self.row);
            emit(self.row)?;
        }
        let mut tail = *b"\0\0\0\0\0\0\0\0\0\0\0\0IEND\xae\x42\x60\x82";
        tail[..4].copy_from_slice(&((b << 16) | a).to_be_bytes());
        data_crc = crc(data_crc, &tail[..4]);
        tail[4..8].copy_from_slice(&(!data_crc).to_be_bytes());
        emit(&tail)
    }
}
