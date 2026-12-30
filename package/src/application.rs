//! Canonical application manifest and component layout. Parsing is inspection;
//! only `verify` additionally proves publisher policy and exact content bytes.
use crate::*;
pub mod stream;
pub const MANIFEST_BYTES: usize = 512;
pub const DESCRIPTOR_BYTES: usize = 112;
pub const MAX_METADATA_BYTES: usize = 16 * 1024;
pub const MAX_RESOURCES: usize = 128;
pub const MAX_ELF_BYTES: u64 = 192 * 1024 * 1024;
pub const MAX_RESOURCE_BYTES: u64 = 16 * 1024 * 1024;
/// Signed, static SVG source. Rendering belongs to the desktop's user-mode worker.
pub const SVG_ICON: u16 = 6;
pub const MAX_SVG_BYTES: usize = 64 * 1024;
pub const MAX_ICON_BYTES: u64 = 8 + 256 * 256 * 4;
/// Aggregate process charge, including mappings created after loading the ELF.
/// The image loader enforces its separate image-frame representation limit.
pub const MAX_MEMORY_BYTES: u64 = u32::MAX as u64 * 4096;
const MAX_DRIVER_MEMORY_BYTES: u64 = 65535 * 4096;
/// The main thread and up to 62 workers. A separate selector in the
/// kernel's 64-bit timed-receive mask belongs to the document handler.
pub const MAX_THREADS: u16 = 63;
/// Per-application storage when the signed manifest omits private_data_bytes.
pub const DEFAULT_PRIVATE_DATA_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_PRIVATE_DATA_BYTES: u64 = 256 * 1024 * 1024;
pub const MIN_STACK_BYTES: u32 = 16 * 1024;
pub const MAX_STACK_BYTES: u32 = 1024 * 1024;
/// Which optional values byte 450 of the manifest says are given.
const PRIVATE_DATA_GIVEN: u8 = 1;
const STACK_GIVEN: u8 = 2;

/// Signed discovery metadata only; categories confer no runtime privileges.
pub mod category {
    pub const NAMES: [&str; 10] = [
        "other",
        "system",
        "utilities",
        "office",
        "graphics",
        "multimedia",
        "internet",
        "games",
        "development",
        "education",
    ];
}

/// Requests, never grants. Privileged system roles have no bit in this mask.
pub mod permission {
    pub const SELECTED_FILE_READ: u64 = 1;
    pub const SELECTED_FILE_WRITE: u64 = 2;
    pub const DESKTOP_APPEARANCE_WRITE: u64 = 4;
    pub const SYSTEM_METRICS_READ: u64 = 8;
    /// Opt-in rendering through an isolated package renderer. This grants no
    /// display, MMIO or DMA authority; the host must approve the signed request.
    pub const GPU_RENDER: u64 = 16;
    /// Aggregate volume usage and NVMe identification/health; no file or device access.
    pub const DISK_INFO_READ: u64 = 32;
    /// Change the time zone or set the clock. Reading it needs no right.
    pub const DATE_TIME_WRITE: u64 = 64;
    /// With SELECTED_FILE_READ: also the other pictures in the folder of a
    /// picture the person chose, one at a time (`picker::BESIDE`).
    pub const FOLDER_PICTURES_READ: u64 = 128;
    /// Memory for machine code that the application makes itself while it runs,
    /// such as compiled scripts. No page is writable and executable at once.
    pub const RUN_OWN_CODE: u64 = 256;
    /// Ask the person for connections to the internet. Every connection still
    /// needs their consent; without this right the application cannot ask.
    pub const INTERNET: u64 = 512;
    /// Choose the keyboard layout. Reading it needs no right.
    pub const KEYBOARD_LAYOUT_WRITE: u64 = 1024;
    /// Read the accounts of the computer and ask for changes. It works only in
    /// the session of an administrator, whom the system asks before an account
    /// gains or loses anything.
    pub const ACCOUNTS_WRITE: u64 = 2048;
    /// Read which program opens which files, and choose it for the person whose
    /// session is open.
    pub const FILE_PROGRAMS_WRITE: u64 = 4096;
    /// Answer an agent's questions about the data of a window that the person
    /// has shared with it. The answers only read, see `questions` in the runtime.
    pub const AGENT_ANSWERS: u64 = 8192;
    /// With AGENT_ANSWERS: put text from the Assistant into such a window, each
    /// time after the person has approved it, see `questions::Change`.
    pub const AGENT_CHANGES: u64 = 16384;
    /// With INTERNET: ask for connections without a limit of time or bytes
    /// (`network::control::lasting`), such as web sockets and large downloads.
    /// Every one still needs the person's consent for its site.
    pub const LONG_CONNECTIONS: u64 = 32768;
    /// Tell the person something in a notification. They can switch the
    /// notifications of an application off, and it is not told.
    pub const NOTIFICATIONS: u64 = 65536;
    /// Read the notifications of every application, delete them and carry out
    /// what they offer, see `notifications` in the runtime.
    pub const NOTIFICATIONS_READ: u64 = 131072;
    /// Read how disks are divided and ask for changes: format a disk or a
    /// partition, add, remove and resize one, see `partitions` in the runtime.
    /// Local users can inspect layouts. Changes require an administrator and
    /// system confirmation. The system disk itself stays as it is.
    pub const DISKS_WRITE: u64 = 262144;
    /// Add and remove the fonts of the computer, see `fonts` in the runtime. It
    /// works only in the session of an administrator. Using them needs no right.
    pub const FONTS_WRITE: u64 = 524288;
    pub const KNOWN: u64 = SELECTED_FILE_READ
        | SELECTED_FILE_WRITE
        | DESKTOP_APPEARANCE_WRITE
        | SYSTEM_METRICS_READ
        | GPU_RENDER
        | DISK_INFO_READ
        | DATE_TIME_WRITE
        | FOLDER_PICTURES_READ
        | RUN_OWN_CODE
        | INTERNET
        | KEYBOARD_LAYOUT_WRITE
        | ACCOUNTS_WRITE
        | FILE_PROGRAMS_WRITE
        | AGENT_ANSWERS
        | AGENT_CHANGES
        | LONG_CONNECTIONS
        | NOTIFICATIONS
        | NOTIFICATIONS_READ
        | DISKS_WRITE
        | FONTS_WRITE;
}

#[derive(Clone, Copy, Debug)]
pub struct Component<'a> {
    record: &'a [u8],
}
impl<'a> Component<'a> {
    pub fn kind(&self) -> u16 {
        u16_at(self.record, 0)
    }
    pub fn offset(&self) -> u64 {
        u64_at(self.record, 8)
    }
    pub fn length(&self) -> u64 {
        u64_at(self.record, 16)
    }
    pub fn sha256(&self) -> [u8; 32] {
        self.record[24..56].try_into().unwrap()
    }
    pub fn name(&self) -> &'a str {
        text(&self.record[56..112]).unwrap()
    }
}

#[derive(Debug)]
pub struct Manifest<'a> {
    bytes: &'a [u8],
    descriptors: &'a [u8],
    domain: Domain,
}
impl<'a> Manifest<'a> {
    /// Parse metadata separately from large image bytes. Offsets are absolute
    /// within the envelope; exact component bytes are checked by the verifier.
    pub fn parse(bytes: &'a [u8], object_bytes: u64) -> Result<Self, Error> {
        Self::parse_for(bytes, object_bytes, Domain::Application)
    }
    /// Domain is selected by the trusted owner, never inferred from a role field.
    pub fn parse_for(bytes: &'a [u8], object_bytes: u64, domain: Domain) -> Result<Self, Error> {
        if !matches!(domain, Domain::Application | Domain::Driver) {
            return Err(Error::Format);
        }
        if bytes.len() < MANIFEST_BYTES || bytes.len() > MAX_METADATA_BYTES {
            return Err(Error::Length);
        }
        let version = u32_at(bytes, 8);
        if (domain == Domain::Application
            && (&bytes[..8] != b"OSAMNF01" || !matches!(version, 1..=5)))
            || (domain == Domain::Driver
                && (&bytes[..8] != b"OSADMF01" || !matches!(version, 1 | 2 | 3)))
        {
            return Err(Error::Format);
        }
        if u32_at(bytes, 12) as usize != bytes.len() {
            return Err(Error::Length);
        }
        let compatibility_len = usize::from(u16_at(bytes, 60));
        let count = usize::from(u16_at(bytes, 62));
        let gpu = domain == Domain::Driver && crate::driver::gpu_format(bytes);
        let executables = if gpu { 2 } else { 1 };
        if count < executables
            || count > MAX_RESOURCES + executables
            || compatibility_len > compatibility::MAX_BYTES
        {
            return Err(Error::Limit);
        }
        let opens = if domain == Domain::Application && version == 5 {
            usize::from(u16_at(bytes, 468))
        } else {
            0
        };
        if opens > crate::opens::MAX_BYTES {
            return Err(Error::Limit);
        }
        let extra = if domain == Domain::Driver {
            crate::driver::extension(bytes)?
        } else {
            (opens + 7) & !7
        };
        let table = ((MANIFEST_BYTES + compatibility_len + 7) & !7) + extra;
        if table + count * DESCRIPTOR_BYTES != bytes.len() {
            return Err(Error::Length);
        }
        let requirements = compatibility::Requirements::decode(
            &bytes[MANIFEST_BYTES..MANIFEST_BYTES + compatibility_len],
        )
        .map_err(|_| Error::Compatibility)?;
        zero(&bytes[MANIFEST_BYTES + compatibility_len..table - extra])?;
        if domain == Domain::Driver {
            crate::driver::validate_records(bytes, table - extra, table)?;
        } else if version == 1 {
            zero(&bytes[448..512])?;
        } else {
            if usize::from(u16_at(bytes, 448)) >= category::NAMES.len() {
                return Err(Error::Manifest);
            }
            let requires_1_1 = |id| {
                requirements.protocols().any(|p| {
                    p.id == id && !p.optional && p.version.major == 1 && p.version.minor >= 1
                })
            };
            // An explicit zero disk budget differs from the default one. The
            // stack is always given in v4, and in v5 when its bit is set.
            let given = match version {
                4 => PRIVATE_DATA_GIVEN,
                5 => PRIVATE_DATA_GIVEN | STACK_GIVEN,
                _ => 0,
            };
            if bytes[450] & !given != 0 {
                return Err(Error::Manifest);
            }
            zero(&bytes[451..456])?;
            zero(&bytes[470..512])?;
            if version == 4 || bytes[450] & STACK_GIVEN != 0 {
                let stack = u32_at(bytes, 464);
                if !(MIN_STACK_BYTES..=MAX_STACK_BYTES).contains(&stack)
                    || stack % 4096 != 0
                    || u64::from(stack) > u64_at(bytes, 32)
                {
                    return Err(Error::Limit);
                }
                if !requires_1_1(compatibility::protocol::PROCESS_CONTEXT) {
                    return Err(Error::Compatibility);
                }
            } else {
                zero(&bytes[464..468])?;
            }
            if version == 5 {
                // Only a window can show the file, and only this right reads it.
                if u16_at(bytes, 54) != 2 || u64_at(bytes, 24) & permission::SELECTED_FILE_READ == 0
                {
                    return Err(Error::Manifest);
                }
                let list = &bytes[table - extra..table];
                crate::opens::Opens::parse(&list[..opens])?;
                zero(&list[opens..])?;
            } else {
                zero(&bytes[468..470])?;
            }
            if version == 3 || bytes[450] & PRIVATE_DATA_GIVEN != 0 {
                if u64_at(bytes, 456) > MAX_PRIVATE_DATA_BYTES {
                    return Err(Error::Limit);
                }
                if !requires_1_1(compatibility::protocol::PRIVATE_DATA) {
                    return Err(Error::Compatibility);
                }
            } else {
                zero(&bytes[456..464])?;
            }
        }
        let id = text(&bytes[64..192])?;
        if !identifier(id) || reserved_identity(id) {
            return Err(Error::Identity);
        }
        text(&bytes[192..320])?;
        for field in [&bytes[320..384], &bytes[384..448]] {
            if !text(field)?
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_+".contains(&b))
            {
                return Err(Error::Identity);
            }
        }
        let entry = u16_at(bytes, 54);
        let width = u16_at(bytes, 56);
        let height = u16_at(bytes, 58);
        let (max_threads, max_memory) = if domain == Domain::Driver {
            (16, MAX_DRIVER_MEMORY_BYTES)
        } else {
            (MAX_THREADS, MAX_MEMORY_BYTES)
        };
        if u64_at(bytes, 16) == 0
            || u64_at(bytes, 24)
                & !(if domain == Domain::Driver {
                    crate::driver::RESOURCES
                } else {
                    permission::KNOWN
                })
                != 0
            || !(4096..=max_memory).contains(&u64_at(bytes, 32))
            || !(1..=MAX_RESOURCE_BYTES).contains(&u64_at(bytes, 40))
            || !(1..=max_threads).contains(&u16_at(bytes, 48))
            || !(1..=64).contains(&u16_at(bytes, 50))
            || u16_at(bytes, 52) > 16
            || !matches!(entry, 1 | 2)
            || (entry == 1 && (width != 0 || height != 0 || u16_at(bytes, 52) != 0))
            || (entry == 2
                && (!(64..=4096).contains(&width)
                    || !(64..=4096).contains(&height)
                    || u16_at(bytes, 52) == 0))
        {
            return Err(Error::Manifest);
        }
        let descriptors = &bytes[table..];
        let mut previous = "";
        let mut end = HEADER_BYTES as u64 + bytes.len() as u64;
        let mut icon = false;
        for (i, record) in descriptors.chunks_exact(DESCRIPTOR_BYTES).enumerate() {
            zero(&record[2..8])?;
            let name = text(&record[56..112])?;
            if !identifier(name) {
                return Err(Error::Identity);
            }
            let c = Component { record };
            let limit = match c.kind() {
                1 if !gpu && i == 0 && name == "executable" => {
                    if domain == Domain::Driver {
                        128 * 1024 * 1024
                    } else {
                        MAX_ELF_BYTES
                    }
                }
                4 if gpu && i == 0 && name == "gpu-backend" => {
                    crate::driver::gpu_protocol::MAX_BACKEND_ELF
                }
                5 if gpu && i == 1 && name == "gpu-renderer" => {
                    crate::driver::gpu_protocol::MAX_RENDERER_ELF
                }
                2 if i >= if gpu { 2 } else { 1 } => {
                    if domain == Domain::Driver {
                        crate::driver::MAX_FIRMWARE_BYTES
                    } else {
                        MAX_RESOURCE_BYTES
                    }
                }
                crate::native_library::KIND if i > 0 && domain == Domain::Application => {
                    crate::native_library::MAX_BYTES
                }
                3 | SVG_ICON if i > 0 && !icon && domain == Domain::Application => {
                    icon = true;
                    if c.kind() == SVG_ICON {
                        MAX_SVG_BYTES as u64
                    } else {
                        MAX_ICON_BYTES
                    }
                }
                _ => return Err(Error::Manifest),
            };
            let resource = i >= if gpu { 2 } else { 1 };
            if resource
                && (matches!(name, "executable" | "gpu-backend" | "gpu-renderer")
                    || name <= previous)
            {
                return Err(Error::Identity);
            }
            if resource {
                previous = name;
            }
            if c.length() == 0 || c.length() > limit {
                return Err(Error::Limit);
            }
            let aligned = end.checked_add(7).ok_or(Error::Layout)? & !7;
            if c.offset() != aligned {
                return Err(Error::Layout);
            }
            end = c.offset().checked_add(c.length()).ok_or(Error::Layout)?;
        }
        if end != object_bytes || end > MAX_PACKAGE_BYTES {
            return Err(Error::Layout);
        }
        Ok(Self {
            bytes,
            descriptors,
            domain,
        })
    }
    pub fn domain(&self) -> Domain {
        self.domain
    }
    pub fn raw_metadata(&self) -> &'a [u8] {
        self.bytes
    }
    pub fn id(&self) -> &'a str {
        text(&self.bytes[64..192]).unwrap()
    }
    pub fn name(&self) -> &'a str {
        text(&self.bytes[192..320]).unwrap()
    }
    pub fn version(&self) -> &'a str {
        text(&self.bytes[320..384]).unwrap()
    }
    pub fn category(&self) -> u16 {
        u16_at(self.bytes, 448)
    }
    pub fn category_name(&self) -> &'static str {
        category::NAMES[usize::from(self.category())]
    }
    pub fn release(&self) -> u64 {
        u64_at(self.bytes, 16)
    }
    pub fn memory_bytes(&self) -> u64 {
        u64_at(self.bytes, 32)
    }
    pub fn io_bytes(&self) -> u64 {
        u64_at(self.bytes, 40)
    }
    /// Signed per-release disk limit. None preserves the v1/v2 storage contract.
    pub fn private_data_bytes(&self) -> Option<u64> {
        (self.domain == Domain::Application
            && (u32_at(self.bytes, 8) == 3 || self.bytes[450] & PRIVATE_DATA_GIVEN != 0))
            .then(|| u64_at(self.bytes, 456))
    }
    /// Initial application thread only. Earlier manifests keep the platform default.
    pub fn stack_bytes(&self) -> Option<u32> {
        (self.domain == Domain::Application
            && (u32_at(self.bytes, 8) == 4 || self.bytes[450] & STACK_GIVEN != 0))
            .then(|| u32_at(self.bytes, 464))
    }
    /// The files it opens, by the ending of their names.
    pub fn opens(&self) -> crate::opens::Opens<'a> {
        if self.domain != Domain::Application || u32_at(self.bytes, 8) != 5 {
            return crate::opens::Opens::NONE;
        }
        let at = (MANIFEST_BYTES + usize::from(u16_at(self.bytes, 60)) + 7) & !7;
        crate::opens::Opens::parse(&self.bytes[at..at + usize::from(u16_at(self.bytes, 468))])
            .unwrap()
    }
    pub fn threads(&self) -> u16 {
        u16_at(self.bytes, 48)
    }
    pub fn instances(&self) -> u16 {
        u16_at(self.bytes, 50)
    }
    pub fn permissions(&self) -> u64 {
        u64_at(self.bytes, 24)
    }
    pub fn compatibility(&self) -> compatibility::Requirements<'a> {
        let requirements = compatibility::Requirements::decode(
            &self.bytes[MANIFEST_BYTES..MANIFEST_BYTES + usize::from(u16_at(self.bytes, 60))],
        )
        .unwrap();
        if self.domain == Domain::Driver && crate::driver::gpu_format(self.bytes) {
            requirements.with_gpu(crate::driver::gpu(self).unwrap().unwrap())
        } else {
            requirements
        }
    }
    pub fn icon(&self) -> Option<Component<'_>> {
        self.components().find(|c| matches!(c.kind(), 3 | SVG_ICON))
    }
    pub fn components(&self) -> impl ExactSizeIterator<Item = Component<'a>> + '_ {
        self.descriptors
            .chunks_exact(DESCRIPTOR_BYTES)
            .map(|record| Component { record })
    }
}

pub fn reserved_identity(id: &str) -> bool {
    id == "osaiku"
        || id.starts_with("osaiku.")
        || id == "org.osaiku"
        || id.starts_with("org.osaiku.")
        || matches!(
            id,
            "initd"
                | "inputd"
                | "logd"
                | "consoled"
                | "compositord"
                | "policyd"
                | "serviced"
                | "assistantd"
                | "updated"
                | "modeld"
                | "themes"
                | "file-manager"
                | "system-manager"
                | "system-update"
                | "document"
                | "report-host"
                | "assistant-window"
        )
}

#[derive(Debug)]
pub struct Package<'a> {
    bytes: &'a [u8],
    manifest: Manifest<'a>,
    envelope: Envelope<'a>,
}
impl<'a> Package<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        Self::parse_for(bytes, Domain::Application)
    }
    pub fn parse_for(bytes: &'a [u8], domain: Domain) -> Result<Self, Error> {
        let envelope = Envelope::parse(
            bytes.get(..HEADER_BYTES).ok_or(Error::Length)?,
            bytes.len() as u64,
            domain,
        )?;
        let prefix = bytes
            .get(HEADER_BYTES..HEADER_BYTES + MANIFEST_BYTES)
            .ok_or(Error::Length)?;
        let length = u32_at(prefix, 12) as usize;
        if length > MAX_METADATA_BYTES {
            return Err(Error::Limit);
        }
        let metadata = bytes
            .get(HEADER_BYTES..HEADER_BYTES + length)
            .ok_or(Error::Length)?;
        let manifest = Manifest::parse_for(metadata, bytes.len() as u64, domain)?;
        let mut end = HEADER_BYTES + length;
        for component in manifest.components() {
            let start = component.offset() as usize;
            zero(&bytes[end..start])?;
            end = start + component.length() as usize;
            let content = &bytes[start..end];
            if digest(content) != component.sha256() {
                return Err(Error::Digest);
            }
            match component.kind() {
                1 | 4 | 5 => elf_header(content)?,
                crate::native_library::KIND => {
                    crate::native_library::layout(content, component.length())?;
                }
                3 => icon(content)?,
                _ => {}
            }
        }
        Ok(Self {
            bytes,
            manifest,
            envelope,
        })
    }
    pub fn manifest(&self) -> &Manifest<'a> {
        &self.manifest
    }
    pub fn publisher(&self) -> [u8; 32] {
        self.envelope.key_id()
    }
    pub fn verify(self, policy: &TrustPolicy<'_>) -> Result<VerifiedPackage<'a>, Error> {
        let sha256 = verify_bytes(self.bytes, self.manifest.domain, policy)?;
        if self.manifest.domain == Domain::Driver {
            crate::driver::authorize(
                policy,
                self.envelope.key_id(),
                self.envelope.epoch(),
                &self.manifest,
            )?;
        }
        Ok(VerifiedPackage {
            package: self,
            sha256,
        })
    }
}

#[derive(Debug)]
pub struct VerifiedPackage<'a> {
    package: Package<'a>,
    sha256: [u8; 32],
}
impl<'a> VerifiedPackage<'a> {
    pub fn manifest(&self) -> &Manifest<'a> {
        self.package.manifest()
    }
    pub fn publisher(&self) -> [u8; 32] {
        self.package.publisher()
    }
    pub fn sha256(&self) -> [u8; 32] {
        self.sha256
    }
    pub fn length(&self) -> u64 {
        self.package.bytes.len() as u64
    }
    /// Exact rollback approval is a host policy input, not a manifest flag.
    /// Persistence and user-consent binding are the catalog/broker's job.
    pub fn check_rollback(
        &self,
        highest_release: u64,
        approved_digest: Option<[u8; 32]>,
    ) -> Result<(), Error> {
        if self.manifest().release() < highest_release && approved_digest != Some(self.sha256) {
            Err(Error::Rollback)
        } else {
            Ok(())
        }
    }
}

fn elf_header(bytes: &[u8]) -> Result<(), Error> {
    // Only identify the target here. Segment/BSS/W^X/address validation belongs
    // to the shared process loader, not a second loader in the package parser.
    if bytes.len() < 64
        || &bytes[..7] != b"\x7fELF\x02\x01\x01"
        || u16_at(bytes, 16) != 2
        || u16_at(bytes, 18) != 62
        || u32_at(bytes, 20) != 1
        || u16_at(bytes, 52) != 64
    {
        Err(Error::Elf)
    } else {
        Ok(())
    }
}
fn icon(bytes: &[u8]) -> Result<(), Error> {
    icon_prefix(bytes, bytes.len() as u64)
}
fn icon_prefix(bytes: &[u8], length: u64) -> Result<(), Error> {
    if bytes.len() < 8 || &bytes[..4] != b"RGBA" {
        return Err(Error::Icon);
    }
    let width = usize::from(u16_at(bytes, 4));
    let height = usize::from(u16_at(bytes, 6));
    if !(1..=256).contains(&width)
        || !(1..=256).contains(&height)
        || length != (8 + width * height * 4) as u64
    {
        Err(Error::Icon)
    } else {
        Ok(())
    }
}
