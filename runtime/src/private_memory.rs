//! Large private memory for any thread of an application. Unlike
//! `window_buffer::PrivateBytes`, which shares a 256 MiB window with surfaces
//! and belongs to the window thread, these mappings live in the process's own
//! wide address range and can be made and released by worker threads too.
//! Every page is zeroed and charged to the signed memory budget at once.

/// The ProcessMapping call: `ALLOCATE`, 0, bytes or `UNMAP`, address, bytes.
#[cfg(any(target_os = "none", target_os = "uefi"))]
const PROCESS_MAPPING: u64 = 418;
#[cfg(any(test, target_os = "none", target_os = "uefi"))]
const ALLOCATE: u64 = 1;
#[cfg(any(target_os = "none", target_os = "uefi"))]
const UNMAP: u64 = 3;
const START: u64 = 1 << 39;
const END: u64 = 1 << 47;

/// One owned, writable, page-aligned mapping. Dropping it returns the memory.
pub struct PrivateMemory {
    address: u64,
    bytes: usize,
}
impl PrivateMemory {
    /// `bytes` is rounded up to whole pages. An error leaves nothing behind:
    /// the budget or the system's memory does not allow the request.
    #[cfg(any(target_os = "none", target_os = "uefi"))]
    pub fn new(bytes: usize) -> Result<Self, isize> {
        Self::with(bytes, |operation, address, bytes| unsafe {
            crate::raw::syscall(PROCESS_MAPPING, [operation, address, bytes, 0, 0])
        })
    }
    /// On a development computer this is a real zeroed, page-aligned block,
    /// charged against the same budget as the simulated process heap.
    #[cfg(not(any(target_os = "none", target_os = "uefi")))]
    pub fn new(bytes: usize) -> Result<Self, isize> {
        use core::alloc::{GlobalAlloc, Layout};
        let size = bytes
            .checked_next_multiple_of(4096)
            .filter(|n| *n > 0 && *n as u64 <= END - START)
            .ok_or(crate::abi::SYSCALL_ERR_INVALID_BUFFER)?;
        if crate::host::memory::current().is_none() {
            return Err(crate::abi::SYSCALL_ERR_NOT_SUPPORTED);
        }
        let layout = Layout::from_size_align(size, 4096)
            .map_err(|_| crate::abi::SYSCALL_ERR_INVALID_BUFFER)?;
        let p = unsafe { crate::host::memory::Metered.alloc_zeroed(layout) };
        if p.is_null() {
            return Err(crate::abi::SYSCALL_ERR_LIMIT_EXCEEDED);
        }
        Ok(Self {
            address: p as u64,
            bytes: size,
        })
    }
    #[cfg(any(test, target_os = "none", target_os = "uefi"))]
    fn with(bytes: usize, call: impl Fn(u64, u64, u64) -> u64) -> Result<Self, isize> {
        let size = bytes
            .checked_next_multiple_of(4096)
            .filter(|n| *n != 0 && *n as u64 <= END - START)
            .ok_or(crate::abi::SYSCALL_ERR_INVALID_BUFFER)?;
        let address = call(ALLOCATE, 0, size as u64);
        if (address as isize) < 0 {
            return Err(address as isize);
        }
        let inside = address.is_multiple_of(4096)
            && address >= START
            && address
                .checked_add(size as u64)
                .is_some_and(|end| end <= END);
        if !inside {
            return Err(crate::abi::SYSCALL_ERR_INVALID_STATE);
        }
        Ok(Self {
            address,
            bytes: size,
        })
    }
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: the kernel mapped exactly this zeroed range for this process.
        // Only this value releases it, after every borrow has ended.
        unsafe { core::slice::from_raw_parts(self.address as *const u8, self.bytes) }
    }
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as above, and the exclusive borrow excludes other views.
        unsafe { core::slice::from_raw_parts_mut(self.address as *mut u8, self.bytes) }
    }
    /// Keep the memory until `reclaim`, or as long as the process lives.
    pub fn leak(mut self) -> &'static mut [u8] {
        let (address, bytes) = (self.bytes_mut().as_mut_ptr(), self.bytes);
        core::mem::forget(self);
        // SAFETY: nothing releases the mapping now, and nobody else refers to it.
        unsafe { core::slice::from_raw_parts_mut(address, bytes) }
    }
    /// Own a leaked mapping again.
    ///
    /// # Safety
    /// `address` comes from `leak` of a mapping made for so many `bytes`, and
    /// nothing uses that memory any more.
    pub unsafe fn reclaim(address: *mut u8, bytes: usize) -> Self {
        Self {
            address: address as u64,
            bytes: bytes.next_multiple_of(4096),
        }
    }
}
impl Drop for PrivateMemory {
    fn drop(&mut self) {
        #[cfg(not(any(target_os = "none", target_os = "uefi")))]
        {
            use core::alloc::{GlobalAlloc, Layout};
            // SAFETY: new used this exact layout and allocator. reclaim requires
            // that its caller supply the original length and leaked pointer.
            let layout = Layout::from_size_align(self.bytes, 4096).unwrap();
            unsafe { crate::host::memory::Metered.dealloc(self.address as *mut u8, layout) }
        }
        // A refused release keeps its charge until the process ends.
        #[cfg(any(target_os = "none", target_os = "uefi"))]
        unsafe {
            crate::raw::syscall(
                PROCESS_MAPPING,
                [UNMAP, self.address, self.bytes as u64, 0, 0],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_reply_must_be_a_page_in_the_private_range() {
        let make = |bytes, reply: u64| {
            PrivateMemory::with(bytes, |operation, address, size| {
                assert_eq!((operation, address, size % 4096), (ALLOCATE, 0, 0));
                assert!(size >= bytes as u64);
                reply
            })
            .map(|m| {
                let seen = (m.address, m.bytes);
                core::mem::forget(m);
                seen
            })
        };
        assert_eq!(make(1, START), Ok((START, 4096)));
        assert_eq!(make(4097, END - 8192), Ok((END - 8192, 8192)));
        assert_eq!(make(1, -10i64 as u64), Err(-10));
        for bad in [0, START - 4096, START + 8, END, END - 4096 + 1] {
            assert_eq!(make(4096, bad), Err(crate::abi::SYSCALL_ERR_INVALID_STATE));
        }
        for bytes in [0, usize::MAX, 1 << 48] {
            assert_eq!(
                make(bytes, START),
                Err(crate::abi::SYSCALL_ERR_INVALID_BUFFER)
            );
        }
    }
}
