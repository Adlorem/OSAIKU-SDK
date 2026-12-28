//! Read-only snapshots of the disks, returned to an application through its
//! live window.
use super::{status, FileReply, FileRequest, VERSION};

pub const CATEGORIES: usize = crate::report::metadata::CATEGORIES;
const SPACE_TAG: &[u8; 8] = b"OSASPC01";
const HEALTH_TAG: &[u8; 8] = b"OSANVM01";
const DISK_TAG: &[u8; 8] = b"OSADSK02";
pub(crate) const ENTRY_BYTES: usize = 22 + NAME_BYTES;
pub const PAGE_ENTRIES: usize = (super::CONTENT_BYTES - DISK_TAG.len()) / ENTRY_BYTES;
pub const MAX_DISKS: usize = 17;
/// A disk's name: 40 characters in both the NVMe and the ATA identification.
pub const NAME_BYTES: usize = 40;

/// How a disk is attached.
pub mod bus {
    pub const NVME: u32 = 1;
    pub const SATA: u32 = 2;
    pub const USB: u32 = 3;
    /// A memory card or memory soldered to the board.
    pub const CARD: u32 = 4;
    /// Any other controller, a RAID one among them.
    pub const OTHER: u32 = 5;
}
/// What the system can do with a disk now.
pub mod state {
    /// It is there, but no driver reads it.
    pub const NO_DRIVER: u8 = 0;
    /// Its driver has not reported it yet, or lost it.
    pub const NOT_READY: u8 = 1;
    pub const READY: u8 = 2;
}
pub mod flag {
    /// It holds the volume `DISK_SPACE` measures.
    pub const SYSTEM: u8 = 1;
    /// `DISK_HEALTH` answers for it.
    pub const HEALTH: u8 = 2;
    pub const READ_ONLY: u8 = 4;
    pub const ALL: u8 = SYSTEM | HEALTH | READ_ONLY;
}
/// One physical disk of the computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disk {
    /// Opaque nonzero identity of a disk location for this boot.
    pub id: u64,
    /// Bytes, or zero when nobody has told yet.
    pub capacity: u64,
    pub bus: u32,
    pub state: u8,
    pub flags: u8,
    /// Text of the disk itself, padded with spaces or zeros.
    pub name: [u8; NAME_BYTES],
}
impl Disk {
    pub const EMPTY: Self = Self {
        id: 0,
        capacity: 0,
        bus: 0,
        state: 0,
        flags: 0,
        name: [0; NAME_BYTES],
    };
    pub const fn has(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
    /// The name without its padding, and only when it is plain text.
    pub fn name(&self) -> Option<&str> {
        plain(&self.name)
    }
    pub(crate) fn encode(&self, b: &mut [u8]) {
        b[..8].copy_from_slice(&self.id.to_le_bytes());
        b[8..16].copy_from_slice(&self.capacity.to_le_bytes());
        b[16..20].copy_from_slice(&self.bus.to_le_bytes());
        b[20] = self.state;
        b[21] = self.flags;
        b[22..].copy_from_slice(&self.name);
    }
    pub(crate) fn decode(b: &[u8]) -> Option<Self> {
        let disk = Self {
            id: u64::from_le_bytes(b[..8].try_into().unwrap()),
            capacity: u64::from_le_bytes(b[8..16].try_into().unwrap()),
            bus: u32::from_le_bytes(b[16..20].try_into().unwrap()),
            state: b[20],
            flags: b[21],
            name: b[22..].try_into().unwrap(),
        };
        (disk.id != 0
            && matches!(disk.bus, bus::NVME..=bus::OTHER)
            && disk.state <= state::READY
            && disk.flags & !flag::ALL == 0)
            .then_some(disk)
    }
}

/// The text in a padded name.
pub(crate) fn plain(name: &[u8]) -> Option<&str> {
    let end = name.iter().rposition(|b| !matches!(b, 0 | b' '))? + 1;
    let start = name.iter().position(|b| *b != b' ')?;
    core::str::from_utf8(name.get(start..end)?)
        .ok()
        .filter(|s| s.bytes().all(|b| (32..127).contains(&b)))
}

/// A page of one inventory generation. Even the empty inventory carries a
/// total, so clients can stop without an extra request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskPage {
    pub revision: u64,
    pub total: usize,
    entries: [Disk; PAGE_ENTRIES],
    count: usize,
}
impl DiskPage {
    pub fn disks(&self) -> &[Disk] {
        &self.entries[..self.count]
    }
    pub fn write(reply: &mut FileReply, request: &FileRequest, revision: u64, disks: &[Disk]) {
        let start = request.object as usize;
        reply.catalog_revision = revision;
        reply.object = request.object;
        reply.capacity = disks.len() as u64;
        reply.content_len = 0;
        if revision == 0 || disks.len() > MAX_DISKS {
            reply.status = status::INVALID;
        } else if start != 0 && request.catalog_revision != revision {
            reply.status = status::STALE;
        } else if start == 0 && request.catalog_revision == revision {
            reply.status = status::END;
        } else if request.object > disks.len() as u64 || (start > 0 && start == disks.len()) {
            reply.status = status::INVALID;
        } else {
            let n = PAGE_ENTRIES.min(disks.len() - start);
            reply.content[..8].copy_from_slice(DISK_TAG);
            for (dst, disk) in reply.content[8..]
                .chunks_exact_mut(ENTRY_BYTES)
                .zip(&disks[start..])
            {
                disk.encode(dst);
            }
            reply.content_len = (8 + n * ENTRY_BYTES) as u64;
            reply.status = status::OK;
        }
    }
    pub fn read(reply: &FileReply, request: &FileRequest) -> Option<Self> {
        let start = usize::try_from(request.object).ok()?;
        let total = usize::try_from(reply.capacity).ok()?;
        let revision = reply.catalog_revision;
        let count = PAGE_ENTRIES.min(total.checked_sub(start)?);
        if revision == 0
            || total > MAX_DISKS
            || reply.object != request.object
            || reply.sequence != request.sequence
            || start != 0 && (count == 0 || request.catalog_revision != revision)
            || !body(reply, DISK_TAG, 8 + count * ENTRY_BYTES)
        {
            return None;
        }
        let mut entries = [Disk::EMPTY; PAGE_ENTRIES];
        for (i, b) in reply.content[8..]
            .chunks_exact(ENTRY_BYTES)
            .take(count)
            .enumerate()
        {
            let disk = Disk::decode(b)?;
            if entries[..i].iter().any(|d| d.id == disk.id) {
                return None;
            }
            entries[i] = disk;
        }
        Some(Self {
            revision,
            total,
            entries,
            count,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    pub total: u64,
    pub free: u64,
    pub categories: [u64; CATEGORIES],
}
impl Space {
    pub fn write(&self, reply: &mut FileReply) {
        reply.content[..8].copy_from_slice(SPACE_TAG);
        let values = [self.total, self.free].into_iter().chain(self.categories);
        for (field, value) in reply.content[8..].chunks_exact_mut(8).zip(values) {
            field.copy_from_slice(&value.to_le_bytes());
        }
        reply.content_len = (24 + CATEGORIES * 8) as u64;
    }
    pub fn read(reply: &FileReply) -> Option<Self> {
        if !body(reply, SPACE_TAG, 24 + 8 * CATEGORIES) {
            return None;
        }
        let word = |i: usize| u64::from_le_bytes(reply.content[i..i + 8].try_into().unwrap());
        let total = word(8);
        let free = word(16);
        (total != 0 && free <= total).then(|| Self {
            total,
            free,
            categories: core::array::from_fn(|i| word(24 + i * 8)),
        })
    }
}

fn body(r: &FileReply, tag: &[u8; 8], len: usize) -> bool {
    r.version == VERSION
        && r.status == status::OK
        && r.content_len == len as u64
        && &r.content[..8] == tag
}

/// Only the human-readable Identify fields and standardized SMART values cross
/// the file broker. Preserve the full unsigned 128-bit lifetime counters.
#[derive(Clone, Copy)]
pub struct Health {
    pub controller: [u8; 68],
    pub version: u32,
    pub capacity: u64,
    pub smart: Option<Smart>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Smart {
    pub warning: u8,
    pub kelvin: u16,
    pub spare: u8,
    pub threshold: u8,
    pub used: u8,
    pub read_units: u128,
    pub written_units: u128,
    pub cycles: u128,
    pub hours: u128,
    pub unsafe_shutdowns: u128,
    pub media_errors: u128,
    pub error_entries: u128,
}
impl Smart {
    pub fn from_log(log: &[u8; 512]) -> Self {
        let counter = |i: usize| u128::from_le_bytes(log[i..i + 16].try_into().unwrap());
        Self {
            warning: log[0],
            kelvin: u16::from_le_bytes([log[1], log[2]]),
            spare: log[3],
            threshold: log[4],
            used: log[5],
            read_units: counter(32),
            written_units: counter(48),
            cycles: counter(112),
            hours: counter(128),
            unsafe_shutdowns: counter(144),
            media_errors: counter(160),
            error_entries: counter(176),
        }
    }
}
impl Health {
    pub fn write(&self, reply: &mut FileReply) {
        let b = &mut reply.content;
        b[..8].copy_from_slice(HEALTH_TAG);
        b[8..16].copy_from_slice(&self.capacity.to_le_bytes());
        b[16..20].copy_from_slice(&self.version.to_le_bytes());
        b[20..88].copy_from_slice(&self.controller);
        reply.content_len = 88;
        if let Some(s) = self.smart {
            b[88] = s.warning;
            b[89..91].copy_from_slice(&s.kelvin.to_le_bytes());
            b[91..94].copy_from_slice(&[s.spare, s.threshold, s.used]);
            for (out, n) in b[94..206].chunks_exact_mut(16).zip([
                s.read_units,
                s.written_units,
                s.cycles,
                s.hours,
                s.unsafe_shutdowns,
                s.media_errors,
                s.error_entries,
            ]) {
                out.copy_from_slice(&n.to_le_bytes());
            }
            reply.content_len = 206;
        }
    }
    pub fn read(r: &FileReply) -> Option<Self> {
        let b = &r.content;
        let smart = if body(r, HEALTH_TAG, 206) {
            let n = |i: usize| u128::from_le_bytes(b[i..i + 16].try_into().unwrap());
            Some(Smart {
                warning: b[88],
                kelvin: u16::from_le_bytes([b[89], b[90]]),
                spare: b[91],
                threshold: b[92],
                used: b[93],
                read_units: n(94),
                written_units: n(110),
                cycles: n(126),
                hours: n(142),
                unsafe_shutdowns: n(158),
                media_errors: n(174),
                error_entries: n(190),
            })
        } else if body(r, HEALTH_TAG, 88) {
            None
        } else {
            return None;
        };
        Some(Self {
            controller: b[20..88].try_into().unwrap(),
            version: u32::from_le_bytes(b[16..20].try_into().unwrap()),
            capacity: u64::from_le_bytes(b[8..16].try_into().unwrap()),
            smart,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn smart_offsets_full_width_counters_and_absence_survive_the_wire() {
        let mut log = [0u8; 512];
        log[..6].copy_from_slice(&[4, 47, 1, 92, 10, 108]);
        for (i, off) in [32, 48, 112, 128, 144, 160, 176].iter().enumerate() {
            log[*off..*off + 16].copy_from_slice(&(u128::MAX - i as u128).to_le_bytes());
        }
        let expected = Smart {
            warning: 4,
            kelvin: 303,
            spare: 92,
            threshold: 10,
            used: 108,
            read_units: u128::MAX,
            written_units: u128::MAX - 1,
            cycles: u128::MAX - 2,
            hours: u128::MAX - 3,
            unsafe_shutdowns: u128::MAX - 4,
            media_errors: u128::MAX - 5,
            error_entries: u128::MAX - 6,
        };
        assert_eq!(Smart::from_log(&log), expected);
        let mut reply = FileReply {
            status: status::OK,
            ..FileReply::EMPTY
        };
        for smart in [Some(expected), None] {
            Health {
                controller: [b'A'; 68],
                capacity: 1 << 40,
                version: 0x10400,
                smart,
            }
            .write(&mut reply);
            let decoded = Health::read(&reply).unwrap();
            assert_eq!(decoded.smart, smart);
            assert_eq!(decoded.capacity, 1 << 40);
            assert_eq!(decoded.controller, [b'A'; 68]);
            assert!(Space::read(&reply).is_none());
            reply.content_len -= 1;
            assert!(Health::read(&reply).is_none());
        }
    }
    #[test]
    fn a_disk_keeps_its_place_and_name_and_a_strange_record_is_refused() {
        let mut name = [b' '; NAME_BYTES];
        name[..7].copy_from_slice(b"  WD 10");
        let disk = Disk {
            id: 3,
            capacity: 1 << 40,
            bus: bus::SATA,
            state: state::NO_DRIVER,
            flags: flag::READ_ONLY,
            name,
        };
        let mut reply = FileReply {
            status: status::OK,
            ..FileReply::EMPTY
        };
        let request = FileRequest::EMPTY;
        DiskPage::write(&mut reply, &request, 1, &[disk]);
        assert_eq!(DiskPage::read(&reply, &request).unwrap().disks(), &[disk]);
        assert_eq!(disk.name(), Some("WD 10"));
        assert!(Health::read(&reply).is_none());
        for (at, value) in [(24, 0), (24, 6), (28, 3), (29, 8)] {
            let mut strange = reply;
            strange.content[at] = value;
            assert_eq!(DiskPage::read(&strange, &request), None);
        }
        assert_eq!(Disk::EMPTY.name(), None);
        let odd = Disk {
            name: [7; NAME_BYTES],
            ..disk
        };
        assert_eq!(odd.name(), None);
    }
    #[test]
    fn list_pages_are_bounded_and_revision_bound() {
        let mut req = FileRequest {
            operation: super::super::operation::DISK_LIST,
            window_id: 1,
            window_generation: 1,
            sequence: 7,
            ..FileRequest::EMPTY
        };
        let mut r = FileReply {
            sequence: 7,
            ..FileReply::EMPTY
        };
        let disks: [Disk; MAX_DISKS] = core::array::from_fn(|i| Disk {
            id: i as u64 + 1,
            bus: bus::NVME,
            ..Disk::EMPTY
        });
        assert!(req.canonical());
        DiskPage::write(&mut r, &req, 1, &[]);
        assert!(DiskPage::read(&r, &req).unwrap().disks().is_empty());
        let mut calls = 0;
        while req.object < MAX_DISKS as u64 {
            DiskPage::write(&mut r, &req, 7, &disks);
            let page = DiskPage::read(&r, &req).unwrap();
            assert_eq!(page.total, MAX_DISKS);
            assert_eq!(
                page.disks(),
                &disks[req.object as usize..][..page.disks().len()]
            );
            assert!(r.content_len <= 256);
            r.content_len -= 1;
            assert!(DiskPage::read(&r, &req).is_none());
            req.catalog_revision = page.revision;
            req.object += page.disks().len() as u64;
            assert!(req.canonical());
            calls += 1;
        }
        assert_eq!(calls, 5);
        DiskPage::write(&mut r, &req, 8, &disks);
        assert_eq!(r.status, status::STALE);
        req.object = 0;
        DiskPage::write(&mut r, &req, 7, &disks);
        assert_eq!(r.status, status::END);
        DiskPage::write(&mut r, &req, 8, &disks);
        assert_eq!(DiskPage::read(&r, &req).unwrap().revision, 8);
        req.catalog_revision = 0;
        req.operation = super::super::operation::DISK_HEALTH;
        assert!(!req.canonical());
        req.object = disks[0].id;
        assert!(req.canonical());
    }
    #[test]
    fn impossible_volume_counts_and_different_reply_kinds_are_rejected() {
        let mut r = FileReply {
            status: status::OK,
            ..FileReply::EMPTY
        };
        let mut v = Space {
            total: 4096,
            free: 512,
            categories: [9; CATEGORIES],
        };
        v.write(&mut r);
        assert_eq!(Space::read(&r), Some(v));
        assert!(Health::read(&r).is_none());
        v.free += 4096;
        v.write(&mut r);
        assert!(Space::read(&r).is_none());
    }
}
