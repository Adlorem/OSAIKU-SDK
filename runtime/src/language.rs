//! System UI language for an application. The hosted loop samples the kernel at
//! window creation and before rendering. Reading a label uses only local memory.
pub use osaiku_ui::language::{current, pack::Tag, tag, tag_of, Catalog, Domain, Message, EN};

/// UI language query. Operation zero returns the desktop's committed language.
pub const QUERY: u64 = 426;

pub const PACK_SIZE: u64 = 2;
pub const PACK_PAGE: u64 = 3;
/// Write the [`Listed`] with a place in the list of languages. Zero when there
/// is one.
pub const LISTED: u64 = 6;
/// Choose the language with a tag; needs `permission::DESKTOP_APPEARANCE_WRITE`.
/// The storage owner saves the choice, and then everything shows it.
pub const CHOOSE: u64 = 7;
/// How far the last choice is, as a [`Choice`].
pub const CHOICE: u64 = 8;

/// A language that the person can choose.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Listed {
    pub tag: [u8; 32],
    pub name: [u8; 96],
}
impl Listed {
    pub const EMPTY: Self = Self {
        tag: [0; 32],
        name: [0; 96],
    };
    pub fn new(tag: Tag, name: &str) -> Option<Self> {
        let mut listed = Self {
            tag: tag.bytes(),
            ..Self::EMPTY
        };
        // A zero ends the name.
        let place = listed.name[..95].get_mut(..name.len())?;
        place.copy_from_slice(name.as_bytes());
        Some(listed)
    }
    pub fn tag(&self) -> Option<Tag> {
        Tag::from_bytes(self.tag)
    }
    /// What the people who speak it call it.
    pub fn name(&self) -> &str {
        let end = self.name.iter().position(|b| *b == 0);
        core::str::from_utf8(&self.name[..end.unwrap_or(self.name.len())]).unwrap_or("")
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u64)]
pub enum Choice {
    /// The language that the person chose last is in use.
    Ready = 0,
    Saving = 1,
    /// It could not be saved, so the one before stays.
    Failed = 2,
}
impl Choice {
    pub fn from_word(word: u64) -> Self {
        match word {
            0 => Self::Ready,
            1 => Self::Saving,
            _ => Self::Failed,
        }
    }
}

#[test]
fn an_unknown_reply_does_not_confirm_a_language_change() {
    assert_eq!(Choice::from_word(0), Choice::Ready);
    assert_eq!(Choice::from_word(1), Choice::Saving);
    for reply in [2, 3, u64::MAX] {
        assert_eq!(Choice::from_word(reply), Choice::Failed);
    }
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn listed(index: usize) -> Option<Listed> {
    let mut listed = Listed::EMPTY;
    let out = (&raw mut listed) as u64;
    let size = core::mem::size_of::<Listed>() as u64;
    // SAFETY: the kernel writes at most these bytes, all of which are plain.
    let result = unsafe { crate::raw::syscall(QUERY, [LISTED, index as u64, 0, out, size]) };
    (result == 0).then_some(listed)
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn choose(tag: Tag) -> Result<(), isize> {
    let bytes = tag.bytes();
    let (at, len) = (bytes.as_ptr() as u64, bytes.len() as u64);
    // SAFETY: the kernel only reads these bytes.
    match unsafe { crate::raw::syscall(QUERY, [CHOOSE, at, len, 0, 0]) } as isize {
        0 => Ok(()),
        error => Err(error),
    }
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn choice() -> Choice {
    // SAFETY: this operation exchanges scalar values only.
    Choice::from_word(unsafe { crate::raw::syscall(QUERY, [CHOICE, 0, 0, 0, 0]) } as u64)
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn sync_tag(tag: u64, compositor: bool) -> bool {
    use osaiku_ui::language::pack::{self, Pack};
    if tag == EN || pack::installed(tag).is_some() {
        osaiku_ui::language::select(tag);
        return true;
    }
    let len = unsafe { crate::raw::syscall(QUERY, [PACK_SIZE, tag, 0, 0, 0]) } as usize;
    if !(1..=pack::MAX_VIEW_BYTES).contains(&len) {
        return false;
    }
    use crate::window_buffer::PrivateBytes;
    let Ok(mut owned) = (if compositor {
        PrivateBytes::compositor_catalog(len)
    } else {
        PrivateBytes::new(len)
    }) else {
        return false;
    };
    // These pages use a regular syscall output buffer even for private mappings.
    let mut page = [0u8; 1024];
    for (index, dst) in owned.bytes_mut().chunks_mut(page.len()).enumerate() {
        let n = unsafe {
            crate::raw::syscall(
                QUERY,
                [
                    PACK_PAGE,
                    tag,
                    (index * page.len()) as u64,
                    page.as_mut_ptr() as u64,
                    dst.len() as u64,
                ],
            )
        };
        if n != dst.len() as u64 {
            return false;
        }
        dst.copy_from_slice(&page[..dst.len()]);
    }
    if Pack::parse(owned.bytes()).is_none_or(|p| p.handle != tag) {
        return false;
    }
    if !pack::register(tag, || {
        Pack::parse(owned.freeze()).expect("validated catalog")
    }) {
        return false;
    }
    osaiku_ui::language::select(tag);
    true
}

// Host painters can select English or a previously installed in-memory catalog.
#[cfg(not(all(target_arch = "x86_64", target_os = "none")))]
pub fn sync_tag(tag: u64, _compositor: bool) -> bool {
    if tag != EN && osaiku_ui::language::pack::installed(tag).is_none() {
        return false;
    }
    osaiku_ui::language::select(tag);
    true
}

/// Synchronize a custom event loop before it prepares a view. Hosted windows
/// do this automatically. An unknown reply preserves the last supported tag.
pub fn refresh() -> u64 {
    #[cfg(all(target_arch = "x86_64", target_os = "none"))]
    {
        // Operation zero has no pointers, allocates nothing and grants no rights.
        let tag = unsafe { crate::raw::syscall(QUERY, [0; 5]) };
        if tag != current() {
            sync_tag(tag, false);
        }
    }
    current()
}
