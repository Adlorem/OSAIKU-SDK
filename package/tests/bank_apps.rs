use osaiku_package::{digest, system::catalog::Bank, Error};

fn empty_catalog() -> Vec<u8> {
    // The catalog format uses one byte of padding for a zero-entry bundle.
    let mut bytes = vec![0u8; 65];
    bytes[..8].copy_from_slice(b"OSACAT01");
    bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
    bytes[16..24].copy_from_slice(&1u64.to_le_bytes());
    bytes[24..32].copy_from_slice(&64u64.to_le_bytes());
    bytes[32..64].copy_from_slice(&digest(&[0]));
    bytes
}

#[test]
fn embedded_bundle_checks_extent_and_digest_before_exposing_bytes() {
    let mut raw = empty_catalog();
    let bank = Bank::parse(&raw).unwrap();
    assert_eq!(bank.bodies, &[0]);
    assert_eq!(bank.catalog.entries().count(), 0);
    for end in 0..raw.len() {
        assert!(Bank::parse(&raw[..end]).is_err());
    }
    raw[64] ^= 1;
    assert!(matches!(Bank::parse(&raw), Err(Error::Digest)));
    raw.push(0);
    assert!(matches!(Bank::parse(&raw), Err(Error::Length)));
    for split in [0u64, 63, 65, u64::MAX] {
        raw[24..32].copy_from_slice(&split.to_le_bytes());
        assert!(Bank::parse(&raw).is_err());
    }
}
