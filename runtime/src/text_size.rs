//! How large the person wants the text. The whole system follows: every window,
//! the taskbar, the start menu and the questions of the system. The hosted loop
//! asks for it before each frame, and views follow on their own, see
//! [`osaiku_ui::text_size`].
//!
//! A small desktop has no room for the largest text. The person's choice stays,
//! and the system uses the largest level before it that fits.
use osaiku_ui::text_size::Level;

pub const SYSCALL: u64 = 442;

/// What the person has chosen, what the desktop shows, and the largest level it
/// has room for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Levels {
    pub chosen: Level,
    pub shown: Level,
    pub largest: Level,
}
impl Levels {
    pub const fn bits(self) -> u32 {
        self.largest.index() << 16 | self.shown.index() << 8 | self.chosen.index()
    }
    pub fn from_bits(bits: u64) -> Option<Self> {
        let bits = u32::try_from(bits).ok()?;
        Some(Self {
            chosen: Level::from_index(bits & 0xff)?,
            shown: Level::from_index(bits >> 8 & 0xff)?,
            largest: Level::from_index(bits >> 16)?,
        })
    }
}

/// The levels, as [`Levels::bits`].
pub const GET: u64 = 0;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn levels() -> Option<Levels> {
    // SAFETY: this operation exchanges scalar values only.
    Levels::from_bits(unsafe { crate::raw::syscall(SYSCALL, [GET, 0, 0, 0, 0]) } as u64)
}

/// Choose a level; needs `permission::DESKTOP_APPEARANCE_WRITE`. The desktop
/// changes within a moment, and the storage owner saves the choice.
pub const CHOOSE: u64 = 1;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn choose(level: Level) -> Result<(), isize> {
    // SAFETY: this operation exchanges scalar values only.
    match unsafe { crate::raw::syscall(SYSCALL, [CHOOSE, level.index().into(), 0, 0, 0]) } as isize
    {
        0 => Ok(()),
        error => Err(error),
    }
}

/// Synchronize a custom event loop before it prepares a view. Hosted windows do
/// this automatically. A system without this setting leaves the size as it is.
pub fn refresh() -> Level {
    #[cfg(all(target_arch = "x86_64", target_os = "none"))]
    if let Some(levels) = levels() {
        osaiku_ui::text_size::select(levels.shown);
    }
    osaiku_ui::text_size::level()
}

#[cfg(test)]
mod tests {
    use super::*;
    use osaiku_ui::text_size::LEVELS;
    #[test]
    fn levels_survive_their_bits_and_an_error_is_none() {
        for chosen in LEVELS {
            for shown in LEVELS {
                for largest in LEVELS {
                    let levels = Levels {
                        chosen,
                        shown,
                        largest,
                    };
                    assert_eq!(Levels::from_bits(levels.bits().into()), Some(levels));
                }
            }
        }
        assert_eq!(Levels::from_bits(0), Some(Levels::default()));
        for bits in [
            4,
            4 << 8,
            4 << 16,
            1 << 24,
            1 << 32,
            -1i64 as u64,
            -38i64 as u64,
        ] {
            assert_eq!(Levels::from_bits(bits), None, "{bits:x}");
        }
    }
}
