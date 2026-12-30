//! Atomic private files. The kernel resolves the caller's live package
//! lease; no publisher, path, Context or capability supplied here grants access.
//!
//! Up to [`MAX_FILES`] files of [`MAX_FILE_BYTES`], together as many bytes as
//! `private_data_bytes` of the package says. `safety.rs` of the paint example shows
//! both directions: [`replace_with`] writes a whole file, READ takes it in blocks.
//!
//! - READ of a file that is not there answers UNAVAILABLE, and OK with length 0 at
//!   or behind the end of a file.
//! - BUSY means that the store is in use, and for good that the limit is reached.
//! - A file cannot be deleted. An empty one takes no room, only its name.
//! - Only one call of a program may be under way at a time, from any one thread.
//!   They wait for the disk, so make them from a worker.
pub const SYSCALL: u64 = 396;
pub const VERSION: u64 = 1;
pub const CAPACITY: usize = 4096;
pub const READ: u64 = 1;
pub const REPLACE: u64 = 2;
/// NATIVE_LIBRARY v1, open a signed ordinary package component by its exact name.
pub const OPEN_LIBRARY: u64 = 3;
/// PRIVATE_DATA 1.1. Full blocks are unpublished until the final short or full
/// block. A lease has one staging area, keyed by sequence and name.
pub const STAGE: u64 = 4;
pub const PUBLISH: u64 = 5;
pub const DISCARD: u64 = 6;
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_FILES: usize = 64;
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub version: u64,
    pub sequence: u64,
    pub operation: u64,
    pub offset: u64,
    pub length: u64,
    pub name: [u8; 64],
    pub bytes: [u8; CAPACITY],
}
impl Request {
    pub const EMPTY: Self = Self {
        version: VERSION,
        sequence: 0,
        operation: 0,
        offset: 0,
        length: 0,
        name: [0; 64],
        bytes: [0; CAPACITY],
    };
    pub fn name(&self) -> &[u8] {
        &self.name[..self.name.iter().position(|b| *b == 0).unwrap_or(64)]
    }
    pub fn canonical(&self) -> bool {
        let name = self.name();
        self.version == VERSION
            && self.sequence != 0
            && !name.is_empty()
            && name.len() < 64
            && name != b"."
            && name != b".."
            && name
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(b))
            && self.name[name.len()..].iter().all(|b| *b == 0)
            && self.length <= CAPACITY as u64
            && match self.operation {
                READ => {
                    self.length != 0
                        && self.offset <= MAX_FILE_BYTES as u64
                        && self.bytes.iter().all(|b| *b == 0)
                }
                OPEN_LIBRARY => {
                    self.length == 16 && self.offset == 0 && self.bytes.iter().all(|b| *b == 0)
                }
                STAGE | PUBLISH => {
                    self.offset % CAPACITY as u64 == 0
                        && self.offset <= (MAX_FILE_BYTES - CAPACITY) as u64
                        && self.bytes[self.length as usize..].iter().all(|b| *b == 0)
                        && if self.operation == STAGE {
                            self.length == CAPACITY as u64
                                && self.offset + self.length < MAX_FILE_BYTES as u64
                        } else {
                            self.offset != 0 && self.length != 0
                        }
                }
                DISCARD => {
                    self.offset == 0 && self.length == 0 && self.bytes.iter().all(|b| *b == 0)
                }
                REPLACE => {
                    self.offset == 0 && self.bytes[self.length as usize..].iter().all(|b| *b == 0)
                }
                _ => false,
            }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reply {
    pub version: u64,
    pub sequence: u64,
    pub status: u64,
    pub length: u64,
    pub bytes: [u8; CAPACITY],
}
const _: () = assert!(core::mem::size_of::<Request>() == 4200);
const _: () = assert!(core::mem::size_of::<Reply>() == 4128);
impl Reply {
    pub const EMPTY: Self = Self {
        version: VERSION,
        sequence: 0,
        status: crate::packages::status::UNAVAILABLE,
        length: 0,
        bytes: [0; CAPACITY],
    };
    pub fn valid_for(&self, request: &Request) -> bool {
        request.canonical()
            && self.version == VERSION
            && self.sequence == request.sequence
            && self.status <= crate::packages::status::FAILED
            && self.length <= request.length
            && (self.status == crate::packages::status::OK || self.length == 0)
            && (request.operation == READ
                || self.length == 0
                || (request.operation == OPEN_LIBRARY && self.length == 16))
            && self.bytes[self.length as usize..].iter().all(|b| *b == 0)
    }
}
/// Serialize calls on the same application instance. A sequence identifies
/// the whole replacement. Failed staging never publishes a file prefix.
pub fn replace_with(
    sequence: u64,
    name: &[u8],
    bytes: &[u8],
    mut send: impl FnMut(&Request) -> Result<Reply, isize>,
) -> Result<(), u64> {
    use crate::packages::status;
    if bytes.len() > MAX_FILE_BYTES || name.len() >= 64 {
        return Err(status::FAILED);
    }
    let mut r = Request {
        sequence,
        operation: REPLACE,
        ..Request::EMPTY
    };
    r.name[..name.len()].copy_from_slice(name);
    if !r.canonical() {
        return Err(status::FAILED);
    }
    for (i, chunk) in bytes.chunks(CAPACITY).enumerate() {
        r.offset = (i * CAPACITY) as u64;
        r.operation = if bytes.len() <= CAPACITY {
            REPLACE
        } else if (i + 1) * CAPACITY < bytes.len() {
            STAGE
        } else {
            PUBLISH
        };
        r.length = chunk.len() as u64;
        r.bytes[..chunk.len()].copy_from_slice(chunk);
        r.bytes[chunk.len()..].fill(0);
        let status = send(&r)
            .ok()
            .filter(|reply| reply.valid_for(&r))
            .map_or(status::FAILED, |reply| reply.status);
        if status != status::OK {
            if bytes.len() > CAPACITY {
                r.operation = DISCARD;
                r.offset = 0;
                r.length = 0;
                r.bytes.fill(0);
                let _ = send(&r);
            }
            return Err(status);
        }
    }
    if bytes.is_empty() {
        let reply = send(&r).map_err(|_| status::FAILED)?;
        if !reply.valid_for(&r) {
            return Err(status::FAILED);
        }
        if reply.status != status::OK {
            return Err(reply.status);
        }
    }
    Ok(())
}

pub fn exchange_with(
    request: &Request,
    mut exchange: impl FnMut(&Request, &mut Reply) -> isize,
) -> Result<Reply, isize> {
    if !request.canonical() {
        return Err(crate::abi::SYSCALL_ERR_INVALID_STATE);
    }
    let mut reply = Reply::EMPTY;
    let code = exchange(request, &mut reply);
    if code != crate::abi::SYSCALL_OK {
        return Err(code);
    }
    if !reply.valid_for(request) {
        return Err(crate::abi::SYSCALL_ERR_INVALID_STATE);
    }
    Ok(reply)
}
/// The longest `exchange_patiently` waits for one request, in microseconds.
pub const PATIENCE: u64 = 2_000_000;
/// Repeat a request while the storage is busy with somebody else's. `pause`
/// sleeps for so many microseconds. `BUSY` comes back only after `PATIENCE`:
/// a store without room for more answers the same.
pub fn exchange_patiently_with(
    request: &Request,
    mut send: impl FnMut(&Request) -> Result<Reply, isize>,
    mut pause: impl FnMut(u64),
) -> Result<Reply, isize> {
    let (mut waited, mut step) = (0, 1_000);
    loop {
        let reply = send(request)?;
        if reply.status != crate::packages::status::BUSY || waited >= PATIENCE {
            return Ok(reply);
        }
        pause(step);
        waited += step;
        step = (2 * step).min(64_000);
    }
}
/// `exchange` that waits for its turn. A file of many blocks needs this: the
/// storage may be busy at any of them. Blocks only the calling thread.
#[cfg(not(target_os = "uefi"))]
pub fn exchange_patiently(request: &Request) -> Result<Reply, isize> {
    exchange_patiently_with(request, exchange, |_us| {
        #[cfg(target_os = "none")]
        crate::desktop::thread_sleep(_us);
    })
}
#[cfg(not(any(target_os = "none", target_os = "uefi")))]
pub fn exchange(request: &Request) -> Result<Reply, isize> {
    let system = crate::host::system()?;
    exchange_with(request, |request, reply| {
        system.private_data(request, reply)
    })
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn exchange(request: &Request) -> Result<Reply, isize> {
    exchange_with(request, |request, reply| {
        let result: isize;
        unsafe {
            core::arch::asm!("int 0x80", inlateout("rax") SYSCALL as isize => result,
                in("rdi") request as *const Request, in("rsi") reply as *mut Reply,
                in("rdx") 0u64, in("r8") 0u64, in("r9") 0u64, options(nostack));
        }
        result
    })
}
