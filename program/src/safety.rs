//! Copies of unsaved work in the private data of the program, one for each document.
//! They survive the end of the process.
//!
//! The system asks a program before it closes its window, but a power cut or a crash
//! asks nobody. So write a copy a moment after each change, not at the end.
//!
//! A private file has at most 4 MiB, so a document lies in several, its *parts*. The
//! small file INDEX says which parts belong to which document. A new copy goes into
//! parts that nobody uses, then the index names them instead of the old ones, which are
//! emptied. The power can go at any point: the index names either the old copy or the
//! new one, and both are whole.
//!
//! So each document stands alone. One that has grown too large keeps its last copy and
//! stops none of the others, and only what has changed is written again.
//!
//! These calls wait for the disk, and a program may have only one of them under way. So
//! a single [`Worker`](crate::worker::Worker) makes them all: a [`Keeper`]. A program
//! with several documents keeps a [`Shelf`] beside them, which knows what has changed.
use alloc::{format, string::String, vec::Vec};
use osaiku_runtime::{
    monotonic_ms,
    packages::status,
    private_data::{
        exchange_patiently, replace_with, Request, CAPACITY, MAX_FILES, MAX_FILE_BYTES, READ,
    },
};

const INDEX: &str = "copies";
const MAGIC: &[u8; 4] = b"OSc1";
/// Every private file but the index.
const PARTS: usize = MAX_FILES - 1;
/// All copies together. While a document is written, its old copy is there as well:
/// `private_data_bytes` of the package has to cover both and the index.
pub const MAX_BYTES: usize = PARTS * MAX_FILE_BYTES;
const MAX_TITLE: usize = 255;

/// One document in the list that a program wants to have kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    /// The number of the copy, which the program chooses. It comes back with it.
    pub key: u64,
    /// At most 255 bytes of it are kept.
    pub title: String,
    pub data: Data,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Data {
    New(Vec<u8>),
    /// The copy that is already there is right.
    Same,
    /// The program could not make one. An older copy stays.
    Failed,
}
/// A copy of an earlier run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub key: u64,
    pub title: String,
    /// The bytes, or why they could not be read. Such a copy stays until the program
    /// leaves it out of a list.
    pub data: Result<Vec<u8>, u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    key: u64,
    title: String,
    length: u64,
    parts: Vec<u8>,
}
fn decode(bytes: &[u8]) -> Option<Vec<Entry>> {
    fn take<'a>(rest: &mut &'a [u8], length: usize) -> Option<&'a [u8]> {
        let (part, after) = rest.split_at_checked(length)?;
        *rest = after;
        Some(part)
    }
    fn number(rest: &mut &[u8]) -> Option<u64> {
        Some(u64::from_le_bytes(take(rest, 8)?.try_into().ok()?))
    }
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    let mut rest = bytes.strip_prefix(MAGIC)?;
    let (mut entries, mut used) = (Vec::<Entry>::new(), [false; PARTS]);
    while !rest.is_empty() {
        let (key, length) = (number(&mut rest)?, number(&mut rest)?);
        let title = take(&mut rest, 1)?[0];
        let title = take(&mut rest, usize::from(title))?;
        let title = String::from(core::str::from_utf8(title).ok()?);
        if length > MAX_BYTES as u64 {
            return None;
        }
        let parts = take(&mut rest, (length as usize).div_ceil(MAX_FILE_BYTES))?.to_vec();
        for part in &parts {
            // Two documents in one part would destroy each other.
            if core::mem::replace(used.get_mut(usize::from(*part))?, true) {
                return None;
            }
        }
        if entries.iter().any(|e| e.key == key) {
            return None;
        }
        entries.push(Entry {
            key,
            title,
            length,
            parts,
        });
    }
    Some(entries)
}
fn encode(entries: &[Entry]) -> Vec<u8> {
    let mut bytes = Vec::new();
    if entries.is_empty() {
        return bytes;
    }
    bytes.extend_from_slice(MAGIC);
    for e in entries {
        bytes.extend_from_slice(&e.key.to_le_bytes());
        bytes.extend_from_slice(&e.length.to_le_bytes());
        bytes.push(e.title.len() as u8);
        bytes.extend_from_slice(e.title.as_bytes());
        bytes.extend_from_slice(&e.parts);
    }
    bytes
}
mod legacy;
/// An existing empty index is authoritative even if an old copy survived cleanup.
fn read_index() -> Result<Option<Vec<Entry>>, u64> {
    let mut bytes = Vec::new();
    loop {
        let at = bytes.len();
        bytes.resize(at + CAPACITY, 0);
        let length = match read(INDEX, at, &mut bytes[at..]) {
            Err(status::UNAVAILABLE) if at == 0 => return Ok(None),
            result => result?,
        };
        bytes.truncate(at + length);
        if length < CAPACITY {
            return decode(&bytes).map(Some).ok_or(status::FAILED);
        }
    }
}
fn index() -> Result<Vec<Entry>, u64> {
    Ok(read_index()?.unwrap_or_default())
}
fn name(part: u8) -> String {
    format!("part-{part}")
}
/// Files cannot be deleted, but an empty one takes no room. One that stays is written
/// over the next time.
fn clear(parts: &[u8]) {
    for part in parts {
        let _ = write(&name(*part), &[]);
    }
}
fn free(entries: &[Entry]) -> impl Iterator<Item = u8> + '_ {
    (0..PARTS as u8).filter(|p| !entries.iter().any(|e| e.parts.contains(p)))
}

/// Write unused parts. Publish the index only once the entire set is ready.
fn stage(entries: &[Entry], key: u64, title: &str, bytes: &[u8]) -> Result<Entry, u64> {
    let count = bytes.len().div_ceil(MAX_FILE_BYTES);
    let parts: Vec<u8> = free(entries).take(count).collect();
    if parts.len() < count {
        return Err(status::BUSY);
    }
    for (i, bytes) in bytes.chunks(MAX_FILE_BYTES).enumerate() {
        if let Err(error) = write(&name(parts[i]), bytes) {
            clear(&parts[..=i]);
            return Err(error);
        }
    }
    Ok(Entry {
        key,
        title: title[..title.floor_char_boundary(MAX_TITLE)].into(),
        length: bytes.len() as u64,
        parts,
    })
}
/// Put a new copy in the place of the last one with this key.
fn store(entries: &mut Vec<Entry>, key: u64, title: &str, bytes: &[u8]) -> Result<(), Trouble> {
    let new = stage(entries, key, title, bytes).map_err(|_| Trouble::Document)?;
    let old = match entries.iter_mut().find(|e| e.key == key) {
        Some(old) => core::mem::replace(old, new).parts,
        None => {
            entries.push(new);
            Vec::new()
        }
    };
    // Nobody knows which index counts after this went wrong, so nothing is cleared.
    write(INDEX, &encode(entries)).map_err(Trouble::Index)?;
    clear(&old);
    Ok(())
}
enum Trouble {
    /// This document has no new copy. The others are as they were.
    Document,
    Index(u64),
}
/// Afterwards there are copies of these documents and of no others. The answer has the
/// keys of those whose newest work has none.
fn keep(copies: &[Copy]) -> Result<Vec<u64>, u64> {
    // Never guess which parts are free after a failed read.
    let mut entries = index()?;
    let (stay, gone) = entries
        .into_iter()
        .partition::<Vec<_>, _>(|e| copies.iter().any(|c| c.key == e.key));
    entries = stay;
    if !gone.is_empty() {
        write(INDEX, &encode(&entries))?;
        gone.iter().for_each(|e| clear(&e.parts));
    }
    let mut missing = Vec::new();
    for copy in copies {
        let safe = match &copy.data {
            Data::New(bytes) => match store(&mut entries, copy.key, &copy.title, bytes) {
                Ok(()) => true,
                Err(Trouble::Document) => false,
                Err(Trouble::Index(error)) => return Err(error),
            },
            Data::Same => entries.iter().any(|e| e.key == copy.key),
            Data::Failed => false,
        };
        if !safe {
            missing.push(copy.key);
        }
    }
    Ok(missing)
}
fn found(legacy: Option<&[u8]>) -> Result<Vec<Found>, u64> {
    let index = read_index()?;
    let migrate = legacy.filter(|_| index.is_none());
    let mut entries = index.unwrap_or_default();
    // The power went before these were emptied, and they take room.
    for part in free(&entries) {
        if matches!(read(&name(part), 0, &mut [0]), Ok(1)) {
            clear(&[part]);
        }
    }
    if let Some(header) = migrate {
        entries = legacy::import(header)?;
    }
    let read = |e: Entry| Found {
        // A disk that failed once may work the second time.
        data: content(&e).or_else(|_| content(&e)),
        key: e.key,
        title: e.title,
    };
    Ok(entries.into_iter().map(read).collect())
}
fn content(entry: &Entry) -> Result<Vec<u8>, u64> {
    read_parts(entry.length as usize, entry.parts.iter().copied().map(name))
}
fn read_parts(length: usize, names: impl Iterator<Item = String>) -> Result<Vec<u8>, u64> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| status::FAILED)?;
    bytes.resize(length, 0);
    for (name, bytes) in names.zip(bytes.chunks_mut(MAX_FILE_BYTES)) {
        for (block, out) in bytes.chunks_mut(CAPACITY).enumerate() {
            let want = out.len();
            if read(&name, block * CAPACITY, out)? != want {
                return Err(status::FAILED);
            }
        }
    }
    Ok(bytes)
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
    if length > out.len() {
        return Err(status::FAILED);
    }
    out[..length].copy_from_slice(&reply.bytes[..length]);
    Ok(length)
}

/// The value of the worker. It looks for copies of an earlier run when it is started for
/// the first time: `Worker::new(Keeper::new(), Keeper::work)`.
pub struct Keeper {
    pub task: Task,
    pub done: Care,
    // Nothing may destroy copies that we could not read.
    readable: Result<(), u64>,
    legacy: Option<&'static [u8]>,
}
pub enum Task {
    Look,
    /// Have copies of these documents and of no others, and the revision of the work in
    /// them. An empty list when all work is in files.
    Keep(Vec<Copy>, u64),
}
/// What the last task came to. Take it when the worker has returned.
#[derive(Debug)]
pub enum Care {
    Nothing,
    /// The copies of an earlier run. They stay until a list leaves them out.
    Found(Vec<Found>),
    /// There may be copies, but nobody knows which. Only a successful `Look` allows
    /// `Keep` again. Tell the person to save their work to a file.
    ReadFailed(u64),
    Kept {
        revision: u64,
        /// The keys of the documents whose newest work has no copy. An older one may be
        /// there. With an error it is that way for all.
        result: Result<Vec<u64>, u64>,
        /// How many milliseconds it took. A program with large documents waits several
        /// times as long before the next copy.
        took: u64,
    },
}
impl Keeper {
    #[allow(clippy::new_without_default)] // Its first task is no default.
    pub fn new() -> Self {
        Self {
            task: Task::Look,
            done: Care::Nothing,
            readable: Err(status::BUSY),
            legacy: None,
        }
    }
    /// Also import a previous version's single safety copy. Use an empty header
    /// for raw bytes, or the prefix used before the title/data pairs.
    pub fn with_legacy(header: &'static [u8]) -> Self {
        Self {
            legacy: Some(header),
            ..Self::new()
        }
    }
    pub fn work(&mut self) {
        self.done = match core::mem::replace(&mut self.task, Task::Look) {
            Task::Look => {
                // Once more after a passing error of the disk. A lasting one must not
                // make the window ask forever.
                let result = found(self.legacy).or_else(|_| found(self.legacy));
                self.readable = result.as_ref().map(|_| ()).map_err(|e| *e);
                match result {
                    Ok(copies) => Care::Found(copies),
                    Err(error) => Care::ReadFailed(error),
                }
            }
            Task::Keep(copies, revision) => {
                let now = || monotonic_ms().unwrap_or(0);
                let start = now();
                let result = self.readable.and_then(|()| keep(&copies));
                let took = now() - start;
                Care::Kept {
                    revision,
                    result,
                    took,
                }
            }
        };
    }
}

/// Which copy belongs to which open document, and which state of it is there. `S` is
/// what the program compares two states by, such as the number of the last change.
#[derive(Debug)]
pub struct Shelf<S> {
    next: u64,
    places: Vec<Place<S>>,
}
#[derive(Debug)]
struct Place<S> {
    key: u64,
    /// None for a copy of an earlier run that is not open yet.
    doc: Option<u64>,
    stored: Option<S>,
    asked: Option<S>,
}
/// One line of the list for [`Task::Keep`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub key: u64,
    /// The document that needs a new copy. Without one the line is [`Data::Same`].
    pub changed: Option<u64>,
}
impl<S> Default for Shelf<S> {
    fn default() -> Self {
        Self {
            next: 1,
            places: Vec::new(),
        }
    }
}
impl<S: PartialEq> Shelf<S> {
    /// There is this copy of an earlier run. It stays until a document
    /// [`takes`](Self::takes) it or the program [drops](Self::drops) it.
    pub fn found(&mut self, key: u64) {
        self.next = self.next.max(key.saturating_add(1));
        self.places.push(Place {
            key,
            doc: None,
            stored: None,
            asked: None,
        });
    }
    /// This document was opened from the copy, and has this state now.
    pub fn takes(&mut self, key: u64, doc: u64, state: S) {
        if let Some(place) = self.places.iter_mut().find(|p| p.key == key) {
            (place.doc, place.stored) = (Some(doc), Some(state));
        }
    }
    /// The person does not want this copy of an earlier run.
    pub fn drops(&mut self, key: u64) {
        self.places.retain(|p| p.key != key);
    }
    /// The list, from the documents with unsaved work. What is not among them any more
    /// is in a file or was given up, so its copy goes.
    pub fn wanted(&mut self, docs: impl IntoIterator<Item = (u64, S)>) -> Vec<Wanted> {
        let mut places: Vec<Place<S>> = Vec::new();
        let mut old = core::mem::take(&mut self.places);
        for (doc, state) in docs {
            let place = match old.iter().position(|p| p.doc == Some(doc)) {
                Some(at) => old.swap_remove(at),
                None => {
                    self.next += 1;
                    Place {
                        key: self.next - 1,
                        doc: Some(doc),
                        stored: None,
                        asked: None,
                    }
                }
            };
            let asked = Some(state);
            places.push(Place { asked, ..place });
        }
        places.extend(old.into_iter().filter(|p| p.doc.is_none()));
        self.places = places;
        let line = |p: &Place<S>| Wanted {
            key: p.key,
            changed: p.doc.filter(|_| p.stored != p.asked),
        };
        self.places.iter().map(line).collect()
    }
    /// The answer to that list: all but these have a copy now.
    pub fn kept(&mut self, missing: &[u64]) {
        for place in &mut self.places {
            if let Some(state) = place.asked.take().filter(|_| !missing.contains(&place.key)) {
                place.stored = Some(state);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use osaiku_runtime::private_data::{PUBLISH, REPLACE, STAGE};
    use osaiku_testkit::Computer;

    fn new(key: u64, data: &[u8]) -> Copy {
        Copy {
            key,
            title: format!("d{key}"),
            data: Data::New(data.into()),
        }
    }
    fn same(key: u64) -> Copy {
        Copy {
            data: Data::Same,
            ..new(key, &[])
        }
    }
    fn there() -> Vec<(u64, Vec<u8>)> {
        let copies = found(None).unwrap().into_iter();
        copies.map(|c| (c.key, c.data.unwrap())).collect()
    }

    #[test]
    fn every_document_has_a_copy_of_its_own() {
        let computer = Computer::for_package("private_data_bytes = 67_108_864");
        let _running = computer.run();
        let large = vec![7; MAX_FILE_BYTES + 3];
        assert_eq!(
            keep(&[new(1, b"one"), new(5, &large), new(3, b"")]),
            Ok(vec![])
        );
        assert_eq!(
            there(),
            [(1, b"one".to_vec()), (5, large.clone()), (3, vec![])]
        );
        // Only the first one has changed, so the parts of the other are not touched.
        computer.put_private_file("part-1", b"seen by nobody");
        assert_eq!(keep(&[new(1, b"two"), same(5)]), Ok(vec![]));
        assert_eq!(computer.private_file("part-1").unwrap(), b"seen by nobody");
        let copies = found(None).unwrap();
        assert_eq!(copies[0].data, Ok(b"two".to_vec()));
        assert_eq!((copies[1].title.as_str(), copies.len()), ("d5", 2));
        assert_eq!(copies[1].data, Err(status::FAILED));
        assert_eq!(keep(&[]), Ok(vec![]));
        assert!(there().is_empty());
        for part in 0..PARTS as u8 {
            assert!(computer
                .private_file(&name(part))
                .is_none_or(|f| f.is_empty()));
        }
    }
    #[test]
    fn a_document_without_room_keeps_its_last_copy_and_stops_no_other() {
        let computer = Computer::for_package("private_data_bytes = 12_582_912");
        let _running = computer.run();
        let large = |byte| vec![byte; 2 * MAX_FILE_BYTES - 9000];
        assert_eq!(keep(&[new(1, &large(1)), new(2, b"a")]), Ok(vec![]));
        // The new copy does not fit beside the old one.
        assert_eq!(keep(&[new(1, &large(2)), new(2, b"b")]), Ok(vec![1]));
        assert_eq!(there(), [(1, large(1)), (2, b"b".to_vec())]);
        let failed = Copy {
            data: Data::Failed,
            ..new(2, &[])
        };
        assert_eq!(keep(&[same(1), failed, same(9)]), Ok(vec![2, 9]));
        assert_eq!(there(), [(1, large(1)), (2, b"b".to_vec())]);
        assert!(store(
            &mut index().unwrap_or_default(),
            1,
            "",
            &vec![0; MAX_BYTES + 1]
        )
        .is_err());
    }
    #[test]
    fn the_power_may_go_after_every_single_write() {
        // Each run ends one write later. What is there then is the old work or the new.
        for writes in 0.. {
            let computer = Computer::for_package("private_data_bytes = 67_108_864");
            let _running = computer.run();
            let old = vec![1; MAX_FILE_BYTES + 1];
            let new_one = vec![2; MAX_FILE_BYTES + 2];
            keep(&[new(1, &old), new(2, b"old")]).unwrap();
            computer.power_for(Some(writes));
            let ended = keep(&[new(1, &new_one), new(2, b"new")]);
            computer.power_for(None);
            let left = there();
            assert_eq!(left.len(), 2);
            assert!(left[0].1 == old || left[0].1 == new_one, "after {writes}");
            assert!(left[1].1 == b"old" || left[1].1 == b"new", "after {writes}");
            if ended == Ok(vec![]) {
                assert_eq!(
                    (left[0].1.len(), &left[1].1[..]),
                    (new_one.len(), &b"new"[..])
                );
                break;
            }
        }
    }
    #[test]
    fn what_was_left_behind_gives_its_room_back() {
        let computer = Computer::new();
        let _running = computer.run();
        keep(&[new(1, b"work")]).unwrap();
        computer.put_private_file("part-7", b"left");
        assert_eq!(there(), [(1, b"work".to_vec())]);
        assert_eq!(computer.private_file("part-7").unwrap(), b"");
    }
    #[test]
    fn a_damaged_index_is_never_written_over() {
        let entry = |key, length, parts: &[u8]| Entry {
            key,
            title: "ą".into(),
            length,
            parts: parts.into(),
        };
        let good = [entry(1, 5, &[4]), entry(2, 0, &[])];
        assert_eq!(decode(&encode(&good)).unwrap(), good);
        assert_eq!(decode(&[]), Some(vec![]));
        let twice = encode(&[entry(1, 5, &[4]), entry(2, 5, &[4])]);
        let same = encode(&[entry(1, 5, &[4]), entry(1, 5, &[5])]);
        let far = encode(&[entry(1, 5, &[PARTS as u8])]);
        let long = encode(&[entry(1, u64::MAX, &[4])]);
        let cut = encode(&good)[..20].to_vec();
        let computer = Computer::new();
        let _running = computer.run();
        for damaged in [twice, same, far, long, cut, b"OSc2".to_vec(), vec![0; 9]] {
            assert_eq!(decode(&damaged), None);
            computer.put_private_file(INDEX, &damaged);
            let mut keeper = Keeper::new();
            keeper.work();
            assert!(matches!(keeper.done, Care::ReadFailed(_)));
            keeper.task = Task::Keep(vec![new(1, b"x")], 2);
            keeper.work();
            assert!(matches!(keeper.done, Care::Kept { result: Err(_), .. }));
            assert_eq!(computer.private_file(INDEX).unwrap(), damaged);
        }
    }
    #[test]
    fn a_passing_error_of_the_disk_loses_nothing() {
        let computer = Computer::new();
        let _running = computer.run();
        keep(&[new(1, b"draft")]).unwrap();
        computer.fail_private(READ, status::FAILED);
        assert_eq!(keep(&[new(1, b"next")]), Err(status::FAILED));
        assert_eq!(there(), [(1, b"draft".to_vec())]);
        computer.fail_private(READ, status::FAILED);
        let mut keeper = Keeper::new();
        keeper.work();
        let Care::Found(copies) = &keeper.done else {
            panic!("the second try works");
        };
        assert_eq!(copies[0].data, Ok(b"draft".to_vec()));
        for operation in [REPLACE, STAGE, PUBLISH] {
            computer.fail_private(operation, status::FAILED);
            let large = vec![3; CAPACITY + 1];
            let data = if operation == REPLACE {
                b"x"
            } else {
                &large[..]
            };
            keeper.task = Task::Keep(vec![new(1, data)], 4);
            keeper.work();
            assert!(
                matches!(&keeper.done, Care::Kept { result: Ok(missing), revision: 4, .. } if missing == &[1])
            );
            assert_eq!(there(), [(1, b"draft".to_vec())]);
        }
    }
    #[test]
    fn a_shelf_knows_what_has_changed() {
        let list = |shelf: &mut Shelf<u32>, docs: &[(u64, u32)]| {
            let wanted = shelf.wanted(docs.iter().copied());
            wanted
                .iter()
                .map(|w| (w.key, w.changed))
                .collect::<Vec<_>>()
        };
        let mut shelf = Shelf::default();
        shelf.found(4);
        shelf.found(9);
        shelf.takes(4, 100, 1);
        // The copy that nobody has opened stays in every list.
        assert_eq!(list(&mut shelf, &[(100, 1)]), [(4, None), (9, None)]);
        let both = [(100, 2), (7, 1)];
        assert_eq!(
            list(&mut shelf, &both),
            [(4, Some(100)), (10, Some(7)), (9, None)]
        );
        shelf.kept(&[10]);
        assert_eq!(
            list(&mut shelf, &both),
            [(4, None), (10, Some(7)), (9, None)]
        );
        // Without an answer nothing counts as kept.
        assert_eq!(list(&mut shelf, &both)[1], (10, Some(7)));
        shelf.kept(&[]);
        assert_eq!(list(&mut shelf, &both)[1], (10, None));
        shelf.drops(9);
        assert_eq!(list(&mut shelf, &[(7, 1)]), [(10, None)]);
        // A document that is unsaved again gets a new copy.
        assert_eq!(list(&mut shelf, &[(7, 1), (100, 2)])[1], (11, Some(100)));
        assert_eq!(list(&mut shelf, &[]), []);
    }
}
