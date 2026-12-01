//! Versioned, process-local thread ABI. IDs confer no IPC or process authority.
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
