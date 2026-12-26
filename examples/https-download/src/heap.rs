//! The TLS library allocates; this program has one thread.
use core::{
    alloc::{GlobalAlloc, Layout},
    cell::UnsafeCell,
    ptr::{null_mut, NonNull},
};
use linked_list_allocator::Heap;
use osaiku_runtime::private_memory::PrivateMemory;

const BYTES: usize = 2 * 1024 * 1024;

struct Allocator(UnsafeCell<Heap>);
// SAFETY: `threads = 1` in the manifest, and no allocation happens in a signal.
unsafe impl Sync for Allocator {}
#[global_allocator]
static HEAP: Allocator = Allocator(UnsafeCell::new(Heap::empty()));
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { &mut *self.0.get() }
            .allocate_first_fit(layout)
            .map_or(null_mut(), NonNull::as_ptr)
    }
    unsafe fn dealloc(&self, address: *mut u8, layout: Layout) {
        unsafe { (*self.0.get()).deallocate(NonNull::new_unchecked(address), layout) }
    }
}

/// Once, before the first allocation.
pub fn start() -> Option<()> {
    let mut memory = PrivateMemory::new(BYTES).ok()?;
    let bytes = memory.bytes_mut();
    unsafe { (*HEAP.0.get()).init(bytes.as_mut_ptr(), bytes.len()) };
    core::mem::forget(memory);
    Some(())
}
