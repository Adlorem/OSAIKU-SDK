//! What the mouse pointer looks like. The system draws the pointer over every
//! window. It knows by itself where a window is moved or resized and where its
//! text fields are. An application says it for a picture that it draws, see
//! [`show`].
//!
//! A person chooses one of the drawn sets and its size, which otherwise follows
//! the height of the screen; both are saved with their other settings.
pub const SYSCALL: u64 = 437;

/// A drawn set. Settings keep the number of a set, so a new one goes to the end.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Set {
    /// Dark with a white edge.
    #[default]
    Dart = 0,
    /// White with a dark edge.
    Wedge = 1,
    /// Blue with a white edge.
    Blue = 2,
    /// White with a dark edge and a tail.
    Classic = 3,
}
impl Set {
    pub const ALL: [Self; 4] = [Self::Dart, Self::Wedge, Self::Blue, Self::Classic];
    pub const fn index(self) -> u8 {
        self as u8
    }
    pub fn from_index(index: u64) -> Option<Self> {
        Self::ALL.get(usize::try_from(index).ok()?).copied()
    }
}

/// How large the pointer is. Settings keep the number of a size, so a new one
/// goes to the end.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Size {
    /// Whatever suits the height of the screen.
    #[default]
    Automatic = 0,
    Px24 = 1,
    Px32 = 2,
    Px40 = 3,
    Px48 = 4,
    Px64 = 5,
}
impl Size {
    /// The sizes that are drawn, from the smallest.
    pub const DRAWN: [Self; 5] = [Self::Px24, Self::Px32, Self::Px40, Self::Px48, Self::Px64];
    /// The side of the square that holds a drawing, in the order of
    /// [`Size::DRAWN`].
    pub const PIXELS: [u32; Self::DRAWN.len()] = [24, 32, 40, 48, 64];
    pub const fn index(self) -> u8 {
        self as u8
    }
    pub fn from_index(index: u64) -> Option<Self> {
        match index {
            0 => Some(Self::Automatic),
            _ => Self::DRAWN.get(usize::try_from(index - 1).ok()?).copied(),
        }
    }
    /// Which of [`Size::DRAWN`] a screen of this height shows.
    pub const fn drawn(self, screen_height: u32) -> usize {
        match self {
            Self::Automatic => match screen_height {
                0..=1399 => 0,
                1400..=1799 => 1,
                1800..=2159 => 2,
                _ => 3,
            },
            chosen => chosen as usize - 1,
        }
    }
}

/// What a person chooses about the pointer.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Pointers {
    pub set: Set,
    pub size: Size,
}
impl Pointers {
    pub const fn bits(self) -> u16 {
        (self.size.index() as u16) << 8 | self.set.index() as u16
    }
    pub fn from_bits(bits: u64) -> Option<Self> {
        Some(Self {
            set: Set::from_index(bits & 0xff)?,
            size: Size::from_index(bits >> 8)?,
        })
    }
}

/// What the pointer says about the place under it. Every set has all of them.
/// Applications name a shape by its number, so a new one goes to the end.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Shape {
    #[default]
    Arrow = 0,
    /// The arrow while a button is down.
    Click = 1,
    /// The arrow while something is being started.
    Busy = 2,
    /// A link.
    Hand = 3,
    /// Text that takes a caret or can be selected.
    Text = 4,
    /// Something that is being moved, or can be in every direction.
    Move = 5,
    /// An edge or a corner that is being moved, or can be: left and right, up
    /// and down, and the two diagonals, named after where they start and end.
    SizeEw = 6,
    SizeNs = 7,
    SizeNwse = 8,
    SizeNesw = 9,
    /// Nothing can be done or dropped here.
    No = 10,
    /// A place to choose exactly.
    Cross = 11,
    /// The arrow with a file that is being dragged, over a place that takes it.
    Drag = 12,
}
impl Shape {
    pub const ALL: [Self; 13] = [
        Self::Arrow,
        Self::Click,
        Self::Busy,
        Self::Hand,
        Self::Text,
        Self::Move,
        Self::SizeEw,
        Self::SizeNs,
        Self::SizeNwse,
        Self::SizeNesw,
        Self::No,
        Self::Cross,
        Self::Drag,
    ];
    pub const fn index(self) -> u8 {
        self as u8
    }
    pub fn from_index(index: u64) -> Option<Self> {
        Self::ALL.get(usize::try_from(index).ok()?).copied()
    }
}

/// The set and the size in use.
pub const GET: u64 = 0;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn chosen() -> Pointers {
    // SAFETY: this operation exchanges scalar values only.
    let bits = unsafe { crate::raw::syscall(SYSCALL, [GET, 0, 0, 0, 0]) } as u64;
    Pointers::from_bits(bits).unwrap_or_default()
}

/// Choose a set and a size; needs `permission::DESKTOP_APPEARANCE_WRITE`. The
/// pointer changes at once and the storage owner saves the choice shortly
/// afterwards.
pub const CHOOSE: u64 = 1;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn choose(pointers: Pointers) -> Result<(), isize> {
    let bits = u64::from(pointers.bits());
    // SAFETY: this operation exchanges scalar values only.
    match unsafe { crate::raw::syscall(SYSCALL, [CHOOSE, bits, 0, 0, 0]) } as isize {
        0 => Ok(()),
        error => Err(error),
    }
}

/// The shape over one picture of the calling application, a `ui-icon` with an
/// action, until it says something else. It needs no permission: it shows only
/// over this picture of this application, in the window that has the focus.
/// While a button that was pressed on the picture is down it stays, wherever the
/// pointer goes. The last picture named counts.
pub const SHOW: u64 = 2;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn show(element: u32, shape: Shape) {
    // SAFETY: this operation exchanges scalar values only.
    unsafe { crate::raw::syscall(SYSCALL, [SHOW, shape.index().into(), element.into(), 0, 0]) };
}
#[cfg(not(any(target_os = "none", target_os = "uefi")))]
pub fn show(element: u32, shape: Shape) {
    if let Ok(system) = crate::host::system() {
        system.pointer(element, shape);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_set_and_a_shape_keep_their_numbers() {
        for (index, set) in Set::ALL.into_iter().enumerate() {
            assert_eq!(usize::from(set.index()), index);
            assert_eq!(Set::from_index(index as u64), Some(set));
        }
        for (index, shape) in Shape::ALL.into_iter().enumerate() {
            assert_eq!(usize::from(shape.index()), index);
            assert_eq!(Shape::from_index(index as u64), Some(shape));
        }
        assert_eq!(Set::from_index(Set::ALL.len() as u64), None);
        assert_eq!(Shape::from_index(Shape::ALL.len() as u64), None);
        // An error of the system is no set either.
        assert_eq!(Set::from_index(-1i64 as u64), None);
        assert_eq!(
            (Set::default(), Shape::default()),
            (Set::Dart, Shape::Arrow)
        );
    }
    #[test]
    fn a_choice_survives_its_bits_and_nothing_else_is_one() {
        let sizes = || core::iter::once(Size::Automatic).chain(Size::DRAWN);
        for (index, size) in sizes().enumerate() {
            assert_eq!(usize::from(size.index()), index);
            assert_eq!(Size::from_index(index as u64), Some(size));
            for set in Set::ALL {
                let chosen = Pointers { set, size };
                assert_eq!(Pointers::from_bits(chosen.bits().into()), Some(chosen));
            }
        }
        let beyond = 1 + Size::DRAWN.len() as u64;
        assert_eq!(Size::from_index(beyond), None);
        for bits in [Set::ALL.len() as u64, beyond << 8, 1 << 16, -1i64 as u64] {
            assert_eq!(Pointers::from_bits(bits), None, "{bits:x}");
        }
        assert_eq!(Pointers::from_bits(0), Some(Pointers::default()));
    }
    #[test]
    fn a_chosen_size_is_the_same_on_every_screen_and_the_automatic_one_follows_it() {
        let heights = [720, 1080, 1399, 1400, 1799, 1800, 2159, 2160];
        for (n, size) in Size::DRAWN.into_iter().enumerate() {
            assert!(heights.iter().all(|height| size.drawn(*height) == n));
        }
        let shown = heights.map(|height| Size::PIXELS[Size::Automatic.drawn(height)]);
        assert_eq!(shown, [24, 24, 24, 32, 32, 40, 40, 48]);
    }
}
