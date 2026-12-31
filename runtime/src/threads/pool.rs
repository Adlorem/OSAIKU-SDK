//! Process-local, opt-in CPU work. Submission never waits for a slot.
//! The application owns the pool and result storage for the process lifetime.
use crate::abi::*;
use core::ops::Range;
#[cfg(all(target_os = "none", target_arch = "x86_64"))]
use native::*;

/// A static, lazily populated pool. N is a ceiling on *additional* threads, and STACK
/// is the stack of each in bytes: 64 KiB unless the type says more, up to
/// [`MAX_STACK_BYTES`](super::MAX_STACK_BYTES), as in `TaskPool<1, { 1 << 20 }>`.
/// An idle worker sleeps indefinitely on a latched event. The process owns its
/// stack and TLS until exit. A pool does not reserve a CPU or change priority.
pub struct TaskPool<const N: usize, const STACK: usize = 65536> {
    #[cfg(all(target_os = "none", target_arch = "x86_64"))]
    lanes: [Lane; N],
    #[cfg(not(any(target_os = "none", target_os = "uefi")))]
    running: core::sync::atomic::AtomicUsize,
}
impl<const N: usize, const STACK: usize> TaskPool<N, STACK> {
    pub const fn new() -> Self {
        assert!(N > 0 && N <= super::MAX_WORKERS);
        assert!(STACK >= 8192 && STACK as u64 <= super::MAX_STACK_BYTES);
        Self {
            #[cfg(all(target_os = "none", target_arch = "x86_64"))]
            lanes: [const { Lane::NEW }; N],
            #[cfg(not(any(target_os = "none", target_os = "uefi")))]
            running: core::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Enqueue an independent operation and wake the window host on completion.
    /// Publish results in application-owned synchronized storage before returning.
    /// BUSY leaves the work with the caller. Never run a rejected task inline
    /// on the window thread: ask again a little later. Fewer than N tasks run at
    /// once on a computer with few processors, one with two of them. The end of a
    /// task is all that wakes the window. Workers have no foreign CRT.
    #[cfg(all(target_os = "none", target_arch = "x86_64"))]
    pub fn try_submit<T: Sync>(&'static self, data: &'static T, run: fn(&T)) -> Result<(), isize> {
        unsafe fn invoke<T>(job: Job) -> bool {
            // SAFETY: this job was built below with this exact type and a static borrow.
            let f = unsafe { core::mem::transmute::<usize, fn(&T)>(job.function) };
            f(unsafe { &*job.data.cast::<T>() });
            true // Notify the window once this lane is reusable.
        }
        let job = Job {
            call: invoke::<T>,
            data: core::ptr::from_ref(data).cast(),
            function: run as usize,
            start: 0,
            end: 0,
        };
        self.post(job, online().max(2) - 1)
    }
    /// The same on the developer's computer: a thread for each task, N at a time.
    /// An optimized build gives it as much stack as a worker has in the system.
    #[cfg(not(any(target_os = "none", target_os = "uefi")))]
    pub fn try_submit<T: Sync>(&'static self, data: &'static T, run: fn(&T)) -> Result<(), isize> {
        self.spawn(move || run(data))
    }

    /// Like `try_submit`, passing an owned word instead of borrowing static storage.
    /// On success exactly one call consumes the token. On failure it is still yours.
    #[cfg(all(target_os = "none", target_arch = "x86_64"))]
    pub fn try_submit_token(&'static self, token: usize, run: fn(usize)) -> Result<(), isize> {
        unsafe fn invoke(job: Job) -> bool {
            // SAFETY: this job stores the exact fn(usize) passed below.
            let run = unsafe { core::mem::transmute::<usize, fn(usize)>(job.function) };
            run(job.start);
            true
        }
        let job = Job {
            call: invoke,
            data: core::ptr::null(),
            function: run as usize,
            start: token,
            end: 0,
        };
        self.post(job, online().max(2) - 1)
    }
    #[cfg(not(any(target_os = "none", target_os = "uefi")))]
    pub fn try_submit_token(&'static self, token: usize, run: fn(usize)) -> Result<(), isize> {
        self.spawn(move || run(token))
    }

    #[cfg(not(any(target_os = "none", target_os = "uefi")))]
    fn spawn(&'static self, task: impl FnOnce() + Send + 'static) -> Result<(), isize> {
        extern crate std;
        use core::sync::atomic::Ordering::*;
        let admitted = |n| (n < N).then_some(n + 1);
        self.running
            .fetch_update(Acquire, Relaxed, admitted)
            .map_err(|_| SYSCALL_ERR_BUSY)?;
        struct Lane(&'static core::sync::atomic::AtomicUsize);
        impl Drop for Lane {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Release);
            }
        }
        // Dropped in this order: the lane is free before the window hears of it.
        let held = (Lane(&self.running), crate::host::Task::begin());
        let stack = if cfg!(debug_assertions) {
            // Unoptimized code needs many times as much.
            (STACK * 16).max(4 << 20)
        } else if cfg!(windows) {
            // The standard library keeps 20 KiB back to report an overflow.
            STACK + (20 << 10)
        } else {
            STACK
        };
        let budget = crate::host::memory::current();
        let started = crate::host::memory::unmetered(|| {
            std::thread::Builder::new()
                .stack_size(stack)
                .spawn(move || {
                    let _held = held;
                    let _scope = budget.as_ref().map(|m| m.enter());
                    task();
                })
        });
        started.map(|_| ()).map_err(|_| SYSCALL_ERR_LIMIT_EXCEEDED)
    }

    /// Partition a mutable slice by groups of unit elements (e.g. scanlines).
    /// The callback receives the starting unit and exclusive access to its span.
    pub fn for_each_chunk_mut<T: Send, F: Fn(usize, &mut [T]) + Sync>(
        &'static self,
        data: &mut [T],
        unit: usize,
        grain: usize,
        f: F,
    ) -> Result<(), isize> {
        if unit == 0 || data.len() % unit != 0 {
            return Err(SYSCALL_ERR_INVALID_BUFFER);
        }
        struct Parts<T>(*mut T);
        // SAFETY: for_each_range partitions the slice exactly once. No two
        // live callbacks overlap, and none outlives this exclusive borrow.
        unsafe impl<T: Send> Sync for Parts<T> {}
        impl<T> Parts<T> {
            unsafe fn run(&self, range: Range<usize>, unit: usize, f: &impl Fn(usize, &mut [T])) {
                let piece = unsafe {
                    core::slice::from_raw_parts_mut(
                        self.0.add(range.start * unit),
                        range.len() * unit,
                    )
                };
                f(range.start, piece);
            }
        }
        let parts = Parts(data.as_mut_ptr());
        self.for_each_range(data.len() / unit, grain, |r| unsafe {
            parts.run(r, unit, &f)
        })
    }

    /// Fork independent ranges on a background thread. Joining on the entry
    /// thread is refused. Small inputs and unavailable lanes stay on the
    /// calling worker. Nested/concurrent operations never wait for admission.
    /// The callback cannot retain a range's borrowed inputs after return.
    pub fn for_each_range<F: Fn(Range<usize>) + Sync>(
        &'static self,
        count: usize,
        grain: usize,
        f: F,
    ) -> Result<(), isize> {
        if grain == 0 {
            return Err(SYSCALL_ERR_INVALID_BUFFER);
        }
        if count == 0 {
            return Ok(());
        }
        #[cfg(all(target_os = "none", target_arch = "x86_64"))]
        return self.split(count, grain, &f);
        #[cfg(not(all(target_os = "none", target_arch = "x86_64")))]
        {
            // One part after the other, but refused where the system refuses it.
            #[cfg(not(any(target_os = "none", target_os = "uefi")))]
            if crate::host::is_window() {
                return Err(SYSCALL_ERR_INVALID_STATE);
            }
            f(0..count);
            Ok(())
        }
    }
}
impl<const N: usize, const STACK: usize> Default for TaskPool<N, STACK> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(test, all(target_os = "none", target_arch = "x86_64")))]
mod handoff {
    use core::sync::atomic::{AtomicU8, Ordering::*};

    const FREE: u8 = 0;
    const OWNED: u8 = 1;
    const READY: u8 = 2;
    const RUNNING: u8 = 3;
    // The producer can still retract READY if its wake syscall fails.
    const POSTING: u8 = 4;
    const WINDOW: u8 = 8;

    pub(super) struct State(AtomicU8);
    impl State {
        pub const NEW: Self = Self(AtomicU8::new(FREE));

        pub fn reserve(&self) -> bool {
            self.0
                .compare_exchange(FREE, OWNED, Acquire, Relaxed)
                .is_ok()
        }
        pub fn cancel(&self) {
            self.0.store(FREE, Release);
        }
        pub fn publish(&self) {
            self.0.store(READY | POSTING, Release);
        }
        pub fn take(&self) -> bool {
            self.0
                .fetch_update(Acquire, Relaxed, |s| {
                    (s & !POSTING == READY).then_some(RUNNING | (s & POSTING))
                })
                .is_ok()
        }

        // The last party to finish publishes FREE and delivers the wake.
        // Acquire the early worker's results before forwarding its notification.
        pub fn posted(&self, rc: isize) -> Result<bool, isize> {
            if rc < 0
                && self
                    .0
                    .compare_exchange(READY | POSTING, FREE, AcqRel, Acquire)
                    .is_ok()
            {
                return Err(rc);
            }
            Ok(self.0.fetch_and(!(POSTING | WINDOW), AcqRel) & WINDOW != 0)
        }

        pub fn complete(&self, window: bool) -> bool {
            let previous = self
                .0
                .fetch_update(AcqRel, Acquire, |s| {
                    Some(if s & POSTING == 0 {
                        FREE
                    } else if window {
                        POSTING | WINDOW
                    } else {
                        POSTING
                    })
                })
                .unwrap();
            window && previous & POSTING == 0
        }
    }

    #[test]
    fn completion_notifies_only_after_the_lane_can_be_reused() {
        for early in [false, true] {
            let lane = State::NEW;
            assert!(lane.reserve());
            lane.publish();
            if early {
                assert!(lane.take());
                assert!(!lane.complete(true));
                assert!(!lane.reserve());
                // A failed syscall cannot retract an already consumed job.
                assert_eq!(lane.posted(-16), Ok(true));
            } else {
                assert_eq!(lane.posted(0), Ok(false));
                assert!(lane.take());
                assert!(lane.complete(true));
            }
            assert!(lane.reserve());
            lane.cancel();
            assert!(lane.reserve());
            lane.publish();
            assert_eq!(lane.posted(-16), Err(-16));
            assert!(!lane.take());
            assert!(lane.reserve());
            lane.publish();
            assert!(lane.take());
            assert_eq!(lane.posted(0), Ok(false));
            assert!(!lane.complete(false));
            assert!(lane.reserve());
        }
    }
}

#[cfg(all(target_os = "none", target_arch = "x86_64"))]
mod native {
    use super::*;
    use crate::{desktop, threads::WorkerStorage};
    use core::{
        cell::UnsafeCell,
        mem::MaybeUninit,
        sync::atomic::{AtomicUsize, Ordering::*},
    };
    pub(super) struct Lane {
        state: handoff::State,
        worker: UnsafeCell<Option<(u64, WorkerStorage)>>,
        job: UnsafeCell<MaybeUninit<Job>>,
    }
    // A successful FREE->OWNED reserves the slot for one producer. Only
    // its permanent consumer can read READY, then release the slot.
    unsafe impl Sync for Lane {}
    #[derive(Clone, Copy)]
    pub(super) struct Job {
        pub call: unsafe fn(Job) -> bool,
        pub data: *const (),
        pub function: usize,
        pub start: usize,
        pub end: usize,
    }
    pub(super) fn online() -> usize {
        let n =
            unsafe { crate::raw::syscall(number::APPLICATION_PROCESSOR_COUNT, [0; 5]) } as isize;
        n.max(1) as usize
    }
    pub(super) fn notify(id: u64) -> isize {
        unsafe { crate::raw::syscall(number::THREAD_EVENT_NOTIFY, [id, 0, 0, 0, 0]) as isize }
    }
    extern "C" fn worker(arg: u64) -> ! {
        // SAFETY: the pool, its lanes and admitted stacks live until exit.
        let lane = unsafe { &*(arg as *const Lane) };
        loop {
            if !lane.state.take() {
                desktop::graphics_event_wait(0);
                continue;
            }
            // SAFETY: READY publishes a complete job. This is the only consumer.
            let job = unsafe { (*lane.job.get()).assume_init_read() };
            let window = unsafe { (job.call)(job) };
            if lane.state.complete(window) {
                notify(0);
            }
        }
    }
    impl Lane {
        pub(super) const NEW: Self = Self {
            state: handoff::State::NEW,
            worker: UnsafeCell::new(None),
            job: UnsafeCell::new(MaybeUninit::uninit()),
        };
        fn post(&'static self, job: Job, stack: usize) -> Result<(), isize> {
            if !self.state.reserve() {
                return Err(SYSCALL_ERR_BUSY);
            }
            let id = match self.ensure_worker(stack) {
                Ok(id) => id,
                Err(e) => {
                    self.state.cancel();
                    return Err(e);
                }
            };
            // SAFETY: only the reserving producer has access until READY.
            unsafe {
                (*self.job.get()).write(job);
            }
            self.state.publish();
            if self.state.posted(notify(id))? {
                notify(0);
            }
            Ok(())
        }
        fn ensure_worker(&'static self, stack: usize) -> Result<u64, isize> {
            // SAFETY: called only by the OWNED producer. The worker never
            // reads this descriptor, only its registered stack and TLS.
            let slot = unsafe { &mut *self.worker.get() };
            if let Some((id, _)) = slot {
                return Ok(*id);
            }
            let storage = WorkerStorage::new(stack as u64)?;
            let req = storage.request(worker, self as *const _ as u64);
            let id = unsafe { desktop::thread_create(&req) };
            if id <= 0 {
                return Err(id);
            }
            *slot = Some((id as u64, storage));
            Ok(id as u64)
        }
    }
    struct Batch<'a, F> {
        f: &'a F,
        left: AtomicUsize,
        owner: u64,
    }
    unsafe fn range<F: Fn(Range<usize>) + Sync>(job: Job) -> bool {
        // SAFETY: split retains the batch and F until the last release.
        let batch = unsafe { &*job.data.cast::<Batch<'_, F>>() };
        (batch.f)(job.start..job.end);
        let id = batch.owner;
        if batch.left.fetch_sub(1, AcqRel) == 1 {
            notify(id);
        }
        false
    }
    impl<const N: usize, const STACK: usize> TaskPool<N, STACK> {
        pub(super) fn post(&'static self, job: Job, limit: usize) -> Result<(), isize> {
            for lane in self.lanes.iter().take(limit) {
                match lane.post(job, STACK) {
                    Err(SYSCALL_ERR_BUSY) => continue,
                    result => return result,
                }
            }
            Err(SYSCALL_ERR_BUSY)
        }
        pub(super) fn split<F: Fn(Range<usize>) + Sync>(
            &'static self,
            count: usize,
            grain: usize,
            f: &F,
        ) -> Result<(), isize> {
            let owner = unsafe { crate::raw::syscall(number::THREAD_SELF, [0; 5]) };
            if owner as isize <= 1 {
                return Err(SYSCALL_ERR_INVALID_STATE);
            }
            let max = (count / grain).min(N + 1);
            let parts = if max >= 2 { max.min(online()) } else { 1 };
            if parts == 1 {
                f(0..count);
                return Ok(());
            }
            let batch = Batch {
                f,
                left: AtomicUsize::new(1),
                owner,
            };
            let mut start = 0;
            let size = count / parts;
            // Keep one reference until the final local range. Completion
            // of an early worker must not finish a batch still being posted.
            for _ in 1..parts {
                batch.left.fetch_add(1, Relaxed);
                let job = Job {
                    call: range::<F>,
                    data: core::ptr::from_ref(&batch).cast(),
                    function: 0,
                    start,
                    end: start + size,
                };
                if self.post(job, parts - 1).is_err() {
                    batch.left.fetch_sub(1, AcqRel);
                    break;
                }
                start += size;
            }
            f(start..count);
            if batch.left.fetch_sub(1, AcqRel) > 1 {
                while batch.left.load(Acquire) != 0 {
                    desktop::graphics_event_wait(10_000);
                }
            }
            Ok(())
        }
    }
}
