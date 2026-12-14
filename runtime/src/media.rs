//! Opt-in media helpers. The caller owns its packets, clock and wait policy.
pub use osaiku_gpu_protocol::playback::{Delivery, Sample};
use osaiku_gpu_protocol::video::op;

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn report(sample: Sample) -> isize {
    let mut line = [0; crate::abi::MAX_LOG_WRITE_LEN];
    match sample.encode(&mut line) {
        Some(text) => crate::log_write(text),
        None => crate::abi::SYSCALL_ERR_INVALID_BUFFER,
    }
}

/// Record a sample with cumulative source and host counters modulo 65536.
/// A single bounded numeric record keeps all stages on one kernel timestamp.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn report_delivery(sample: Sample, source: Delivery) -> isize {
    let mut line = [0; crate::abi::MAX_LOG_WRITE_LEN];
    match crate::hosted::delivery::snapshot(source).encode(sample, &mut line) {
        Some(text) => crate::log_write(text),
        None => crate::abi::SYSCALL_ERR_INVALID_BUFFER,
    }
}

/// Transport refusal is distinct from a reply to an admitted operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CallError {
    NotAdmitted,
    Status(isize),
}
impl CallError {
    /// Only the transport's refusal guarantees the request was not queued.
    /// Always wrap a status from a decoded driver reply in Status instead.
    pub fn transport(code: isize) -> Self {
        match code {
            osaiku_gpu_protocol::channel::BUSY => Self::NotAdmitted,
            _ => Self::Status(code),
        }
    }
}
impl From<isize> for CallError {
    fn from(code: isize) -> Self {
        Self::Status(code)
    }
}

/// For use on media workers. Only retry a START refused before admission.
/// A driver can already have held an accepted START for a free surface.
/// Account for the first attempt, and bound retries even without a clock.
/// A single blocking call cannot be preempted by this helper.
pub fn retry<T>(
    operation: u32,
    budget_ms: u64,
    mut now: impl FnMut() -> Option<u64>,
    mut wait: impl FnMut(u64),
    mut call: impl FnMut() -> Result<T, CallError>,
) -> Result<T, isize> {
    let began = now();
    let mut slept = 0u64;
    let mut delay = 1u64;
    let elapsed = |at: Option<u64>, slept| match began.zip(at) {
        Some((a, b)) => b.checked_sub(a).unwrap_or(u64::MAX).max(slept),
        None => slept,
    };
    loop {
        match call() {
            Ok(value) => return Ok(value),
            Err(CallError::NotAdmitted) => (),
            Err(CallError::Status(-16)) if operation != op::START => (),
            Err(CallError::Status(code)) => return Err(code),
        }
        let left = budget_ms.saturating_sub(elapsed(now(), slept));
        if left == 0 {
            return Err(-16);
        }
        let ms = delay.min(left);
        wait(ms);
        slept += ms;
        if elapsed(now(), slept) >= budget_ms {
            return Err(-16);
        }
        delay = (delay * 2).min(32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;
    #[test]
    fn admitted_start_never_stacks_driver_waits() {
        let t = Cell::new(0);
        let mut calls = 0;
        let result = retry::<()>(
            op::START,
            1000,
            || Some(t.get()),
            |_| panic!(),
            || {
                calls += 1;
                t.set(t.get() + 500);
                Err(CallError::Status(-16))
            },
        );
        assert_eq!((calls, t.get(), result), (1, 500, Err(-16)));
    }
    #[test]
    fn refusal_before_admission_allows_a_retry() {
        let mut calls = 0;
        let got = retry(
            op::START,
            32,
            || None,
            |ms| assert_eq!(ms, 1),
            || {
                calls += 1;
                if calls == 1 {
                    Err(CallError::transport(osaiku_gpu_protocol::channel::BUSY))
                } else {
                    Ok(9)
                }
            },
        );
        assert_eq!(got, Ok(9));
        assert_eq!(calls, 2);
    }
    #[test]
    fn clock_failure_and_elapsed_time_bound_retries() {
        let mut slept = 0;
        assert_eq!(
            retry::<()>(
                op::RELEASE_PICTURE,
                7,
                || None,
                |ms| slept += ms,
                || Err(CallError::Status(-16))
            ),
            Err(-16)
        );
        assert_eq!(slept, 7);
        let t = Cell::new(7);
        assert_eq!(
            retry::<()>(
                op::WRITE,
                5,
                || Some(t.get()),
                |_| panic!(),
                || {
                    t.set(12);
                    Err(CallError::NotAdmitted)
                }
            ),
            Err(-16)
        );
        assert_eq!(
            retry::<()>(
                op::START,
                50,
                || None,
                |_| panic!(),
                || Err(CallError::Status(-13))
            ),
            Err(-13)
        );
    }
}
