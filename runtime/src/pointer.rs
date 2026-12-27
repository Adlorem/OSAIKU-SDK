//! What the mouse pointer looks like. The system draws the pointer over every
//! window, in a size that follows the height of the screen. It knows by itself
//! where a window is moved or resized and where its text fields are. An
//! application says it for a picture that it draws, see [`show`].
//!
//! A person chooses one of the drawn sets; the choice is saved with their other
//! settings.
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

/// What the pointer says about the place under it. Every set has all of them.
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
}
impl Shape {
    pub const ALL: [Self; 12] = [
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
    ];
    pub const fn index(self) -> u8 {
        self as u8
    }
    pub fn from_index(index: u64) -> Option<Self> {
        Self::ALL.get(usize::try_from(index).ok()?).copied()
    }
}

/// The set in use.
pub const GET: u64 = 0;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn chosen() -> Set {
    // SAFETY: this operation exchanges scalar values only.
    let index = unsafe { crate::raw::syscall(SYSCALL, [GET, 0, 0, 0, 0]) } as u64;
    Set::from_index(index).unwrap_or_default()
}

/// Choose a set; needs `permission::DESKTOP_APPEARANCE_WRITE`. The pointer
/// changes at once and the storage owner saves the choice shortly afterwards.
pub const CHOOSE: u64 = 1;
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn choose(set: Set) -> Result<(), isize> {
    // SAFETY: this operation exchanges scalar values only.
    match unsafe { crate::raw::syscall(SYSCALL, [CHOOSE, set.index().into(), 0, 0, 0]) } as isize {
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
}
