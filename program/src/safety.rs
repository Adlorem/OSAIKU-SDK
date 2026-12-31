//! One value in the private data of the program that survives the end of the process:
//! a safety copy of work that is in no file yet.
//!
//! The system does not ask a program before it closes its window or switches the
//! computer off. So write such a copy a moment after each change, not at the end.
//!
//! A private file has at most 4 MiB, so the value lies in several. Only one file
//! changes at a time, and the power can go between two of them. Therefore the new
//! value goes beside the old one, and the small file HEAD then says which of the
//! two counts.
//!
//! These calls wait for the disk, and a program may have only one of them under way. So
//! a single [`Worker`](crate::worker::Worker) makes them all: a [`Keeper`].
use alloc::{format, string::String, vec, vec::Vec};
use osaiku_runtime::{
    monotonic_ms,
    packages::status,
    private_data::{exchange_patiently, replace_with, Request, CAPACITY, MAX_FILE_BYTES, READ},
};

const HEAD: &str = "copy";
/// Of the 64 files that a program may have. The new value and the old one are both there
/// for a moment, so `private_data_bytes` of the package has to cover both and the header.
const PARTS: usize = 8;
pub const MAX_BYTES: usize = PARTS * MAX_FILE_BYTES;

/// Append one document to a multi-document copy. Both the UTF-8 title and
/// the data have a little-endian u32 byte count. The caller supplies the
/// format header and must abandon the whole copy on failure.
pub fn append_document(copy: &mut Vec<u8>, title: &str, data: &[u8]) -> Option<()> {
    let extra = record_size(copy.len(), title.len(), data.len())?;
    copy.try_reserve_exact(extra).ok()?;
    for part in [title.as_bytes(), data] {
        copy.extend_from_slice(&(part.len() as u32).to_le_bytes());
        copy.extend_from_slice(part);
    }
    Some(())
}

fn record_size(used: usize, title: usize, data: usize) -> Option<usize> {
    let extra = title.checked_add(data)?.checked_add(8)?;
    (extra <= MAX_BYTES.checked_sub(used)?).then_some(extra)
}

/// Which of the two places counts, and the length of what is there.
fn head() -> Result<Option<(u8, usize)>, u64> {
    // Ask for one extra byte so that a longer record is not a valid prefix.
    let mut bytes = [0; 10];
    let result = read(HEAD, 0, &mut bytes);
    decode_head(result, &bytes)
}
fn decode_head(result: Result<usize, u64>, bytes: &[u8; 10]) -> Result<Option<(u8, usize)>, u64> {
    match result {
        Ok(0) | Err(status::UNAVAILABLE) => return Ok(None),
        Ok(9) if bytes[0] < 2 => {}
        Ok(_) => return Err(status::FAILED),
        Err(error) => return Err(error),
    }
    let length = u64::from_le_bytes(bytes[1..9].try_into().unwrap());
    if length > MAX_BYTES as u64 {
        return Err(status::FAILED);
    }
    Ok(Some((bytes[0], length as usize)))
}
fn part(place: u8, index: usize) -> String {
    format!("copy-{place}-{index}")
}

/// Keep these bytes instead of the last ones. After an error the last ones are
/// still there. BUSY means that they are too many for `private_data_bytes`, for
/// a store that is in use has been waited for.
fn keep(bytes: &[u8]) -> Result<(), u64> {
    if bytes.len() > MAX_BYTES {
        return Err(status::FAILED);
    }
    // Never guess which slot is free after a failed read.
    let old = head()?;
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
/// Only an absent or cleared header means that there is no previous copy.
fn kept() -> Result<Option<Vec<u8>>, u64> {
    let Some((place, length)) = head()? else {
        return Ok(None);
    };
    let mut bytes = vec![0; length];
    for (index, part_bytes) in bytes.chunks_mut(MAX_FILE_BYTES).enumerate() {
        let name = part(place, index);
        for (block, out) in part_bytes.chunks_mut(CAPACITY).enumerate() {
            let want = out.len();
            if read(&name, block * CAPACITY, out)? != want {
                return Err(status::FAILED);
            }
        }
    }
    Ok((length != 0).then_some(bytes))
}
fn forget() -> Result<(), u64> {
    let Some((place, length)) = head()? else {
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

/// The value of the worker. It looks for a copy of an earlier run when it is started for
/// the first time: `Worker::new(Keeper::new(), Keeper::work)`.
pub struct Keeper {
    pub task: Task,
    pub done: Care,
    // Neither a save nor cleanup may destroy a copy we could not read.
    readable: Result<(), u64>,
}
pub enum Task {
    Look,
    /// The copy, and the revision of the work in it.
    Keep(Vec<u8>, u64),
    /// The work is in a file now.
    Forget,
}
/// What the last task came to. Take it when the worker has returned.
pub enum Care {
    Nothing,
    Found(Option<Vec<u8>>),
    /// The previous copy may still exist. Only a successful Look re-enables
    /// Keep and Forget. Tell the person to save their work to a file.
    ReadFailed(u64),
    /// The revision that is safe now, or why it is not, and how many milliseconds it took.
    /// A program with large documents waits several times as long before the next copy.
    Kept(Result<u64, u64>, u64),
    Forgot(Result<(), u64>),
}
impl Keeper {
    #[allow(clippy::new_without_default)] // Its first task is no default.
    pub fn new() -> Self {
        Self {
            task: Task::Look,
            done: Care::Nothing,
            readable: Err(status::BUSY),
        }
    }
    pub fn work(&mut self) {
        self.done = match core::mem::replace(&mut self.task, Task::Look) {
            Task::Look => {
                // Retry a transient disk error once, on this worker. Persistent
                // errors must not cause the window to poll the disk forever.
                let result = kept().or_else(|_| kept());
                self.readable = result.as_ref().map(|_| ()).map_err(|e| *e);
                match result {
                    Ok(copy) => Care::Found(copy),
                    Err(error) => Care::ReadFailed(error),
                }
            }
            Task::Keep(copy, revision) => {
                let now = || monotonic_ms().unwrap_or(0);
                let start = now();
                let result = self.readable.and_then(|_| keep(&copy)).map(|()| revision);
                Care::Kept(result, now() - start)
            }
            Task::Forget => Care::Forgot(self.readable.and_then(|_| forget())),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use osaiku_testkit::Computer;

    #[test]
    fn document_limits_include_the_header_and_both_lengths() {
        let last = MAX_BYTES - 4 - 8 - 2;
        assert_eq!(record_size(4, 2, last), Some(MAX_BYTES - 4));
        assert_eq!(record_size(4, 2, last + 1), None);
        assert_eq!(record_size(4, usize::MAX, 1), None);
        assert_eq!(record_size(MAX_BYTES, 0, 0), None);
        let mut copy = b"head".to_vec();
        append_document(&mut copy, "ą", b"abc").unwrap();
        assert_eq!(copy, b"head\x02\0\0\0\xc4\x85\x03\0\0\0abc");
        let before = copy.clone();
        let too_long = vec![0; MAX_BYTES];
        assert!(append_document(&mut copy, "", &too_long).is_none());
        assert_eq!(copy, before);
    }

    #[test]
    fn a_failed_header_read_never_overwrites_the_last_copy() {
        let computer = Computer::new();
        let _running = computer.run();
        keep(b"original").unwrap();
        computer.fail_private(READ, status::FAILED);
        assert_eq!(keep(b"changed"), Err(status::FAILED));
        assert_eq!(kept().unwrap().unwrap(), b"original");
        for damaged in [vec![0; 8], vec![0; 10], vec![2; 9], vec![1; 9]] {
            computer.put_private_file(HEAD, &damaged);
            assert_eq!(keep(b"changed"), Err(status::FAILED));
            assert_eq!(computer.private_file(HEAD).unwrap(), damaged);
            assert_eq!(computer.private_file("copy-0-0").unwrap(), b"original");
        }
    }
    #[test]
    fn a_transient_read_restores_the_original_instead_of_starting_empty() {
        let computer = Computer::new();
        let _running = computer.run();
        keep(b"draft").unwrap();
        computer.fail_private(READ, status::FAILED);
        assert_eq!(kept(), Err(status::FAILED));
        computer.fail_private(READ, status::FAILED);
        let mut keeper = Keeper::new();
        keeper.work();
        assert!(matches!(keeper.done, Care::Found(Some(ref bytes)) if bytes == b"draft"));
    }

    #[test]
    fn a_short_or_missing_part_blocks_both_mutations_until_a_good_read() {
        let computer = Computer::new();
        let _running = computer.run();
        keep(b"draft").unwrap();
        let original = computer.private_file(HEAD).unwrap();
        let mut keeper = Keeper::new();
        for damaged in [
            vec![1; 8],
            {
                let mut other = original.clone();
                other[0] = 1;
                other
            },
            original.clone(),
        ] {
            computer.put_private_file(HEAD, &damaged);
            computer.put_private_file("copy-0-0", b"dr");
            keeper.task = Task::Look;
            keeper.work();
            assert!(matches!(keeper.done, Care::ReadFailed(_)));
            // Even if the disk recovers, the user has not seen the draft yet.
            computer.put_private_file(HEAD, &original);
            computer.put_private_file("copy-0-0", b"draft");
            keeper.task = Task::Keep(b"new".to_vec(), 2);
            keeper.work();
            assert!(matches!(keeper.done, Care::Kept(Err(_), _)));
            keeper.task = Task::Forget;
            keeper.work();
            assert!(matches!(keeper.done, Care::Forgot(Err(_))));
            assert_eq!(kept().unwrap().unwrap(), b"draft");
        }
        keeper.work();
        assert!(matches!(keeper.done, Care::Found(Some(ref bytes)) if bytes == b"draft"));
        keeper.task = Task::Keep(b"next".to_vec(), 3);
        keeper.work();
        assert!(matches!(keeper.done, Care::Kept(Ok(3), _)));
    }

    #[test]
    fn a_keeper_looks_keeps_and_forgets() {
        let computer = Computer::for_package("private_data_bytes = 16_777_216");
        let _running = computer.run();
        let mut keeper = Keeper::new();
        keeper.work();
        assert!(matches!(keeper.done, Care::Found(None)));
        // More than one file, twice, so that both places are used.
        for (revision, byte) in [(7, 1u8), (8, 2)] {
            keeper.task = Task::Keep(vec![byte; MAX_FILE_BYTES + 3], revision);
            keeper.work();
            assert!(matches!(keeper.done, Care::Kept(Ok(r), _) if r == revision));
            keeper.work();
            let Care::Found(Some(copy)) = &keeper.done else {
                panic!("there is a copy");
            };
            assert!(copy.len() == MAX_FILE_BYTES + 3 && copy.iter().all(|b| *b == byte));
        }
        keeper.task = Task::Forget;
        keeper.work();
        assert!(matches!(keeper.done, Care::Forgot(Ok(()))));
        keeper.work();
        assert!(matches!(keeper.done, Care::Found(None)));
    }

    #[test]
    fn only_a_missing_or_cleared_record_has_no_active_slot() {
        let mut bytes = [0u8; 10];
        bytes[1] = 72;
        assert_eq!(decode_head(Ok(9), &bytes), Ok(Some((0, 72))));
        assert_eq!(decode_head(Ok(0), &bytes), Ok(None));
        assert_eq!(decode_head(Err(status::UNAVAILABLE), &bytes), Ok(None));
        for error in [status::FAILED, status::BUSY, status::DENIED] {
            assert_eq!(decode_head(Err(error), &bytes), Err(error));
        }
        for size in [1, 8, 10] {
            assert_eq!(decode_head(Ok(size), &bytes), Err(status::FAILED));
        }
        bytes[0] = 2;
        assert!(decode_head(Ok(9), &bytes).is_err());
        bytes[0] = 1;
        bytes[8] = 1;
        assert!(decode_head(Ok(9), &bytes).is_err());
    }
}
