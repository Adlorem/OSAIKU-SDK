//! Optional background operations on application-owned, tightly packed images.
use super::{dirty, Rect};
use crate::{abi::SYSCALL_ERR_INVALID_BUFFER, threads::TaskPool};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Each output entry describes one complete row. These are noncryptographic
/// change hints. A different layout or base requires a new complete scan.
pub fn fingerprint_rows<const N: usize>(
    pool: &'static TaskPool<N>,
    bytes: &[u8],
    stride: usize,
    out: &mut [[u64; 2]],
) -> Result<(), isize> {
    if stride == 0 || stride.checked_mul(out.len()) != Some(bytes.len()) {
        return Err(SYSCALL_ERR_INVALID_BUFFER);
    }
    pool.for_each_chunk_mut(out, 1, (256usize * 1024).div_ceil(stride), |y, hashes| {
        for (hash, row) in hashes
            .iter_mut()
            .zip(bytes[y * stride..].chunks_exact(stride))
        {
            *hash = dirty::fingerprint(row);
        }
    })
}

/// Resolve a paint hint, updating a private comparison image. An invalid hint
/// means a full scan. Empty damage means that no pixel in the hint changed.
/// The owner must replace the base after dropping an unpublished revision.
pub fn compare_pixels<const N: usize>(
    pool: &'static TaskPool<N>,
    previous: &mut [u32],
    pixels: &[u32],
    width: u32,
    height: u32,
    hint: Rect,
) -> Result<Rect, isize> {
    let stride = width as usize;
    if width == 0
        || height == 0
        || previous.len() != pixels.len()
        || stride.checked_mul(height as usize) != Some(pixels.len())
    {
        return Err(SYSCALL_ERR_INVALID_BUFFER);
    }
    if hint == Rect::default() {
        return Ok(hint);
    }
    let area = if hint.width != 0
        && hint.height != 0
        && hint.x.checked_add(hint.width).is_some_and(|x| x <= width)
        && hint.y.checked_add(hint.height).is_some_and(|y| y <= height)
    {
        hint
    } else {
        Rect {
            x: 0,
            y: 0,
            width,
            height,
        }
    };
    let left = AtomicU32::new(width);
    let top = AtomicU32::new(height);
    let right = AtomicU32::new(0);
    let bottom = AtomicU32::new(0);
    let start = area.y as usize * stride;
    let end = start + area.height as usize * stride;
    let grain = (128usize * 1024).div_ceil(area.width as usize);
    pool.for_each_chunk_mut(&mut previous[start..end], stride, grain, |offset, rows| {
        let mut dirty = Rect::default();
        for (row, data) in rows.chunks_exact_mut(stride).enumerate() {
            let y = area.y as usize + offset + row;
            let x = area.x as usize;
            let old = &mut data[x..x + area.width as usize];
            let at = y * stride + x;
            let new = &pixels[at..at + old.len()];
            if old == new {
                continue;
            }
            let l = old.iter().zip(new).position(|(a, b)| a != b).unwrap();
            let r = old.iter().zip(new).rposition(|(a, b)| a != b).unwrap() + 1;
            old[l..r].copy_from_slice(&new[l..r]);
            dirty = dirty.union(Rect {
                x: area.x + l as u32,
                y: y as u32,
                width: (r - l) as u32,
                height: 1,
            });
        }
        if dirty.width != 0 {
            left.fetch_min(dirty.x, Relaxed);
            right.fetch_max(dirty.x + dirty.width, Relaxed);
            top.fetch_min(dirty.y, Relaxed);
            bottom.fetch_max(dirty.y + dirty.height, Relaxed);
        }
    })?;
    let (x, y) = (left.into_inner(), top.into_inner());
    Ok(if x == width {
        Rect::default()
    } else {
        Rect {
            x,
            y,
            width: right.into_inner() - x,
            height: bottom.into_inner() - y,
        }
    })
}
