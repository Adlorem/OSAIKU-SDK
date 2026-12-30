//! Memory for `Box`, `Vec`, `String` and everything else of `alloc`, for any
//! number of threads:
//!
//! ```ignore
//! extern crate alloc;
//! #[global_allocator]
//! static HEAP: osaiku_heap::Heap = osaiku_heap::Heap::new();
//! ```
//!
//! It needs no start and has no size of its own: it takes memory from the system
//! when it is asked for some, as far as `memory_bytes` of the package allows. An
//! allocation above 32 KiB is a mapping of its own and goes back to the system
//! when it is dropped. Smaller ones are kept for the next one of that size.
//!
//! Where nothing is left, `Box` and `Vec::push` end the program. Ask with
//! `Vec::try_reserve_exact` for whatever can be large, such as a picture, and
//! tell the person when it is refused.
//!
//! In a build for the developer's computer the same line uses the memory of that
//! computer.
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
use core::alloc::{GlobalAlloc, Layout};

pub struct Heap(System);
impl Heap {
    #[allow(clippy::new_without_default)] // It is only ever a static.
    pub const fn new() -> Self {
        Self(NEW)
    }
}
// SAFETY: both allocators behind it are allocators.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { self.0.alloc(layout) }
    }
    unsafe fn dealloc(&self, address: *mut u8, layout: Layout) {
        unsafe { self.0.dealloc(address, layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        unsafe { self.0.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, address: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        unsafe { self.0.realloc(address, layout, size) }
    }
}

#[cfg(not(target_os = "none"))]
extern crate std;
#[cfg(not(target_os = "none"))]
use std::alloc::System;
#[cfg(not(target_os = "none"))]
const NEW: System = System;

#[cfg(target_os = "none")]
type System = pages::Classes<native::Mappings>;
#[cfg(target_os = "none")]
const NEW: System = pages::Classes::new(native::Mappings);

#[cfg(any(test, target_os = "none"))]
mod pages {
    use core::{
        alloc::{GlobalAlloc, Layout},
        cell::UnsafeCell,
        ptr::null_mut,
        sync::atomic::{AtomicBool, Ordering},
    };

    pub const PAGE: usize = 4096;
    /// The smallest and the largest size that is kept, as powers of two.
    const FIRST: u32 = 4;
    const LAST: u32 = 15;
    const CLASSES: usize = (LAST - FIRST + 1) as usize;
    /// What is taken from the system at once for a class.
    const RUN: usize = 64 * 1024;

    /// Zeroed memory in whole pages.
    pub trait Pages {
        /// Null when there is none.
        fn take(&self, bytes: usize) -> *mut u8;
        /// # Safety
        /// The whole of one `take`, which nothing uses any more.
        unsafe fn give(&self, address: *mut u8, bytes: usize);
        /// Let the thread that holds the lock go on.
        fn pause(&self);
    }

    /// Free blocks of one size each, linked through their first word.
    pub struct Classes<P> {
        pages: P,
        held: AtomicBool,
        free: UnsafeCell<[*mut u8; CLASSES]>,
    }
    // SAFETY: `free` and the blocks in it are used under `held` only.
    unsafe impl<P: Sync> Sync for Classes<P> {}

    impl<P: Pages> Classes<P> {
        pub const fn new(pages: P) -> Self {
            Self {
                pages,
                held: AtomicBool::new(false),
                free: UnsafeCell::new([null_mut(); CLASSES]),
            }
        }
        /// The class that holds this layout. None for a mapping of its own.
        fn class(layout: Layout) -> Option<usize> {
            let bits = layout
                .size()
                .max(layout.align())
                .checked_next_power_of_two()?
                .trailing_zeros()
                .max(FIRST);
            (bits <= LAST && layout.align() <= PAGE).then_some((bits - FIRST) as usize)
        }
        fn with<T>(&self, class: usize, work: impl FnOnce(&mut *mut u8) -> T) -> T {
            while self.held.swap(true, Ordering::Acquire) {
                self.pages.pause();
            }
            // SAFETY: `held` admits one thread, and `work` cannot come back here.
            let result = work(unsafe { &mut (*self.free.get())[class] });
            self.held.store(false, Ordering::Release);
            result
        }
        /// Split a new run into blocks: one for the caller, the rest for later.
        fn refill(&self, class: usize) -> *mut u8 {
            let block = 1usize << (FIRST + class as u32);
            let bytes = RUN.max(4 * block);
            let run = self.pages.take(bytes);
            if run.is_null() {
                return run;
            }
            self.with(class, |free| {
                for at in (block..bytes).step_by(block) {
                    // SAFETY: a block of this new run, large enough for a pointer
                    // and aligned to the smaller of its size and a page.
                    unsafe {
                        let next = run.add(at);
                        next.cast::<*mut u8>().write(*free);
                        *free = next;
                    }
                }
            });
            run
        }
    }
    unsafe impl<P: Pages> GlobalAlloc for Classes<P> {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let Some(class) = Self::class(layout) else {
                return if layout.align() <= PAGE {
                    self.pages.take(layout.size())
                } else {
                    null_mut()
                };
            };
            let block = self.with(class, |free| {
                let block = *free;
                if !block.is_null() {
                    // SAFETY: a free block, written by `refill` or `dealloc`.
                    *free = unsafe { block.cast::<*mut u8>().read() };
                }
                block
            });
            if block.is_null() {
                self.refill(class)
            } else {
                block
            }
        }
        unsafe fn dealloc(&self, address: *mut u8, layout: Layout) {
            match Self::class(layout) {
                Some(class) => self.with(class, |free| {
                    // SAFETY: the caller gives the block back.
                    unsafe { address.cast::<*mut u8>().write(*free) };
                    *free = address;
                }),
                // SAFETY: `alloc` took exactly this for the same layout.
                None => unsafe { self.pages.give(address, layout.size()) },
            }
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            // SAFETY: the caller's.
            let address = unsafe { self.alloc(layout) };
            // Pages of the system are zeroed already.
            if !address.is_null() && Self::class(layout).is_some() {
                // SAFETY: just allocated with this size.
                unsafe { address.write_bytes(0, layout.size()) };
            }
            address
        }
        unsafe fn realloc(&self, address: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            // SAFETY: the caller has checked the new size for this alignment.
            let new = unsafe { Layout::from_size_align_unchecked(size, layout.align()) };
            let stays = match (Self::class(layout), Self::class(new)) {
                (None, None) => layout.size().div_ceil(PAGE) == size.div_ceil(PAGE),
                (old, new) => old == new,
            };
            if stays {
                return address;
            }
            // SAFETY: two separate allocations; the old one ends here.
            unsafe {
                let to = self.alloc(new);
                if !to.is_null() {
                    to.copy_from_nonoverlapping(address, size.min(layout.size()));
                    self.dealloc(address, layout);
                }
                to
            }
        }
    }
}

#[cfg(target_os = "none")]
mod native {
    use osaiku_runtime::{private_memory::PrivateMemory, scheduler_yield};

    pub struct Mappings;
    impl super::pages::Pages for Mappings {
        fn take(&self, bytes: usize) -> *mut u8 {
            PrivateMemory::new(bytes)
                .map_or(core::ptr::null_mut(), |memory| memory.leak().as_mut_ptr())
        }
        unsafe fn give(&self, address: *mut u8, bytes: usize) {
            // SAFETY: the caller's; `take` leaked exactly this mapping.
            drop(unsafe { PrivateMemory::reclaim(address, bytes) });
        }
        fn pause(&self) {
            scheduler_yield();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::pages::{Classes, Pages, PAGE};
    use core::{
        alloc::{GlobalAlloc, Layout},
        sync::atomic::{AtomicUsize, Ordering::Relaxed},
    };
    use std::{alloc::System, thread, vec::Vec};

    /// Pages of this computer, up to a budget.
    struct Budget {
        used: AtomicUsize,
        limit: usize,
    }
    fn whole(bytes: usize) -> Layout {
        Layout::from_size_align(bytes.next_multiple_of(PAGE), PAGE).unwrap()
    }
    impl Pages for Budget {
        fn take(&self, bytes: usize) -> *mut u8 {
            let layout = whole(bytes);
            if self.used.fetch_add(layout.size(), Relaxed) + layout.size() > self.limit {
                self.used.fetch_sub(layout.size(), Relaxed);
                return core::ptr::null_mut();
            }
            unsafe { System.alloc_zeroed(layout) }
        }
        unsafe fn give(&self, address: *mut u8, bytes: usize) {
            let layout = whole(bytes);
            self.used.fetch_sub(layout.size(), Relaxed);
            unsafe { System.dealloc(address, layout) }
        }
        fn pause(&self) {
            thread::yield_now();
        }
    }
    fn heap(limit: usize) -> Classes<Budget> {
        Classes::new(Budget {
            used: AtomicUsize::new(0),
            limit,
        })
    }
    #[test]
    fn a_large_allocation_goes_back_and_a_refused_one_leaves_nothing() {
        let heap = heap(1 << 20);
        let layout = Layout::from_size_align(700_000, 16).unwrap();
        for _ in 0..4 {
            // Without its return the second one would not fit.
            unsafe {
                let first = heap.alloc_zeroed(layout);
                assert!(!first.is_null() && heap.alloc(layout).is_null());
                assert!((0..layout.size()).all(|i| *first.add(i) == 0));
                first.write_bytes(7, layout.size());
                heap.dealloc(first, layout);
            }
        }
        let far = Layout::from_size_align(64, 2 * PAGE).unwrap();
        assert!(unsafe { heap.alloc(far) }.is_null());
    }
    #[test]
    fn threads_never_share_a_block() {
        let heap = &heap(256 << 20);
        thread::scope(|scope| {
            for seed in 1..=8u64 {
                scope.spawn(move || {
                    let mut random = seed;
                    let mut next = move |below: usize| {
                        random = random.wrapping_mul(0x5851f42d4c957f2d).wrapping_add(seed);
                        (random >> 33) as usize % below
                    };
                    let mut live: Vec<(*mut u8, Layout, u8)> = Vec::new();
                    let check = |(at, layout, mark): (*mut u8, Layout, u8)| {
                        assert_eq!(at.align_offset(layout.align()), 0);
                        let bytes = unsafe { core::slice::from_raw_parts(at, layout.size()) };
                        assert!(bytes.iter().all(|b| *b == mark), "{layout:?}");
                    };
                    for turn in 0..20_000 {
                        let mark = turn as u8 ^ seed as u8;
                        if live.len() < 64 && next(3) != 0 {
                            let (bits, align) = (next(17), 1 << next(13));
                            let size = 1 + next(1 << bits);
                            let layout = Layout::from_size_align(size, align).unwrap();
                            let at = unsafe { heap.alloc(layout) };
                            assert!(!at.is_null());
                            unsafe { at.write_bytes(mark, size) };
                            live.push((at, layout, mark));
                        } else if !live.is_empty() {
                            let i = next(live.len());
                            let (at, layout, mark) = live.swap_remove(i);
                            check((at, layout, mark));
                            let size = 1 + next(80_000);
                            let new = Layout::from_size_align(size, layout.align()).unwrap();
                            let to = unsafe { heap.realloc(at, layout, size) };
                            let kept = Layout::from_size_align(size.min(layout.size()), 1);
                            check((to, kept.unwrap(), mark));
                            unsafe { heap.dealloc(to, new) };
                        }
                    }
                    for (at, layout, mark) in live {
                        check((at, layout, mark));
                        unsafe { heap.dealloc(at, layout) };
                    }
                });
            }
        });
    }
}
