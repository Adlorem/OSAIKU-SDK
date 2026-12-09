//! System UI language for an application. The hosted loop samples the kernel at
//! window creation and before rendering. Reading a label uses only local memory.
pub use osaiku_ui::language::{current, is_polish, Catalog, Domain, Message, EN, PL};

/// UI language query. Operation zero returns the desktop's committed language.
pub const QUERY: u64 = 426;

pub const PACK_SIZE: u64 = 2;
pub const PACK_PAGE: u64 = 3;

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn sync_tag(tag: u64, compositor: bool) -> bool {
    use osaiku_ui::language::pack::{self, Pack};
    if matches!(tag, EN | PL) || pack::installed(tag).is_some() {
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

// Host painters can select a built-in or previously installed in-memory catalog.
#[cfg(not(all(target_arch = "x86_64", target_os = "none")))]
pub fn sync_tag(tag: u64, _compositor: bool) -> bool {
    if !matches!(tag, EN | PL) && osaiku_ui::language::pack::installed(tag).is_none() {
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
        let tag = unsafe { crate::raw::syscall(QUERY, [0, 1, 0, 0, 0]) };
        if tag != current() {
            sync_tag(tag, false);
        }
    }
    current()
}
