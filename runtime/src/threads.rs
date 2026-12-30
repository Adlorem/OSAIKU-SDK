//! Versioned, process-local thread ABI. IDs confer no IPC or process authority.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub mod library;
pub mod own;
mod pool;
pub use own::OwnThread;
pub use pool::TaskPool;
pub const VERSION: u64 = 1;
/// Default workers for boot images without an application manifest.
pub const DEFAULT_WORKERS: usize = 2;
pub const GRAPHICS_WORKERS: usize = 8;
/// The signed application's ordinary thread budget also includes its main thread.
pub const MAX_WORKERS: usize = osaiku_package::application::MAX_THREADS as usize - 1;
pub const ORDINARY_TASKS: usize = MAX_WORKERS + 1;
pub const fn ordinary_selection(index: usize) -> usize {
    if index == 0 {
        0
    } else {
        index + 1
    }
}
pub const TLS_BYTES: usize = 64;
/// Application stacks may also use owned writable process mappings. Stack
/// and TLS ranges are retained until the kernel completes the worker's join.
pub const MAX_STACK_BYTES: u64 = 0x100000;
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Create {
    pub version: u64,
    pub entry: u64,
    pub argument: u64,
    pub stack_base: u64,
    pub stack_bytes: u64,
    pub tls: u64,
}
impl Create {
    pub fn valid(&self) -> bool {
        self.version == VERSION
            && self.entry != 0
            && self.entry < (1 << 47)
            && self.stack_base % 16 == 0
            && (8192..=MAX_STACK_BYTES).contains(&self.stack_bytes)
            && self.stack_bytes % 16 == 0
            && self.tls != 0
            && self.tls % 16 == 0
            && self
                .stack_base
                .checked_add(self.stack_bytes)
                .is_some_and(|end| {
                    end < (1 << 47)
                        && (self.tls.saturating_add(TLS_BYTES as u64) <= self.stack_base
                            || self.tls >= end)
                })
            && self
                .tls
                .checked_add(TLS_BYTES as u64)
                .is_some_and(|end| end < (1 << 47))
    }
}

/// Owned stack and TLS backing admitted by ThreadCreate. The ProcessMapping ABI
/// charges this RW/NX mapping to the calling process and pins it until join.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub struct WorkerStorage {
    base: u64,
    stack: u64,
    control: u64,
    mapped: u64,
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
impl WorkerStorage {
    const PROCESS_MAPPING: u64 = 418;
    const ALLOCATE: u64 = 1;
    const UNMAP: u64 = 3;

    pub fn new(stack: u64) -> Result<Self, isize> {
        if !(8192..=MAX_STACK_BYTES).contains(&stack) || stack % 16 != 0 {
            return Err(crate::abi::SYSCALL_ERR_INVALID_BUFFER);
        }
        // The variables of the standard library lie between the two, if there are any.
        let control = (stack + library::span() as u64).next_multiple_of(64);
        let mapped = (control + TLS_BYTES as u64).next_multiple_of(4096);
        let base = unsafe {
            crate::raw::syscall(Self::PROCESS_MAPPING, [Self::ALLOCATE, 0, mapped, 0, 0])
        };
        if (base as isize) < 0 {
            return Err(base as isize);
        }
        if base < 1 << 39
            || base % 4096 != 0
            || base.checked_add(mapped).is_none_or(|end| end > 1 << 47)
        {
            return Err(crate::abi::SYSCALL_ERR_INVALID_STATE);
        }
        // SAFETY: the mapping is new and zero, and holds all of the block.
        unsafe {
            library::prepare(core::ptr::with_exposed_provenance_mut(
                (base + control) as usize,
            ))
        };
        Ok(Self {
            base,
            stack,
            control,
            mapped,
        })
    }
    pub fn request(&self, entry: extern "C" fn(u64) -> !, argument: u64) -> Create {
        Create {
            version: VERSION,
            entry: entry as *const () as u64,
            argument,
            stack_base: self.base,
            stack_bytes: self.stack,
            tls: self.base + self.control,
        }
    }
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
impl Drop for WorkerStorage {
    fn drop(&mut self) {
        // A live kernel thread pin refuses unmapping, even if a caller drops early.
        unsafe {
            crate::raw::syscall(
                Self::PROCESS_MAPPING,
                [Self::UNMAP, self.base, self.mapped, 0, 0],
            );
        }
    }
}
