//! One value in the private data of the application that survives the end of the
//! process: a safety copy of work that is in no file yet.
//!
//! The system does not ask an application before it closes its window or switches
//! the computer off. So write such a copy a moment after each change, not at the
//! end.
//!
//! A private file has at most 4 MiB, so the value lies in several. Only one file
//! changes at a time, and the power can go between two of them. Therefore the new
//! value goes beside the old one, and the small file HEAD then says which of the
//! two counts.
//!
//! These calls take a while: a worker makes them, and always the same one, since
//! an application may have only one of them under way.
use alloc::{format, string::String, vec, vec::Vec};
use osaiku_runtime::{
    packages::status,
    private_data::{exchange_patiently, replace_with, Request, CAPACITY, MAX_FILE_BYTES, READ},
};

const HEAD: &str = "copy";
/// Of 64 files that an application may have. The new value and the old one are
/// both there for a moment, so `private_data_bytes` has to be twice the largest.
const PARTS: usize = 8;
pub const MAX_BYTES: usize = PARTS * MAX_FILE_BYTES;

/// Which of the two places counts, and the length of what is there.
fn head() -> Option<(u8, usize)> {
    let mut bytes = [0; 9];
    let read = read(HEAD, 0, &mut bytes).ok()?;
    let length = u64::from_le_bytes(bytes[1..].try_into().ok()?);
    (read == 9 && bytes[0] < 2 && length <= MAX_BYTES as u64).then_some((bytes[0], length as usize))
}
fn part(place: u8, index: usize) -> String {
    format!("copy-{place}-{index}")
}

/// Keep these bytes instead of the last ones. After an error the last ones are
/// still there. BUSY means that they are too many for `private_data_bytes`, for
/// a store that is in use has been waited for.
pub fn keep(bytes: &[u8]) -> Result<(), u64> {
    if bytes.len() > MAX_BYTES {
        return Err(status::FAILED);
    }
    let old = head();
    let place = old.map_or(0, |(place, _)| 1 - place);
    for (index, part_bytes) in bytes.chunks(MAX_FILE_BYTES).enumerate() {
        write(&part(place, index), part_bytes)?;
    }
    let mut head = [place; 9];
    head[1..].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
    write(HEAD, &head)?;
    if let Some((place, length)) = old {
        clear(place, length);
    }
    Ok(())
}
/// What `keep` kept, here or in an earlier run.
pub fn kept() -> Option<Vec<u8>> {
    let (place, length) = head()?;
    let mut bytes = vec![0; length];
    for (index, part_bytes) in bytes.chunks_mut(MAX_FILE_BYTES).enumerate() {
        let name = part(place, index);
        for (block, out) in part_bytes.chunks_mut(CAPACITY).enumerate() {
            let want = out.len();
            if read(&name, block * CAPACITY, out).ok()? != want {
                return None;
            }
        }
    }
    (length != 0).then_some(bytes)
}
pub fn forget() -> Result<(), u64> {
    let Some((place, length)) = head() else {
        return Ok(());
    };
    write(HEAD, &[])?;
    clear(place, length);
    Ok(())
}
/// Give the room back. Files cannot be deleted, but an empty one takes none.
fn clear(place: u8, length: usize) {
    for index in 0..length.div_ceil(MAX_FILE_BYTES) {
        // What stays is written over the next time.
        let _ = write(&part(place, index), &[]);
    }
}
fn write(name: &str, bytes: &[u8]) -> Result<(), u64> {
    replace_with(1, name.as_bytes(), bytes, exchange_patiently)
}
/// The number of bytes read. UNAVAILABLE means that there is no such file.
fn read(name: &str, offset: usize, out: &mut [u8]) -> Result<usize, u64> {
    let mut request = Request {
        sequence: 1,
        operation: READ,
        offset: offset as u64,
        length: out.len() as u64,
        ..Request::EMPTY
    };
    request.name[..name.len()].copy_from_slice(name.as_bytes());
    let reply = exchange_patiently(&request).map_err(|_| status::FAILED)?;
    if reply.status != status::OK {
        return Err(reply.status);
    }
    let length = reply.length as usize;
    out[..length].copy_from_slice(&reply.bytes[..length]);
    Ok(length)
}
