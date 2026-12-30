//! Uncompressed Windows bitmaps: 24- and 32-bit (BI_RGB or 8-bit BI_BITFIELDS
//! masks) and 8-bit palettized, stored bottom-up or top-down.
use crate::{check_size, reader::Reader, rgb, Error, Rows, Source, MAX_WIDTH};

pub(crate) struct Buffers {
    line: [u8; MAX_WIDTH * 4],
    palette: [u32; 256],
    row: [u32; MAX_WIDTH],
}
impl Buffers {
    pub(crate) const EMPTY: Self = Self {
        line: [0; MAX_WIDTH * 4],
        palette: [0; 256],
        row: [0; MAX_WIDTH],
    };
}

const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
const FILE_HEADER: u32 = 14;

pub(crate) fn decode<S: Source>(
    input: &mut Reader<'_, S>,
    b: &mut Buffers,
    rows: &mut impl Rows,
) -> Result<(), Error> {
    let mut file = [0; FILE_HEADER as usize];
    input.bytes(&mut file)?;
    if &file[..2] != b"BM" {
        return Err(Error::Format);
    }
    let offset = u32::from_le_bytes([file[10], file[11], file[12], file[13]]);
    let info = input.u32_le()?;
    // The 12-byte OS/2 header and anything unknown are not read.
    if !matches!(info, 40 | 52 | 56 | 108 | 124) {
        return Err(Error::Unsupported);
    }
    let width = input.u32_le()? as i32;
    let height = input.u32_le()? as i32;
    let planes = input.u16_le()?;
    let depth = input.u16_le()?;
    let compression = input.u32_le()?;
    input.skip(12)?; // image size, horizontal and vertical resolution
    let colors = input.u32_le()?;
    input.skip(4)?; // important colours
    let mut consumed = FILE_HEADER + 40;
    // BI_BITFIELDS masks follow a 40-byte header and open the longer ones.
    let mut masks = [0x00ff_0000, 0x0000_ff00, 0x0000_00ff];
    if compression == BI_BITFIELDS {
        for mask in &mut masks {
            *mask = input.u32_le()?;
        }
        consumed += 12;
    }
    let header_end = FILE_HEADER + info.max(consumed - FILE_HEADER);
    input.skip(u64::from(header_end - consumed))?;
    consumed = header_end;

    let bottom_up = height > 0;
    let (width, height) = (width.unsigned_abs(), height.unsigned_abs());
    check_size(width, height)?;
    if planes != 1
        || !matches!(
            (depth, compression),
            (24, BI_RGB) | (32, BI_RGB) | (32, BI_BITFIELDS) | (8, BI_RGB)
        )
    {
        return Err(Error::Unsupported);
    }
    let shifts = masks.map(|mask: u32| {
        let shift = mask.trailing_zeros();
        (mask >> shift.min(31) == 0xff).then_some(shift)
    });
    let [Some(red), Some(green), Some(blue)] = shifts else {
        return Err(Error::Unsupported);
    };
    if depth == 8 {
        let count = if colors == 0 { 256 } else { colors };
        if count > 256 {
            return Err(Error::Format);
        }
        b.palette.fill(0);
        for entry in &mut b.palette[..count as usize] {
            let mut bgra = [0; 4];
            input.bytes(&mut bgra)?;
            *entry = rgb(bgra[2], bgra[1], bgra[0]);
        }
        consumed += count * 4;
    }
    let offset = offset.checked_sub(consumed).ok_or(Error::Format)?;
    input.skip(u64::from(offset))?;

    let stride = (width as usize * depth as usize).div_ceil(32) * 4;
    rows.begin(width, height)?;
    for i in 0..height {
        let line = &mut b.line[..stride];
        input.bytes(line)?;
        let row = &mut b.row[..width as usize];
        match depth {
            8 => {
                for (pixel, index) in row.iter_mut().zip(line.iter()) {
                    *pixel = b.palette[usize::from(*index)];
                }
            }
            24 => {
                for (pixel, bgr) in row.iter_mut().zip(line.chunks_exact(3)) {
                    *pixel = rgb(bgr[2], bgr[1], bgr[0]);
                }
            }
            _ => {
                for (pixel, bytes) in row.iter_mut().zip(line.chunks_exact(4)) {
                    let value = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                    let channel = |shift: u32| (value >> shift) as u8;
                    *pixel = rgb(channel(red), channel(green), channel(blue));
                }
            }
        }
        rows.row(if bottom_up { height - 1 - i } else { i }, row)?;
    }
    Ok(())
}
