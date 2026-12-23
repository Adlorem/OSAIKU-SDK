//! Geometry shared by controls drawn into application-owned ARGB images.

pub(crate) fn canvas(pixels: &mut [u32], (w, h): (usize, usize)) -> Option<&mut [u32]> {
    pixels.get_mut(..w.checked_mul(h)?)
}

/// Clamp the pointer to the axis and round to the nearest control value.
pub(crate) fn value_at(position: usize, size: usize, max: u16) -> u16 {
    let last = size.saturating_sub(1).max(1);
    let position = position.min(last);
    let max = usize::from(max);
    if let Some(n) = position
        .checked_mul(max)
        .and_then(|n| n.checked_add(last / 2))
    {
        (n / last) as u16
    } else {
        ((position as u128 * max as u128 + (last / 2) as u128) / last as u128) as u16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimensions_and_positions_are_bounded() {
        assert!(canvas(&mut [0; 8], (usize::MAX / 2 + 1, 2)).is_none());
        assert_eq!(value_at(0, 0, 255), 0);
        assert_eq!(value_at(1, 3, 255), 128);
        assert_eq!(value_at(usize::MAX, usize::MAX, 3599), 3599);
    }
}
