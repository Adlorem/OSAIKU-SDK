//! The cryptography that rustls uses: TLS 1.3 with one key exchange, one cipher
//! and ECDSA certificates, from libraries written in Rust alone.
use alloc::{boxed::Box, sync::Arc, vec};
use chacha20poly1305::{AeadInPlace, ChaCha20Poly1305, KeyInit, Tag as AeadTag};
use hmac::Mac;
use rustls::{
    crypto::{
        cipher::{
            make_tls13_aad, AeadKey, InboundOpaqueMessage, InboundPlainMessage, Iv,
            MessageDecrypter, MessageEncrypter, Nonce, OutboundOpaqueMessage, OutboundPlainMessage,
            PrefixedPayload, Tls13AeadAlgorithm, UnsupportedOperationError,
        },
        hash, hmac as tls_hmac,
        tls13::HkdfUsingHmac,
        ActiveKeyExchange, CipherSuiteCommon, CryptoProvider, GetRandomFailed, KeyProvider,
        SecureRandom, SharedSecret, SupportedKxGroup, WebPkiSupportedAlgorithms,
    },
    pki_types::{
        alg_id, AlgorithmIdentifier, InvalidSignature, PrivateKeyDer,
        SignatureVerificationAlgorithm,
    },
    sign::SigningKey,
    CipherSuite, ConnectionTrafficSecrets, ContentType, Error, NamedGroup, PeerMisbehaved,
    ProtocolVersion, SignatureScheme, SupportedCipherSuite, Tls13CipherSuite,
};
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};

const TAG: usize = 16;

pub(crate) fn provider() -> CryptoProvider {
    CryptoProvider {
        cipher_suites: vec![SupportedCipherSuite::Tls13(&SUITE)],
        kx_groups: vec![&Exchange],
        signature_verification_algorithms: WebPkiSupportedAlgorithms {
            all: &[&Ecdsa::P256, &Ecdsa::P384],
            mapping: &[
                (SignatureScheme::ECDSA_NISTP256_SHA256, &[&Ecdsa::P256]),
                (SignatureScheme::ECDSA_NISTP384_SHA384, &[&Ecdsa::P384]),
            ],
        },
        secure_random: &Processor,
        key_provider: &NoKeys,
    }
}

static SUITE: Tls13CipherSuite = Tls13CipherSuite {
    common: CipherSuiteCommon {
        suite: CipherSuite::TLS13_CHACHA20_POLY1305_SHA256,
        hash_provider: &Sha,
        confidentiality_limit: u64::MAX,
    },
    hkdf_provider: &HkdfUsingHmac(&Sha),
    aead_alg: &ChaCha,
    quic: None,
};

struct Sha;
struct Hashing(Sha256);
impl hash::Hash for Sha {
    fn start(&self) -> Box<dyn hash::Context> {
        Box::new(Hashing(Sha256::new()))
    }
    fn hash(&self, data: &[u8]) -> hash::Output {
        hash::Output::new(&Sha256::digest(data))
    }
    fn output_len(&self) -> usize {
        32
    }
    fn algorithm(&self) -> hash::HashAlgorithm {
        hash::HashAlgorithm::SHA256
    }
}
impl hash::Context for Hashing {
    fn fork_finish(&self) -> hash::Output {
        hash::Output::new(&self.0.clone().finalize())
    }
    fn fork(&self) -> Box<dyn hash::Context> {
        Box::new(Hashing(self.0.clone()))
    }
    fn finish(self: Box<Self>) -> hash::Output {
        hash::Output::new(&self.0.finalize())
    }
    fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }
}

struct Keyed(hmac::Hmac<Sha256>);
impl tls_hmac::Hmac for Sha {
    fn with_key(&self, key: &[u8]) -> Box<dyn tls_hmac::Key> {
        // HMAC takes a key of any length, so this cannot fail.
        Box::new(Keyed(
            <hmac::Hmac<Sha256> as Mac>::new_from_slice(key).unwrap(),
        ))
    }
    fn hash_output_len(&self) -> usize {
        32
    }
}
impl tls_hmac::Key for Keyed {
    fn sign_concat(&self, first: &[u8], middle: &[&[u8]], last: &[u8]) -> tls_hmac::Tag {
        let mut mac = self.0.clone();
        mac.update(first);
        for part in middle {
            mac.update(part);
        }
        mac.update(last);
        tls_hmac::Tag::new(&mac.finalize().into_bytes())
    }
    fn tag_len(&self) -> usize {
        32
    }
}

struct ChaCha;
struct Cipher {
    key: ChaCha20Poly1305,
    iv: Iv,
}
impl Cipher {
    fn new(key: AeadKey, iv: Iv) -> Box<Self> {
        // rustls hands over exactly `key_len` bytes.
        let key = ChaCha20Poly1305::new_from_slice(key.as_ref()).unwrap();
        Box::new(Self { key, iv })
    }
    fn nonce(&self, sequence: u64) -> chacha20poly1305::Nonce {
        Nonce::new(&self.iv, sequence).0.into()
    }
}
impl Tls13AeadAlgorithm for ChaCha {
    fn encrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageEncrypter> {
        Cipher::new(key, iv)
    }
    fn decrypter(&self, key: AeadKey, iv: Iv) -> Box<dyn MessageDecrypter> {
        Cipher::new(key, iv)
    }
    fn key_len(&self) -> usize {
        32
    }
    fn extract_keys(
        &self,
        _: AeadKey,
        _: Iv,
    ) -> Result<ConnectionTrafficSecrets, UnsupportedOperationError> {
        Err(UnsupportedOperationError)
    }
}
impl MessageEncrypter for Cipher {
    fn encrypt(
        &mut self,
        message: OutboundPlainMessage<'_>,
        sequence: u64,
    ) -> Result<OutboundOpaqueMessage, Error> {
        let total = self.encrypted_payload_len(message.payload.len());
        let mut payload = PrefixedPayload::with_capacity(total);
        payload.extend_from_chunks(&message.payload);
        payload.extend_from_slice(&message.typ.to_array());
        let tag = self
            .key
            .encrypt_in_place_detached(
                &self.nonce(sequence),
                &make_tls13_aad(total),
                payload.as_mut(),
            )
            .map_err(|_| Error::EncryptError)?;
        payload.extend_from_slice(&tag);
        Ok(OutboundOpaqueMessage::new(
            ContentType::ApplicationData,
            // The outer record of TLS 1.3 names the older version.
            ProtocolVersion::TLSv1_2,
            payload,
        ))
    }
    fn encrypted_payload_len(&self, payload: usize) -> usize {
        payload + 1 + TAG
    }
}
impl MessageDecrypter for Cipher {
    fn decrypt<'a>(
        &mut self,
        mut message: InboundOpaqueMessage<'a>,
        sequence: u64,
    ) -> Result<InboundPlainMessage<'a>, Error> {
        let total = message.payload.len();
        let plain = total.checked_sub(TAG).ok_or(Error::DecryptError)?;
        let (data, tag) = message.payload.split_at_mut(plain);
        self.key
            .decrypt_in_place_detached(
                &self.nonce(sequence),
                &make_tls13_aad(total),
                data,
                AeadTag::from_slice(tag),
            )
            .map_err(|_| Error::DecryptError)?;
        message.payload.truncate(plain);
        message.into_tls13_unpadded_message()
    }
}

#[derive(Debug)]
struct Exchange;
struct Started {
    secret: StaticSecret,
    public: PublicKey,
}
impl SupportedKxGroup for Exchange {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        let mut bytes = [0; 32];
        Processor.fill(&mut bytes)?;
        let secret = StaticSecret::from(bytes);
        let public = PublicKey::from(&secret);
        Ok(Box::new(Started { secret, public }))
    }
    fn name(&self) -> NamedGroup {
        NamedGroup::X25519
    }
}
impl ActiveKeyExchange for Started {
    fn complete(self: Box<Self>, peer: &[u8]) -> Result<SharedSecret, Error> {
        let peer: [u8; 32] = peer
            .try_into()
            .map_err(|_| PeerMisbehaved::InvalidKeyShare)?;
        let shared = self.secret.diffie_hellman(&PublicKey::from(peer));
        if !shared.was_contributory() {
            return Err(PeerMisbehaved::InvalidKeyShare.into());
        }
        Ok(SharedSecret::from(&shared.as_bytes()[..]))
    }
    fn pub_key(&self) -> &[u8] {
        self.public.as_bytes()
    }
    fn group(&self) -> NamedGroup {
        NamedGroup::X25519
    }
}

/// Each curve with the digest that belongs to it.
#[derive(Debug)]
enum Ecdsa {
    P256,
    P384,
}
impl SignatureVerificationAlgorithm for Ecdsa {
    fn verify_signature(
        &self,
        key: &[u8],
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), InvalidSignature> {
        match self {
            Self::P256 => {
                use p256::ecdsa::{signature::Verifier, DerSignature, VerifyingKey};
                let signature = DerSignature::try_from(signature).map_err(|_| InvalidSignature)?;
                VerifyingKey::from_sec1_bytes(key)
                    .and_then(|key| key.verify(message, &signature))
                    .map_err(|_| InvalidSignature)
            }
            Self::P384 => {
                use p384::ecdsa::{signature::Verifier, DerSignature, VerifyingKey};
                let signature = DerSignature::try_from(signature).map_err(|_| InvalidSignature)?;
                VerifyingKey::from_sec1_bytes(key)
                    .and_then(|key| key.verify(message, &signature))
                    .map_err(|_| InvalidSignature)
            }
        }
    }
    fn public_key_alg_id(&self) -> AlgorithmIdentifier {
        match self {
            Self::P256 => alg_id::ECDSA_P256,
            Self::P384 => alg_id::ECDSA_P384,
        }
    }
    fn signature_alg_id(&self) -> AlgorithmIdentifier {
        match self {
            Self::P256 => alg_id::ECDSA_SHA256,
            Self::P384 => alg_id::ECDSA_SHA384,
        }
    }
}

/// The processor's own generator. Without it there is no connection.
#[derive(Debug)]
struct Processor;
impl SecureRandom for Processor {
    fn fill(&self, out: &mut [u8]) -> Result<(), GetRandomFailed> {
        use core::arch::x86_64::{__cpuid, _rdrand64_step};
        if __cpuid(1).ecx & (1 << 30) == 0 {
            return Err(GetRandomFailed);
        }
        for chunk in out.chunks_mut(8) {
            let mut word = 0;
            if !(0..16).any(|_| unsafe { _rdrand64_step(&mut word) } == 1) {
                return Err(GetRandomFailed);
            }
            chunk.copy_from_slice(&word.to_ne_bytes()[..chunk.len()]);
        }
        Ok(())
    }
}

/// A download never proves who asks for it.
#[derive(Debug)]
struct NoKeys;
impl KeyProvider for NoKeys {
    fn load_private_key(&self, _: PrivateKeyDer<'static>) -> Result<Arc<dyn SigningKey>, Error> {
        Err(Error::General("client keys are not supported".into()))
    }
}
