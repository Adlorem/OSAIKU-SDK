//! The few system calls that the standard library makes on OSAIKU. Numbers and
//! meanings are those of the SDK's `abi.rs`, `private_memory.rs` and `wall_clock.rs`.
#![allow(dead_code)]
use core::arch::asm;

const LOG_WRITE: u64 = 0;
const PROCESS_EXIT: u64 = 1;
const SCHEDULER_YIELD: u64 = 22;
const THREAD_SELF: u64 = 373;
const THREAD_SLEEP: u64 = 374;
const THREAD_EVENT_WAIT: u64 = 402;
const THREAD_EVENT_NOTIFY: u64 = 403;
const MAX_WAIT_US: u64 = 200_000;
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
    if address <= 0 {
        core::ptr::null_mut()
    } else {
        address as *mut u8
    }
}
/// # Safety
/// The whole of one `map`, which nothing uses any more.
pub unsafe fn unmap(address: *mut u8, bytes: usize) {
    call(
        PROCESS_MAPPING,
        [3, address as u64, bytes.next_multiple_of(4096) as u64],
    );
}
pub fn sleep_us(micros: u64) {
    sleep_with(micros, |number, arg| call(number, [arg, 0, 0]));
}
pub fn yield_now() {
    call(SCHEDULER_YIELD, [0; 3]);
}
pub(super) fn sleep_with(mut micros: u64, mut syscall: impl FnMut(u64, u64) -> i64) {
    if micros == 0 {
        return;
    }
    // ThreadSleep is worker-only. Unlike a worker, the main thread may
    // wake early for a coalesced window notification.
    let main = syscall(THREAD_SELF, 0) == 1;
    if !main {
        while micros != 0 {
            let part = micros.min(MAX_WAIT_US);
            if syscall(THREAD_SLEEP, part) < 0 {
                break;
            }
            micros -= part;
        }
        if micros == 0 {
            return;
        }
    }
    // The monotonic clock counts whole milliseconds. Include the first
    // partial tick so a notification can never shorten the requested sleep.
    let end = syscall(CLOCK_MS, 0).saturating_add(micros.div_ceil(1000) as i64 + 1);
    loop {
        let left = end.saturating_sub(syscall(CLOCK_MS, 0));
        if left <= 0 {
            break;
        }
        let wait = (left as u64).saturating_mul(1000).min(MAX_WAIT_US);
        if !main || syscall(THREAD_EVENT_WAIT, wait) < 0 {
            syscall(SCHEDULER_YIELD, 0);
        }
    }
    if main {
        // A timeout and a notification both return OK. Replace any consumed
        // notice once, after waiting, so the window cannot miss a completion.
        syscall(THREAD_EVENT_NOTIFY, 0);
    }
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
static osaiku_clock_shift_minutes: core::sync::atomic::AtomicI64 =
    core::sync::atomic::AtomicI64::new(0);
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
    log_parts(bytes, |text| {
        call(LOG_WRITE, [text.as_ptr() as u64, text.len() as u64, 0]);
    });
}
pub(super) fn log_parts(mut bytes: &[u8], mut write: impl FnMut(&str)) {
    while !bytes.is_empty() {
        let piece = &bytes[..bytes.len().min(LONGEST_LOG)];
        let (text, skip) = match core::str::from_utf8(piece) {
            Ok(text) => (text, 0),
            Err(error) => {
                let good = error.valid_up_to();
                // Retry a split character in the next piece. Skip genuinely
                // invalid input, including a truncated final character.
                let skip = error.error_len().unwrap_or_else(|| {
                    if bytes.len() == piece.len() {
                        piece.len() - good
                    } else {
                        0
                    }
                });
                (core::str::from_utf8(&piece[..good]).unwrap(), skip)
            }
        };
        if !text.is_empty() {
            write(text);
        }
        bytes = &bytes[text.len() + skip..];
    }
}
