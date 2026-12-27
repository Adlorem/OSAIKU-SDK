use crate::application::{stream::VerifiedManifest, Manifest, VerifiedPackage};
use crate::*;
pub const PREFIX_BYTES: usize = 160;
pub const ENTRY_BYTES: usize = 896;
/// An entry about a driver also says which devices it is for.
pub const DRIVER_ENTRY_BYTES: usize = ENTRY_BYTES + driver::LISTED_BYTES;
const NAME: core::ops::Range<usize> = 512..640;
const VERSION: core::ops::Range<usize> = 640..704;
const ENGLISH: core::ops::Range<usize> = 704..800;
const POLISH: core::ops::Range<usize> = 800..896;
pub const MAX_ENTRIES: usize = 1024;
/// An index without a new package is signed again this often. Until it expires,
/// whoever controls the server can go on serving it and hide a newer one.
pub const MAX_VALIDITY_SECONDS: u64 = 90 * 24 * 60 * 60;

#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    bytes: &'a [u8],
    domain: Domain,
}
const fn entry_bytes(domain: Domain) -> usize {
    match domain {
        Domain::Driver => DRIVER_ENTRY_BYTES,
        _ => ENTRY_BYTES,
    }
}
impl<'a> Entry<'a> {
    pub fn publisher(&self) -> [u8; 32] {
        self.bytes[..32].try_into().unwrap()
    }
    pub fn id(&self) -> &'a str {
        text(&self.bytes[32..160]).unwrap()
    }
    pub fn release(&self) -> u64 {
        u64_at(self.bytes, 160)
    }
    pub fn package_bytes(&self) -> u64 {
        u64_at(self.bytes, 168)
    }
    pub fn sha256(&self) -> [u8; 32] {
        self.bytes[176..208].try_into().unwrap()
    }
    pub fn url(&self) -> &'a str {
        text(&self.bytes[216..512]).unwrap()
    }
    /// The name and the version label are those of the package.
    pub fn name(&self) -> &'a str {
        text(&self.bytes[NAME]).unwrap()
    }
    pub fn version(&self) -> &'a str {
        text(&self.bytes[VERSION]).unwrap()
    }
    /// One line about it from whoever has signed the index: in English, and in
    /// Polish where there is one.
    pub fn description(&self, polish: bool) -> &'a str {
        let polish = text(&self.bytes[POLISH]).ok().filter(|_| polish);
        polish.unwrap_or_else(|| text(&self.bytes[ENGLISH]).unwrap())
    }
    /// Which devices the driver is for, where this is one.
    pub fn driver(&self) -> Option<driver::Listed<'a>> {
        driver::Listed::parse(self.bytes.get(ENTRY_BYTES..)?).ok()
    }
    pub fn bind(&self, package: &VerifiedPackage<'_>) -> Result<(), Error> {
        self.fits(
            package.manifest(),
            package.publisher(),
            package.length(),
            package.sha256(),
        )
    }
    /// The same for a package that was read and verified in pieces.
    pub fn bind_streamed(&self, package: &VerifiedManifest) -> Result<(), Error> {
        self.fits(
            &package.manifest(),
            package.publisher(),
            package.length(),
            package.sha256(),
        )
    }
    fn fits(
        &self,
        manifest: &Manifest<'_>,
        publisher: [u8; 32],
        length: u64,
        sha256: [u8; 32],
    ) -> Result<(), Error> {
        let profile = manifest.compatibility().profile();
        if self.domain != manifest.domain()
            || self.publisher() != publisher
            || self.id() != manifest.id()
            || self.release() != manifest.release()
            || self.package_bytes() != length
            || self.sha256() != sha256
            || self.name() != manifest.name()
            || self.version() != manifest.version()
            || u16_at(self.bytes, 208) != profile.architecture
            || u16_at(self.bytes, 210) != profile.process_abi.major
            || u16_at(self.bytes, 212) != profile.process_abi.minor
        {
            return Err(Error::Binding);
        }
        if let Some(listed) = self.driver() {
            if !listed.agrees(manifest)? {
                return Err(Error::Binding);
            }
        }
        Ok(())
    }
}
pub struct RepositoryState<'a> {
    pub id: &'a str,
    pub sequence: u64,
    pub digest: [u8; 32],
}
#[derive(Debug)]
pub struct Index<'a> {
    bytes: &'a [u8],
    domain: Domain,
    payload: &'a [u8],
}
impl<'a> Index<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        Self::parse_for(bytes, Domain::Application)
    }
    pub fn parse_for(bytes: &'a [u8], domain: Domain) -> Result<Self, Error> {
        let signature = signature_domain(domain)?;
        Envelope::parse(
            bytes.get(..HEADER_BYTES).ok_or(Error::Length)?,
            bytes.len() as u64,
            signature,
        )?;
        let payload = bytes.get(HEADER_BYTES..).ok_or(Error::Length)?;
        if payload.len() < PREFIX_BYTES {
            return Err(Error::Length);
        }
        if !identifier(text(&payload[..128])?) || u64_at(payload, 128) == 0 {
            return Err(Error::Repository);
        }
        let count = u32_at(payload, 152) as usize;
        if count > MAX_ENTRIES {
            return Err(Error::Limit);
        }
        let entry_bytes = entry_bytes(domain);
        if payload.len() != PREFIX_BYTES + count * entry_bytes {
            return Err(Error::Length);
        }
        zero(&payload[156..160])?;
        let issued = u64_at(payload, 136);
        let expires = u64_at(payload, 144);
        if issued == 0 || expires <= issued || expires - issued > MAX_VALIDITY_SECONDS {
            return Err(Error::Time);
        }
        let mut previous: Option<&[u8]> = None;
        for record in payload[PREFIX_BYTES..].chunks_exact(entry_bytes) {
            let id = text(&record[32..160])?;
            if !identifier(id)
                || application::reserved_identity(id)
                || record[..32].iter().all(|&b| b == 0)
            {
                return Err(Error::Identity);
            }
            if previous.is_some_and(|p| p >= &record[..160]) {
                return Err(Error::Identity);
            }
            previous = Some(&record[..160]);
            if u64_at(record, 160) == 0
                || !(HEADER_BYTES as u64 + 1..=MAX_PACKAGE_BYTES).contains(&u64_at(record, 168))
                || u16_at(record, 208) == 0
                || u16_at(record, 210) == 0
            {
                return Err(Error::Manifest);
            }
            zero(&record[214..216])?;
            if !https_url(text(&record[216..512])?) {
                return Err(Error::Url);
            }
            for label in [NAME, VERSION, ENGLISH] {
                text(&record[label])?;
            }
            if record[POLISH].iter().any(|&b| b != 0) {
                text(&record[POLISH])?;
            }
            if domain == Domain::Driver {
                driver::Listed::parse(&record[ENTRY_BYTES..])?;
            }
        }
        Ok(Self {
            bytes,
            payload,
            domain,
        })
    }
    pub fn id(&self) -> &'a str {
        text(&self.payload[..128]).unwrap()
    }
    pub fn sequence(&self) -> u64 {
        u64_at(self.payload, 128)
    }
    pub fn entries(&self) -> impl ExactSizeIterator<Item = Entry<'a>> + '_ {
        self.payload[PREFIX_BYTES..]
            .chunks_exact(entry_bytes(self.domain))
            .map(|bytes| Entry {
                bytes,
                domain: self.domain,
            })
    }
    pub fn entry(&self, at: usize) -> Option<Entry<'a>> {
        let length = entry_bytes(self.domain);
        let start = PREFIX_BYTES + at.checked_mul(length)?;
        Some(Entry {
            bytes: self.payload.get(start..start + length)?,
            domain: self.domain,
        })
    }
    /// Returned checkpoint MUST be committed durably before any entry is used.
    /// `now` must come from the trusted clock, never the downloaded index.
    pub fn verify(
        &self,
        policy: &TrustPolicy<'_>,
        now: Option<u64>,
        state: &RepositoryState<'_>,
    ) -> Result<[u8; 32], Error> {
        let hash = verify_bytes(self.bytes, signature_domain(self.domain)?, policy)?;
        let now = now.ok_or(Error::Time)?;
        if now < u64_at(self.payload, 136) || now >= u64_at(self.payload, 144) {
            return Err(Error::Time);
        }
        if state.id != self.id() {
            return Err(Error::Repository);
        }
        if self.sequence() < state.sequence {
            return Err(Error::Rollback);
        }
        if self.sequence() == state.sequence && hash != state.digest {
            return Err(Error::Equivocation);
        }
        Ok(hash)
    }
}
/// Deliberately narrow v1 URL grammar: HTTPS/443, DNS hostname and an ASCII
/// path. No credentials, redirects, IP literals, escapes, queries or fragments.
/// The network broker still applies destination/DNS policy at connection time.
pub fn https_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let Some((host, path)) = rest.split_once('/') else {
        return false;
    };
    if host.len() > 253 || host.is_empty() || path.is_empty() {
        return false;
    }
    if !host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && label
                .as_bytes()
                .last()
                .is_some_and(u8::is_ascii_alphanumeric)
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    }) {
        return false;
    }
    if host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return false;
    }
    path.split('/').all(|part| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    })
}

/// The name of the server and the path, without the first slash.
pub fn address(url: &str) -> Option<(&str, &str)> {
    https_url(url)
        .then(|| url.strip_prefix("https://")?.split_once('/'))
        .flatten()
}

/// Package domains and repository signature domains are deliberately distinct.
pub fn signature_domain(domain: Domain) -> Result<Domain, Error> {
    match domain {
        Domain::Application => Ok(Domain::Repository),
        Domain::Driver => Ok(Domain::DriverRepository),
        _ => Err(Error::Policy),
    }
}
pub mod sources;
