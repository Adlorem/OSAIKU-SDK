//! Waiting for another thread. There is no call that waits for a word, so a
//! thread looks again after short sleeps. A program has few threads and holds its
//! locks briefly.
use crate::sync::atomic::{AtomicU32, Ordering};
use crate::sys::osaiku;
use crate::time::Duration;

pub type Futex = AtomicU32;
pub type Primitive = u32;
pub type SmallFutex = AtomicU32;
pub type SmallPrimitive = u32;

/// False only when the time is over.
pub fn futex_wait(futex: &AtomicU32, expected: u32, timeout: Option<Duration>) -> bool {
    let end = timeout.and_then(|t| osaiku::clock_ms().checked_add(u64::try_from(t.as_millis()).ok()?.max(1)));
    let mut pause = 20;
    while futex.load(Ordering::Relaxed) == expected {
        if end.is_some_and(|end| osaiku::clock_ms() >= end) {
            return false;
        }
        osaiku::sleep_us(pause);
        pause = (pause * 2).min(2_000);
    }
    true
}
/// Nobody sleeps in the kernel, so nobody has to be woken there.
pub fn futex_wake(_: &AtomicU32) -> bool {
    false
}
pub fn futex_wake_all(_: &AtomicU32) {}
