//! Opt-in accounting for test processes. The allocation owns its charge even
//! when a different thread drops it, or a new window has since been opened.
use super::std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::RefCell,
    marker::PhantomData,
    ptr,
    sync::{
        atomic::{AtomicUsize, Ordering::Relaxed},
        Arc,
    },
    thread_local,
};

#[derive(Default)]
struct Account {
    limit: AtomicUsize,
    used: AtomicUsize,
    peak: AtomicUsize,
    refused: AtomicUsize,
}

/// One simulated process. Clones refer to the same counters.
#[derive(Clone)]
pub struct Memory(Arc<Account>);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Usage {
    pub limit: usize,
    pub used: usize,
    pub peak: usize,
    pub refused: usize,
}

thread_local! {
    static ACTIVE: RefCell<Option<Memory>> = const { RefCell::new(None) };
}

impl Memory {
    pub fn new(limit: usize) -> Self {
        Self(Arc::new(Account {
            limit: AtomicUsize::new(limit),
            ..Account::default()
        }))
    }
    /// New requests see this limit. Live buffers keep their existing charge.
    pub fn set_limit(&self, bytes: usize) {
        self.0.limit.store(bytes, Relaxed);
    }
    pub fn usage(&self) -> Usage {
        let a = &self.0;
        Usage {
            limit: a.limit.load(Relaxed),
            used: a.used.load(Relaxed),
            peak: a.peak.load(Relaxed),
            refused: a.refused.load(Relaxed),
        }
    }
    /// Run application code. Calls can nest, and panic unwinding restores
    /// the previous scope. Just entering a scope allocates nothing.
    pub fn run<T>(&self, f: impl FnOnce() -> T) -> T {
        let _scope = self.enter();
        f()
    }
    pub fn enter(&self) -> Scope {
        Scope::set(Some(self.clone()))
    }
    fn take(&self, n: usize) -> bool {
        let a = &self.0;
        if n == 0 {
            return true;
        }
        match a.used.fetch_update(Relaxed, Relaxed, |old| {
            old.checked_add(n).filter(|v| *v <= a.limit.load(Relaxed))
        }) {
            Ok(old) => {
                a.peak.fetch_max(old + n, Relaxed);
                true
            }
            Err(_) => {
                a.refused.fetch_add(1, Relaxed);
                false
            }
        }
    }
    fn give(&self, n: usize) {
        self.0.used.fetch_sub(n, Relaxed);
    }
}

#[must_use]
pub struct Scope(Option<Memory>, PhantomData<*mut ()>);
impl Scope {
    fn set(next: Option<Memory>) -> Self {
        Self(ACTIVE.with(|s| s.replace(next)), PhantomData)
    }
}
impl Drop for Scope {
    fn drop(&mut self) {
        ACTIVE.with(|s| s.replace(self.0.take()));
    }
}
/// Allocate simulator or thread-library state outside the application budget.
pub fn unmetered<T>(f: impl FnOnce() -> T) -> T {
    let _scope = Scope::set(None);
    f()
}
pub(crate) fn current() -> Option<Memory> {
    ACTIVE
        .try_with(|s| s.try_borrow().ok().and_then(|v| v.clone()))
        .ok()
        .flatten()
}

/// Install as the global allocator in a host test executable. Mappings use
/// this allocator directly, even if the executable has its own allocator.
pub struct Metered;
type Header = Option<Memory>;
fn layout(l: Layout) -> Option<(Layout, usize)> {
    Layout::new::<Header>().extend(l).ok()
}

// SAFETY: all blocks, even uncharged ones, have the same header. Layout::extend
// gives the payload's offset and preserves both alignments. System never calls
// this allocator recursively. No lock, allocation or panic in the accounting path.
unsafe impl GlobalAlloc for Metered {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let Some((whole, offset)) = layout(l) else {
            return ptr::null_mut();
        };
        let account = current();
        if account.as_ref().is_some_and(|m| !m.take(l.size())) {
            return ptr::null_mut();
        }
        let base = unsafe { System.alloc(whole) };
        if base.is_null() {
            if let Some(m) = account {
                m.give(l.size())
            }
            return base;
        }
        unsafe {
            base.cast::<Header>().write(account);
            base.add(offset)
        }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        // This layout succeeded for the matching allocation.
        let (whole, offset) = unsafe { layout(l).unwrap_unchecked() };
        let base = unsafe { p.sub(offset) };
        if let Some(m) = unsafe { base.cast::<Header>().read() } {
            m.give(l.size())
        }
        unsafe { System.dealloc(base, whole) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let (whole, offset) = unsafe { layout(l).unwrap_unchecked() };
        let Ok(next) = Layout::from_size_align(size, l.align()) else {
            return ptr::null_mut();
        };
        let Some((new, _)) = layout(next) else {
            return ptr::null_mut();
        };
        let base = unsafe { p.sub(offset) };
        // The header can move inside System.realloc. Do not retain a reference.
        let account = unsafe { (&*base.cast::<Header>()).clone() };
        let extra = size.saturating_sub(l.size());
        if account.as_ref().is_some_and(|m| !m.take(extra)) {
            return ptr::null_mut();
        }
        let next = unsafe { System.realloc(base, whole, new.size()) };
        if let Some(m) = account {
            m.give(if next.is_null() {
                extra
            } else {
                l.size().saturating_sub(size)
            });
        }
        if next.is_null() {
            next
        } else {
            unsafe { next.add(offset) }
        }
    }
}
