//! Julia sets. Preview and export share the same coordinates and palette.
//! On export one row at a time goes straight into the PNG encoder.
use crate::model::Recipe;
use alloc::{sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicBool, Ordering};
use osaiku_image::encode_png::Encoder;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    Memory,
}
#[derive(Clone, Default)]
pub struct Stop(Arc<AtomicBool>);
impl Stop {
    pub fn request(&self) {
        self.0.store(true, Ordering::Release)
    }
    pub fn check(&self) -> Result<(), Failure> {
        if self.0.load(Ordering::Acquire) {
            Err(Failure::Cancelled)
        } else {
            Ok(())
        }
    }
}
pub type Size = (u16, u16);
pub const FULL: Size = (1920, 1080);

fn pixel(doc: Recipe, (w, h): Size, x: usize, y: usize) -> [u8; 3] {
    let (a, b) = [
        (-0.80, 0.156),
        (-0.4, 0.60),
        (0.285, 0.01),
        (-0.70176, -0.3842),
    ][doc.shape as usize];
    let step = 3.45 / (w as f32 * [1.0, 1.35, 1.8, 2.4, 3.2][doc.zoom as usize]);
    let mut re = (x as f32 + 0.5 - w as f32 * 0.5) * step;
    let mut im = (y as f32 + 0.5 - h as f32 * 0.5) * step;
    let mut depth = 0u32;
    while re * re + im * im < 4.0 && depth < 104 {
        (re, im) = (re * re - im * im + a, 2.0 * re * im + b);
        depth += 1;
    }
    if depth == 104 {
        return [10, 16, 36];
    }
    let stops = [
        [
            [10, 21, 49],
            [15, 111, 148],
            [42, 215, 194],
            [255, 245, 189],
        ],
        [[32, 17, 49], [152, 43, 86], [253, 111, 76], [255, 231, 141]],
        [
            [24, 16, 63],
            [76, 66, 182],
            [183, 129, 253],
            [255, 230, 252],
        ],
    ][doc.palette as usize];
    let n = depth * 48 / (depth + 8);
    let i = (n / 16) as usize;
    core::array::from_fn(|c| {
        ((stops[i][c] * (16 - n % 16) + stops[i + 1][c] * (n % 16)) / 16) as u8
    })
}

#[derive(Default)]
pub struct Preview {
    pub input: Option<(Recipe, Size)>,
    pub pixels: Vec<u32>,
    pub failed: bool,
}
impl Preview {
    pub fn work(&mut self) {
        let Some((doc, size @ (w, h))) = self.input else {
            return;
        };
        self.pixels.clear();
        self.failed = self
            .pixels
            .try_reserve_exact(w as usize * h as usize)
            .is_err();
        if self.failed {
            return;
        }
        for y in 0..h as usize {
            for x in 0..w as usize {
                let [r, g, b] = pixel(doc, size, x, y);
                self.pixels.push(u32::from_be_bytes([255, r, g, b]));
            }
        }
    }
}
pub struct Export {
    pub doc: Recipe,
    pub stop: Stop,
    pub result: Result<Vec<u8>, Failure>,
}
impl Export {
    pub fn work(&mut self) {
        self.result = png(self.doc, FULL, &self.stop);
    }
}
fn png(doc: Recipe, size @ (w, h): Size, stop: &Stop) -> Result<Vec<u8>, Failure> {
    stop.check()?;
    let mut scratch = [0u8; 6 + FULL.0 as usize * 3];
    let mut encoder =
        Encoder::new(w.into(), h.into(), false, &mut scratch).expect("fixed export dimensions");
    let mut file = Vec::new();
    file.try_reserve_exact(encoder.file_len() as usize)
        .map_err(|_| Failure::Memory)?;
    encoder.write(
        |y, row| {
            if stop.check().is_err() {
                return;
            }
            for (x, rgb) in row.chunks_exact_mut(3).enumerate() {
                rgb.copy_from_slice(&pixel(doc, size, x, y));
            }
        },
        |part| {
            stop.check()?;
            file.extend_from_slice(part);
            Ok(())
        },
    )?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_work_never_produces_a_partial_png() {
        let stop = Stop::default();
        let doc = crate::model::START[0];
        let png = png(doc, (64, 36), &stop).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        stop.request();
        assert_eq!(super::png(doc, FULL, &stop), Err(Failure::Cancelled));
    }
}
