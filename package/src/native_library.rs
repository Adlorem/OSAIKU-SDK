//! Native library ABI 1. Import-free x86-64 position-independent code, one RX
//! PT_LOAD with a single SysV dispatch entry. All mutable state belongs to the caller.
use crate::Error;
pub const KIND: u16 = 7;
pub const MAX_BYTES: u64 = crate::application::MAX_RESOURCE_BYTES;
pub const HEADER: usize = 120;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    pub entry: usize,
    /// Number of bytes in the ELF segment, before rounding to physical pages.
    pub mapped_bytes: usize,
}

/// Parse only the prefix the streaming installer retains. The signed descriptor
/// supplies the exact total length, including when the rest is not resident.
pub fn layout(header: &[u8], file_bytes: u64) -> Result<Layout, Error> {
    let h = header.get(..HEADER).ok_or(Error::Length)?;
    let w = |at| u16::from_le_bytes(h[at..at + 2].try_into().unwrap());
    let d = |at| u32::from_le_bytes(h[at..at + 4].try_into().unwrap());
    let q = |at| u64::from_le_bytes(h[at..at + 8].try_into().unwrap());
    let entry = q(24);
    let size = q(96);
    if h[..7] != *b"\x7fELF\x02\x01\x01"
        || w(16) != 3
        || w(18) != 62
        || d(20) != 1
        || q(32) != 64
        || w(52) != 64
        || w(54) != 56
        || w(56) != 1
        || d(64) != 1
        || d(68) != 5
        || q(72) != 0
        || q(80) != 0
        || q(104) != size
        || q(112) != 4096
        || size != file_bytes
        || file_bytes > MAX_BYTES
        || entry < HEADER as u64
        || entry >= size
    {
        return Err(Error::Manifest);
    }
    Ok(Layout {
        entry: entry as usize,
        mapped_bytes: size as usize,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_sealed_pic_segment_and_an_in_bounds_entry_are_required() {
        let mut h = [0; HEADER];
        h[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        for (i, v) in [(16, 3u16), (18, 62), (52, 64), (54, 56), (56, 1)] {
            h[i..i + 2].copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in [(20, 1u32), (64, 1), (68, 5)] {
            h[i..i + 4].copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in [(24, 128u64), (32, 64), (96, 200), (104, 200), (112, 4096)] {
            h[i..i + 8].copy_from_slice(&v.to_le_bytes());
        }
        assert_eq!(layout(&h, 200).unwrap().entry, 128);
        for (offset, byte) in [
            (16, 2),
            (24, 119),
            (24, 200),
            (56, 2),
            (64, 2),
            (68, 7),
            (72, 8),
            (80, 1),
            (96, 199),
            (104, 201),
            (112, 4),
        ] {
            let mut other = h;
            other[offset] = byte;
            assert!(layout(&other, 200).is_err(), "field {offset}");
        }
        assert!(layout(&h, 201).is_err());
        assert!(layout(&h[..119], 200).is_err());
    }
}
