//! `thread_local!` of the standard library, for programs that are built with one
//! (`tools/std_build.py`). `linker-std.ld` puts the first values of the variables
//! between its symbols. A program without the library has none of this: nothing
//! refers to the symbols unless it calls [`begin`].
use super::TLS_BYTES;
use crate::abi::number;
use core::{
    cell::UnsafeCell,
    sync::atomic::{AtomicUsize, Ordering::*},
};

unsafe extern "C" {
    static __osaiku_tls_start: u8;
    static __osaiku_tls_file_end: u8;
    static __osaiku_tls_span: u8;
}
/// What `linker-std.ld` allows for the variables of one thread.
const VARIABLES: usize = 16384;

#[repr(C, align(64))]
struct First(UnsafeCell<[u8; VARIABLES + TLS_BYTES]>);
// SAFETY: `begin` fills it before there is another thread. From then on it belongs
// to the first one.
unsafe impl Sync for First {}
static FIRST: First = First(UnsafeCell::new([0; VARIABLES + TLS_BYTES]));

/// Where the first values lie, how many bytes they are, and how much room all
/// variables take. Zero in a program that has none.
static TEMPLATE: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];
pub(super) fn span() -> usize {
    TEMPLATE[2].load(Acquire)
}
/// Put the first values in front of the control block of a thread. The address of
/// the block is also the first thing in it: that is how x86-64 finds them.
///
/// # Safety
/// `span()` bytes before `control` and `TLS_BYTES` behind it are writable, zero and
/// used by nobody yet, and `control` is aligned to 64 bytes.
pub(super) unsafe fn prepare(control: *mut u8) {
    let [start, filled, span] = TEMPLATE.each_ref().map(|part| part.load(Acquire));
    // SAFETY: the linker script puts so many bytes at `start`; the caller has the block
    // for itself.
    unsafe {
        if span != 0 {
            let template = core::ptr::with_exposed_provenance::<u8>(start);
            core::ptr::copy_nonoverlapping(template, control.sub(span), filled);
        }
        control.cast::<u64>().write(control.addr() as u64);
    }
}

/// Give every thread of the program storage for `thread_local!`. The very first
/// thing in `_start`, before anything of the standard library.
pub fn begin() {
    let start = &raw const __osaiku_tls_start;
    // SAFETY: both symbols belong to one section.
    let filled = unsafe { (&raw const __osaiku_tls_file_end).offset_from_unsigned(start) };
    TEMPLATE[0].store(start.expose_provenance(), Relaxed);
    TEMPLATE[1].store(filled, Relaxed);
    TEMPLATE[2].store((&raw const __osaiku_tls_span).addr(), Release);
    let base = FIRST.0.get().cast::<u8>();
    // SAFETY: nothing else runs, and the linker script checks the span against VARIABLES.
    let done = unsafe {
        let control = base.add(VARIABLES);
        prepare(control);
        let block = [
            base.addr() as u64,
            (VARIABLES + TLS_BYTES) as u64,
            control.addr() as u64,
            0,
            0,
        ];
        crate::raw::syscall(number::THREAD_BIND_ENTRY_TLS, block) as isize
    };
    if done != 0 {
        crate::process_exit(31);
    }
}
