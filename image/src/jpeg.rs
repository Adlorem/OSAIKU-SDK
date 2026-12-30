//! Baseline and extended sequential JPEG (SOF0/SOF1, 8-bit, Huffman):
//! greyscale, YCbCr or Adobe RGB, sampling factors 1-2, restart markers, and
//! the EXIF orientations that only mirror. One interleaved scan; progressive,
//! lossless and arithmetic-coded files, CMYK and rotating orientations are
//! refused. Decoding streams one MCU row at a time.
use crate::{check_size, reader::Reader, rgb, Error, Rows, Source, MAX_WIDTH};

/// One component's samples for one MCU row: up to 16 rows of the padded width.
const PLANE: usize = (MAX_WIDTH + 16) * 16;
/// Leading bytes of an EXIF segment read for the orientation tag.
const EXIF: usize = 4096;

/// Natural (row-major) position of each coefficient in zigzag order.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

#[derive(Clone, Copy)]
struct Huffman {
    /// Largest code of each length, -1 for none (JPEG Annex F.2.2.3).
    maxcode: [i32; 18],
    mincode: [i32; 17],
    valptr: [i32; 17],
    values: [u8; 256],
}
impl Huffman {
    const EMPTY: Self = Self {
        maxcode: [-1; 18],
        mincode: [0; 17],
        valptr: [0; 17],
        values: [0; 256],
    };
    fn build(&mut self, counts: &[u8; 16]) -> Result<(), Error> {
        let (mut code, mut k) = (0i32, 0i32);
        for length in 1..=16 {
            let count = i32::from(counts[length - 1]);
            self.valptr[length] = k;
            self.mincode[length] = code;
            code += count;
            k += count;
            if code > 1 << length {
                return Err(Error::Format);
            }
            self.maxcode[length] = if count > 0 { code - 1 } else { -1 };
            code <<= 1;
        }
        self.maxcode[17] = i32::MAX;
        Ok(())
    }
    fn decode<S: Source>(&self, bits: &mut Bits, input: &mut Reader<'_, S>) -> Result<u8, Error> {
        let mut code = bits.bit(input)? as i32;
        let mut length = 1;
        while code > self.maxcode[length] {
            length += 1;
            if length > 16 {
                return Err(Error::Format);
            }
            code = code << 1 | bits.bit(input)? as i32;
        }
        let index = self.valptr[length] + code - self.mincode[length];
        self.values
            .get(index as usize)
            .copied()
            .ok_or(Error::Format)
    }
}

struct Tables {
    quant: [[u16; 64]; 4],
    dc: [Huffman; 4],
    ac: [Huffman; 4],
}

pub(crate) struct Buffers {
    planes: [[u8; PLANE]; 3],
    row: [u32; MAX_WIDTH],
    exif: [u8; EXIF],
    tables: Tables,
}
impl Buffers {
    pub(crate) const EMPTY: Self = Self {
        planes: [[0; PLANE]; 3],
        row: [0; MAX_WIDTH],
        exif: [0; EXIF],
        tables: Tables {
            quant: [[0; 64]; 4],
            dc: [Huffman::EMPTY; 4],
            ac: [Huffman::EMPTY; 4],
        },
    };
}

#[derive(Clone, Copy, Default)]
struct Component {
    id: u8,
    h: usize,
    v: usize,
    quant: usize,
    dc: usize,
    ac: usize,
    predictor: i32,
}

/// The entropy-coded bit stream: 0xFF00 is a data 0xFF, any other marker
/// ends the data and reads as zero bits until a restart consumes it.
struct Bits {
    buffer: u32,
    count: u32,
    marker: Option<u8>,
}
impl Bits {
    fn bit<S: Source>(&mut self, input: &mut Reader<'_, S>) -> Result<u32, Error> {
        if self.count == 0 {
            let byte = if self.marker.is_some() {
                0
            } else {
                match input.byte()? {
                    0xff => match input.byte()? {
                        0 => 0xff,
                        marker => {
                            self.marker = Some(marker);
                            0
                        }
                    },
                    byte => byte,
                }
            };
            self.buffer = u32::from(byte);
            self.count = 8;
        }
        self.count -= 1;
        Ok((self.buffer >> self.count) & 1)
    }
    /// A `size`-bit magnitude, sign-extended as JPEG codes it (F.2.2.1).
    fn signed<S: Source>(&mut self, input: &mut Reader<'_, S>, size: u8) -> Result<i32, Error> {
        if size > 15 {
            return Err(Error::Format);
        }
        let mut value = 0i32;
        for _ in 0..size {
            value = value << 1 | self.bit(input)? as i32;
        }
        Ok(if size != 0 && value < 1 << (size - 1) {
            value - (1 << size) + 1
        } else {
            value
        })
    }
}

/// Mirroring requested by an EXIF orientation.
#[derive(Clone, Copy, Default)]
struct Flip {
    horizontal: bool,
    vertical: bool,
}

pub(crate) fn decode<S: Source>(
    input: &mut Reader<'_, S>,
    b: &mut Buffers,
    rows: &mut impl Rows,
) -> Result<(), Error> {
    input.skip(2)?;
    let mut frame: Option<(u32, u32, usize)> = None;
    let mut components = [Component::default(); 3];
    let mut interval = 0u32;
    let mut flip = Flip::default();
    let mut adobe_rgb = false;
    loop {
        let marker = next_marker(input)?;
        if matches!(marker, 0xd0..=0xd7 | 0x01) {
            continue;
        }
        if marker == 0xd8 {
            continue;
        }
        if marker == 0xd9 {
            return Err(Error::Format);
        }
        let length = usize::from(input.u16_be()?)
            .checked_sub(2)
            .ok_or(Error::Format)?;
        match marker {
            0xc0 | 0xc1 => {
                if frame.is_some() || length < 6 {
                    return Err(Error::Format);
                }
                let precision = input.byte()?;
                let height = u32::from(input.u16_be()?);
                let width = u32::from(input.u16_be()?);
                let count = usize::from(input.byte()?);
                if precision != 8 || height == 0 {
                    return Err(Error::Unsupported);
                }
                check_size(width, height)?;
                if !matches!(count, 1 | 3) {
                    return Err(Error::Unsupported);
                }
                if length != 6 + 3 * count {
                    return Err(Error::Format);
                }
                for component in &mut components[..count] {
                    component.id = input.byte()?;
                    let sampling = input.byte()?;
                    component.h = usize::from(sampling >> 4);
                    component.v = usize::from(sampling & 15);
                    component.quant = usize::from(input.byte()?);
                    if !(1..=2).contains(&component.h)
                        || !(1..=2).contains(&component.v)
                        || component.quant > 3
                    {
                        return Err(Error::Unsupported);
                    }
                }
                // A single component is never interleaved: one block per MCU.
                if count == 1 {
                    components[0].h = 1;
                    components[0].v = 1;
                }
                frame = Some((width, height, count));
            }
            0xc2 | 0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcc | 0xcd..=0xcf => {
                return Err(Error::Unsupported)
            }
            0xc4 => {
                let mut left = length;
                while left != 0 {
                    let class_id = input.byte()?;
                    let mut counts = [0u8; 16];
                    input.bytes(&mut counts)?;
                    let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
                    let (class, id) = (class_id >> 4, usize::from(class_id & 15));
                    if class > 1 || id > 3 || total > 256 || left < 17 + total {
                        return Err(Error::Format);
                    }
                    let table = if class == 0 {
                        &mut b.tables.dc[id]
                    } else {
                        &mut b.tables.ac[id]
                    };
                    table.values.fill(0);
                    input.bytes(&mut table.values[..total])?;
                    table.build(&counts)?;
                    left -= 17 + total;
                }
            }
            0xdb => {
                let mut left = length;
                while left != 0 {
                    let precision_id = input.byte()?;
                    let (wide, id) = (precision_id >> 4, usize::from(precision_id & 15));
                    let size = if wide == 1 { 128 } else { 64 };
                    if wide > 1 || id > 3 || left < 1 + size {
                        return Err(Error::Format);
                    }
                    for value in &mut b.tables.quant[id] {
                        *value = if wide == 1 {
                            input.u16_be()?
                        } else {
                            u16::from(input.byte()?)
                        };
                    }
                    left -= 1 + size;
                }
            }
            0xdd => {
                if length != 2 {
                    return Err(Error::Format);
                }
                interval = u32::from(input.u16_be()?);
            }
            0xe1 => {
                let read = length.min(EXIF);
                input.bytes(&mut b.exif[..read])?;
                input.skip((length - read) as u64)?;
                flip = orientation(&b.exif[..read])?;
            }
            0xee => {
                let read = length.min(12);
                let mut adobe = [0u8; 12];
                input.bytes(&mut adobe[..read])?;
                input.skip((length - read) as u64)?;
                adobe_rgb = read == 12 && &adobe[..5] == b"Adobe" && adobe[11] == 0;
            }
            0xda => {
                let (width, height, count) = frame.ok_or(Error::Format)?;
                if input.byte()? as usize != count || length != 4 + 2 * count {
                    // Each component in its own scan needs the whole image.
                    return Err(Error::Unsupported);
                }
                for _ in 0..count {
                    let id = input.byte()?;
                    let tables = input.byte()?;
                    let component = components[..count]
                        .iter_mut()
                        .find(|c| c.id == id)
                        .ok_or(Error::Format)?;
                    component.dc = usize::from(tables >> 4);
                    component.ac = usize::from(tables & 15);
                    if component.dc > 3 || component.ac > 3 {
                        return Err(Error::Format);
                    }
                }
                let (start, end, approximation) = (input.byte()?, input.byte()?, input.byte()?);
                if start != 0 || end != 63 || approximation != 0 {
                    return Err(Error::Unsupported);
                }
                let scan = Scan {
                    width,
                    height,
                    components: &mut components[..count],
                    interval,
                    flip,
                    rgb: adobe_rgb && count == 3,
                };
                return scan.decode(input, b, rows);
            }
            _ => input.skip(length as u64)?,
        }
    }
}

fn next_marker<S: Source>(input: &mut Reader<'_, S>) -> Result<u8, Error> {
    if input.byte()? != 0xff {
        return Err(Error::Format);
    }
    let mut marker = input.byte()?;
    while marker == 0xff {
        marker = input.byte()?;
    }
    Ok(marker)
}

/// Orientation tag 0x0112 of an APP1 "Exif" segment, as mirroring.
fn orientation(segment: &[u8]) -> Result<Flip, Error> {
    let Some(tiff) = segment.strip_prefix(b"Exif\0\0") else {
        return Ok(Flip::default());
    };
    let little = match tiff.get(..2) {
        Some(b"II") => true,
        Some(b"MM") => false,
        _ => return Ok(Flip::default()),
    };
    let u16_at = |at: usize| {
        tiff.get(at..at + 2).map(|b| {
            let b = [b[0], b[1]];
            if little {
                u16::from_le_bytes(b)
            } else {
                u16::from_be_bytes(b)
            }
        })
    };
    let u32_at = |at: usize| {
        tiff.get(at..at + 4).map(|b| {
            let b = [b[0], b[1], b[2], b[3]];
            if little {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            }
        })
    };
    let Some(ifd) = u32_at(4).map(|offset| offset as usize) else {
        return Ok(Flip::default());
    };
    let entries = u16_at(ifd).unwrap_or(0);
    for i in 0..usize::from(entries) {
        let at = ifd + 2 + i * 12;
        if u16_at(at) == Some(0x0112) {
            return match u16_at(at + 8) {
                None | Some(0 | 1) => Ok(Flip::default()),
                Some(2) => Ok(Flip {
                    horizontal: true,
                    vertical: false,
                }),
                Some(3) => Ok(Flip {
                    horizontal: true,
                    vertical: true,
                }),
                Some(4) => Ok(Flip {
                    horizontal: false,
                    vertical: true,
                }),
                // A quarter turn swaps width and height: rows cannot stream.
                Some(_) => Err(Error::Unsupported),
            };
        }
    }
    Ok(Flip::default())
}

struct Scan<'a> {
    width: u32,
    height: u32,
    components: &'a mut [Component],
    interval: u32,
    flip: Flip,
    rgb: bool,
}

impl Scan<'_> {
    fn decode<S: Source>(
        self,
        input: &mut Reader<'_, S>,
        b: &mut Buffers,
        rows: &mut impl Rows,
    ) -> Result<(), Error> {
        let h_max = self.components.iter().map(|c| c.h).max().unwrap_or(1);
        let v_max = self.components.iter().map(|c| c.v).max().unwrap_or(1);
        let mcus_x = (self.width as usize).div_ceil(8 * h_max);
        let mcus_y = (self.height as usize).div_ceil(8 * v_max);
        for c in self.components.iter_mut() {
            c.predictor = 0;
        }
        rows.begin(self.width, self.height)?;
        let mut bits = Bits {
            buffer: 0,
            count: 0,
            marker: None,
        };
        let mut block = [0i32; 64];
        let mut mcus = 0u32;
        for mcu_y in 0..mcus_y {
            for mcu_x in 0..mcus_x {
                if self.interval != 0 && mcus != 0 && mcus % self.interval == 0 {
                    restart(&mut bits, input)?;
                    for c in self.components.iter_mut() {
                        c.predictor = 0;
                    }
                }
                mcus += 1;
                for (index, c) in self.components.iter_mut().enumerate() {
                    let stride = mcus_x * c.h * 8;
                    for v in 0..c.v {
                        for h in 0..c.h {
                            read_block(&mut bits, input, &b.tables, c, &mut block)?;
                            let at = v * 8 * stride + (mcu_x * c.h + h) * 8;
                            idct(&block, &mut b.planes[index], at, stride);
                        }
                    }
                }
            }
            for line in 0..8 * v_max {
                let y = mcu_y * 8 * v_max + line;
                if y >= self.height as usize {
                    break;
                }
                let row = &mut b.row[..self.width as usize];
                let sample = |index: usize, x: usize| {
                    let c = &self.components[index];
                    let stride = mcus_x * c.h * 8;
                    b.planes[index][line * c.v / v_max * stride + x * c.h / h_max]
                };
                for (x, pixel) in row.iter_mut().enumerate() {
                    *pixel = if self.components.len() == 1 {
                        let v = sample(0, x);
                        rgb(v, v, v)
                    } else if self.rgb {
                        rgb(sample(0, x), sample(1, x), sample(2, x))
                    } else {
                        ycc(sample(0, x), sample(1, x), sample(2, x))
                    };
                }
                if self.flip.horizontal {
                    row.reverse();
                }
                let y = y as u32;
                let y = if self.flip.vertical {
                    self.height - 1 - y
                } else {
                    y
                };
                rows.row(y, row)?;
            }
        }
        Ok(())
    }
}

fn restart<S: Source>(bits: &mut Bits, input: &mut Reader<'_, S>) -> Result<(), Error> {
    bits.buffer = 0;
    bits.count = 0;
    let marker = match bits.marker.take() {
        Some(marker) => marker,
        None => next_marker(input)?,
    };
    if !(0xd0..=0xd7).contains(&marker) {
        return Err(Error::Format);
    }
    Ok(())
}

fn read_block<S: Source>(
    bits: &mut Bits,
    input: &mut Reader<'_, S>,
    tables: &Tables,
    c: &mut Component,
    out: &mut [i32; 64],
) -> Result<(), Error> {
    let quant = &tables.quant[c.quant];
    let dequantize = |value: i32, k: usize| {
        (value * i32::from(quant[k])).clamp(i32::from(i16::MIN), i32::from(i16::MAX))
    };
    out.fill(0);
    let size = tables.dc[c.dc].decode(bits, input)?;
    c.predictor = c.predictor.wrapping_add(bits.signed(input, size)?);
    out[0] = dequantize(c.predictor, 0);
    let mut k = 1;
    while k < 64 {
        let symbol = tables.ac[c.ac].decode(bits, input)?;
        let (run, size) = (usize::from(symbol >> 4), symbol & 15);
        if size == 0 {
            if run != 15 {
                break;
            }
            k += 16;
            continue;
        }
        k += run;
        if k > 63 {
            return Err(Error::Format);
        }
        out[ZIGZAG[k]] = dequantize(bits.signed(input, size)?, k);
        k += 1;
    }
    Ok(())
}

/// One 1-D pass of the integer IDCT of Loeffler, Ligtenberg and Moschytz, as
/// in IJG `jidctint`, constants scaled by 2^12. Returns the even part x0..x3
/// and the odd part t0..t3, which the caller combines and descales.
fn pass(s: [i64; 8]) -> [i64; 8] {
    let p1 = (s[2] + s[6]) * 2217;
    let t2 = p1 + s[6] * -7568;
    let t3 = p1 + s[2] * 3135;
    let t0 = (s[0] + s[4]) * 4096;
    let t1 = (s[0] - s[4]) * 4096;
    let (x0, x3, x1, x2) = (t0 + t3, t0 - t3, t1 + t2, t1 - t2);
    let (t0, t1, t2, t3) = (s[7], s[5], s[3], s[1]);
    let (p3, p4, p1, p2) = (t0 + t2, t1 + t3, t0 + t3, t1 + t2);
    let p5 = (p3 + p4) * 4816;
    let (t0, t1, t2, t3) = (t0 * 1223, t1 * 8410, t2 * 12586, t3 * 6149);
    let p1 = p5 + p1 * -3686;
    let p2 = p5 + p2 * -10498;
    let p3 = p3 * -8035;
    let p4 = p4 * -1598;
    [
        x0,
        x1,
        x2,
        x3,
        t0 + p1 + p3,
        t1 + p2 + p4,
        t2 + p2 + p3,
        t3 + p1 + p4,
    ]
}

/// Inverse DCT of one dequantized block into 8x8 samples at `at`.
fn idct(block: &[i32; 64], out: &mut [u8], at: usize, stride: usize) {
    let mut v = [0i64; 64];
    for column in 0..8 {
        let s: [i64; 8] = core::array::from_fn(|r| i64::from(block[r * 8 + column]));
        if s[1..].iter().all(|&c| c == 0) {
            for r in 0..8 {
                v[r * 8 + column] = s[0] * 4;
            }
            continue;
        }
        // Keep two extra bits of precision for the row pass.
        let [x0, x1, x2, x3, t0, t1, t2, t3] = pass(s);
        let (x0, x1, x2, x3) = (x0 + 512, x1 + 512, x2 + 512, x3 + 512);
        for (r, value) in [
            (0, x0 + t3),
            (7, x0 - t3),
            (1, x1 + t2),
            (6, x1 - t2),
            (2, x2 + t1),
            (5, x2 - t1),
            (3, x3 + t0),
            (4, x3 - t0),
        ] {
            v[r * 8 + column] = value >> 10;
        }
    }
    for r in 0..8 {
        let s: [i64; 8] = core::array::from_fn(|c| v[r * 8 + c]);
        let [x0, x1, x2, x3, t0, t1, t2, t3] = pass(s);
        // Descale 2^12 (constants), 2^2 (first pass) and 2^3 (the two
        // sqrt(8) normalisations), rounding, and shift back to 0..255.
        let bias = 65536 + (128 << 17);
        let (x0, x1, x2, x3) = (x0 + bias, x1 + bias, x2 + bias, x3 + bias);
        let row = &mut out[at + r * stride..at + r * stride + 8];
        for (c, value) in [
            (0, x0 + t3),
            (7, x0 - t3),
            (1, x1 + t2),
            (6, x1 - t2),
            (2, x2 + t1),
            (5, x2 - t1),
            (3, x3 + t0),
            (4, x3 - t0),
        ] {
            row[c] = (value >> 17).clamp(0, 255) as u8;
        }
    }
}

/// JFIF YCbCr to RGB in 16.16 fixed point.
fn ycc(y: u8, cb: u8, cr: u8) -> u32 {
    let y = i32::from(y) << 16;
    let (cb, cr) = (i32::from(cb) - 128, i32::from(cr) - 128);
    let channel = |value: i32| ((value + 32768) >> 16).clamp(0, 255) as u8;
    rgb(
        channel(y + 91881 * cr),
        channel(y - 22554 * cb - 46802 * cr),
        channel(y + 116130 * cb),
    )
}
