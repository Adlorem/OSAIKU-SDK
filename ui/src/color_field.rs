//! A colour picker for an `ui-icon src` image: a saturation and brightness
//! field with a hue strip beside it. The application owns the pixels and
//! passes pointer positions through the same geometry, so a press lands on
//! the colour that is drawn there. Use `drag-pointer` on the image.
//!
//! The picture has to be as large as its element, so that positions in both are
//! the same: give the element a size and `text-size-adjust: none`. The gap between
//! the parts is clear, so its name must not start with `picture-`.
//!
//! ```
//! use osaiku_ui::{color_field::*, input::{self, Event}};
//!
//! struct Field { color: Hsv, held: Option<Part> }
//! impl Field {
//!     /// Same as in the style sheet.
//!     const SIZE: (usize, usize) = (200, 120);
//!     /// The events of the image. True when the colour is another one.
//!     fn event(&mut self, event: &Event) -> bool {
//!         let at = event.image_position().map(|(x, y)| (x as usize, y as usize));
//!         match (event.kind, at) {
//!             (input::IMAGE_PRESS, Some(at)) => self.held = hit(Self::SIZE, at),
//!             (input::IMAGE_DRAG, Some(_)) => {}
//!             _ => self.held = None,
//!         }
//!         let (Some(part), Some(at)) = (self.held, at) else { return false };
//!         self.color = value(Self::SIZE, at, part, self.color);
//!         true
//!     }
//!     /// After every change, for `images()`.
//!     fn draw(&self, pixels: &mut [u32]) { render(pixels, Self::SIZE, self.color) }
//! }
//! let mut field = Field { color: Hsv::from_rgb(0xdc2626), held: None };
//! let mut pixels = vec![0; 200 * 120];
//! field.draw(&mut pixels);
//! assert_eq!(pixels[0], 0xffff_ffff); // no saturation, full brightness
//! // Somebody types the grey of a text: the hue stays for the next drag.
//! field.color = field.color.follow(0x808080);
//! assert_eq!((field.color.hue, field.color.saturation), (0, 0));
//! # let _ = Field::event;
//! ```

use crate::pixel_control::{canvas, value_at};

/// Hue 0..=3599 tenths of a degree, saturation and brightness 0..=1000.
/// Kept apart from the RGB value: black and grey have no hue of their own and
/// must not lose the one the user chose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hsv {
    pub hue: u16,
    pub saturation: u16,
    pub value: u16,
}
impl Hsv {
    pub fn from_rgb(rgb: u32) -> Self {
        let [_, r, g, b] = rgb.to_be_bytes().map(i32::from);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let span = max - min;
        let hue = if span == 0 {
            0
        } else {
            let sector = if max == r {
                600 * (g - b) / span
            } else if max == g {
                1200 + 600 * (b - r) / span
            } else {
                2400 + 600 * (r - g) / span
            };
            sector.rem_euclid(3600)
        };
        Self {
            hue: hue as u16,
            saturation: if max == 0 {
                0
            } else {
                ((span * 1000 + max / 2) / max) as u16
            },
            value: ((max * 1000 + 127) / 255) as u16,
        }
    }
    /// `0xffRRGGBB`.
    pub fn rgb(self) -> u32 {
        let hue = u32::from(self.hue % 3600);
        let s = u32::from(self.saturation.min(1000));
        let v = u32::from(self.value.min(1000)) * 255;
        let (sector, part) = (hue / 600, hue % 600);
        let level = |weight: u32| {
            let part = u64::from(v) * u64::from(600_000 - s * weight);
            ((part + 300_000_000) / 600_000_000) as u32
        };
        let (full, low) = (level(0), level(600));
        let (up, down) = (level(600 - part), level(part));
        let (r, g, b) = match sector {
            0 => (full, up, low),
            1 => (down, full, low),
            2 => (low, full, up),
            3 => (low, down, full),
            4 => (up, low, full),
            _ => (full, low, down),
        };
        0xff00_0000 | r << 16 | g << 8 | b
    }
    /// Take the shade of `rgb`, but keep hue and saturation where the colour
    /// itself has none.
    pub fn follow(self, rgb: u32) -> Self {
        let mut next = Self::from_rgb(rgb);
        if next.value == 0 {
            next.saturation = self.saturation;
        }
        if next.saturation == 0 || next.value == 0 {
            next.hue = self.hue;
        }
        next
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Field,
    Hue,
}
const STRIP: usize = 16;
const GAP: usize = 8;

/// The width of the field, left of the hue strip.
fn field_width(width: usize) -> usize {
    width.saturating_sub(STRIP + GAP)
}
/// The part under a press. Keep it until the release and pass it to `value`.
pub fn hit((width, height): (usize, usize), (x, y): (usize, usize)) -> Option<Part> {
    if y >= height || field_width(width) == 0 {
        None
    } else if x < field_width(width) {
        Some(Part::Field)
    } else {
        (x >= width - STRIP && x < width).then_some(Part::Hue)
    }
}
/// The colour at a position, clamped to the pressed part.
pub fn value(
    (width, height): (usize, usize),
    (x, y): (usize, usize),
    part: Part,
    color: Hsv,
) -> Hsv {
    match part {
        Part::Field => Hsv {
            saturation: value_at(x, field_width(width), 1000),
            value: 1000 - value_at(y, height, 1000),
            ..color
        },
        Part::Hue => Hsv {
            hue: value_at(y, height, 3599),
            ..color
        },
    }
}
/// Paint straight ARGB. A buffer shorter than the size stays untouched.
pub fn render(pixels: &mut [u32], (width, height): (usize, usize), color: Hsv) {
    let field = field_width(width);
    let Some(pixels) = canvas(pixels, (width, height)) else {
        return;
    };
    if field == 0 || height == 0 {
        return;
    }
    let mark = (
        usize::from(color.saturation.min(1000)) * (field - 1) / 1000,
        (1000 - usize::from(color.value.min(1000))) * (height - 1) / 1000,
    );
    let row = usize::from(color.hue.min(3599)) * (height - 1) / 3599;
    for (y, line) in pixels.chunks_exact_mut(width).enumerate() {
        line[field..width - STRIP].fill(0);
        let value = 1000 - value_at(y, height, 1000);
        for (x, p) in line[..field].iter_mut().enumerate() {
            *p = Hsv {
                saturation: value_at(x, field, 1000),
                value,
                ..color
            }
            .rgb();
        }
        let dy = y.abs_diff(mark.1);
        if dy <= 5 {
            for x in mark.0.saturating_sub(5)..=(mark.0 + 5).min(field - 1) {
                let p = &mut line[x];
                // A ring that shows on any colour: dark inside light.
                let dx = x.abs_diff(mark.0);
                match dx * dx + dy * dy {
                    13..=20 => *p = 0xff00_0000,
                    21..=34 => *p = 0xffff_ffff,
                    _ => (),
                }
            }
        }
        let hue = Hsv {
            hue: (y * 3599 / (height - 1).max(1)) as u16,
            saturation: 1000,
            value: 1000,
        };
        line[width - STRIP..].fill(match y.abs_diff(row) {
            0 | 1 => 0xff00_0000,
            2 => 0xffff_ffff,
            _ => hue.rgb(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colours_round_trip_and_keep_their_hue_through_black() {
        for rgb in [
            0xff000000, 0xffffffff, 0xffff0000, 0xff00ff00, 0xff0000ff, 0xff808080,
        ] {
            assert_eq!(Hsv::from_rgb(rgb).rgb(), rgb);
        }
        for i in 0..4096u32 {
            let rgb = 0xff00_0000 | (i * 4099) & 0xff_ffff;
            let back = Hsv::from_rgb(rgb).rgb();
            for shift in [0, 8, 16] {
                let level = |v: u32| (v >> shift & 255) as i32;
                assert!((level(rgb) - level(back)).abs() <= 1, "{rgb:x} {back:x}");
            }
        }
        let blue = Hsv::from_rgb(0xff2040ff);
        assert_eq!(blue.follow(0xff000000).hue, blue.hue);
        assert_eq!(blue.follow(0xff777777).hue, blue.hue);
        assert_ne!(blue.follow(0xffff0000).hue, blue.hue);
    }
}
