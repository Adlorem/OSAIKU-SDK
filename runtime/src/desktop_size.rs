//! How large the desktop is. The screen keeps the one mode that the computer
//! started it in. The desktop can be smaller: the system then draws all of it
//! in the chosen size and scales the finished picture to the whole screen, with
//! the graphics card or without one. Everything on it looks larger.
//!
//! The sizes come from the screen's own proportions, so every screen has some
//! and no list of screens is needed. A person chooses one; it is saved with
//! their other settings.
pub const SYSCALL: u64 = 439;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Size {
    pub width: u16,
    pub height: u16,
}
impl Size {
    /// The smallest desktop on which the windows and panels of the system fit.
    pub const SMALLEST: Self = Self {
        width: 1024,
        height: 576,
    };
    pub fn new(width: u32, height: u32) -> Option<Self> {
        let (width, height) = (u16::try_from(width).ok()?, u16::try_from(height).ok()?);
        (width != 0 && height != 0).then_some(Self { width, height })
    }
    pub const fn bits(self) -> u32 {
        (self.width as u32) << 16 | self.height as u32
    }
    pub fn from_bits(bits: u64) -> Option<Self> {
        let bits = u32::try_from(bits).ok()?;
        Self::new(bits >> 16, bits & 0xffff)
    }
    /// Every pixel of the desktop covers the same whole number of pixels of
    /// this screen, so nothing gets blurred.
    pub const fn whole_on(self, screen: Self) -> bool {
        self.width != 0
            && self.height != 0
            && screen.width % self.width == 0
            && screen.height % self.height == 0
    }
}

/// The parts of the screen's width and height that a desktop can have, from the
/// largest.
const PARTS: [(u32, u32); 5] = [(5, 6), (3, 4), (2, 3), (1, 2), (1, 3)];
/// The most sizes that a screen has.
pub const SIZES: usize = 1 + PARTS.len();

/// The sizes for one screen, from the largest, which is its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sizes {
    list: [Size; SIZES],
    count: usize,
}
impl Sizes {
    pub fn of(screen: Size) -> Self {
        let mut sizes = Self {
            list: [screen; SIZES],
            count: 1,
        };
        for (part, whole) in PARTS {
            // An odd number of pixels would only add another uneven step.
            let even = |side: u16| {
                let doubled = 2 * whole;
                ((u32::from(side) * part + doubled / 2) / doubled * 2) as u16
            };
            let size = Size {
                width: even(screen.width),
                height: even(screen.height),
            };
            if size.width >= Size::SMALLEST.width && size.height >= Size::SMALLEST.height {
                sizes.list[sizes.count] = size;
                sizes.count += 1;
            }
        }
        sizes
    }
    pub fn all(&self) -> &[Size] {
        &self.list[..self.count]
    }
    /// The size of the desktop for this choice: another screen than the one it
    /// was made for may not have it, and is then used whole.
    pub fn fitting(&self, chosen: Option<Size>) -> Size {
        chosen
            .filter(|size| self.all().contains(size))
            .unwrap_or(self.list[0])
    }
}

/// The size of the desktop now, as [`Size::bits`].
pub const GET: u64 = 0;
/// The size of the screen, as [`Size::bits`].
pub const SCREEN: u64 = 1;
/// Choose a size of [`Sizes`]; needs `permission::DESKTOP_APPEARANCE_WRITE`. The
/// desktop changes within a moment, open windows move onto it, and the storage
/// owner saves the choice. `SYSCALL_ERR_NOT_SUPPORTED`: the driver of the
/// graphics card draws the desktop and cannot scale it.
pub const CHOOSE: u64 = 2;

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
fn size(operation: u64) -> Option<Size> {
    // SAFETY: this operation exchanges scalar values only.
    Size::from_bits(unsafe { crate::raw::syscall(SYSCALL, [operation, 0, 0, 0, 0]) } as u64)
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn desktop() -> Option<Size> {
    size(GET)
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn screen() -> Option<Size> {
    size(SCREEN)
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn choose(size: Size) -> Result<(), isize> {
    let bits = u64::from(size.bits());
    // SAFETY: this operation exchanges scalar values only.
    match unsafe { crate::raw::syscall(SYSCALL, [CHOOSE, bits, 0, 0, 0]) } as isize {
        0 => Ok(()),
        error => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::vec::Vec;

    fn sizes(width: u16, height: u16) -> Vec<(u16, u16)> {
        Sizes::of(Size { width, height })
            .all()
            .iter()
            .map(|size| (size.width, size.height))
            .collect()
    }
    #[test]
    fn every_screen_has_sizes_of_its_own_shape() {
        assert_eq!(
            sizes(1920, 1080),
            [(1920, 1080), (1600, 900), (1440, 810), (1280, 720)]
        );
        assert_eq!(
            sizes(3840, 2160),
            [
                (3840, 2160),
                (3200, 1800),
                (2880, 1620),
                (2560, 1440),
                (1920, 1080),
                (1280, 720)
            ]
        );
        assert_eq!(
            sizes(1920, 1200),
            [(1920, 1200), (1600, 1000), (1440, 900), (1280, 800)]
        );
        assert_eq!(sizes(1366, 768), [(1366, 768), (1138, 640), (1024, 576)]);
        assert_eq!(sizes(1024, 768), [(1024, 768)]);
        assert_eq!(sizes(640, 480), [(640, 480)]);
    }
    #[test]
    fn a_size_is_never_larger_than_the_screen_nor_out_of_shape() {
        for width in (640..=4096u16).step_by(2) {
            for (w, h) in [(16, 9), (16, 10), (4, 3), (21, 9), (3, 2)] {
                let height = (u32::from(width) * h / w) as u16;
                let screen = Size { width, height };
                let all = Sizes::of(screen);
                assert_eq!(all.all()[0], screen);
                for pair in all.all().windows(2) {
                    assert!(pair[0].width > pair[1].width && pair[0].height > pair[1].height);
                }
                for size in &all.all()[1..] {
                    assert!(size.width % 2 == 0 && size.height % 2 == 0);
                    // Each side is at most one pixel away from its part.
                    let wide = u32::from(size.width) * u32::from(height);
                    let high = u32::from(size.height) * u32::from(width);
                    assert!(wide.abs_diff(high) < wide / 350, "{screen:?} {size:?}");
                }
            }
        }
    }
    #[test]
    fn a_choice_made_for_another_screen_leaves_the_whole_one() {
        let screen = Size::new(1920, 1080).unwrap();
        let sizes = Sizes::of(screen);
        assert_eq!(sizes.fitting(None), screen);
        assert_eq!(sizes.fitting(Size::new(2880, 1620)), screen);
        assert_eq!(
            sizes.fitting(Size::new(1600, 900)),
            Size::new(1600, 900).unwrap()
        );
    }
    #[test]
    fn a_size_survives_its_bits_and_an_error_is_none() {
        let size = Size::new(3840, 2160).unwrap();
        assert_eq!(Size::from_bits(size.bits().into()), Some(size));
        for bits in [0, 1920 << 16, 1080, 1 << 32 | 5, -1i64 as u64, -5i64 as u64] {
            assert_eq!(Size::from_bits(bits), None, "{bits:x}");
        }
        assert_eq!(Size::new(1 << 16, 1), None);
    }
    #[test]
    fn half_a_screen_stays_sharp() {
        let screen = Size::new(3840, 2160).unwrap();
        let sharp = |w, h| Size::new(w, h).unwrap().whole_on(screen);
        assert!(sharp(3840, 2160) && sharp(1920, 1080) && sharp(1280, 720));
        assert!(!sharp(3200, 1800) && !sharp(2560, 1440));
    }
}
