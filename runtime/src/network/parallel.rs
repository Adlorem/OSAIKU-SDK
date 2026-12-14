//! Opt-in parallelism on a single application event loop. No additional threads.
use super::{error, flag, op, Message, CLIENT_SLOTS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capacity {
    pub initial: usize,
    pub maximum: usize,
}

impl Capacity {
    pub fn from_reply(m: &Message) -> Result<Self, i64> {
        if m.operation != op::CAPACITY
            || m.result != 0
            || m.kind == 0
            || m.kind > m.budget
            || m.budget > CLIENT_SLOTS as u64
        {
            return Err(error::INVALID);
        }
        Ok(Self {
            initial: m.kind as usize,
            maximum: m.budget as usize,
        })
    }

    #[cfg(all(target_arch = "x86_64", target_os = "none"))]
    pub fn query() -> Result<Self, i64> {
        Self::from_reply(&super::exchange(&Message::new(op::CAPACITY))?)
    }

    /// Only mark new submissions, never POLL, CANCEL, or a policy message.
    pub fn independent(self, request: &mut Message) {
        if matches!(
            request.operation,
            op::OPEN | op::SEND | op::RECEIVE | op::CLOSE | op::RESOLVE | op::STATUS
        ) {
            request.flags |= flag::INDEPENDENT;
        }
    }
}

/// A point-in-time hint. Unknown (including expired) IDs must still be polled.
/// Always fall back to ordinary POLL if this query fails.
pub struct Waiting {
    ids: [u64; CLIENT_SLOTS],
    count: usize,
}
impl Waiting {
    pub fn from_reply(m: &Message) -> Result<Self, i64> {
        let data = m.payload()?;
        if m.operation != op::WAITING
            || m.result != 0
            || data.len() > CLIENT_SLOTS * 8
            || data.len() % 8 != 0
        {
            return Err(error::INVALID);
        }
        let mut ids = [0; CLIENT_SLOTS];
        for (i, chunk) in data.chunks_exact(8).enumerate() {
            ids[i] = u64::from_le_bytes(chunk.try_into().map_err(|_| error::INVALID)?);
        }
        Ok(Self {
            ids,
            count: data.len() / 8,
        })
    }

    pub fn contains(&self, id: u64) -> bool {
        id != 0 && self.ids[..self.count].contains(&id)
    }

    #[cfg(all(target_arch = "x86_64", target_os = "none"))]
    pub fn query() -> Result<Self, i64> {
        Self::from_reply(&super::exchange(&Message::new(op::WAITING))?)
    }
}

/// Feedback for one measurement interval. Count payload once, at completion.
#[derive(Default, Debug)]
pub struct TransferSample {
    pub bytes: u64,
    pub elapsed_ms: u64,
    /// Work was queued but all available transfer slots were in use.
    pub backlogged: bool,
    /// Allocation failures, service overload or repeated event-loop overruns.
    /// An ordinary pending read is not pressure.
    pub pressure: bool,
}

/// Adjust *new* admissions only. Existing transfers are always allowed to drain.
/// The caller controls the sampling period and refreshes the hardware ceiling.
pub struct TransferWindow {
    target: usize,
    baseline: u64,
    previous: usize,
    pause: u8,
    stalled: u8,
}
impl TransferWindow {
    pub fn new(capacity: Capacity) -> Self {
        Self {
            target: capacity
                .initial
                .clamp(1, capacity.maximum.clamp(1, CLIENT_SLOTS)),
            baseline: 0,
            previous: 0,
            pause: 0,
            stalled: 0,
        }
    }
    pub fn target(&self) -> usize {
        self.target
    }

    pub fn update(&mut self, capacity: Capacity, sample: TransferSample) -> usize {
        let max = capacity.maximum.clamp(1, CLIENT_SLOTS);
        if sample.pressure || self.target > max {
            if sample.pressure {
                self.target = self.target.div_ceil(2);
            }
            self.target = self.target.min(max);
            self.previous = 0;
            self.baseline = 0;
            self.stalled = 0;
            self.pause = 2;
        } else if !sample.backlogged {
            // End of a burst: don't mistake an idle connection for congestion.
            self.previous = 0;
            self.baseline = 0;
            self.stalled = 0;
            self.pause = self.pause.saturating_sub(1);
        } else if sample.elapsed_ms != 0 {
            let rate = sample.bytes.saturating_mul(1000) / sample.elapsed_ms;
            self.stalled = if rate == 0 {
                self.stalled.saturating_add(1)
            } else {
                0
            };
            if self.pause != 0 {
                self.pause -= 1;
            } else if self.previous != 0
                && self.baseline != 0
                && rate < self.baseline.saturating_add(self.baseline / 20)
            {
                // A probe that gains less than 5% is not worth keeping.
                self.target = self.previous;
                self.previous = 0;
                self.pause = 3;
            } else if self.target < max && (rate != 0 || self.stalled >= 2) {
                // If every peer is stalled, make room for a different peer too.
                self.previous = self.target;
                self.target = (self.target + self.target.div_ceil(2)).min(max);
                self.baseline = rate;
                self.stalled = 0;
            } else if self.target == max {
                self.previous = 0;
            }
        }
        self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CAP: Capacity = Capacity {
        initial: 2,
        maximum: 27,
    };
    fn busy(n: u64) -> TransferSample {
        TransferSample {
            bytes: n,
            elapsed_ms: 500,
            backlogged: true,
            pressure: false,
        }
    }
    #[test]
    fn probes_beyond_cpu_count_and_returns_to_last_efficient_level() {
        let mut w = TransferWindow::new(CAP);
        for (n, next) in [(100, 3), (200, 5), (300, 8), (400, 12), (401, 8)] {
            assert_eq!(w.update(CAP, busy(n)), next);
        }
        for _ in 0..3 {
            assert_eq!(w.update(CAP, busy(500)), 8);
        }
        assert_eq!(w.update(CAP, busy(500)), 12);
        let pressure = TransferSample {
            pressure: true,
            ..busy(100)
        };
        assert_eq!(w.update(CAP, pressure), 6);
        assert_eq!(
            w.update(
                Capacity {
                    initial: 1,
                    maximum: 1
                },
                busy(800)
            ),
            1
        );
    }
    #[test]
    fn idle_does_not_grow_but_blocked_peers_can_be_bypassed() {
        let mut w = TransferWindow::new(CAP);
        for _ in 0..6 {
            assert_eq!(w.update(CAP, TransferSample::default()), 2);
        }
        assert_eq!(w.update(CAP, busy(0)), 2);
        assert_eq!(w.update(CAP, busy(0)), 3);
        for i in 1..=15 {
            w.update(CAP, busy(1 << i));
        }
        assert_eq!(w.target(), CAP.maximum);
    }
    #[test]
    fn parse_only_valid_hints_and_mark_only_new_operations() {
        let mut m = Message::new(op::CAPACITY);
        assert_eq!(Capacity::from_reply(&m), Err(error::INVALID));
        m.kind = 1;
        m.budget = 3;
        let cap = Capacity::from_reply(&m).unwrap();
        let mut poll = Message::new(op::POLL);
        cap.independent(&mut poll);
        assert_eq!(poll.flags, 0);
        let mut q = Message::new(op::RECEIVE);
        cap.independent(&mut q);
        assert_eq!(q.flags, flag::INDEPENDENT);
        let mut ids = Message::new(op::WAITING);
        ids.length = 7;
        assert!(Waiting::from_reply(&ids).is_err());
        ids.length = 8;
        ids.data[..8].copy_from_slice(&42u64.to_le_bytes());
        let w = Waiting::from_reply(&ids).unwrap();
        assert!(w.contains(42) && !w.contains(0) && !w.contains(1));
    }
}
