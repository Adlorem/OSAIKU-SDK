//! The place of the system in a build for the developer's computer. No OSAIKU is
//! there to answer the calls of an application, so whoever runs the application
//! on that computer answers them, such as `osaiku-testkit`. The code of the
//! application is the same in both builds.
//!
//! Without anybody to answer, every call fails with `SYSCALL_ERR_NOT_SUPPORTED`.
extern crate std;
pub mod memory;
use crate::{abi::*, fonts, picker, pointer, private_data};
use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock},
    thread::{current, ThreadId},
};

/// What the system does for an application, call by call.
pub trait System: Send + Sync {
    /// A disconnected service by default. A host never contacts the network.
    fn network(
        &self,
        _request: &crate::network::Message,
        _bulk: Option<&mut [u8]>,
    ) -> Result<crate::network::Message, i64> {
        Err(crate::network::error::UNSUPPORTED)
    }
    fn picker(&self, request: &picker::Request, reply: &mut picker::Reply) -> isize;
    fn private_data(
        &self,
        request: &private_data::Request,
        reply: &mut private_data::Reply,
    ) -> isize;
    fn monotonic_ms(&self) -> Result<u64, isize>;
    fn log(&self, message: &str) -> isize;
    fn pointer(&self, element: u32, shape: pointer::Shape);
    fn fonts(&self, _request: fonts::Request<'_>) -> Result<u64, isize> {
        Err(SYSCALL_ERR_NOT_SUPPORTED)
    }
    /// See [`crate::address::open`]: zero when the person is asked.
    fn open_address(&self, _address: &str) -> isize {
        SYSCALL_ERR_NOT_SUPPORTED
    }
    /// See [`crate::address::Offer::take`]: how long the address is.
    fn take_address(&self, _token: u64, _out: &mut [u8]) -> isize {
        SYSCALL_ERR_NOT_SUPPORTED
    }
}

/// With the window thread.
static SYSTEM: RwLock<Option<(ThreadId, Arc<dyn System>)>> = RwLock::new(None);
/// From here on `system` answers every thread of this process, and the calling
/// thread is the one of the window.
pub fn install(system: Option<Arc<dyn System>>) {
    let system = system.map(|system| (current().id(), system));
    *SYSTEM.write().unwrap_or_else(PoisonError::into_inner) = system;
}
pub(crate) fn system() -> Result<Arc<dyn System>, isize> {
    let system = SYSTEM.read().unwrap_or_else(PoisonError::into_inner);
    let system = system.as_ref().map(|(_, system)| system.clone());
    system.ok_or(SYSCALL_ERR_NOT_SUPPORTED)
}
/// Whether this is the window thread, which may not wait for others.
pub(crate) fn is_window() -> bool {
    let system = SYSTEM.read().unwrap_or_else(PoisonError::into_inner);
    system.as_ref().is_some_and(|(id, _)| *id == current().id())
}

/// As in the running system: milliseconds that never go back.
pub fn monotonic_ms() -> Result<u64, isize> {
    system()?.monotonic_ms()
}
/// As in the running system: a line for the log.
pub fn log_write(message: &str) -> isize {
    if message.len() > MAX_LOG_WRITE_LEN {
        return SYSCALL_ERR_INVALID_BUFFER;
    }
    system().map_or_else(|code| code, |system| system.log(message))
}

/// The tasks of every `TaskPool`: how many run, and how many have ended so far.
/// The end of a task is what wakes the window in the running system.
static TASKS: Mutex<(usize, u64)> = Mutex::new((0, 0));
static ENDED: Condvar = Condvar::new();
fn tasks() -> MutexGuard<'static, (usize, u64)> {
    TASKS.lock().unwrap_or_else(PoisonError::into_inner)
}
/// How many tasks run now and how many have ended.
pub fn work() -> (usize, u64) {
    *tasks()
}
/// Wait until a task has ended after `work` said so many. False when none runs.
pub fn wait(ended: u64) -> bool {
    let mut tasks = tasks();
    while tasks.1 == ended {
        if tasks.0 == 0 {
            return false;
        }
        tasks = ENDED.wait(tasks).unwrap_or_else(PoisonError::into_inner);
    }
    true
}
/// One running task. It counts as ended even when it panics.
pub(crate) struct Task;
impl Task {
    pub(crate) fn begin() -> Self {
        tasks().0 += 1;
        Self
    }
}
impl Drop for Task {
    fn drop(&mut self) {
        let mut tasks = tasks();
        tasks.0 -= 1;
        tasks.1 += 1;
        ENDED.notify_all();
    }
}
