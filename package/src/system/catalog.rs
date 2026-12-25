//! Ordinary signed applications in the authenticated base. The bank catalog
//! is followed by its bodies. The installer catalog refers to APPS.PKG.
use crate::*;
pub const BANK_ROLE: u32 = 27;
pub const ROLE: u32 = 32;
pub const MAX_ENTRIES: usize = 32;
pub const HEADER: usize = 64;
pub const RECORD: usize = 64;
pub const IMAGE_BLOCK_BYTES: usize = 32 * 1024;
pub const MAX_METADATA: usize = HEADER
    + MAX_ENTRIES * (RECORD + HEADER_BYTES + application::MAX_METADATA_BYTES + 7 + 64 + 32)
    + MAX_PACKAGE_BYTES as usize / IMAGE_BLOCK_BYTES * 32;
/// A single immutable base entry, already bound to the verified release.
/// Neither a package name nor this container confers a service identity.
pub struct Bank<'a> {
    pub catalog: Catalog<'a>,
    pub bodies: &'a [u8],
}
impl<'a> Bank<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER {
            return Err(Error::Length);
        }
        let split = usize::try_from(u64_at(bytes, 24)).map_err(|_| Error::Length)?;
        let (metadata, bodies) = bytes.split_at_checked(split).ok_or(Error::Length)?;
        let catalog = Catalog::parse(metadata)?;
        if catalog.bundle_bytes() != bodies.len() as u64 {
            return Err(Error::Length);
        }
        if catalog.bundle_digest() != digest(bodies) {
            return Err(Error::Digest);
        }
        Ok(Self { catalog, bodies })
    }
}

pub struct Catalog<'a> {
    bytes: &'a [u8],
}
#[derive(Clone, Copy)]
pub struct Entry<'a> {
    record: &'a [u8],
    metadata: &'a [u8],
    index: &'a [u8],
}
impl<'a> Catalog<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() < HEADER || bytes.len() > MAX_METADATA {
            return Err(Error::Length);
        }
        if &bytes[..8] != b"OSACAT01" || u32_at(bytes, 8) != 1 {
            return Err(Error::Format);
        }
        let count = u32_at(bytes, 12) as usize;
        if count > MAX_ENTRIES {
            return Err(Error::Limit);
        }
        if !(1..=MAX_PACKAGE_BYTES).contains(&u64_at(bytes, 16))
            || u64_at(bytes, 24) != bytes.len() as u64
            || bytes[32..64] == [0; 32]
        {
            return Err(Error::Length);
        }
        let mut at = HEADER + count * RECORD;
        if at > bytes.len() {
            return Err(Error::Length);
        }
        let mut body_end = 0;
        for index in 0..count {
            let r = &bytes[HEADER + index * RECORD..HEADER + (index + 1) * RECORD];
            let offset = u64_at(r, 0);
            let length = u64_at(r, 8);
            let metadata_at = u32_at(r, 48) as usize;
            let metadata_len = u32_at(r, 52) as usize;
            if offset != (body_end + 7) & !7
                || length <= HEADER_BYTES as u64
                || length > MAX_PACKAGE_BYTES
                || r[16..48] == [0; 32]
                || metadata_at != at
                || !(HEADER_BYTES + application::MANIFEST_BYTES
                    ..=HEADER_BYTES + application::MAX_METADATA_BYTES)
                    .contains(&metadata_len)
            {
                return Err(Error::Layout);
            }
            body_end = offset
                .checked_add(length)
                .filter(|v| *v <= u64_at(bytes, 16))
                .ok_or(Error::Length)?;
            let end = at
                .checked_add(metadata_len)
                .filter(|v| *v <= bytes.len())
                .ok_or(Error::Length)?;
            let metadata = &bytes[at..end];
            Envelope::parse(&metadata[..HEADER_BYTES], length, Domain::Application)?;
            let manifest = application::Manifest::parse(&metadata[HEADER_BYTES..], length)?;
            let index_at = u32_at(r, 56) as usize;
            let index_len = u32_at(r, 60) as usize;
            at = end;
            if index_len == 0 {
                zero(&r[56..64])?;
            } else {
                let elf = manifest.components().next().ok_or(Error::Manifest)?;
                let blocks = elf.length().div_ceil(IMAGE_BLOCK_BYTES as u64) as usize;
                if index_at != end || index_len != 64 + blocks * 32 {
                    return Err(Error::Layout);
                }
                at = end
                    .checked_add(index_len)
                    .filter(|&v| v <= bytes.len())
                    .ok_or(Error::Length)?;
            }
            // Duplicate publisher/id pairs are ambiguous even when releases differ.
            for old in (Self { bytes }).entries().take(index) {
                let old_manifest = old.manifest()?;
                if old_manifest.id() == manifest.id() && old.metadata[32..64] == metadata[32..64] {
                    return Err(Error::Identity);
                }
            }
        }
        if at != bytes.len() || body_end != if count == 0 { 0 } else { u64_at(bytes, 16) } {
            return Err(Error::Length);
        }
        if count == 0 && u64_at(bytes, 16) != 1 {
            return Err(Error::Length);
        }
        Ok(Self { bytes })
    }
    pub fn bundle_bytes(&self) -> u64 {
        u64_at(self.bytes, 16)
    }
    pub fn bundle_digest(&self) -> [u8; 32] {
        self.bytes[32..64].try_into().unwrap()
    }
    pub fn entries(&self) -> impl Iterator<Item = Entry<'a>> + '_ {
        self.bytes[HEADER..HEADER + u32_at(self.bytes, 12) as usize * RECORD]
            .chunks_exact(RECORD)
            .map(|record| {
                let at = u32_at(record, 48) as usize;
                let len = u32_at(record, 52) as usize;
                let index_at = u32_at(record, 56) as usize;
                let index_len = u32_at(record, 60) as usize;
                Entry {
                    record,
                    metadata: &self.bytes[at..at + len],
                    index: &self.bytes[index_at..index_at + index_len],
                }
            })
    }
}
impl<'a> Entry<'a> {
    pub fn offset(&self) -> u64 {
        u64_at(self.record, 0)
    }
    pub fn length(&self) -> u64 {
        u64_at(self.record, 8)
    }
    pub fn digest(&self) -> [u8; 32] {
        self.record[16..48].try_into().unwrap()
    }
    pub fn metadata(&self) -> &'a [u8] {
        self.metadata
    }
    pub fn manifest(&self) -> Result<application::Manifest<'a>, Error> {
        application::Manifest::parse(&self.metadata[HEADER_BYTES..], self.length())
    }
    pub fn authenticate_image(
        &self,
        policy: &TrustPolicy<'_>,
    ) -> Result<Option<(application::stream::VerifiedManifest, ImageIndex<'a>)>, Error> {
        if self.index.is_empty() {
            return Ok(None);
        }
        let proof = application::stream::VerifiedManifest::from_image_index(
            self.metadata,
            self.length(),
            self.digest(),
            self.index,
            policy,
        )?;
        let length = self
            .manifest()?
            .components()
            .next()
            .ok_or(Error::Manifest)?
            .length();
        Ok(Some((
            proof,
            ImageIndex {
                length,
                hashes: &self.index[64..],
            },
        )))
    }

    /// Host release admission validates the index against the complete,
    /// independently signed ordinary package before distributing it.
    pub fn verify_indexed_body(&self, body: &[u8], policy: &TrustPolicy<'_>) -> Result<(), Error> {
        let Some((proof, index)) = self.authenticate_image(policy)? else {
            return Ok(());
        };
        let package = application::Package::parse(body)?.verify(policy)?;
        if package.sha256() != proof.sha256() || !body.starts_with(self.metadata) {
            return Err(Error::Digest);
        }
        let elf = self
            .manifest()?
            .components()
            .next()
            .ok_or(Error::Manifest)?;
        let bytes = body
            .get(elf.offset() as usize..(elf.offset() + elf.length()) as usize)
            .ok_or(Error::Length)?;
        for (i, block) in bytes.chunks(IMAGE_BLOCK_BYTES).enumerate() {
            index.verify_block((i * IMAGE_BLOCK_BYTES) as u64, block)?;
        }
        Ok(())
    }
}

/// A checked executable view from the immutable publisher-signed block table.
#[derive(Clone, Copy)]
pub struct ImageIndex<'a> {
    length: u64,
    hashes: &'a [u8],
}
impl<'a> ImageIndex<'a> {
    fn block_hash(self, start: u64) -> Result<&'a [u8; 32], Error> {
        let block = usize::try_from(start / IMAGE_BLOCK_BYTES as u64).map_err(|_| Error::Length)?;
        self.hashes
            .get(block.checked_mul(32).ok_or(Error::Length)?..)
            .and_then(|tail| tail.first_chunk::<32>())
            .ok_or(Error::Length)
    }

    pub fn length(self) -> u64 {
        self.length
    }

    pub fn verify_block(self, start: u64, bytes: &[u8]) -> Result<(), Error> {
        if start % IMAGE_BLOCK_BYTES as u64 != 0
            || start >= self.length
            || bytes.len() as u64 != (self.length - start).min(IMAGE_BLOCK_BYTES as u64)
        {
            return Err(Error::Length);
        }
        if &digest(bytes) != self.block_hash(start)? {
            return Err(Error::Digest);
        }
        Ok(())
    }
}

/// Reuse verified bytes only while their complete digest matches the target.
pub struct ImageBlockCache {
    bytes: [u8; IMAGE_BLOCK_BYTES],
    valid: Option<[u8; 32]>,
}
impl ImageBlockCache {
    pub fn new() -> Self {
        Self {
            bytes: [0; IMAGE_BLOCK_BYTES],
            valid: None,
        }
    }

    pub fn scratch(&mut self) -> &mut [u8; IMAGE_BLOCK_BYTES] {
        self.valid = None;
        &mut self.bytes
    }

    pub fn read(
        &mut self,
        index: ImageIndex<'_>,
        mut offset: u64,
        mut out: &mut [u8],
        mut fetch: impl FnMut(u64, &mut [u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        if offset
            .checked_add(out.len() as u64)
            .is_none_or(|end| end > index.length)
        {
            return Err(Error::Length);
        }
        while !out.is_empty() {
            let start = offset & !(IMAGE_BLOCK_BYTES as u64 - 1);
            let length = (index.length - start).min(IMAGE_BLOCK_BYTES as u64) as usize;
            let hash = *index.block_hash(start)?;
            if self.valid != Some(hash) {
                self.valid = None;
                fetch(start, &mut self.bytes[..length])?;
                index.verify_block(start, &self.bytes[..length])?;
                self.valid = Some(hash);
            }
            let skip = (offset - start) as usize;
            let count = out.len().min(length - skip);
            out[..count].copy_from_slice(&self.bytes[skip..skip + count]);
            out = &mut out[count..];
            offset += count as u64;
        }
        Ok(())
    }
}
