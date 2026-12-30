//! Copy-only, asynchronous IPv4 service ABI. Access requires a policy grant.
pub use osaiku_network_protocol::*;
mod parallel;
pub use parallel::*;
/// Submit once, then POLL the returned id. BUSY at submission accepts nothing.
/// BUSY at POLL keeps the original receipt live, do not repeat the submission.
/// CANCEL revokes the connection grant: accepted bytes are never replayed.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn exchange(request: &Message) -> Result<Message, i64> {
    let mut bytes = request.encode();
    let code =
        unsafe { crate::raw::syscall(SYSCALL, [0, bytes.as_mut_ptr() as u64, BYTES as u64, 0, 0]) }
            as i64;
    if code != 0 {
        return Err(code);
    }
    Message::decode(&bytes)
}
/// Bulk form for TCP SEND/RECEIVE (up to `BULK` bytes per request). SEND
/// submits `request.length` bytes from `buffer`; POLL of a bulk RECEIVE copies
/// the returned `length` bytes into `buffer` (its `data` stays empty). The
/// buffer must live in this image's static or stack memory.
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn exchange_bulk(request: &Message, buffer: &mut [u8]) -> Result<Message, i64> {
    if buffer.is_empty() || buffer.len() > BULK {
        return Err(error::INVALID);
    }
    let mut bytes = request.encode();
    let code = unsafe {
        crate::raw::syscall(
            SYSCALL,
            [
                0,
                bytes.as_mut_ptr() as u64,
                BYTES as u64,
                buffer.as_mut_ptr() as u64,
                buffer.len() as u64,
            ],
        )
    } as i64;
    if code != 0 {
        return Err(code);
    }
    Message::decode_with_bulk(&bytes, buffer.len())
}

#[cfg(not(any(target_os = "none", target_os = "uefi")))]
pub fn exchange(request: &Message) -> Result<Message, i64> {
    host_exchange(request, None)
}
#[cfg(not(any(target_os = "none", target_os = "uefi")))]
pub fn exchange_bulk(request: &Message, buffer: &mut [u8]) -> Result<Message, i64> {
    if buffer.is_empty() || buffer.len() > BULK {
        return Err(error::INVALID);
    }
    host_exchange(request, Some(buffer))
}
#[cfg(not(any(target_os = "none", target_os = "uefi")))]
fn host_exchange(request: &Message, bulk: Option<&mut [u8]>) -> Result<Message, i64> {
    let capacity = bulk.as_ref().map_or(0, |b| b.len());
    Message::decode_with_bulk(&request.encode(), capacity)?;
    let system = crate::host::system().map_err(|_| error::UNSUPPORTED)?;
    let answer = crate::host::memory::unmetered(|| system.network(request, bulk))?;
    Message::decode_with_bulk(&answer.encode(), capacity)
}
