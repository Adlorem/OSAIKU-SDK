//! A thread that a program keeps for itself, for work that takes seconds or needs
//! more stack than a task of a [`TaskPool`](super::TaskPool) has.
#[cfg(all(target_os = "none", target_arch = "x86_64"))]
use core::sync::atomic::{AtomicU64, Ordering::*};

/// A static, like a pool. It lives as long as the program:
///
/// ```ignore
/// static ENGINE: OwnThread = OwnThread::new();
/// ENGINE.start(MAX_STACK_BYTES as usize, engine)?;   // once
/// ENGINE.wake();                                     // when there is work for it
///
/// fn engine() -> ! {
///     loop {
///         while let Some(work) = next() { … }
///         own::sleep();
///     }
/// }
/// ```
///
/// Work that ends is easier with a [`TaskPool`](super::TaskPool), which can have a large
/// stack too: this is for a thread that keeps something the window only asks about.
pub struct OwnThread {
    #[cfg(all(target_os = "none", target_arch = "x86_64"))]
    id: AtomicU64,
    #[cfg(not(any(target_os = "none", target_os = "uefi")))]
    thread: host::Handle,
}
impl OwnThread {
    #[allow(clippy::new_without_default)] // It is only ever a static.
    pub const fn new() -> Self {
        Self {
            #[cfg(all(target_os = "none", target_arch = "x86_64"))]
            id: AtomicU64::new(0),
            #[cfg(not(any(target_os = "none", target_os = "uefi")))]
            thread: host::Handle::new(),
        }
    }
}

#[cfg(all(target_os = "none", target_arch = "x86_64"))]
mod native {
    use super::*;
    use crate::{abi::number, desktop, threads::WorkerStorage};

    extern "C" fn enter(run: u64) -> ! {
        // SAFETY: `start` passes such a function.
        let run = unsafe { core::mem::transmute::<*const (), fn() -> !>(run as *const ()) };
        run()
    }
    impl OwnThread {
        /// Start it, with a stack of so many bytes: at most
        /// [`MAX_STACK_BYTES`](crate::threads::MAX_STACK_BYTES). The memory of the
        /// package pays for it, and `threads` of the package counts it.
        pub fn start(&'static self, stack: usize, run: fn() -> !) -> Result<(), isize> {
            let storage = WorkerStorage::new(stack as u64)?;
            let request = storage.request(enter, run as *const () as u64);
            // SAFETY: the stack and the storage stay for as long as the program runs.
            let id = unsafe { desktop::thread_create(&request) };
            if id <= 0 {
                return Err(id);
            }
            core::mem::forget(storage);
            self.id.store(id as u64, Release);
            Ok(())
        }
        /// End its [`sleep`], or the next one if it does not sleep now.
        pub fn wake(&self) {
            let id = self.id.load(Acquire);
            if id != 0 {
                notify(id);
            }
        }
    }
    fn notify(id: u64) {
        // SAFETY: the call takes no address.
        unsafe { crate::raw::syscall(number::THREAD_EVENT_NOTIFY, [id, 0, 0, 0, 0]) };
    }
    /// Let the window poll. For any other thread.
    pub fn wake_window() {
        notify(0);
    }
    /// Until somebody calls [`OwnThread::wake`] for this thread. A call that came
    /// before counts too.
    pub fn sleep() {
        desktop::graphics_event_wait(0);
    }
}
#[cfg(all(target_os = "none", target_arch = "x86_64"))]
pub use native::{sleep, wake_window};

/// The same on the developer's computer. The window of a test polls by itself.
#[cfg(not(any(target_os = "none", target_os = "uefi")))]
mod host {
    extern crate std;
    use super::*;
    use std::{sync::OnceLock, thread};

    pub(super) struct Handle(OnceLock<thread::Thread>);
    impl Handle {
        pub const fn new() -> Self {
            Self(OnceLock::new())
        }
    }
    impl OwnThread {
        pub fn start(&'static self, stack: usize, run: fn() -> !) -> Result<(), isize> {
            // Code without optimization needs a few times as much.
            let room = if cfg!(debug_assertions) { 8 } else { 1 };
            let started = thread::Builder::new()
                .stack_size(stack * room)
                .spawn(move || run())
                .map_err(|_| crate::abi::SYSCALL_ERR_BUSY)?;
            let _ = self.thread.0.set(started.thread().clone());
            Ok(())
        }
        pub fn wake(&self) {
            if let Some(thread) = self.thread.0.get() {
                thread.unpark();
            }
        }
    }
    pub fn wake_window() {}
    pub fn sleep() {
        thread::park();
    }
}
#[cfg(not(any(target_os = "none", target_os = "uefi")))]
pub use host::{sleep, wake_window};
