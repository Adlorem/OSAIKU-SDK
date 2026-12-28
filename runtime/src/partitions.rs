//! The partitions of a disk that is not the system's, and changes to them.
//!
//! Every call needs `permission::DISKS_WRITE`. Signed-in local users can inspect
//! layouts. Changes need an unlocked administrator session. The system says on
//! a page of its own what is going to be lost, and writes after the person has
//! agreed there. No content of a disk ever reaches an application.

pub const SYSCALL: u64 = 438;

/// Copy the `Layout` that the last `LOOK` found: a buffer and `Layout::BYTES`.
pub const READ: u64 = 1;
/// Ask for something: the address of a `Message` and `Message::BYTES`. Zero
/// means that the system works on it; ask for the `OUTCOME`. INVALID_STATE
/// means that nothing can be asked now.
pub const ASK: u64 = 2;
/// How the last request ended, see `Outcome`. Before that `WAIT`, with the
/// finished part of the work in percent in its low byte.
pub const OUTCOME: u64 = 3;
/// Stop making a partition smaller, as soon as the files allow it. Any other
/// change that has begun goes on to its end.
pub const CANCEL: u64 = 4;
pub const WAIT: u64 = 1 << 32;
/// Copy the list of disks: a buffer and `Disks::BYTES`.
pub const LIST: u64 = 5;

use crate::files::disk_info::{self, ENTRY_BYTES};
pub use crate::{
    file_browser::format,
    files::disk_info::{bus, flag, state, Disk, MAX_DISKS},
};

/// Partitions and the free areas between them.
pub const PIECES: usize = 48;
pub const LABEL_BYTES: usize = 40;
/// New FAT32 and NTFS volumes share a short ASCII name.
pub const NAME_BYTES: usize = 11;
pub const BLOCK_BYTES: u64 = 512;

/// Every disk of the computer, the same ones that Disk Info names.
#[derive(Clone, Eq, PartialEq)]
pub struct Disks([u8; Self::BYTES]);
impl Disks {
    pub const BYTES: usize = MAX_DISKS * ENTRY_BYTES;
    pub const EMPTY: Self = Self([0; Self::BYTES]);

    pub fn new(disks: &[Disk]) -> Self {
        let mut list = Self::EMPTY;
        for (entry, disk) in list.0.chunks_exact_mut(ENTRY_BYTES).zip(disks) {
            disk.encode(entry);
        }
        list
    }
    pub fn disks(&self) -> impl Iterator<Item = Disk> + '_ {
        self.0.chunks_exact(ENTRY_BYTES).map_while(Disk::decode)
    }
    /// `Disk::name` of the disk in this place, borrowed from the list.
    pub fn name(&self, at: usize) -> Option<&str> {
        let entry = self.0.chunks_exact(ENTRY_BYTES).nth(at)?;
        disk_info::plain(&entry[ENTRY_BYTES - disk_info::NAME_BYTES..])
    }
    pub fn bytes(&self) -> &[u8; Self::BYTES] {
        &self.0
    }
}

/// How the disk is divided.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Table {
    /// Nothing that anyone knows. It can only be prepared as a whole.
    Unknown = 0,
    /// Partitions can be added, removed and changed.
    Gpt = 1,
    /// Another kind of list, mostly the older MBR. Its partitions are shown and
    /// not changed.
    Fixed = 2,
    /// One file system on the whole disk.
    Whole = 3,
    /// Its two copies differ or cannot be understood.
    Damaged = 4,
}
/// What a piece of the disk is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Use {
    Free = 1,
    Files = 2,
    /// The start of a computer.
    Start = 3,
    Recovery = 4,
    Reserved = 5,
    Swap = 6,
    /// Another installation of OSAIKU.
    Osaiku = 7,
    Other = 8,
}
impl Table {
    fn from_wire(value: u8) -> Option<Self> {
        [
            Self::Unknown,
            Self::Gpt,
            Self::Fixed,
            Self::Whole,
            Self::Damaged,
        ]
        .into_iter()
        .find(|table| *table as u8 == value)
    }
}
impl Use {
    fn from_wire(value: u8) -> Option<Self> {
        [
            Self::Free,
            Self::Files,
            Self::Start,
            Self::Recovery,
            Self::Reserved,
            Self::Swap,
            Self::Osaiku,
            Self::Other,
        ]
        .into_iter()
        .find(|used| *used as u8 == value)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Piece<'a> {
    /// The first block, which also names the piece in a request.
    pub start: u64,
    pub blocks: u64,
    /// The sizes it can get, or a new partition in a free area can have. Both
    /// are zero where the size cannot change.
    pub least: u64,
    pub most: u64,
    pub used_for: Use,
    /// One of `file_browser::format`.
    pub format: u8,
    pub label: &'a str,
}

/// One disk as it was read: a header of 40 bytes and 88 for every piece.
#[derive(Clone, Eq, PartialEq)]
pub struct Layout([u8; Self::BYTES]);
impl Layout {
    const HEADER: usize = 40;
    const ENTRY: usize = 88;
    pub const BYTES: usize = Self::HEADER + PIECES * Self::ENTRY;
    pub const EMPTY: Self = Self([0; Self::BYTES]);

    pub fn new(disk: u64, revision: u64, blocks: u64, table: Table, changeable: bool) -> Self {
        let mut layout = Self::EMPTY;
        for (at, value) in [(0, disk), (8, revision), (16, blocks)] {
            layout.0[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        layout.0[24] = table as u8;
        layout.0[25] = u8::from(changeable);
        layout
    }
    fn number(&self, at: usize) -> u64 {
        u64::from_le_bytes(self.0[at..at + 8].try_into().unwrap())
    }
    /// `disk_info::Disk::id`, or zero before the first look.
    pub fn disk(&self) -> u64 {
        self.number(0)
    }
    /// Belongs to exactly this content of the table.
    pub fn revision(&self) -> u64 {
        self.number(8)
    }
    pub fn blocks(&self) -> u64 {
        self.number(16)
    }
    pub fn table(&self) -> Table {
        Table::from_wire(self.0[24]).unwrap_or(Table::Unknown)
    }
    /// Whether anything on this disk may be asked for: not the system's own
    /// disk, and not one that refuses writes.
    pub fn changeable(&self) -> bool {
        self.0[25] != 0
    }
    /// Whether every piece is here. Of a disk with more of them only the first
    /// ones are, and nothing but the whole disk can be changed.
    pub fn complete(&self) -> bool {
        self.0[26] == 0
    }
    pub fn pieces(&self) -> impl Iterator<Item = Piece<'_>> {
        self.0[Self::HEADER..]
            .chunks_exact(Self::ENTRY)
            .map_while(|entry| {
                let number = |at: usize| u64::from_le_bytes(entry[at..at + 8].try_into().unwrap());
                let label = entry[40..].get(..usize::from(entry[34]))?;
                Some(Piece {
                    start: number(0),
                    blocks: number(8),
                    least: number(16),
                    most: number(24),
                    used_for: Use::from_wire(entry[32])?,
                    format: entry[33],
                    label: core::str::from_utf8(label).ok()?,
                })
            })
    }
    /// For the system: `false` when there is no place for another piece. The
    /// layout is not `complete` from then on.
    pub fn push(&mut self, piece: Piece<'_>) -> bool {
        let Some(entry) = self.0[Self::HEADER..]
            .chunks_exact_mut(Self::ENTRY)
            .find(|entry| entry[32] == 0)
        else {
            self.0[26] = 1;
            return false;
        };
        for (at, value) in [
            (0, piece.start),
            (8, piece.blocks),
            (16, piece.least),
            (24, piece.most),
        ] {
            entry[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        let mut len = piece.label.len().min(LABEL_BYTES);
        while !piece.label.is_char_boundary(len) {
            len -= 1;
        }
        entry[32..35].copy_from_slice(&[piece.used_for as u8, piece.format, len as u8]);
        entry[40..40 + len].copy_from_slice(&piece.label.as_bytes()[..len]);
        true
    }
    pub fn bytes(&self) -> &[u8; Self::BYTES] {
        &self.0
    }
    pub fn bytes_mut(&mut self) -> &mut [u8; Self::BYTES] {
        &mut self.0
    }
}

/// Target for a quick format. Existing wire operations 3, 4 and 5 keep
/// their FAT32 meaning. Older kernels reject the NTFS operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileSystem {
    Fat32,
    Ntfs,
}
impl FileSystem {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Fat32 => "FAT32",
            Self::Ntfs => "NTFS",
        }
    }
}

/// Every size is in blocks. `start` names a piece of the last `Layout`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Request<'a> {
    /// Read the disk. This changes nothing and asks nobody.
    Look,
    /// Give up everything on the disk for an empty list of partitions.
    Clear,
    /// Replace the contents of a stick with one new volume.
    Whole {
        fs: FileSystem,
        name: &'a str,
    },
    /// A new partition in a free area.
    Add {
        fs: FileSystem,
        start: u64,
        blocks: u64,
        name: &'a str,
    },
    /// An empty volume in the place of what a partition holds.
    Format {
        fs: FileSystem,
        start: u64,
        name: &'a str,
    },
    Remove {
        start: u64,
    },
    /// Another size for a FAT32 partition, which keeps its files.
    Resize {
        start: u64,
        blocks: u64,
    },
}
impl Request<'_> {
    pub fn file_system(self) -> Option<FileSystem> {
        match self {
            Self::Whole { fs, .. } | Self::Add { fs, .. } | Self::Format { fs, .. } => Some(fs),
            _ => None,
        }
    }
}

/// A `Request` as the system reads it: disk, revision, start, size, operation,
/// the length of the name, the name, zeros.
#[derive(Clone, Eq, PartialEq)]
pub struct Message([u8; Self::BYTES]);
impl Message {
    pub const BYTES: usize = 48;
    /// Asks for nothing.
    pub const EMPTY: Self = Self([0; Self::BYTES]);
    /// None for a name that is too long.
    pub fn new(disk: u64, revision: u64, request: Request<'_>) -> Option<Self> {
        let (operation, start, blocks, name) = match request {
            Request::Look => (1, 0, 0, ""),
            Request::Clear => (2, 0, 0, ""),
            Request::Whole { fs, name } => (if fs == FileSystem::Ntfs { 8 } else { 3 }, 0, 0, name),
            Request::Add {
                fs,
                start,
                blocks,
                name,
            } => (
                if fs == FileSystem::Ntfs { 9 } else { 4 },
                start,
                blocks,
                name,
            ),
            Request::Format { fs, start, name } => {
                (if fs == FileSystem::Ntfs { 10 } else { 5 }, start, 0, name)
            }
            Request::Remove { start } => (6, start, 0, ""),
            Request::Resize { start, blocks } => (7, start, blocks, ""),
        };
        let mut bytes = [0; Self::BYTES];
        for (at, value) in [(0, disk), (8, revision), (16, start), (24, blocks)] {
            bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        bytes[32] = operation;
        bytes[33] = u8::try_from(name.len()).ok()?;
        bytes[34..]
            .get_mut(..name.len())
            .filter(|_| name.len() <= NAME_BYTES)?
            .copy_from_slice(name.as_bytes());
        Some(Self(bytes))
    }
    pub fn from_bytes(bytes: [u8; Self::BYTES]) -> Self {
        Self(bytes)
    }
    pub fn bytes(&self) -> &[u8; Self::BYTES] {
        &self.0
    }
    fn number(&self, at: usize) -> u64 {
        u64::from_le_bytes(self.0[at..at + 8].try_into().unwrap())
    }
    pub fn disk(&self) -> u64 {
        self.number(0)
    }
    pub fn revision(&self) -> u64 {
        self.number(8)
    }
    /// Operation identifier for diagnostics. Validate with request() before use.
    pub fn operation(&self) -> u8 {
        self.0[32]
    }
    /// None for anything that `new` does not write.
    pub fn request(&self) -> Option<Request<'_>> {
        let (start, blocks) = (self.number(16), self.number(24));
        let name = self.0[34..].get(..usize::from(self.0[33]))?;
        let name = core::str::from_utf8(name).ok()?;
        let fs = if matches!(self.0[32], 8..=10) {
            FileSystem::Ntfs
        } else {
            FileSystem::Fat32
        };
        let request = match self.0[32] {
            1 => Request::Look,
            2 => Request::Clear,
            3 | 8 => Request::Whole { fs, name },
            4 | 9 => Request::Add {
                fs,
                start,
                blocks,
                name,
            },
            5 | 10 => Request::Format { fs, start, name },
            6 => Request::Remove { start },
            7 => Request::Resize { start, blocks },
            _ => return None,
        };
        (Self::new(self.disk(), self.revision(), request)? == *self).then_some(request)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub enum Outcome {
    Done = 0,
    /// The person did not agree on the page of the system.
    Declined = 1,
    /// Ended by the person. The partition has its old size and all its files.
    Cancelled = 2,
    /// The disk is not what the last look found, or it is gone. Look again.
    Changed = 3,
    /// Somebody copies files to or from this disk.
    InUse = 4,
    /// The name is not allowed for a new volume.
    BadName = 5,
    /// The size or the place does not fit.
    NoRoom = 6,
    /// This disk, partition or file system does not allow it.
    NotPossible = 7,
    /// The volume was not closed properly or is damaged. Nothing was changed.
    Unhealthy = 8,
    /// Nothing was changed.
    Failed = 9,
    /// It broke off in the middle: look at the disk before anything else.
    Interrupted = 10,
}
impl Outcome {
    pub fn from_wire(value: u64) -> Option<Self> {
        [
            Self::Done,
            Self::Declined,
            Self::Cancelled,
            Self::Changed,
            Self::InUse,
            Self::BadName,
            Self::NoRoom,
            Self::NotPossible,
            Self::Unhealthy,
            Self::Failed,
            Self::Interrupted,
        ]
        .into_iter()
        .find(|outcome| *outcome as u64 == value)
    }
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
mod calls {
    use super::*;

    fn call(operation: u64, address: u64, length: usize) -> Result<(), isize> {
        let arguments = [operation, address, length as u64, 0, 0];
        // SAFETY: every caller below passes a buffer of exactly this length. The
        // system reads or writes only in it, and any bytes are allowed there.
        match unsafe { crate::raw::syscall(SYSCALL, arguments) } as isize {
            0 => Ok(()),
            error => Err(error),
        }
    }
    /// PERMISSION_DENIED when inspection is unavailable. Older kernels also
    /// require an administrator to inspect disks. A list never grants a write.
    pub fn list(disks: &mut Disks) -> Result<(), isize> {
        call(LIST, disks.0.as_mut_ptr() as u64, Disks::BYTES)
    }
    /// What the last finished `Request::Look` of this application found.
    pub fn read(layout: &mut Layout) -> Result<(), isize> {
        call(READ, layout.0.as_mut_ptr() as u64, Layout::BYTES)
    }
    pub fn ask(message: &Message) -> Result<(), isize> {
        call(ASK, message.0.as_ptr() as u64, Message::BYTES)
    }
    pub fn cancel() -> Result<(), isize> {
        call(CANCEL, 0, 0)
    }
    /// The finished part in percent while the system still works on the request
    /// or the person has not answered.
    pub fn outcome() -> Result<Outcome, u8> {
        // SAFETY: there are no pointers.
        let answer = unsafe { crate::raw::syscall(SYSCALL, [OUTCOME, 0, 0, 0, 0]) };
        match answer & !0xff == WAIT {
            true => Err(answer as u8),
            false => Ok(Outcome::from_wire(answer).unwrap_or(Outcome::Failed)),
        }
    }
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub use calls::*;

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    fn piece(start: u64, label: &str) -> Piece<'_> {
        Piece {
            start,
            blocks: 2048,
            least: 1024,
            most: 4096,
            used_for: Use::Files,
            format: 1,
            label,
        }
    }

    #[test]
    fn a_layout_keeps_every_piece_and_its_order() {
        let mut layout = Layout::new(3, 9, 1 << 40, Table::Gpt, true);
        for at in 1..=PIECES as u64 {
            assert!(layout.push(piece(at, "Zdjęcia")));
        }
        assert!(layout.complete());
        assert!(!layout.push(piece(99, "")));
        assert!(!layout.complete());
        assert_eq!(
            (layout.disk(), layout.revision(), layout.blocks()),
            (3, 9, 1 << 40)
        );
        assert_eq!((layout.table(), layout.changeable()), (Table::Gpt, true));
        let all: Vec<_> = layout.pieces().collect();
        assert_eq!(all.len(), PIECES);
        assert_eq!(all[7], piece(8, "Zdjęcia"));
        // A name is cut between letters.
        let mut layout = Layout::new(3, 9, 1, Table::Whole, false);
        assert!(layout.push(piece(1, &"ł".repeat(LABEL_BYTES))));
        let label = layout.pieces().next().unwrap().label;
        assert_eq!(label, "ł".repeat(LABEL_BYTES / 2));
    }

    #[test]
    fn a_request_has_exactly_one_form() {
        let name = "ZDJECIA";
        let (start, blocks) = (2048, 1 << 30);
        for request in [
            Request::Look,
            Request::Clear,
            Request::Whole {
                fs: FileSystem::Fat32,
                name,
            },
            Request::Add {
                fs: FileSystem::Fat32,
                start,
                blocks,
                name,
            },
            Request::Format {
                fs: FileSystem::Fat32,
                start,
                name,
            },
            Request::Whole {
                fs: FileSystem::Ntfs,
                name,
            },
            Request::Add {
                fs: FileSystem::Ntfs,
                start,
                blocks,
                name,
            },
            Request::Format {
                fs: FileSystem::Ntfs,
                start,
                name,
            },
            Request::Remove { start },
            Request::Resize { start, blocks },
        ] {
            let message = Message::new(5, 6, request).unwrap();
            assert_eq!(message.request(), Some(request));
            assert_eq!((message.disk(), message.revision()), (5, 6));
            for at in 16..Message::BYTES {
                let mut bytes = *message.bytes();
                bytes[at] ^= 0x80;
                assert_ne!(Message::from_bytes(bytes).request(), Some(request));
            }
        }
        let name = "A NAME TOO LONG";
        assert!(Message::new(
            5,
            6,
            Request::Whole {
                fs: FileSystem::Fat32,
                name
            }
        )
        .is_none());
    }

    #[test]
    fn old_format_operations_remain_fat32_and_unknown_targets_are_rejected() {
        for (fs, codes) in [
            (FileSystem::Fat32, [3, 4, 5]),
            (FileSystem::Ntfs, [8, 9, 10]),
        ] {
            let name = "DATA";
            let start = 2048;
            let requests = [
                Request::Whole { fs, name },
                Request::Add {
                    fs,
                    start,
                    blocks: 131072,
                    name,
                },
                Request::Format { fs, start, name },
            ];
            for (request, code) in requests.into_iter().zip(codes) {
                let message = Message::new(1, 2, request).unwrap();
                assert_eq!(message.operation(), code);
                let mut bytes = *message.bytes();
                bytes[32] = 11;
                assert_eq!(Message::from_bytes(bytes).request(), None);
            }
        }
    }

    #[test]
    fn a_list_names_every_disk() {
        let disk = |id| Disk {
            id,
            capacity: 1 << 40,
            bus: bus::USB,
            state: state::READY,
            ..Disk::EMPTY
        };
        let all: Vec<_> = (1..=MAX_DISKS as u64).map(disk).collect();
        assert!(Disks::new(&all).disks().eq(all.iter().copied()));
        assert_eq!(Disks::EMPTY.disks().count(), 0);
    }

    #[test]
    fn an_outcome_is_never_taken_for_waiting() {
        for value in 0..32 {
            if let Some(outcome) = Outcome::from_wire(value) {
                assert_eq!(outcome as u64, value);
            }
        }
        assert_eq!(Outcome::from_wire(WAIT), None);
    }
}
