//! The few system calls that the standard library makes on OSAIKU. Numbers and
//! meanings are those of the SDK's `abi.rs`, `private_memory.rs` and `wall_clock.rs`.
#![allow(dead_code)]
use core::arch::asm;

const LOG_WRITE: u64 = 0;
const PROCESS_EXIT: u64 = 1;
const THREAD_SELF: u64 = 373;
const THREAD_SLEEP: u64 = 374;
const CLOCK_MS: u64 = 380;
const PROCESS_MAPPING: u64 = 418;
const UTC_MICROS: u64 = 419;
const LONGEST_LOG: usize = 160;

fn call(number: u64, args: [u64; 3]) -> i64 {
    let result: i64;
    // SAFETY: the callers below pass live buffers with their lengths. The kernel
    // copies and keeps nothing.
    unsafe {
        asm!("int 0x80", inlateout("rax") number => result, in("rdi") args[0],
             in("rsi") args[1], in("rdx") args[2], in("r8") 0u64, in("r9") 0u64,
             clobber_abi("C"));
    }
    result
}

/// Zeroed pages; null when the memory of the package is used up.
pub fn map(bytes: usize) -> *mut u8 {
    let address = call(PROCESS_MAPPING, [1, 0, bytes.next_multiple_of(4096) as u64]);
    if address <= 0 { core::ptr::null_mut() } else { address as *mut u8 }
}
/// # Safety
/// The whole of one `map`, which nothing uses any more.
pub unsafe fn unmap(address: *mut u8, bytes: usize) {
    call(PROCESS_MAPPING, [3, address as u64, bytes.next_multiple_of(4096) as u64]);
}
pub fn sleep_us(micros: u64) {
    call(THREAD_SLEEP, [micros, 0, 0]);
}
pub fn thread_id() -> u64 {
    call(THREAD_SELF, [0; 3]) as u64
}
pub fn clock_ms() -> u64 {
    call(CLOCK_MS, [0; 3]).max(0) as u64
}
/// Minutes that `SystemTime` is ahead of UTC: none, unless the program puts some here.
/// It is for libraries that take the time of the system for the local one. They get the
/// offset of the desktop, see `osaiku_runtime::wall_clock::zone`:
/// `unsafe extern "C" { safe static osaiku_clock_shift_minutes: AtomicI64; }`
#[unsafe(no_mangle)]
static osaiku_clock_shift_minutes: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(0);
pub fn wall_micros() -> u64 {
    let shift = osaiku_clock_shift_minutes.load(core::sync::atomic::Ordering::Relaxed);
    (call(UTC_MICROS, [0; 3]).max(0) + shift * 60_000_000).max(0) as u64
}
pub fn exit(code: u64) -> ! {
    loop {
        call(PROCESS_EXIT, [code, 0, 0]);
    }
}
/// The system's log takes text in short pieces.
pub fn log(bytes: &[u8]) {
    for piece in bytes.chunks(LONGEST_LOG) {
        // A piece can end inside a letter, and the log takes whole ones only.
        let text = match core::str::from_utf8(piece) {
            Ok(text) => text,
            Err(e) => core::str::from_utf8(&piece[..e.valid_up_to()]).unwrap_or(""),
        };
        if !text.is_empty() {
            call(LOG_WRITE, [text.as_ptr() as u64, text.len() as u64, 0]);
        }
    }
}
