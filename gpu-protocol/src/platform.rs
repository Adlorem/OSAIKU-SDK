//! Platform-owned resources. CPU windows are disjoint from application images,
//! legacy DRM, Driver Kit and GOP. No physical address crosses this interface.
pub const SYSCALL: u64 = 411;
pub const BYTES: usize = 256;
pub const PAGE: u64 = 4096;
pub const MAX_PAGES: u64 = 32;
/// ALLOCATE only: resource admission refused before any CPU or DMA mapping.
pub const ALLOC_NO_SPACE: isize = -28;
/// ALLOCATE args[1] flags. DISPLAY marks memory for the attested display owner
/// (compositord); the kernel funds it from the frames held at handoff.
pub const ALLOC_WRITABLE: u64 = 1;
pub const ALLOC_DISPLAY: u64 = 2;
/// Pages of a picture that [`op::PICTURE`] has opened, alone and for reading.
/// args[2] is its session and args[3] the first page. They are not charged to
/// the backend, and the returned CPU address is never mapped.
pub const ALLOC_PICTURE: u64 = 4;
/// GPU platform protocol (id 11) feature bit: the kernel accepts ALLOC_DISPLAY
/// and funds it from a display-owner grant. A backend that sends the flag must
/// require this bit in its manifest, so an older kernel refuses the package at
/// compatibility check instead of failing its first display allocation.
pub const FEATURE_DISPLAY_GRANT: u64 = 1;
/// A pending window exports only a fence until its real RCS receipt.
pub const FEATURE_PENDING_WINDOW: u64 = 2;
/// SYNC accepts a byte interval, or a request to publish the sole peer writer.
pub const FEATURE_RANGE_SYNC: u64 = 4;
/// RECEIVE_WAIT can distinguish a latched device interrupt from its timeout.
pub const FEATURE_IRQ_NOTICE: u64 = 8;
/// [`op::PICTURE`] and [`ALLOC_PICTURE`]: pictures that another GPU of this
/// computer has finished. The pages belong to the kernel.
pub const FEATURE_PICTURES: u64 = 16;
/// Retired. Windows could have such pictures as a layer, on a screen that the
/// kernel drove. A system offers this or [`FEATURE_SCREEN_OWNER`], so it refuses
/// a driver of the other kind before it runs.
pub const FEATURE_PICTURE_LAYERS: u64 = 32;
/// The driver owns the registers of its screen, see [`display`]. Windows can
/// have pictures as a layer.
pub const FEATURE_SCREEN_OWNER: u64 = 64;
/// What this system offers to the drivers of a GPU.
pub const SYSTEM_FEATURES: u64 = FEATURE_DISPLAY_GRANT
    | FEATURE_PENDING_WINDOW
    | FEATURE_RANGE_SYNC
    | FEATURE_IRQ_NOTICE
    | FEATURE_PICTURES
    | FEATURE_SCREEN_OWNER;
pub const SYNC_PEER_WRITES: u64 = 1;
pub const HANDOFF_VERSION: u64 = 1;
/// Backend attests retirement of firmware GT work and coherent WB RAM access.
/// This is consumed only from the exclusively bound, signed backend instance.
pub const HANDOFF_RETIRED_COHERENT: u64 = 3;
pub const MMIO_START: u64 = 0x20_0000_0000;
pub const MMIO_BYTES: u64 = 32 * 1024 * 1024;
pub const APERTURE_START: u64 = 0x20_1000_0000;
pub const APERTURE_BYTES: u64 = 512 * 1024 * 1024;
pub const DMA_START: u64 = 0x21_0000_0000;
pub const DMA_BYTES: u64 = 512 * 1024 * 1024;
pub const WINDOWS: [(u64, u64); 3] = [
    (MMIO_START, MMIO_BYTES),
    (APERTURE_START, APERTURE_BYTES),
    (DMA_START, DMA_BYTES),
];
pub mod op {
    pub const INFO: u64 = 1;
    pub const MAP_BAR: u64 = 2;
    pub const HANDOFF: u64 = 3;
    pub const ALLOCATE: u64 = 4;
    pub const RELEASE: u64 = 5;
    pub const SYNC: u64 = 6;
    pub const IRQ: u64 = 7;
    pub const REVOKE: u64 = 8;
    pub const CONFIG: u64 = 9;
    /// The preserved firmware interval in this device's DMA address space.
    /// This does not grant CPU access to its backing.
    pub const RESERVATION: u64 = 10;
    /// Grant one immutable session identity CPU access to an owned DMA buffer.
    pub const GRANT: u64 = 11;
    /// The renderer installs/removes its own pre-authorized alias. No IOVA or
    /// MMIO permission is conveyed to it.
    pub const MAP_BUFFER: u64 = 12;
    pub const UNMAP_BUFFER: u64 = 13;
    pub const REVOKE_GRANT: u64 = 14;
    /// Backend-only immutable publication metadata; these operations grant no
    /// CPU mapping, IOVA, display or family-register authority.
    pub const PUBLISH: u64 = 15;
    /// args[5] = 1 asks for the active display scene's cutoff (µs) in
    /// reply[8]. A zero cutoff means no scheduled movie in this scene.
    pub const PUBLICATION_LOOKUP: u64 = 16;
    pub const PUBLICATION_DROP: u64 = 17;
    pub const PUBLICATION_ALIVE: u64 = 18;
    pub const DISPLAY: u64 = 19;
    /// The screen of a driver that owns its registers, see [`super::display`].
    pub const DISPLAY_CONTROL: u64 = 20;
    /// Pictures of another GPU, see [`super::picture`].
    pub const PICTURE: u64 = 21;
}
/// args[0] of [`op::PICTURE`]. No action names a process, a device or an
/// address that the kernel has not given out, and a refusal is a reply.
pub mod picture {
    /// This backend and its renderer can read such pictures.
    pub const OFFER: u64 = 1;
    /// args[1..5] name the renderer of the application like a grant, args[5]
    /// the number of the picture that the application keeps now. The reply has
    /// its session, first page, pages, width and height, or only zeros if the
    /// application does not keep it. The picture does not change before CLOSE.
    pub const OPEN: u64 = 2;
    /// args[1] is the session and args[2] the number. No GPU work that was
    /// accepted reads the picture any more.
    pub const CLOSE: u64 = 3;
    /// Whether the pictures of the session args[1] still come. Pages of a
    /// session that has ended should be released.
    pub const ALIVE: u64 = 4;
    /// Like OFFER, and windows may have such pictures as a layer. The desktop
    /// then asks with NEWEST for each of its scenes.
    pub const LAYERS: u64 = 5;
    /// args[1..5] name the renderer of the application like OPEN. The reply is
    /// that of OPEN for the newest picture that the application shows in a
    /// layer, with its number behind it. The same one can be opened again
    /// until there is a newer one.
    pub const NEWEST: u64 = 6;
}
/// args[0] of [`op::DISPLAY_CONTROL`]. The driver programs the screen. The
/// kernel knows the buffers and the order of the frames, so that it can show
/// its own picture without the driver. args[1..5] name the renderer of the
/// desktop and args[5] the token of a buffer, except where noted.
/// Numbers 1, 5 to 7 and 9 to 12 belonged to a screen that the kernel drove.
pub mod display {
    pub const VERSION: u64 = 4;
    /// The only argument. The reply is the version.
    pub const PROBE: u64 = 0;
    pub const BEGIN: u64 = 2;
    /// args[6] is the first page and args[7] the allocation behind it.
    pub const PAGES: u64 = 3;
    /// The translation of the driver leads to the pages of the buffer.
    pub const BIND: u64 = 4;
    /// That translation is gone. Not for a buffer that is shown or queued.
    pub const RELEASE: u64 = 8;
    /// args[1] is an allocation of eight pages. The kernel draws both shapes
    /// of the pointer into it, 64 by 64 pixels each.
    pub const CURSOR_BACKING: u64 = 13;
    /// The driver has accepted frame args[6], drawn with fence args[7].
    pub const QUEUE: u64 = 14;
    /// Asks whether frame args[6] with fence args[7] may go to the screen now.
    /// args[6] is zero for a frame that was not queued. args[8] and args[9]
    /// tell how often its drawing was not ready and when last.
    /// The answer is a [`super::Turn`].
    pub const ARM: u64 = 15;
    /// The screen shows frame args[6] with fence args[7] since a vertical
    /// blank. args[8] is the time its registers were written.
    /// The answer is a [`super::Turn`].
    pub const SHOWN: u64 = 16;
    /// The screen shows the picture of the firmware again. No token.
    pub const RESTORED: u64 = 17;
    /// The only action without a renderer. args[1] is the last place of the
    /// pointer that the screen has, args[2] how long that took.
    /// The answer is a [`super::Turn`].
    pub const POINTER: u64 = 18;
}
/// Counters of the screen around one look at the clock, for the rhythm of the
/// desktop. Times are microseconds of the clock of the processor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Refresh {
    pub before: u64,
    pub after: u64,
    pub count_before: u32,
    pub count_after: u32,
    pub stamp_before: u32,
    pub stamp_after: u32,
    pub current: u32,
}
impl Refresh {
    /// args[10..15] of ARM, SHOWN and POINTER. All zero without a look.
    pub const AT: usize = 10;
    pub const WORDS: usize = 5;
    pub fn encode(self) -> [u64; Self::WORDS] {
        [
            self.before,
            self.after,
            u64::from(self.count_before) | (u64::from(self.count_after) << 32),
            u64::from(self.stamp_before) | (u64::from(self.stamp_after) << 32),
            u64::from(self.current),
        ]
    }
    pub fn decode(args: &[u64; 16]) -> Option<Self> {
        let a = &args[Self::AT..Self::AT + Self::WORDS];
        (a[0] != 0 && a[1] >= a[0] && a[4] <= u64::from(u32::MAX)).then(|| Self {
            before: a[0],
            after: a[1],
            count_before: a[2] as u32,
            count_after: (a[2] >> 32) as u32,
            stamp_before: a[3] as u32,
            stamp_after: (a[3] >> 32) as u32,
            current: a[4] as u32,
        })
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pointer {
    pub sequence: u64,
    pub x: i32,
    pub y: i32,
    pub pressed: bool,
    pub visible: bool,
    /// The pointer may appear once a frame after this one is shown. Earlier
    /// frames still have a pointer drawn into them.
    pub after: u64,
    /// When it moved, in microseconds of the clock of the processor.
    pub since: u64,
}
/// What the kernel tells a driver whenever it reports progress of its screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Turn {
    /// ARM only: the frame may go to the screen.
    pub go: bool,
    /// ARM only: ask again at this time if it may not. Zero means soon.
    pub not_before: u64,
    /// The desktop wants to know the rhythm of the screen.
    pub refresh: bool,
    pub pointer: Option<Pointer>,
}
impl Turn {
    pub const WORDS: usize = 9;
    pub fn encode(self) -> [u64; Self::WORDS] {
        let p = self.pointer.unwrap_or_default();
        [
            u64::from(self.go),
            self.not_before,
            u64::from(self.refresh),
            p.sequence,
            u64::from(p.x as u32),
            u64::from(p.y as u32),
            u64::from(p.pressed) | (u64::from(p.visible) << 1),
            p.after,
            p.since,
        ]
    }
    pub fn decode(args: &[u64; 16]) -> Option<Self> {
        let a = args;
        let word = |v: u64| u32::try_from(v).ok().map(|v| v as i32);
        if a[0] > 1 || a[2] > 1 || a[6] > 3 || (a[0] == 1 && a[1] != 0) {
            return None;
        }
        let pointer = if a[3] == 0 {
            if a[4..9] != [0; 5] {
                return None;
            }
            None
        } else {
            Some(Pointer {
                sequence: a[3],
                x: word(a[4])?,
                y: word(a[5])?,
                pressed: a[6] & 1 != 0,
                visible: a[6] & 2 != 0,
                after: a[7],
                since: a[8],
            })
        };
        Some(Self {
            go: a[0] == 1,
            not_before: a[1],
            refresh: a[2] == 1,
            pointer,
        })
    }
}
pub mod cache {
    pub const WRITE_BACK: u64 = 0;
    pub const UNCACHED: u64 = 1;
    pub const WRITE_COMBINING: u64 = 2;
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
    pub attempt: u64,
    pub selection: u64,
    pub device: u64,
    pub connection: u64,
    pub digest: [u8; 32],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message {
    pub operation: u64,
    pub scope: Scope,
    pub args: [u64; 16],
}
impl Message {
    pub fn new(operation: u64, scope: Scope) -> Self {
        Self {
            operation,
            scope,
            args: [0; 16],
        }
    }
    pub fn encode(self) -> [u8; BYTES] {
        let mut b = [0; BYTES];
        b[..8].copy_from_slice(b"OSAGPL01");
        for (i, n) in [
            self.operation,
            self.scope.attempt,
            self.scope.selection,
            self.scope.device,
            self.scope.connection,
        ]
        .into_iter()
        .enumerate()
        {
            b[8 + i * 8..16 + i * 8].copy_from_slice(&n.to_le_bytes());
        }
        b[48..80].copy_from_slice(&self.scope.digest);
        for (i, n) in self.args.into_iter().enumerate() {
            b[80 + i * 8..88 + i * 8].copy_from_slice(&n.to_le_bytes());
        }
        b
    }
    pub fn decode(b: &[u8]) -> Result<Self, super::Error> {
        if b.len() != BYTES {
            return Err(super::Error::Length);
        }
        if &b[..8] != b"OSAGPL01" {
            return Err(super::Error::Version);
        }
        if b[208..].iter().any(|b| *b != 0) {
            return Err(super::Error::Reserved);
        }
        let n = |at| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
        if !(op::INFO..=op::PICTURE).contains(&n(8)) {
            return Err(super::Error::Version);
        }
        let scope = Scope {
            attempt: n(16),
            selection: n(24),
            device: n(32),
            connection: n(40),
            digest: b[48..80].try_into().unwrap(),
        };
        if [
            scope.attempt,
            scope.selection,
            scope.device,
            scope.connection,
        ]
        .contains(&0)
            || scope.digest == [0; 32]
        {
            return Err(super::Error::Identity);
        }
        Ok(Self {
            operation: n(8),
            scope,
            args: core::array::from_fn(|i| n(80 + i * 8)),
        })
    }
    pub fn request(&self) -> Result<(), super::Error> {
        let used = match self.operation {
            op::DISPLAY_CONTROL => {
                let a = self.args;
                let named = !a[1..5].contains(&0);
                let frame = named && a[5] != 0 && a[7] != 0;
                let (valid, used) = match a[0] {
                    display::PROBE => (true, 1),
                    display::CURSOR_BACKING => (a[1] != 0, 2),
                    display::RESTORED => (named, 5),
                    display::BEGIN | display::BIND | display::RELEASE => (named && a[5] != 0, 6),
                    display::PAGES => (frame, 8),
                    display::QUEUE => (frame && a[6] != 0, 8),
                    display::ARM => (frame, Refresh::AT + Refresh::WORDS),
                    display::SHOWN => (frame && a[6] != 0, Refresh::AT + Refresh::WORDS),
                    display::POINTER => (a[3..Refresh::AT] == [0; 7], Refresh::AT + Refresh::WORDS),
                    _ => return Err(super::Error::Version),
                };
                if !valid {
                    return Err(super::Error::Identity);
                }
                used
            }
            op::DISPLAY => {
                let a = self.args;
                if !(1..=5).contains(&a[0])
                    || a[1..5].contains(&0)
                    || (a[0] != 4 && a[5] == 0)
                    || (a[0] == 4 && a[5..8] != [0; 3])
                    || (a[0] == 3 && (a[6] == 0 || a[7] == 0))
                    || (a[0] != 3 && a[6..8] != [0; 2])
                {
                    return Err(super::Error::Identity);
                }
                8
            }
            op::PUBLISH => {
                if self.args[..7].contains(&0) || self.args[5] % PAGE != 0 || self.args[7] > 1 {
                    return Err(super::Error::Identity);
                }
                8
            }
            op::PUBLICATION_LOOKUP | op::PUBLICATION_DROP => {
                if self.args[..5].contains(&0) {
                    return Err(super::Error::Identity);
                }
                if self.operation == op::PUBLICATION_LOOKUP && self.args[5] == 1 {
                    6
                } else {
                    5
                }
            }
            op::PUBLICATION_ALIVE => {
                if self.args[0] == 0 {
                    return Err(super::Error::Identity);
                }
                1
            }
            op::INFO | op::REVOKE | op::RESERVATION => 0,
            op::MAP_BAR => {
                if !matches!(self.args[0], 0 | 2)
                    || self.args[1] & (PAGE - 1) != 0
                    || !(1..=MAX_PAGES).contains(&self.args[2])
                    || !matches!(self.args[3], cache::UNCACHED | cache::WRITE_COMBINING)
                    || (self.args[0] == 2 && self.args[3] != cache::WRITE_COMBINING)
                {
                    return Err(super::Error::AddressSpace);
                }
                4
            }
            op::HANDOFF => {
                if self.args[..2] != [HANDOFF_VERSION, HANDOFF_RETIRED_COHERENT] {
                    return Err(super::Error::Version);
                }
                2
            }
            op::ALLOCATE => {
                if !(1..=MAX_PAGES).contains(&self.args[0]) {
                    return Err(super::Error::Budget);
                }
                match self.args[1] {
                    ALLOC_PICTURE if self.args[2] != 0 => 4,
                    flags if flags & !(ALLOC_WRITABLE | ALLOC_DISPLAY) == 0 => 2,
                    _ => return Err(super::Error::Budget),
                }
            }
            op::PICTURE => match self.args[0] {
                picture::OFFER | picture::LAYERS => 1,
                picture::OPEN if !self.args[1..6].contains(&0) => 6,
                picture::CLOSE if !self.args[1..3].contains(&0) => 3,
                picture::ALIVE if self.args[1] != 0 => 2,
                picture::NEWEST if !self.args[1..5].contains(&0) => 5,
                _ => return Err(super::Error::Identity),
            },
            op::SYNC => {
                let [handle, offset, bytes, mode, ..] = self.args;
                if handle == 0 {
                    return Err(super::Error::Identity);
                }
                if mode > SYNC_PEER_WRITES
                    || (mode != 0 && (offset != 0 || bytes != 0))
                    || (bytes == 0 && offset != 0)
                    || offset.checked_add(bytes).is_none()
                {
                    return Err(super::Error::AddressSpace);
                }
                4
            }
            op::RELEASE | op::REVOKE_GRANT => {
                if self.args[0] == 0 {
                    return Err(super::Error::Identity);
                }
                1
            }
            op::GRANT | op::MAP_BUFFER | op::UNMAP_BUFFER => {
                if self.args[..5].contains(&0)
                    || (self.operation == op::GRANT && self.args[5] > 1)
                    || (self.operation == op::UNMAP_BUFFER && self.args[5] != 0)
                    || (self.operation == op::MAP_BUFFER
                        && self.args[5] != 0
                        && (self.args[5] % PAGE != 0
                            || self.args[5] < DMA_START
                            || self.args[5] >= DMA_START + DMA_BYTES))
                {
                    return Err(super::Error::Identity);
                }
                6
            }
            op::IRQ => {
                if self.args[0] > 1 {
                    return Err(super::Error::Identity);
                }
                1
            }
            // Read-only identity, command and graphics firmware observations.
            // No arbitrary config mutation; encoding belongs to the backend.
            op::CONFIG => {
                if !matches!(self.args[0], 0 | 4 | 8 | 0x50 | 0x5c) {
                    return Err(super::Error::AddressSpace);
                }
                1
            }
            _ => return Err(super::Error::Version),
        };
        if self.args[used..].iter().any(|v| *v != 0) {
            return Err(super::Error::Reserved);
        }
        Ok(())
    }
}

impl Scope {
    pub fn from_control(m: super::control::Message) -> Result<Self, super::Error> {
        if m.role != 4
            || m.attempt == 0
            || m.selection == 0
            || m.device == 0
            || m.connection == 0
            || m.digest == [0; 32]
        {
            return Err(super::Error::Identity);
        }
        Ok(Self {
            attempt: m.attempt,
            selection: m.selection,
            device: m.device,
            connection: m.connection,
            digest: m.digest,
        })
    }
}

/// Bounds check only. The broker must separately prove backing, ownership,
/// memory type, permissions and process generation before changing page tables.
pub fn contains(start: u64, bytes: u64) -> bool {
    bytes != 0
        && (start | bytes) & (PAGE - 1) == 0
        && start.checked_add(bytes).is_some_and(|end| {
            WINDOWS
                .iter()
                .any(|&(base, len)| start >= base && end <= base + len)
        })
}
#[cfg(test)]
mod picture_tests {
    use super::*;
    #[test]
    fn every_action_has_its_own_exact_arguments() {
        let scope = Scope {
            attempt: 1,
            selection: 1,
            device: 1,
            connection: 1,
            digest: [1; 32],
        };
        for (action, used) in [
            (picture::OFFER, 0),
            (picture::OPEN, 5),
            (picture::CLOSE, 2),
            (picture::ALIVE, 1),
            (picture::LAYERS, 0),
            (picture::NEWEST, 4),
        ] {
            let mut m = Message::new(op::PICTURE, scope);
            m.args[0] = action;
            m.args[1..=used].fill(3);
            assert_eq!(m.request(), Ok(()), "{action}");
            assert_eq!(Message::decode(&m.encode()), Ok(m));
            for at in 1..=used {
                let mut less = m;
                less.args[at] = 0;
                assert!(less.request().is_err(), "{action} {at}");
            }
            m.args[used + 1] = 1;
            assert!(m.request().is_err(), "{action}");
        }
        for action in [0, 7] {
            let mut m = Message::new(op::PICTURE, scope);
            m.args[0] = action;
            assert!(m.request().is_err());
        }
    }
}
#[cfg(test)]
mod allocate_flag_tests {
    use super::*;
    #[test]
    fn allocate_accepts_writable_and_display_flags_only() {
        let scope = Scope {
            attempt: 1,
            selection: 1,
            device: 1,
            connection: 1,
            digest: [1; 32],
        };
        let mut m = Message::new(op::ALLOCATE, scope);
        m.args[0] = MAX_PAGES;
        for flags in [
            0,
            ALLOC_WRITABLE,
            ALLOC_DISPLAY,
            ALLOC_WRITABLE | ALLOC_DISPLAY,
        ] {
            m.args[1] = flags;
            assert!(m.request().is_ok(), "flags {flags}");
        }
        m.args[1] = 8;
        assert!(m.request().is_err());
        // Pages of a picture need its session and allow nothing else.
        m.args[1] = ALLOC_PICTURE;
        assert!(m.request().is_err());
        (m.args[2], m.args[3]) = (7, 2048);
        assert!(m.request().is_ok());
        for flags in [
            0,
            ALLOC_PICTURE | ALLOC_WRITABLE,
            ALLOC_PICTURE | ALLOC_DISPLAY,
        ] {
            m.args[1] = flags;
            assert!(m.request().is_err(), "flags {flags}");
        }
        (m.args[2], m.args[3]) = (0, 0);
        m.args[1] = ALLOC_WRITABLE;
        m.args[0] = MAX_PAGES + 1;
        assert!(m.request().is_err());
    }
}
