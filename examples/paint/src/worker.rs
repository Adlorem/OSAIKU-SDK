//! Give a value to a thread and get it back.
//!
//! The window must answer within a frame, so anything longer runs elsewhere.
//! Instead of sharing data under a lock, the window gives the value away for one
//! task. The end of the task wakes the window, whose next `poll` finds the value
//! back.
use alloc::boxed::Box;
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
/// The window has gone meanwhile. The task drops the value when it ends.
const ORPHAN: u8 = 3;

struct Desk<T> {
    state: AtomicU8,
    value: UnsafeCell<Option<T>>,
    work: fn(&mut T),
}
// SAFETY: `state` says who may touch the value: the task from AWAY until it
// writes BACK, and nobody else at that time. Otherwise it is the window alone.
unsafe impl<T: Send> Sync for Desk<T> {}

pub struct Worker<T: Send + 'static>(&'static Desk<T>);

impl<T: Send> Worker<T> {
    /// `work` is the task. What it is to do stands in the value.
    pub fn new(value: T, work: fn(&mut T)) -> Self {
        // A task borrows the desk for as long as the process lives. A window has
        // one desk of a few bytes, which stays behind.
        Self(Box::leak(Box::new(Desk {
            state: AtomicU8::new(HOME),
            value: UnsafeCell::new(Some(value)),
            work,
        })))
    }
    /// The value, unless a task has it. After a task that is `None` until
    /// `returned` has said so, and no result is passed over.
    pub fn value(&mut self) -> Option<&mut T> {
        if !self.is_home() {
            return None;
        }
        // SAFETY: no task runs, and `&mut self` is the only way to start one.
        unsafe { (*self.0.value.get()).as_mut() }
    }
    /// Start the task. False while all threads of the pool are busy: ask again
    /// a little later. Never do the work here instead.
    pub fn start<const N: usize>(&mut self, pool: &'static TaskPool<N>) -> bool {
        assert!(self.is_home(), "the last task is not over");
        self.0.state.store(AWAY, Relaxed);
        let started = pool.try_submit(self.0, run::<T>).is_ok();
        if !started {
            // The task did not begin, so the value never left.
            self.0.state.store(HOME, Relaxed);
        }
        started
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
fn run<T: Send>(desk: &Desk<T>) {
    // SAFETY: AWAY, or ORPHAN since then: the value belongs to this task.
    let value = unsafe { &mut *desk.value.get() };
    if let Some(value) = value {
        (desk.work)(value);
    }
    let back = desk.state.compare_exchange(AWAY, BACK, AcqRel, Acquire);
    if back.is_err() {
        *value = None;
    }
}
impl<T: Send> Drop for Worker<T> {
    fn drop(&mut self) {
        let orphan = self.0.state.compare_exchange(AWAY, ORPHAN, AcqRel, Acquire);
        if orphan.is_err() {
            // SAFETY: no task runs, and none can start any more.
            unsafe { *self.0.value.get() = None };
        }
    }
}
