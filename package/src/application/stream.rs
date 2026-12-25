//! Same canonical manifest/component rules as Package, with bounded memory.
//! The constructor authenticates and consumes metadata; push accepts only the
//! remaining bytes, in order. Any failure poisons the verifier permanently.
use super::*;

pub struct Verifier {
    domain: Domain,
    metadata: [u8; MAX_METADATA_BYTES],
    metadata_len: usize,
    total: u64,
    position: u64,
    component: usize,
    hash: Sha256,
    prefix: [u8; crate::native_library::HEADER],
    prefix_len: usize,
    content: ContentVerifier,
    failed: bool,
    publisher: [u8; 32],
}
impl Verifier {
    pub fn new(
        header: &[u8],
        metadata: &[u8],
        total: u64,
        policy: &TrustPolicy<'_>,
    ) -> Result<Self, Error> {
        Self::new_for(header, metadata, total, policy, Domain::Application)
    }
    pub fn new_for(
        header: &[u8],
        metadata: &[u8],
        total: u64,
        policy: &TrustPolicy<'_>,
        domain: Domain,
    ) -> Result<Self, Error> {
        let manifest = Manifest::parse_for(metadata, total, domain)?;
        if domain == Domain::Driver {
            crate::driver::authorize(
                policy,
                Envelope::parse(header, total, domain)?.key_id(),
                Envelope::parse(header, total, domain)?.epoch(),
                &manifest,
            )?;
        }
        let mut content = Envelope::parse(header, total, domain)?.begin(policy)?;
        content.push(metadata)?;
        let mut owned = [0; MAX_METADATA_BYTES];
        owned[..metadata.len()].copy_from_slice(metadata);
        Ok(Self {
            domain,
            metadata: owned,
            metadata_len: metadata.len(),
            total,
            position: (HEADER_BYTES + metadata.len()) as u64,
            component: 0,
            hash: Sha256::new(),
            prefix: [0; crate::native_library::HEADER],
            prefix_len: 0,
            content,
            failed: false,
            publisher: Envelope::parse(header, total, domain)?.key_id(),
        })
    }
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        let result = self.push_inner(bytes);
        self.failed = result.is_err();
        result
    }
    fn push_inner(&mut self, mut bytes: &[u8]) -> Result<(), Error> {
        self.content.push(bytes)?;
        let manifest =
            Manifest::parse_for(&self.metadata[..self.metadata_len], self.total, self.domain)?;
        while !bytes.is_empty() {
            let c = manifest
                .components()
                .nth(self.component)
                .ok_or(Error::Length)?;
            if self.position < c.offset() {
                let n = bytes.len().min((c.offset() - self.position) as usize);
                zero(&bytes[..n])?;
                self.position += n as u64;
                bytes = &bytes[n..];
                continue;
            }
            let n = bytes
                .len()
                .min((c.offset() + c.length() - self.position) as usize);
            self.hash.update(&bytes[..n]);
            let prefix = n.min(self.prefix.len() - self.prefix_len);
            self.prefix[self.prefix_len..self.prefix_len + prefix]
                .copy_from_slice(&bytes[..prefix]);
            self.prefix_len += prefix;
            self.position += n as u64;
            bytes = &bytes[n..];
            if self.position == c.offset() + c.length() {
                if <[u8; 32]>::from(self.hash.clone().finalize()) != c.sha256() {
                    return Err(Error::Digest);
                }
                match c.kind() {
                    1 | 4 | 5 => elf_header(&self.prefix[..self.prefix_len])?,
                    crate::native_library::KIND => {
                        crate::native_library::layout(&self.prefix[..self.prefix_len], c.length())?;
                    }
                    3 => icon_prefix(&self.prefix[..self.prefix_len], c.length())?,
                    _ => {}
                }
                self.component += 1;
                self.hash = Sha256::new();
                self.prefix_len = 0;
            }
        }
        Ok(())
    }
    pub fn finish(self) -> Result<[u8; 32], Error> {
        Ok(self.finish_verified()?.sha256())
    }
    /// Proof of the complete streamed package, including every component.
    /// Metadata alone, a signed header or an incomplete stream cannot create it.
    pub fn finish_verified(self) -> Result<VerifiedManifest, Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        if self.position != self.total {
            return Err(Error::Incomplete);
        }
        let digest = self.content.finish()?;
        Ok(VerifiedManifest {
            domain: self.domain,
            metadata: self.metadata,
            metadata_len: self.metadata_len,
            total: self.total,
            publisher: self.publisher,
            digest,
        })
    }
}

/// Reads a package again that `Verifier` accepted before, when it was
/// installed. The same bytes have the same components, zero padding and signed
/// payload, so one hash over the whole package replaces the three. The trust in
/// its publisher can have changed since, so the signature is checked again.
/// `H` is a SHA-256: the system brings one that uses its processor better.
pub struct Recheck<H> {
    /// Handed out only by `finish`, when every byte has passed.
    proof: VerifiedManifest,
    hash: H,
    remaining: u64,
    failed: bool,
}
impl<H: Digest> Recheck<H> {
    /// `installed` is what `Verifier` returned for this package, kept where
    /// only the system can write.
    pub fn begin(
        header: &[u8],
        metadata: &[u8],
        total: u64,
        policy: &TrustPolicy<'_>,
        domain: Domain,
        installed: [u8; 32],
    ) -> Result<Self, Error> {
        let manifest = Manifest::parse_for(metadata, total, domain)?;
        let envelope = Envelope::parse(header, total, domain)?;
        if domain == Domain::Driver {
            crate::driver::authorize(policy, envelope.key_id(), envelope.epoch(), &manifest)?;
        }
        envelope.authenticate(policy)?;
        let mut hash = H::new();
        hash.update(header);
        hash.update(metadata);
        let mut owned = [0; MAX_METADATA_BYTES];
        owned[..metadata.len()].copy_from_slice(metadata);
        Ok(Self {
            remaining: envelope.payload_bytes() - metadata.len() as u64,
            proof: VerifiedManifest {
                domain,
                metadata: owned,
                metadata_len: metadata.len(),
                total,
                publisher: envelope.key_id(),
                digest: installed,
            },
            hash,
            failed: false,
        })
    }
    /// What the package says of itself, to prepare for it while its bytes are
    /// still being read. Nothing of it may run or be granted before `finish`.
    pub fn manifest(&self) -> Manifest<'_> {
        self.proof.manifest()
    }
    /// The bytes behind the metadata, in their order.
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        if bytes.is_empty() || bytes.len() > CHUNK_BYTES || bytes.len() as u64 > self.remaining {
            self.failed = true;
            return Err(Error::Chunk);
        }
        self.hash.update(bytes);
        self.remaining -= bytes.len() as u64;
        Ok(())
    }
    pub fn finish(self) -> Result<VerifiedManifest, Error> {
        if self.failed {
            return Err(Error::Failed);
        }
        if self.remaining != 0 {
            return Err(Error::Incomplete);
        }
        if self.hash.finalize().as_slice() != self.proof.digest {
            return Err(Error::Digest);
        }
        Ok(self.proof)
    }
}

/// Authenticated metadata retained without keeping the complete package in RAM.
/// This proves package verification, not approval or continued storage ownership.
#[derive(Clone)]
pub struct VerifiedManifest {
    domain: Domain,
    metadata: [u8; MAX_METADATA_BYTES],
    metadata_len: usize,
    total: u64,
    publisher: [u8; 32],
    digest: [u8; 32],
}
impl VerifiedManifest {
    /// An independent publisher signature binds the original package digest,
    /// its exact metadata and its executable block hashes. Only the ordinary
    /// application domain can authorize this alternative to a local full scan.
    pub(crate) fn from_image_index(
        metadata: &[u8],
        total: u64,
        whole: [u8; 32],
        index: &[u8],
        policy: &TrustPolicy<'_>,
    ) -> Result<Self, Error> {
        const DOMAIN: &[u8] = b"OSAIKU/application-image-index/v1\0";
        let env = Envelope::parse(&metadata[..HEADER_BYTES], total, Domain::Application)?;
        env.authenticate(policy)?;
        let (signature, hashes) = index.split_at_checked(64).ok_or(Error::Length)?;
        let mut binding = Sha256::new();
        binding.update(DOMAIN);
        binding.update(whole);
        binding.update(digest(metadata));
        binding.update(digest(hashes));
        let mut message = [0; DOMAIN.len() + 32];
        message[..DOMAIN.len()].copy_from_slice(DOMAIN);
        message[DOMAIN.len()..].copy_from_slice(&binding.finalize());
        policy
            .key(&env.key_id(), Domain::Application, env.epoch())?
            .verify_strict(
                &message,
                &Signature::from_bytes(signature.try_into().unwrap()),
            )
            .map_err(|_| Error::Signature)?;
        let manifest = &metadata[HEADER_BYTES..];
        Manifest::parse(manifest, total)?;
        let mut owned = [0; MAX_METADATA_BYTES];
        owned[..manifest.len()].copy_from_slice(manifest);
        Ok(Self {
            domain: Domain::Application,
            metadata: owned,
            metadata_len: manifest.len(),
            total,
            publisher: env.key_id(),
            digest: whole,
        })
    }

    pub fn manifest(&self) -> Manifest<'_> {
        Manifest::parse_for(&self.metadata[..self.metadata_len], self.total, self.domain)
            .expect("verified manifest")
    }
    pub fn publisher(&self) -> [u8; 32] {
        self.publisher
    }
    pub fn sha256(&self) -> [u8; 32] {
        self.digest
    }
    pub fn length(&self) -> u64 {
        self.total
    }
}
