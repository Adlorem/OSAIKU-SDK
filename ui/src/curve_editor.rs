//! A tone curve for an `ui-icon src` image: a grid, an optional histogram, the
//! curve and its points. Horizontal is the input, vertical the output, both
//! 0..=255 with the origin at the bottom left. The application owns the points
//! and the pixels. Use `drag-pointer` on the image.

use crate::pixel_control::{canvas, value_at};

/// Colours of the parts, `0xAARRGGBB`.
#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub background: u32,
    pub grid: u32,
    pub histogram: u32,
    pub curve: u32,
    pub point: u32,
    pub selected: u32,
}
const REACH: usize = 7;

fn place(size: usize, value: u8) -> usize {
    let last = size.saturating_sub(1);
    let value = usize::from(value);
    (last / 255) * value + (last % 255) * value / 255
}
/// The input and output under a position. Positions outside clamp.
pub fn value((width, height): (usize, usize), (x, y): (usize, usize)) -> (u8, u8) {
    (
        value_at(x, width, 255) as u8,
        255 - value_at(y, height, 255) as u8,
    )
}
/// The nearest point within reach of a press.
pub fn hit(
    (width, height): (usize, usize),
    (x, y): (usize, usize),
    points: &[(u8, u8)],
) -> Option<usize> {
    points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let dx = place(width, p.0).abs_diff(x);
            let dy = place(height, 255 - p.1).abs_diff(y);
            (dx <= REACH && dy <= REACH).then(|| (dx * dx + dy * dy, i))
        })
        .filter(|(d, _)| *d <= REACH * REACH)
        .min()
        .map(|(_, i)| i)
}
/// `curve` maps every input to an output. A buffer shorter than the size stays
/// untouched.
pub fn render(
    pixels: &mut [u32],
    (width, height): (usize, usize),
    look: &Colors,
    histogram: Option<&[u32; 256]>,
    curve: &[u8; 256],
    points: &[(u8, u8)],
    selected: Option<usize>,
) {
    let Some(pixels) = canvas(pixels, (width, height)) else {
        return;
    };
    if width < 2 || height < 2 {
        return;
    }
    pixels.fill(look.background);
    if let Some(bins) = histogram {
        // The largest bin is often one clipped tone. Scale by the third.
        let mut top = [0u32; 3];
        for &n in bins {
            if n > top[0] {
                top = [n, top[0], top[1]];
            } else if n > top[1] {
                top = [top[0], n, top[1]];
            } else if n > top[2] {
                top[2] = n;
            }
        }
        let scale = u64::from(top[2].max(1));
        for x in 0..width {
            let bin = bins[x * 255 / (width - 1)];
            let tall = (u64::from(bin) * height as u64 / scale).min(height as u64) as usize;
            for y in height - tall..height {
                pixels[y * width + x] = look.histogram;
            }
        }
    }
    for i in 0..=4 {
        let (x, y) = (i * (width - 1) / 4, i * (height - 1) / 4);
        pixels[y * width..(y + 1) * width].fill(look.grid);
        for row in pixels.chunks_exact_mut(width) {
            row[x] = look.grid;
        }
    }
    let mut last = None;
    for x in 0..width {
        let y = place(height, 255 - curve[x * 255 / (width - 1)]);
        let from = last.replace(y).unwrap_or(y);
        for y in from.min(y)..=(from.max(y) + 1).min(height - 1) {
            pixels[y * width + x] = look.curve;
        }
    }
    for (i, p) in points.iter().enumerate() {
        let (cx, cy) = (place(width, p.0), place(height, 255 - p.1));
        let color = if selected == Some(i) {
            look.selected
        } else {
            look.point
        };
        for y in cy.saturating_sub(3)..=(cy + 3).min(height - 1) {
            for x in cx.saturating_sub(3)..=(cx + 3).min(width - 1) {
                let edge = x.abs_diff(cx).max(y.abs_diff(cy)) == 3;
                pixels[y * width + x] = if edge { look.curve } else { color };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    const LOOK: Colors = Colors {
        background: 1,
        grid: 2,
        histogram: 3,
        curve: 4,
        point: 5,
        selected: 6,
    };
    #[test]
    fn small_and_empty_buffers_are_left_alone() {
        let curve = [128; 256];
        for size in [(0, 0), (1, 1), (2, 2), (3, 50)] {
            let mut pixels = std::vec![9; size.0 * size.1];
            render(&mut pixels, size, &LOOK, None, &curve, &[(255, 255)], None);
        }
        let mut short = [9; 10];
        render(&mut short, (200, 120), &LOOK, None, &curve, &[], None);
        assert_eq!(short, [9; 10]);
    }
}
