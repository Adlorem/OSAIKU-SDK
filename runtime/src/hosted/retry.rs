//! Only retry timing crosses the host transaction boundary. A retry needs a
//! new authenticated offer and the latest application scene, never old pointers.
#[derive(Default)]
pub(super) struct FrameRetry {
    due: Option<u64>,
    earliest: u64,
    attempts: u8,
}

impl FrameRetry {
    pub fn pending(&self) -> bool {
        self.due.is_some()
    }

    pub fn defer(&mut self, now: u64) {
        let delay = 4 << self.attempts.min(4);
        self.earliest = now.saturating_add(delay / 2);
        self.due = Some(now.saturating_add(delay));
        self.attempts = self.attempts.saturating_add(1);
    }

    /// Local notices are hints, including ones unrelated to this frame.
    /// Shorten the timer once, keeping a minimum gap even in a wake storm.
    pub fn notified(&mut self) {
        if self.pending() {
            self.due = Some(self.earliest);
        }
    }

    /// After six consecutive refusals, allow the application's software
    /// route if the next attempt also encounters pressure.
    pub fn prefer_wait(&self) -> bool {
        self.attempts < 6
    }

    /// Coalesce early mailbox wakes. An idle client with a paused video still
    /// gets exactly one redraw request at the deadline without polling.
    pub fn poll(&mut self, now: u64, visible: bool, changed: &mut bool) -> Option<u64> {
        if !visible {
            return None;
        }
        let due = self.due?;
        if now < due {
            return Some((due - now).saturating_mul(1000));
        }
        self.due = None;
        *changed = true;
        None
    }
}

/// An admitted invalidation stays latched while the host grants an offer.
/// Mailbox traffic for that same view need not call the kernel repeatedly.
/// Only retain the admission time. The owner clears this on every change of
/// identity, refusal, visibility loss or clean state.
#[derive(Default)]
pub(super) struct PendingNotice(Option<u64>);
impl PendingNotice {
    pub fn clear(&mut self) {
        self.0 = None;
    }

    pub fn send(&mut self, now: Option<u64>, send: impl FnOnce() -> bool) -> bool {
        if let Some((then, tick)) = self.0.zip(now) {
            if tick.checked_sub(then).is_some_and(|age| age < 50) {
                return false;
            }
        }
        self.0 = if send() { now } else { None };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_video_retries_once_when_visible_and_resets_after_success() {
        let mut retry = FrameRetry::default();
        let mut changed = false;
        retry.defer(10);
        assert!(retry.pending());
        assert_eq!(retry.poll(11, true, &mut changed), Some(3000));
        assert_eq!(retry.poll(12, true, &mut changed), Some(2000));
        assert_eq!(retry.poll(20, false, &mut changed), None);
        assert!(!changed);
        assert_eq!(retry.poll(21, true, &mut changed), None);
        assert!(changed);
        assert!(!retry.pending());
        changed = false;
        assert_eq!(retry.poll(22, true, &mut changed), None);
        assert!(!changed);
        retry.defer(22);
        assert_eq!(retry.poll(22, true, &mut changed), Some(8000));
        retry = FrameRetry::default();
        assert_eq!(retry.poll(32, true, &mut changed), None);
        assert!(!changed);
    }

    #[test]
    fn repeated_notices_advance_the_deadline_only_once() {
        let mut retry = FrameRetry::default();
        let mut changed = false;
        retry.defer(10);
        for _ in 0..100 {
            retry.notified();
            assert_eq!(retry.poll(11, true, &mut changed), Some(1000));
            assert!(!changed);
        }
        assert_eq!(retry.poll(12, true, &mut changed), None);
        assert!(changed);
        retry.notified();
        assert!(!retry.pending());
    }

    #[test]
    fn persistent_pressure_allows_software_and_bounds_retry_rate() {
        let mut retry = FrameRetry::default();
        let mut changed = false;
        for delay in [4, 8, 16, 32, 64, 64] {
            assert!(retry.prefer_wait());
            retry.defer(0);
            assert_eq!(retry.poll(0, true, &mut changed), Some(delay * 1000));
        }
        assert!(!retry.prefer_wait());
        for _ in 0..300 {
            retry.defer(0);
            assert_eq!(retry.poll(0, true, &mut changed), Some(64000));
        }
    }
}

#[cfg(test)]
#[test]
fn notice_coalescing_ends_on_timeout_rejection_or_new_offer() {
    let mut n = PendingNotice::default();
    assert!(n.send(Some(5), || true));
    for _ in 0..500 {
        assert!(!n.send(Some(54), || panic!("duplicate invalidation")));
    }
    assert!(n.send(Some(55), || false));
    assert!(n.send(Some(55), || true));
    n.clear();
    assert!(n.send(Some(56), || true));
    assert!(n.send(Some(0), || true));
    assert!(n.send(None, || true));
    assert!(n.send(None, || true));
}
