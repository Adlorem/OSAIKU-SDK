#![no_std]
#![forbid(unsafe_code)]
//! Streaming still-image decoding for user-space processes: baseline JPEG,
//! non-interlaced PNG and uncompressed BMP. A decoder reads a forward-only
//! byte source once and hands each finished row to a sink, so its memory is
//! bounded by the row width, never by the image. Formats that need the whole
//! image in memory (progressive JPEG, interlaced PNG) are refused.
//!
//! No allocation and no OS dependency. [`Decoder`] holds every buffer; it is
//! large, so place it in static or session memory, never on a thread stack.
mod bmp;
pub mod encode_png;
mod inflate;
mod jpeg;
mod png;
mod reader;
pub mod scale;

use reader::Reader;

/// Largest accepted width and height, in pixels.
pub const MAX_DIMENSION: u32 = 8192;
pub(crate) const MAX_WIDTH: usize = MAX_DIMENSION as usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bmp,
    Png,
    Jpeg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The source failed or ended before the image did.
    Read,
    /// Not a supported format, or a malformed file.
    Format,
    /// A valid file using a feature these decoders refuse: progressive JPEG,
    /// interlaced PNG, CMYK, a rotated EXIF orientation, ...
    Unsupported,
    /// Width or height is zero or above [`MAX_DIMENSION`].
    Size,
    /// A checksum did not match.
    Corrupt,
    /// The sink refused a row.
    Sink,
}

/// Bytes of the file, in order.
pub trait Source {
    /// Fill the front of `out`; zero means the end of the file.
    fn read(&mut self, out: &mut [u8]) -> Result<usize, Error>;
}

/// Receives the decoded image.
pub trait Rows {
    /// Called once with the image size, before any row.
    fn begin(&mut self, width: u32, height: u32) -> Result<(), Error>;
    /// One complete row of `0x00RRGGBB` pixels, or `0xAARRGGBB` when using
    /// [`Decoder::decode_png_rgba`]. Rows arrive in any order
    /// (an uncompressed BMP is stored bottom-up), each exactly once.
    fn row(&mut self, y: u32, pixels: &[u32]) -> Result<(), Error>;
}

/// The format a file claims by its first bytes.
pub fn format(head: &[u8]) -> Option<Format> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Format::Png)
    } else if head.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(Format::Jpeg)
    } else if head.starts_with(b"BM") {
        Some(Format::Bmp)
    } else {
        None
    }
}

/// Working memory for one decode at a time.
pub struct Decoder {
    reader: reader::Buffer,
    bmp: bmp::Buffers,
    png: png::Buffers,
    jpeg: jpeg::Buffers,
}

impl Decoder {
    pub const EMPTY: Self = Self {
        reader: reader::Buffer::EMPTY,
        bmp: bmp::Buffers::EMPTY,
        png: png::Buffers::EMPTY,
        jpeg: jpeg::Buffers::EMPTY,
    };

    /// Decode one file into `rows`. Transparent PNG pixels are composed over
    /// `background` (`0x00RRGGBB`).
    pub fn decode(
        &mut self,
        source: &mut impl Source,
        rows: &mut impl Rows,
        background: u32,
    ) -> Result<Format, Error> {
        let mut input = Reader::new(source, &mut self.reader);
        let format = format(input.peek(8)?).ok_or(Error::Format)?;
        match format {
            Format::Bmp => bmp::decode(&mut input, &mut self.bmp, rows)?,
            Format::Png => png::decode(&mut input, &mut self.png, rows, Some(background))?,
            Format::Jpeg => jpeg::decode(&mut input, &mut self.jpeg, rows)?,
        }
        Ok(format)
    }

    /// Decode a non-interlaced PNG as straight-alpha `0xAARRGGBB` rows.
    /// Preserve the source color even when the pixel is fully transparent.
    pub fn decode_png_rgba(
        &mut self,
        source: &mut impl Source,
        rows: &mut impl Rows,
    ) -> Result<(), Error> {
        let mut input = Reader::new(source, &mut self.reader);
        if format(input.peek(8)?) != Some(Format::Png) {
            return Err(Error::Format);
        }
        png::decode(&mut input, &mut self.png, rows, None)
    }
}

/// Working memory for JPEG alone, a third the size of [`Decoder`]: for a
/// process that decodes only the JPEG files it was built with.
pub struct JpegDecoder {
    reader: reader::Buffer,
    jpeg: jpeg::Buffers,
}

impl JpegDecoder {
    pub const EMPTY: Self = Self {
        reader: reader::Buffer::EMPTY,
        jpeg: jpeg::Buffers::EMPTY,
    };

    /// Decode one JPEG file into `rows`; any other format is [`Error::Format`].
    pub fn decode(&mut self, source: &mut impl Source, rows: &mut impl Rows) -> Result<(), Error> {
        let mut input = Reader::new(source, &mut self.reader);
        if format(input.peek(8)?) != Some(Format::Jpeg) {
            return Err(Error::Format);
        }
        jpeg::decode(&mut input, &mut self.jpeg, rows)
    }
}

/// A file already in memory, as a [`Source`].
pub struct Bytes<'a> {
    data: &'a [u8],
}

impl<'a> Bytes<'a> {
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data }
    }
}

impl Source for Bytes<'_> {
    fn read(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        let n = out.len().min(self.data.len());
        out[..n].copy_from_slice(&self.data[..n]);
        self.data = &self.data[n..];
        Ok(n)
    }
}

pub(crate) fn check_size(width: u32, height: u32) -> Result<(), Error> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(Error::Size);
    }
    Ok(())
}

pub(crate) const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}
