//! Fitting an image to a target while it streams. Shrinking averages every
//! source pixel of a target pixel's box; enlarging repeats the nearest one.
//! Source rows may arrive in any order, as long as each comes once.
//!
//! Target pixels are straight ARGB: the image opaque, the area it leaves
//! uncovered the caller's `background`, which may be transparent.
use crate::{Error, Rows, MAX_WIDTH};

const OPAQUE: u32 = 0xff00_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Fill the target, keeping proportions; the excess is cropped evenly.
    Cover,
    /// Fill the target exactly, ignoring proportions.
    Stretch,
    /// The whole image, keeping proportions, centred on the background.
    Contain,
    /// Original size, centred; cropped where larger than the target.
    Center,
}

/// Receives finished target rows, each exactly once.
pub trait Target {
    fn row(&mut self, y: u32, pixels: &[u32]) -> Result<(), Error>;
}

pub struct Buffers {
    sums: [[u32; 3]; MAX_WIDTH],
    line: [u32; MAX_WIDTH],
    out: [u32; MAX_WIDTH],
}
impl Buffers {
    pub const EMPTY: Self = Self {
        sums: [[0; 3]; MAX_WIDTH],
        line: [0; MAX_WIDTH],
        out: [0; MAX_WIDTH],
    };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Rect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

/// A [`Rows`] sink that fits the image into `width` x `height` target rows.
pub struct Scaler<'a, T: Target> {
    buffers: &'a mut Buffers,
    target: &'a mut T,
    width: u32,
    height: u32,
    fit: Fit,
    background: u32,
    /// The screen the target stands for; the target itself unless a
    /// thumbnail says otherwise.
    screen: (u32, u32),
    /// The part of the image shown, and where it lands on the target.
    crop: Rect,
    place: Rect,
    /// The target row being averaged, and how many source rows it holds.
    pending: Option<u32>,
    count: u32,
}

impl<'a, T: Target> Scaler<'a, T> {
    pub fn new(
        buffers: &'a mut Buffers,
        target: &'a mut T,
        width: u32,
        height: u32,
        fit: Fit,
        background: u32,
    ) -> Result<Self, Error> {
        if width == 0 || height == 0 || width as usize > MAX_WIDTH {
            return Err(Error::Size);
        }
        Ok(Self {
            buffers,
            target,
            width,
            height,
            fit,
            background,
            screen: (width, height),
            crop: Rect::default(),
            place: Rect::default(),
            pending: None,
            count: 0,
        })
    }

    /// Fit as on a `width` x `height` screen shrunk to the target, for a
    /// thumbnail of what the screen will show.
    pub fn representing(mut self, width: u32, height: u32) -> Result<Self, Error> {
        if width == 0 || height == 0 {
            return Err(Error::Size);
        }
        self.screen = (width, height);
        Ok(self)
    }

    /// Emit the last averaged row; call after the decoder succeeds.
    pub fn finish(mut self) -> Result<(), Error> {
        self.flush()
    }

    fn emit(&mut self, y: u32) -> Result<(), Error> {
        let (place, width) = (self.place, self.width as usize);
        let b = &mut *self.buffers;
        let start = place.x as usize;
        let end = start + place.width as usize;
        b.out[..start].fill(self.background);
        b.out[start..end].copy_from_slice(&b.line[..place.width as usize]);
        b.out[end..width].fill(self.background);
        self.target.row(place.y + y, &b.out[..width])
    }

    fn flush(&mut self) -> Result<(), Error> {
        let Some(y) = self.pending.take() else {
            return Ok(());
        };
        let count = self.count;
        let b = &mut *self.buffers;
        for (pixel, sums) in b.line[..self.place.width as usize]
            .iter_mut()
            .zip(b.sums.iter_mut())
        {
            let channel = |sum: u32| (sum + count / 2) / count;
            *pixel = OPAQUE | channel(sums[0]) << 16 | channel(sums[1]) << 8 | channel(sums[2]);
            *sums = [0; 3];
        }
        self.count = 0;
        self.emit(y)
    }

    /// Shrink or enlarge one cropped source row horizontally into `line`.
    fn resample(&mut self, pixels: &[u32]) {
        let (crop, place) = (self.crop, self.place);
        let source = &pixels[crop.x as usize..(crop.x + crop.width) as usize];
        let (from, to) = (u64::from(crop.width), u64::from(place.width));
        for (i, pixel) in self.buffers.line[..place.width as usize]
            .iter_mut()
            .enumerate()
        {
            let i = i as u64;
            let start = (i * from / to) as usize;
            let end = (((i + 1) * from / to) as usize).max(start + 1);
            let mut sums = [0u32; 3];
            for value in &source[start..end] {
                sums[0] += value >> 16 & 0xff;
                sums[1] += value >> 8 & 0xff;
                sums[2] += value & 0xff;
            }
            let n = (end - start) as u32;
            let channel = |sum: u32| (sum + n / 2) / n;
            *pixel = OPAQUE | channel(sums[0]) << 16 | channel(sums[1]) << 8 | channel(sums[2]);
        }
    }
}

impl<T: Target> Rows for Scaler<'_, T> {
    fn begin(&mut self, width: u32, height: u32) -> Result<(), Error> {
        // The fit is decided on the screen the target stands for, then
        // scaled to the target: a thumbnail shows Center at screen scale.
        let (sw, sh) = self.screen;
        let (w, h) = (u64::from(width), u64::from(height));
        let (tw, th) = (u64::from(sw), u64::from(sh));
        let whole = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        let screen = Rect {
            x: 0,
            y: 0,
            width: sw,
            height: sh,
        };
        let centred = |outer: u32, inner: u32| (outer - inner) / 2;
        let (crop, place) = match self.fit {
            Fit::Stretch => (whole, screen),
            Fit::Cover => {
                let crop = if tw * h >= th * w {
                    let ch = ((th * w / tw) as u32).clamp(1, height);
                    Rect {
                        y: centred(height, ch),
                        height: ch,
                        ..whole
                    }
                } else {
                    let cw = ((tw * h / th) as u32).clamp(1, width);
                    Rect {
                        x: centred(width, cw),
                        width: cw,
                        ..whole
                    }
                };
                (crop, screen)
            }
            Fit::Contain => {
                let (pw, ph) = if tw * h <= th * w {
                    (sw, ((h * tw / w) as u32).clamp(1, sh))
                } else {
                    (((w * th / h) as u32).clamp(1, sw), sh)
                };
                let place = Rect {
                    x: centred(sw, pw),
                    y: centred(sh, ph),
                    width: pw,
                    height: ph,
                };
                (whole, place)
            }
            Fit::Center => {
                let (cw, ch) = (width.min(sw), height.min(sh));
                let crop = Rect {
                    x: centred(width, cw),
                    y: centred(height, ch),
                    width: cw,
                    height: ch,
                };
                let place = Rect {
                    x: centred(sw, cw),
                    y: centred(sh, ch),
                    width: cw,
                    height: ch,
                };
                (crop, place)
            }
        };
        let scale = |at: u32, length: u32, screen: u32, target: u32| {
            let to = |v: u32| (u64::from(v) * u64::from(target) / u64::from(screen)) as u32;
            let start = to(at).min(target - 1);
            (start, (to(at + length) - start).clamp(1, target - start))
        };
        let (x, width) = scale(place.x, place.width, sw, self.width);
        let (y, height) = scale(place.y, place.height, sh, self.height);
        self.crop = crop;
        self.place = Rect {
            x,
            y,
            width,
            height,
        };
        // Target rows the image does not reach.
        let out = &mut self.buffers.out[..self.width as usize];
        out.fill(self.background);
        for y in (0..self.place.y).chain(self.place.y + self.place.height..self.height) {
            self.target.row(y, out)?;
        }
        Ok(())
    }

    fn row(&mut self, y: u32, pixels: &[u32]) -> Result<(), Error> {
        let crop = self.crop;
        if y < crop.y || y >= crop.y + crop.height || pixels.len() < (crop.x + crop.width) as usize
        {
            return Ok(());
        }
        let r = u64::from(y - crop.y);
        let (from, to) = (u64::from(crop.height), u64::from(self.place.height));
        if to <= from {
            let target = (r * to / from) as u32;
            if self.pending != Some(target) {
                self.flush()?;
                self.pending = Some(target);
            }
            self.resample(pixels);
            let b = &mut *self.buffers;
            for (sums, value) in b.sums.iter_mut().zip(&b.line[..self.place.width as usize]) {
                sums[0] += value >> 16 & 0xff;
                sums[1] += value >> 8 & 0xff;
                sums[2] += value & 0xff;
            }
            self.count += 1;
            Ok(())
        } else {
            self.resample(pixels);
            let first = (r * to).div_ceil(from) as u32;
            let last = ((r + 1) * to).div_ceil(from) as u32;
            for target in first..last {
                self.emit(target)?;
            }
            Ok(())
        }
    }
}
