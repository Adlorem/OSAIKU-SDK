//! Give a value to a thread and get it back.
//!
//! The window must answer within a frame, so anything longer runs elsewhere.
//! Instead of sharing data under a lock, the window gives the value away for one
//! task. The end of the task wakes the window, whose next `poll` finds the value
//! back.
use alloc::sync::Arc;
use core::{
    cell::UnsafeCell,
    sync::atomic::{AtomicU8, Ordering::*},
};
use osaiku_runtime::threads::TaskPool;

/// With the window.
const HOME: u8 = 0;
const AWAY: u8 = 1;
/// The task has ended, and `returned` has not said so yet.
const BACK: u8 = 2;
struct Desk<T> {
    state: AtomicU8,
    value: UnsafeCell<T>,
    work: fn(&mut T),
}
// SAFETY: `state` says who may touch the value: the task from AWAY until it
// writes BACK, and nobody else at that time. Otherwise it is the window alone.
unsafe impl<T: Send> Sync for Desk<T> {}

pub struct Worker<T: Send + 'static>(Arc<Desk<T>>);

impl<T: Send> Worker<T> {
    /// `work` is the task. What it is to do stands in the value.
    pub fn new(value: T, work: fn(&mut T)) -> Self {
        Self(Arc::new(Desk {
            state: AtomicU8::new(HOME),
            value: UnsafeCell::new(value),
            work,
        }))
    }
    /// The value, unless a task has it. After a task that is `None` until
    /// `returned` has said so, and no result is passed over.
    pub fn value(&mut self) -> Option<&mut T> {
        if !self.is_home() {
            return None;
        }
        // SAFETY: no task runs, and `&mut self` is the only way to start one.
        Some(unsafe { &mut *self.0.value.get() })
    }
    /// Start the task. False while all threads of the pool are busy: ask again
    /// a little later. Never do the work here instead.
    pub fn start<const N: usize, const STACK: usize>(
        &mut self,
        pool: &'static TaskPool<N, STACK>,
    ) -> bool {
        assert!(self.is_home(), "the last task is not over");
        self.0.state.store(AWAY, Relaxed);
        // The task must own its reference before submission. It can finish
        // before start returns, or after the window has closed.
        let task = Arc::into_raw(self.0.clone());
        if pool
            .try_submit_token(task.expose_provenance(), run::<T>)
            .is_err()
        {
            // SAFETY: rejection guarantees that run never took the reference.
            drop(unsafe { Arc::from_raw(task) });
            self.0.state.store(HOME, Relaxed);
            return false;
        }
        true
    }
    /// True once after each task. Ask in `poll`.
    pub fn returned(&mut self) -> bool {
        let back = self.0.state.compare_exchange(BACK, HOME, AcqRel, Acquire);
        back.is_ok()
    }
    pub fn is_home(&self) -> bool {
        self.0.state.load(Acquire) == HOME
    }
}
fn run<T: Send>(token: usize) {
    // SAFETY: start transferred one Arc<Desk<T>> to this call. No other
    // consumer can see the value until returned acquires BACK.
    let desk = unsafe { Arc::from_raw(core::ptr::with_exposed_provenance::<Desk<T>>(token)) };
    (desk.work)(unsafe { &mut *desk.value.get() });
    desk.state.store(BACK, Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::{sync::Arc, vec::Vec};
    use std::{thread::yield_now, time::Instant};

    fn until(mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed().as_secs() < 20, "the task never ends");
            yield_now();
        }
    }
    #[test]
    fn a_value_goes_away_and_comes_back_once() {
        static POOL: TaskPool<1> = TaskPool::new();
        let mut worker = Worker::new(20, |n: &mut i32| *n += 1);
        assert!(!worker.returned());
        *worker.value().unwrap() += 1;
        assert!(worker.start(&POOL));
        until(|| worker.returned());
        assert!(!worker.returned());
        assert_eq!(worker.value(), Some(&mut 22));
    }
    #[test]
    fn a_task_may_need_a_large_stack() {
        static POOL: TaskPool<1, { 1 << 20 }> = TaskPool::new();
        let mut worker = Worker::new(0u64, |sum| {
            let large = core::hint::black_box([1u8; 700 << 10]);
            *sum = large.iter().map(|b| u64::from(*b)).sum();
        });
        assert!(worker.start(&POOL));
        until(|| worker.returned());
        assert_eq!(worker.value(), Some(&mut (700 << 10)));
    }
    #[test]
    fn a_window_that_closes_leaves_nothing_behind() {
        static POOL: TaskPool<1> = TaskPool::new();
        let kept = Arc::new(());
        let value = alloc::vec![kept.clone()];
        let idle = Worker::new(value.clone(), |_: &mut Vec<Arc<()>>| {});
        let mut busy = Worker::new(value, |_| yield_now());
        let idle_desk = Arc::downgrade(&idle.0);
        let busy_desk = Arc::downgrade(&busy.0);
        assert!(busy.start(&POOL));
        drop((idle, busy));
        assert!(idle_desk.upgrade().is_none());
        until(|| busy_desk.upgrade().is_none());
        until(|| Arc::strong_count(&kept) == 1);
    }

    #[test]
    fn a_rejected_task_returns_its_reference_and_can_be_retried() {
        use core::sync::atomic::{AtomicBool, Ordering};
        static POOL: TaskPool<1> = TaskPool::new();
        let gate = Arc::new(AtomicBool::new(false));
        let mut busy = Worker::new(gate.clone(), |g| until(|| g.load(Ordering::Acquire)));
        assert!(busy.start(&POOL));
        let mut next = Worker::new(0, |v| *v += 1);
        let admitted = next.start(&POOL);
        gate.store(true, Ordering::Release);
        assert!(!admitted);
        assert_eq!(Arc::strong_count(&next.0), 1);
        assert_eq!(next.value(), Some(&mut 0));
        until(|| next.start(&POOL));
        until(|| next.returned());
        assert_eq!(next.value(), Some(&mut 1));
    }
}
