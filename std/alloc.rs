//! The memory of a program. Blocks up to 1 MiB come in fixed sizes and wait for
//! the next one of their size when they are given back. The system keeps a table
//! of the mappings of all programs together, so blocks are cut from few large
//! ones. Only a block of more than 1 MiB is a mapping of its own, which goes back
//! to the system.
use crate::alloc::{GlobalAlloc, Layout, System};
use crate::cell::UnsafeCell;
use crate::ptr::null_mut;
use crate::sync::atomic::{AtomicBool, Ordering};
use crate::sys::osaiku;

const PAGE: usize = 4096;
const SMALLEST: usize = 16;
const LARGEST: usize = 1 << 20;
/// Four sizes for each doubling, so that a block is at most a quarter too large.
/// 16, 32, 48, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320 ...
const CLASSES: usize = 4 + 4 * 14;
/// What a class takes at once.
const RUN: usize = 64 * 1024;
/// What is taken from the system at once: more, the more the program has.
const FIRST_AREA: usize = 1 << 20;
const LAST_AREA: usize = 32 << 20;

struct State {
    /// The blocks of each class that were given back: the first word of each is
    /// the address of the next one.
    free: [*mut u8; CLASSES],
    /// The part of the last run of each class that was never given out.
    fresh: [(*mut u8, usize); CLASSES],
    area: (*mut u8, usize),
    next_area: usize,
}
struct Blocks {
    held: AtomicBool,
    state: UnsafeCell<State>,
}
// SAFETY: `state` and the blocks in it are used under `held` only.
unsafe impl Sync for Blocks {}
static BLOCKS: Blocks = Blocks {
    held: AtomicBool::new(false),
    state: UnsafeCell::new(State {
        free: [null_mut(); CLASSES],
        fresh: [(null_mut(), 0); CLASSES],
        area: (null_mut(), 0),
        next_area: FIRST_AREA,
    }),
};

/// The class of a layout and the size of its blocks. None for a mapping.
fn class(layout: Layout) -> Option<(usize, usize)> {
    // A block is aligned like the largest power of two in its size, so one that
    // has to be aligned to more than 16 bytes takes a power of two.
    let mut size = layout.size().max(SMALLEST);
    if layout.align() > SMALLEST {
        size = size.max(layout.align()).next_power_of_two();
    }
    if size > LARGEST || layout.align() > PAGE {
        return None;
    }
    if size <= 64 {
        let class = (size - 1) / 16;
        return Some((class, (class + 1) * 16));
    }
    // 65..=128 is the first doubling with four steps of 16.
    let doubling = (usize::BITS - (size - 1).leading_zeros()) as usize - 7;
    let step = 16 << doubling;
    let part = (size - (64 << doubling) - 1) / step;
    Some((4 + doubling * 4 + part, (64 << doubling) + (part + 1) * step))
}

impl State {
    fn take(&mut self, class: usize, block: usize) -> *mut u8 {
        let found = self.free[class];
        if !found.is_null() {
            // SAFETY: a free block, whose first word `dealloc` wrote.
            self.free[class] = unsafe { found.cast::<*mut u8>().read() };
            return found;
        }
        let (mut fresh, mut left) = self.fresh[class];
        if left < block {
            // Blocks from 16 KiB on are whole pages, so none is lost at the end.
            let bytes = if block >= 4 * PAGE { block } else { RUN };
            fresh = self.run(bytes);
            if fresh.is_null() {
                return fresh;
            }
            left = bytes;
        }
        self.fresh[class] = (fresh.wrapping_add(block), left - block);
        fresh
    }
    fn run(&mut self, bytes: usize) -> *mut u8 {
        let (mut at, mut left) = self.area;
        if left < bytes {
            let mut size = self.next_area.max(bytes);
            at = osaiku::map(size);
            if at.is_null() && size > bytes {
                size = bytes;
                at = osaiku::map(size);
            }
            if at.is_null() {
                return at;
            }
            self.next_area = (self.next_area * 2).min(LAST_AREA);
            left = size;
        }
        self.area = (at.wrapping_add(bytes), left - bytes);
        at
    }
}
fn with<T>(work: impl FnOnce(&mut State) -> T) -> T {
    let mut turns = 0;
    while BLOCKS.held.swap(true, Ordering::Acquire) {
        turns += 1;
        if turns < 200 {
            core::hint::spin_loop();
        } else {
            osaiku::sleep_us(50);
        }
    }
    // SAFETY: `held` admits one thread, and `work` cannot come back here.
    let result = work(unsafe { &mut *BLOCKS.state.get() });
    BLOCKS.held.store(false, Ordering::Release);
    result
}

#[stable(feature = "alloc_system_type", since = "1.28.0")]
unsafe impl GlobalAlloc for System {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        match class(layout) {
            Some((class, block)) => with(|state| state.take(class, block)),
            None if layout.align() <= PAGE => osaiku::map(layout.size()),
            None => null_mut(),
        }
    }
    unsafe fn dealloc(&self, address: *mut u8, layout: Layout) {
        match class(layout) {
            Some((class, _)) => with(|state| {
                // SAFETY: the caller gives the block back.
                unsafe { address.cast::<*mut u8>().write(state.free[class]) };
                state.free[class] = address;
            }),
            // SAFETY: `alloc` mapped exactly this for the same layout.
            None => unsafe { osaiku::unmap(address, layout.size()) },
        }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's.
        let address = unsafe { self.alloc(layout) };
        // Pages of the system are zeroed already.
        if !address.is_null() && class(layout).is_some() {
            // SAFETY: just allocated with this size.
            unsafe { address.write_bytes(0, layout.size()) };
        }
        address
    }
    unsafe fn realloc(&self, address: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller has checked the new size for this alignment.
        let new = unsafe { Layout::from_size_align_unchecked(size, layout.align()) };
        let stays = match (class(layout), class(new)) {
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
