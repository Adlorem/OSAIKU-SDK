//! File Manager's binding to volumes beside the installed one: sticks and the
//! computer's other disks. No raw block or arbitrary copy API.
pub const SYSCALL: u64 = 392;
pub const SNAPSHOT: u64 = 1;
// Operation 2 (automatic USB binding) is retired.
// Event 14 (USB automatic window opening) is retired.
pub const COPY_DIALOG: u64 = 15;
/// Kernel-to-desktop notice: the bound copy dialog completed successfully.
pub const COPY_COMPLETE: u64 = 19;
pub const BIND_COPY: u64 = 3;
pub const CANCEL: u64 = 16;
pub const DEVICES: u64 = 4;
pub const SELECT_USB: u64 = 17;
/// The part of the list the window needs, as a `Part`.
pub const VIEWPORT: u64 = 18;
pub const REPLACE: u64 = 49;
pub const KEEP_BOTH: u64 = 50;
pub const SKIP: u64 = 51;
pub const CONFLICT: u64 = 5;
pub const CONFLICT_NO_REPLACE: u64 = 6;
/// The application file request a Files window serves (`Picker`).
pub const PICKER: u64 = 60;
/// Return the usual browser snapshot plus display metadata from the same directory page.
pub const SNAPSHOT_WITH_METADATA: u64 = 62;
/// What the volumes on the computer's other disks are, as a `VolumeList`.
pub const VOLUMES: u64 = 63;
/// Grant or revoke write permission for one volume in the current session.
/// Volumes start read-only. Logout or restart ends the grant.
pub const ALLOW_WRITING: u64 = 64;
/// Which files the person has marked together: `View::marks`, then the address
/// of that many `Mark`s, in the order of their objects. It goes before the first
/// frame that shows them.
pub const MARK: u64 = 66;
/// The numbers of the files that stand from one place of a list to another on a
/// volume that `VIEWPORT` puts in order: the first place, how many, and the
/// address for one `u32` each.
pub const RANGE: u64 = 67;
/// The answers to a name conflict, for all that come after it as well.
pub const REPLACE_ALL: u64 = 56;
pub const KEEP_ALL: u64 = 57;
pub const SKIP_ALL: u64 = 58;
/// Ports 1..=32 are USB ports; the volumes on the computer's disks follow.
pub const USB_PORTS: u64 = 32;
pub const MAX_VOLUMES: usize = 16;
pub const PORTS: u64 = USB_PORTS + MAX_VOLUMES as u64;

/// Which rows a window needs, and in which order the folder stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub first: u64,
    pub order: crate::order::Files,
}
impl Part {
    const ORDER: u32 = 32;
    pub fn word(self) -> u64 {
        self.first.min(u64::from(u32::MAX)) | self.order.word() << Self::ORDER
    }
    pub fn from_word(word: u64) -> Option<Self> {
        Some(Self {
            first: word & u64::from(u32::MAX),
            order: crate::order::Files::from_word(word >> Self::ORDER)?,
        })
    }
}

/// One of the files that the person has marked, as `file_manager::Row` names it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    pub object: u64,
    pub version: u64,
}
/// `file_manager::View::marks`: how many files are marked, and which marking of
/// this window it is.
pub fn marks(revision: u32, count: usize) -> u64 {
    u64::from(revision) << 32 | count as u64
}
pub fn marked(marks: u64) -> u64 {
    marks & u64::from(u32::MAX)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntryMetadata {
    pub bytes: u64,
    /// FAT local calendar dates, zero when the directory entry has no date.
    pub created: u16,
    pub modified: u16,
    pub reserved: u32,
}
pub type PageMetadata = [EntryMetadata; crate::file_manager::ROWS];

pub mod picker_mode {
    pub const NONE: u64 = 0;
    pub const OPEN_IN_WINDOW: u64 = 1;
    pub const SAVE_IN_WINDOW: u64 = 2;
    pub const OPEN_AVAILABLE: u64 = 3;
    pub const SAVE_AVAILABLE: u64 = 4;
}

/// An application's pending open/save request as one Files window sees it.
/// The window only presents it: the kernel acts on real presses of the
/// window's own buttons and decides what the application may touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Picker {
    /// 0 none; 1 open, 2 save, chosen in this window; 3 open, 4 save,
    /// waiting for a window to take it.
    pub mode: u64,
    /// The request; a new one restarts the window's suggested name.
    pub token: u64,
    pub name_len: u64,
    /// The name the application suggests for a new file.
    pub name: [u8; 64],
    pub asker_len: u64,
    /// The application that asks, as its window is called; empty if unknown.
    pub asker: [u8; 64],
    /// How many files were opened for this request that the application cannot
    /// use. The window says so when it grows.
    pub refused: u64,
}
impl Picker {
    pub const EMPTY: Self = Self {
        mode: picker_mode::NONE,
        token: 0,
        name_len: 0,
        name: [0; 64],
        asker_len: 0,
        asker: [0; 64],
        refused: 0,
    };
    pub fn canonical(&self) -> bool {
        self.mode <= picker_mode::SAVE_AVAILABLE
            && (self.mode == picker_mode::NONE) == (self.token == 0)
            && self.name_len <= 64
            && self.name[self.name_len as usize..].iter().all(|b| *b == 0)
            && core::str::from_utf8(&self.name[..self.name_len as usize]).is_ok()
            && self.asker_len <= 64
            && self.asker[self.asker_len as usize..]
                .iter()
                .all(|b| *b == 0)
            && core::str::from_utf8(&self.asker[..self.asker_len as usize]).is_ok()
            && (self.refused == 0 || self.mode == picker_mode::OPEN_IN_WINDOW)
    }
    /// The window shows the save/open bar.
    pub fn is_bound_to_window(&self) -> bool {
        matches!(
            self.mode,
            picker_mode::OPEN_IN_WINDOW | picker_mode::SAVE_IN_WINDOW
        )
    }
    pub fn is_save_request(&self) -> bool {
        matches!(
            self.mode,
            picker_mode::SAVE_IN_WINDOW | picker_mode::SAVE_AVAILABLE
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Replace,
    KeepBoth,
    Skip,
}
impl Choice {
    /// The answer, and whether it is for all that follow.
    pub fn from_action(action: u64) -> Option<(Self, bool)> {
        Some(match action {
            REPLACE => (Self::Replace, false),
            KEEP_BOTH => (Self::KeepBoth, false),
            SKIP => (Self::Skip, false),
            REPLACE_ALL => (Self::Replace, true),
            KEEP_ALL => (Self::KeepBoth, true),
            SKIP_ALL => (Self::Skip, true),
            _ => return None,
        })
    }
}
pub fn conflict(transfer: u64) -> bool {
    matches!(transfer, CONFLICT | CONFLICT_NO_REPLACE)
}

/// The file system of a volume.
pub mod format {
    pub const UNKNOWN: u32 = 0;
    pub const FAT32: u32 = 1;
    pub const NTFS: u32 = 2;
    pub const EXT: u32 = 3;
    pub const OSAIFS: u32 = 4;
    pub const EXFAT: u32 = 5;
    pub const BITLOCKER: u32 = 6;
    pub const LUKS: u32 = 7;
    pub const BTRFS: u32 = 8;
    pub const XFS: u32 = 9;
}
/// One volume on a disk of this computer, which may be one nothing here reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Volume {
    /// Zero ends the list. `Devices::contains` tells whether it can be opened.
    pub port: u64,
    /// `disk_info::Disk::id` of its disk.
    pub disk: u64,
    pub bytes: u64,
    pub format: u32,
    /// The name a person gave it, zero padded; empty without one.
    pub label_len: u32,
    pub label: [u8; 48],
}
impl Volume {
    pub const EMPTY: Self = Self {
        port: 0,
        disk: 0,
        bytes: 0,
        format: 0,
        label_len: 0,
        label: [0; 48],
    };
    pub fn label(&self) -> &str {
        let label = self.label.get(..self.label_len as usize);
        core::str::from_utf8(label.unwrap_or(&[])).unwrap_or("")
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct VolumeList {
    /// `Devices::revision` it belongs to.
    pub revision: u64,
    pub entries: [Volume; MAX_VOLUMES],
}
impl VolumeList {
    pub const EMPTY: Self = Self {
        revision: 0,
        entries: [Volume::EMPTY; MAX_VOLUMES],
    };
    pub fn volumes(&self) -> impl Iterator<Item = &Volume> {
        self.entries.iter().take_while(|v| v.port != 0)
    }
}

/// Every volume that can be opened. Selection names a port in this exact
/// revision; the kernel retains the attachment identities and I/O authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Devices {
    pub revision: u64,
    /// One bit for each port, from port 1 on.
    pub ports: u64,
    /// Those of them that can be written now.
    pub writable: u64,
    /// Installed volume: 0 idle/ready, 1 physical claims, 2 namespace, 3 failed.
    pub preparation: u16,
    /// 1 while a copied or cut item waits to be pasted.
    pub clipboard: u16,
    pub reserved: u32,
}
impl Devices {
    pub const EMPTY: Self = Self {
        revision: 0,
        ports: 0,
        writable: 0,
        preparation: 0,
        clipboard: 0,
        reserved: 0,
    };
    pub fn canonical(self) -> bool {
        (self.ports == 0 || self.revision != 0)
            && self.ports >> PORTS == 0
            && self.writable & !self.ports == 0
            && self.preparation <= 3
            && self.clipboard <= 1
            && self.reserved == 0
    }
    pub fn contains(self, port: u64) -> bool {
        (1..=PORTS).contains(&port) && self.canonical() && self.ports & (1 << (port - 1)) != 0
    }
    /// Files can be put on the volume, renamed and removed.
    pub fn writable(self, port: u64) -> bool {
        self.contains(port) && self.writable & (1 << (port - 1)) != 0
    }
}

/// `Location::dialog` of a copy that can ask about more than one file.
pub const SEVERAL: u64 = 2;
/// Public location and copy progress, shared with the window's published rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Location {
    /// Zero is the installed Documents volume; others are named by `PORTS`.
    pub port: u64,
    pub attachment: u64,
    /// 0 idle, 1 copying, 2 complete, 3 cancelled, 4 failed,
    /// 5 awaiting a name-conflict decision, 6 awaiting with Replace unavailable.
    pub transfer: u64,
    pub copied: u64,
    pub total: u64,
    /// 0 none, 1 the window of a copy, `SEVERAL` of more than one file.
    pub dialog: u64,
    pub elapsed_ms: u64,
    /// Copy dialogs: where the item comes from and goes to, as `port`
    pub source: u64,
    pub target: u64,
    /// Copy dialogs of several items: the bytes of those that are done. `copied`
    /// and `total` are of the one under way, `View::first` says which it is and
    /// `View::total` how many there are.
    pub before: u64,
}
impl Location {
    pub const EMPTY: Self = Self {
        port: 0,
        attachment: 0,
        transfer: 0,
        copied: 0,
        total: 0,
        dialog: 0,
        elapsed_ms: 0,
        source: 0,
        target: 0,
        before: 0,
    };
    pub fn canonical(self) -> bool {
        self.port <= PORTS
            && (self.port == 0) == (self.attachment == 0)
            && self.transfer <= CONFLICT_NO_REPLACE
            && self.dialog <= SEVERAL
            && self.copied <= self.total
            && self.source <= PORTS
            && self.target <= PORTS
            && (self.dialog != 0 || (self.source == 0 && self.target == 0 && self.before == 0))
    }
    pub fn words(self) -> [u64; 10] {
        [
            self.port,
            self.attachment,
            self.transfer,
            self.copied,
            self.total,
            self.dialog,
            self.elapsed_ms,
            self.source,
            self.target,
            self.before,
        ]
    }
}
