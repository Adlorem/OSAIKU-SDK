//! Non-interlaced PNG: every colour type and bit depth, palette transparency,
//! chunk CRCs and the zlib Adler-32. Adam7 interlacing needs the whole image
//! and is refused.
use crate::{
    check_size,
    inflate::{Inflate, Input, Output},
    reader::Reader,
    rgb, Error, Rows, Source, MAX_WIDTH,
};

/// Filter byte plus the widest row: four 16-bit channels.
const LINE: usize = 1 + MAX_WIDTH * 8;

pub(crate) struct Buffers {
    inflate: Inflate,
    lines: [[u8; LINE]; 2],
    row: [u32; MAX_WIDTH],
    palette: [u32; 256],
    alpha: [u8; 256],
}
impl Buffers {
    pub(crate) const EMPTY: Self = Self {
        inflate: Inflate::EMPTY,
        lines: [[0; LINE]; 2],
        row: [0; MAX_WIDTH],
        palette: [0; 256],
        alpha: [0; 256],
    };
}

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
}
const CRC: [u32; 256] = crc_table();
pub(super) fn crc(state: u32, bytes: &[u8]) -> u32 {
    bytes.iter().fold(state, |c, &b| {
        CRC[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8)
    })
}

#[derive(Clone, Copy)]
struct Header {
    width: u32,
    height: u32,
    depth: u8,
    color: u8,
    transparent: Option<[u16; 3]>,
}
impl Header {
    fn channels(self) -> usize {
        match self.color {
            2 => 3,
            4 => 2,
            6 => 4,
            _ => 1,
        }
    }
    /// Bytes per row, without the filter byte.
    fn row_bytes(self) -> usize {
        (self.width as usize * self.channels() * usize::from(self.depth)).div_ceil(8)
    }
    /// Distance in bytes to the corresponding byte of the previous pixel.
    fn filter_distance(self) -> usize {
        (self.channels() * usize::from(self.depth) / 8).max(1)
    }
}

pub(crate) fn decode<S: Source>(
    input: &mut Reader<'_, S>,
    b: &mut Buffers,
    rows: &mut impl Rows,
    background: Option<u32>,
) -> Result<(), Error> {
    input.skip(8)?;
    let mut header = None;
    let mut palette = false;
    b.palette.fill(0);
    b.alpha.fill(0xff);
    // Chunks before the image data.
    let first_data = loop {
        let length = input.u32_be()?;
        let mut kind = [0; 4];
        input.bytes(&mut kind)?;
        if &kind == b"IDAT" {
            break length;
        }
        let mut state = crc(!0, &kind);
        let mut body = [0; 768];
        let read = |input: &mut Reader<'_, S>, out: &mut [u8], state: &mut u32| {
            input.bytes(out)?;
            *state = crc(*state, out);
            Ok::<(), Error>(())
        };
        match &kind {
            b"IHDR" => {
                if length != 13 || header.is_some() {
                    return Err(Error::Format);
                }
                let body = &mut body[..13];
                read(input, body, &mut state)?;
                let word = |at: usize| u32::from_be_bytes(body[at..at + 4].try_into().unwrap());
                let h = Header {
                    width: word(0),
                    height: word(4),
                    depth: body[8],
                    color: body[9],
                    transparent: None,
                };
                check_size(h.width, h.height)?;
                if !matches!(
                    (h.color, h.depth),
                    (0, 1 | 2 | 4 | 8 | 16) | (2 | 4 | 6, 8 | 16) | (3, 1 | 2 | 4 | 8)
                ) || body[10] != 0
                    || body[11] != 0
                {
                    return Err(Error::Format);
                }
                if body[12] != 0 {
                    return Err(Error::Unsupported);
                }
                header = Some(h);
            }
            b"PLTE" => {
                if length % 3 != 0 || length > 768 {
                    return Err(Error::Format);
                }
                let body = &mut body[..length as usize];
                read(input, body, &mut state)?;
                for (entry, rgb_) in b.palette.iter_mut().zip(body.chunks_exact(3)) {
                    *entry = rgb(rgb_[0], rgb_[1], rgb_[2]);
                }
                palette = true;
            }
            b"tRNS" if header.is_some_and(|h| h.color == 3) => {
                if length > 256 {
                    return Err(Error::Format);
                }
                let body = &mut body[..length as usize];
                read(input, body, &mut state)?;
                b.alpha[..body.len()].copy_from_slice(body);
            }
            b"tRNS" if background.is_none() => {
                let h = header.as_mut().ok_or(Error::Format)?;
                if !matches!(h.color, 0 | 2)
                    || length as usize != h.channels() * 2
                    || h.transparent.is_some()
                {
                    return Err(Error::Format);
                }
                let body = &mut body[..length as usize];
                read(input, body, &mut state)?;
                let mut key = [0; 3];
                for (value, pair) in key.iter_mut().zip(body.chunks_exact(2)) {
                    *value = u16::from_be_bytes([pair[0], pair[1]]);
                }
                h.transparent = Some(key);
            }
            b"IEND" => return Err(Error::Format),
            // An unknown critical chunk changes how the image is read.
            _ if kind[0].is_ascii_uppercase() => return Err(Error::Unsupported),
            _ => {
                let mut left = length as usize;
                while left != 0 {
                    let part = left.min(body.len());
                    read(input, &mut body[..part], &mut state)?;
                    left -= part;
                }
            }
        }
        if input.u32_be()? != !state {
            return Err(Error::Corrupt);
        }
    };
    let header = header.ok_or(Error::Format)?;
    if header.color == 3 && !palette {
        return Err(Error::Format);
    }
    rows.begin(header.width, header.height)?;

    let mut data = Data {
        input,
        left: first_data,
        state: crc(!0, b"IDAT"),
    };
    // zlib: deflate, a 32 KiB window at most, no preset dictionary.
    let method = data.byte()?;
    let flags = data.byte()?;
    if method & 0x0f != 8
        || method >> 4 > 7
        || (u16::from(method) << 8 | u16::from(flags)) % 31 != 0
    {
        return Err(Error::Format);
    }
    if flags & 0x20 != 0 {
        return Err(Error::Unsupported);
    }
    b.lines[0].fill(0);
    b.lines[1].fill(0);
    let mut lines = Lines {
        header,
        lines: &mut b.lines,
        current: 0,
        filled: 0,
        y: 0,
        row: &mut b.row,
        palette: &b.palette,
        alpha: &b.alpha,
        background,
        rows,
        adler: (1, 0),
    };
    b.inflate.run(&mut data, &mut lines)?;
    let adler = u32::from_be_bytes([data.byte()?, data.byte()?, data.byte()?, data.byte()?]);
    if adler != lines.adler.1 << 16 | lines.adler.0 {
        return Err(Error::Corrupt);
    }
    if lines.y != header.height {
        return Err(Error::Format);
    }
    data.finish()
}

/// The concatenated IDAT bodies, checked chunk by chunk.
struct Data<'r, 'a, S: Source> {
    input: &'r mut Reader<'a, S>,
    left: u32,
    state: u32,
}
impl<S: Source> Data<'_, '_, S> {
    fn end_chunk(&mut self) -> Result<(), Error> {
        if self.input.u32_be()? != !self.state {
            return Err(Error::Corrupt);
        }
        Ok(())
    }
    /// The image data ends exactly with the zlib stream.
    fn finish(&mut self) -> Result<(), Error> {
        if self.left != 0 {
            return Err(Error::Format);
        }
        self.end_chunk()
    }
}
impl<S: Source> Input for Data<'_, '_, S> {
    fn byte(&mut self) -> Result<u8, Error> {
        while self.left == 0 {
            self.end_chunk()?;
            self.left = self.input.u32_be()?;
            let mut kind = [0; 4];
            self.input.bytes(&mut kind)?;
            if &kind != b"IDAT" {
                return Err(Error::Format);
            }
            self.state = crc(!0, &kind);
        }
        let value = self.input.byte()?;
        self.state = crc(self.state, &[value]);
        self.left -= 1;
        Ok(value)
    }
}

/// Assembles inflated bytes into rows, unfilters and converts them.
struct Lines<'a, R: Rows> {
    header: Header,
    lines: &'a mut [[u8; LINE]; 2],
    current: usize,
    filled: usize,
    y: u32,
    row: &'a mut [u32; MAX_WIDTH],
    palette: &'a [u32; 256],
    alpha: &'a [u8; 256],
    background: Option<u32>,
    rows: &'a mut R,
    adler: (u32, u32),
}
impl<R: Rows> Output for Lines<'_, R> {
    fn byte(&mut self, value: u8) -> Result<(), Error> {
        self.adler.0 = (self.adler.0 + u32::from(value)) % 65521;
        self.adler.1 = (self.adler.1 + self.adler.0) % 65521;
        if self.y == self.header.height {
            return Err(Error::Format);
        }
        self.lines[self.current][self.filled] = value;
        self.filled += 1;
        if self.filled == 1 + self.header.row_bytes() {
            self.finish_row()?;
        }
        Ok(())
    }
}
impl<R: Rows> Lines<'_, R> {
    fn finish_row(&mut self) -> Result<(), Error> {
        let h = self.header;
        let length = h.row_bytes();
        let distance = h.filter_distance();
        let [first, second] = &mut *self.lines;
        let (line, previous) = if self.current == 0 {
            (first, &*second)
        } else {
            (second, &*first)
        };
        let filter = line[0];
        let (data, previous) = (&mut line[1..=length], &previous[1..=length]);
        for i in 0..length {
            let left = if i >= distance { data[i - distance] } else { 0 };
            let up = previous[i];
            let corner = if i >= distance {
                previous[i - distance]
            } else {
                0
            };
            data[i] = data[i].wrapping_add(match filter {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => paeth(left, up, corner),
                _ => return Err(Error::Format),
            });
        }
        convert(
            h,
            data,
            &mut self.row[..h.width as usize],
            self.palette,
            self.alpha,
            self.background,
        );
        self.rows.row(self.y, &self.row[..h.width as usize])?;
        self.y += 1;
        self.current ^= 1;
        self.filled = 0;
        Ok(())
    }
}

fn convert(
    h: Header,
    data: &[u8],
    row: &mut [u32],
    palette: &[u32; 256],
    alpha: &[u8; 256],
    background: Option<u32>,
) {
    let depth = usize::from(h.depth);
    let channels = h.channels();
    // The high byte of a 16-bit sample, or a whole 8-bit one.
    let sample = |pixel: usize, channel: usize| data[(pixel * channels + channel) * depth / 8];
    let packed = |pixel: usize| {
        let bit = pixel * depth;
        (data[bit / 8] >> (8 - depth - bit % 8)) & ((1u16 << depth) - 1) as u8
    };
    let over = |color: u32, alpha: u8| {
        let a = u32::from(alpha);
        let Some(background) = background else {
            return color | (a << 24);
        };
        let mix = |shift: u32| {
            let front = (color >> shift) & 0xff;
            let back = (background >> shift) & 0xff;
            ((front * a + back * (255 - a) + 127) / 255) << shift
        };
        mix(16) | mix(8) | mix(0)
    };
    let keyed = |x: usize, color: u32| {
        if background.is_some() {
            return color;
        }
        // Compare tRNS at the source precision, before scaling to eight bits.
        let transparent = h.transparent.is_some_and(|key| {
            (0..channels).all(|c| {
                let v = match depth {
                    16 => {
                        let at = (x * channels + c) * 2;
                        u16::from_be_bytes([data[at], data[at + 1]])
                    }
                    8 => u16::from(sample(x, c)),
                    _ => u16::from(packed(x)),
                };
                key[c] == v
            })
        });
        if transparent {
            color
        } else {
            color | 0xff00_0000
        }
    };
    for (x, pixel) in row.iter_mut().enumerate() {
        *pixel = match h.color {
            0 => {
                let v = if depth < 8 {
                    (u16::from(packed(x)) * 255 / ((1 << depth) - 1)) as u8
                } else {
                    sample(x, 0)
                };
                keyed(x, rgb(v, v, v))
            }
            2 => keyed(x, rgb(sample(x, 0), sample(x, 1), sample(x, 2))),
            3 => {
                let index = usize::from(if depth < 8 { packed(x) } else { sample(x, 0) });
                over(palette[index], alpha[index])
            }
            4 => {
                let v = sample(x, 0);
                over(rgb(v, v, v), sample(x, 1))
            }
            _ => over(rgb(sample(x, 0), sample(x, 1), sample(x, 2)), sample(x, 3)),
        };
    }
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}
