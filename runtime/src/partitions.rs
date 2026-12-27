//! The partitions of a disk that is not the system's, and changes to them.
//!
//! Every call needs `permission::DISKS_WRITE` and the open session of an
//! administrator. An application only asks. The system reads the disk, says on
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
/// Stop a change that is being made, as soon as the files allow it.
pub const CANCEL: u64 = 4;
pub const WAIT: u64 = 1 << 32;

/// Partitions and the free areas between them.
pub const PIECES: usize = 48;
pub const LABEL_BYTES: usize = 40;
/// What a FAT32 volume can be called: plain capitals.
pub const NAME_BYTES: usize = 11;
pub const BLOCK_BYTES: u64 = 512;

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
    /// The sizes it can get. Both are zero where the size cannot change.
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
    /// For the system: `false` when there is no place for another piece.
    pub fn push(&mut self, piece: Piece<'_>) -> bool {
        let Some(entry) = self.0[Self::HEADER..]
            .chunks_exact_mut(Self::ENTRY)
            .find(|entry| entry[32] == 0)
        else {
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

/// Every size is in blocks. `start` names a piece of the last `Layout`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Request<'a> {
    /// Read the disk. This changes nothing and asks nobody.
    Look,
    /// Give up everything on the disk for an empty list of partitions.
    Clear,
    /// Give up everything for one volume that every computer can use. The only
    /// change to a stick.
    Whole {
        name: &'a str,
    },
    /// A FAT32 partition in a free area.
    Add {
        start: u64,
        blocks: u64,
        name: &'a str,
    },
    /// An empty FAT32 volume in the place of what a partition holds.
    Format {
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
/// A `Request` as the system reads it: disk, revision, start, size, operation,
/// the length of the name, the name, zeros.
#[derive(Clone, Eq, PartialEq)]
pub struct Message([u8; Self::BYTES]);
impl Message {
    pub const BYTES: usize = 48;
    /// None for a name that is too long.
    pub fn new(disk: u64, revision: u64, request: Request<'_>) -> Option<Self> {
        let (operation, start, blocks, name) = match request {
            Request::Look => (1, 0, 0, ""),
            Request::Clear => (2, 0, 0, ""),
            Request::Whole { name } => (3, 0, 0, name),
            Request::Add {
                start,
                blocks,
                name,
            } => (4, start, blocks, name),
            Request::Format { start, name } => (5, start, 0, name),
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
    /// None for anything that `new` does not write.
    pub fn request(&self) -> Option<Request<'_>> {
        let (start, blocks) = (self.number(16), self.number(24));
        let name = self.0[34..].get(..usize::from(self.0[33]))?;
        let name = core::str::from_utf8(name).ok()?;
        let request = match self.0[32] {
            1 => Request::Look,
            2 => Request::Clear,
            3 => Request::Whole { name },
            4 => Request::Add {
                start,
                blocks,
                name,
            },
            5 => Request::Format { start, name },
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
    /// The name has a character that FAT32 does not take.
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
