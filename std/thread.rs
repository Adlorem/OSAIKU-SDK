//! A program makes its threads through the SDK. The library can wait on them but
//! does not start any: `spawn` answers with an error.
use crate::num::NonZero;
use crate::sys::osaiku;
use crate::time::Duration;

pub fn yield_now() {
    osaiku::sleep_us(1);
}
pub fn sleep(time: Duration) {
    osaiku::sleep_us(u64::try_from(time.as_micros()).unwrap_or(u64::MAX).max(1));
}
/// One: whoever asks wants to know how many threads are worth starting.
pub fn available_parallelism() -> crate::io::Result<NonZero<usize>> {
    Ok(NonZero::<usize>::MIN)
}
pub fn current_os_id() -> Option<u64> {
    Some(osaiku::thread_id())
}
