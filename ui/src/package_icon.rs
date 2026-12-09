//! Content-addressed artwork in a signed application. The full digest fits
//! the existing 56-byte presentation field, including its type prefix.
pub const NAME_BYTES: usize = 56;
pub const SIZES: [u16; 10] = [8, 12, 16, 20, 24, 32, 36, 40, 48, 56];
pub const BYTES: usize = {
    let mut total = 0;
    let mut i = 0;
    while i < SIZES.len() {
        let side = SIZES[i] as usize;
        total += side * side * 4;
        i += 1;
    }
    total
};

pub fn range(size: u16) -> Option<core::ops::Range<usize>> {
    let mut offset = 0;
    for side in SIZES {
        let end = offset + usize::from(side).pow(2) * 4;
        if size == side {
            return Some(offset..end);
        }
        offset = end;
    }
    None
}

pub fn fit(width: u32, height: u32) -> Option<u16> {
    SIZES
        .iter()
        .copied()
        .rev()
        .find(|s| u32::from(*s) <= width.min(height))
}

pub fn name(digest: &[u8; 32]) -> [u8; NAME_BYTES] {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut out = [0; NAME_BYTES];
    out[..4].copy_from_slice(b"svg:");
    let (mut value, mut bits, mut at) = (0u16, 0, 4);
    for byte in digest {
        value = (value << 8) | u16::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out[at] = ALPHABET[usize::from((value >> bits) & 31)];
            at += 1;
        }
    }
    out[at] = ALPHABET[usize::from((value << (5 - bits)) & 31)];
    out
}

pub fn digest(text: &str) -> Option<[u8; 32]> {
    let data = text.strip_prefix("svg:")?.as_bytes();
    if data.len() != NAME_BYTES - 4 {
        return None;
    }
    let mut out = [0; 32];
    let (mut value, mut bits, mut at) = (0u16, 0, 0);
    for &byte in data {
        let n = match byte {
            b'a'..=b'z' => byte - b'a',
            b'2'..=b'7' => byte - b'2' + 26,
            _ => return None,
        };
        value = (value << 5) | u16::from(n);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out[at] = (value >> bits) as u8;
            at += 1;
        }
    }
    (value & 15 == 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_icon_identity_and_atlas() {
        for d in [[0; 32], [255; 32], core::array::from_fn(|i| (i * 13) as u8)] {
            let text = name(&d);
            assert_eq!(digest(core::str::from_utf8(&text).unwrap()), Some(d));
            let mut invalid = text;
            invalid[55] = b'b';
            assert!(digest(core::str::from_utf8(&invalid).unwrap()).is_none());
        }
        assert_eq!(range(56).unwrap().end, BYTES);
        assert!(range(55).is_none());
        assert_eq!(fit(20, 19), Some(16));
    }
}
