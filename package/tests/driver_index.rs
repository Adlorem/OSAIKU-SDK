//! An index says which devices a driver is for, so that a computer finds the
//! drivers for its devices before it has any of them.
#[path = "support/gpu_fixture.rs"]
#[allow(dead_code)]
mod fixture;
use ed25519_dalek::Signer;
use fixture::{driver::*, MATCH};
use osaiku_gpu_protocol::MemoryModel;
use osaiku_package::{
    digest,
    driver::{self, GPU_CLASS, LISTED_BYTES, MATCH_BYTES},
    policy::PolicyDocument,
    repository::{Index, DRIVER_ENTRY_BYTES, ENTRY_BYTES},
    Domain, Error,
};

const LINE: usize = 192 + 160;
const RULES: usize = LINE + ENTRY_BYTES + 16;

/// A record as `driver-pack` writes it; None stands for "any".
fn rule(bus: u16, fields: [Option<u16>; 6], last: u16) -> Vec<u8> {
    let mut r = vec![0; MATCH_BYTES];
    p16(&mut r, 0, bus);
    for (i, field) in fields.into_iter().enumerate() {
        p16(&mut r, 2 + i * 2, field.unwrap_or(0xffff));
    }
    p16(&mut r, 16, last);
    r
}
fn put(b: &mut [u8], at: usize, text: &str) {
    b[at..at + text.len()].copy_from_slice(text.as_bytes());
}
fn seal(payload: &[u8]) -> Vec<u8> {
    let mut b = vec![0; 192];
    b[..8].copy_from_slice(Domain::DriverRepository.magic());
    p32(&mut b, 8, 1);
    p32(&mut b, 12, 192);
    p64(&mut b, 16, 192 + payload.len() as u64);
    p64(&mut b, 24, 2);
    b[32..64].copy_from_slice(&publisher());
    b[64..96].copy_from_slice(&digest(payload));
    p64(&mut b, 96, payload.len() as u64);
    let mut message = Domain::DriverRepository.signature_domain().to_vec();
    message.extend_from_slice(&b[..128]);
    b[128..192].copy_from_slice(&key().sign(&message).to_bytes());
    b.extend_from_slice(payload);
    b
}
/// An index with one line about `package`.
fn index(package: &[u8], classes: u64, memory: u8, rules: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0; 160 + DRIVER_ENTRY_BYTES];
    put(&mut b, 0, "example.drivers");
    p64(&mut b, 128, 1);
    p64(&mut b, 136, 100);
    p64(&mut b, 144, 1000);
    p32(&mut b, 152, 1);
    let line = &mut b[160..];
    line[..32].copy_from_slice(&package[32..64]);
    line[32..160].copy_from_slice(&package[256..384]);
    line[160..168].copy_from_slice(&package[208..216]);
    p64(line, 168, package.len() as u64);
    line[176..208].copy_from_slice(&digest(package));
    line[208..214].copy_from_slice(&package[706..712]);
    put(line, 216, "https://packages.example/driver.osadrv");
    line[512..704].copy_from_slice(&package[384..576]);
    put(line, 704, "A driver.");
    p64(line, ENTRY_BYTES, classes);
    line[ENTRY_BYTES + 8] = memory;
    for (record, rule) in line[ENTRY_BYTES + 16..]
        .chunks_exact_mut(MATCH_BYTES)
        .zip(rules)
    {
        record.copy_from_slice(rule);
    }
    seal(&b)
}
fn parse(b: &[u8]) -> Result<Index<'_>, Error> {
    Index::parse_for(b, Domain::Driver)
}

#[test]
fn a_line_finds_its_devices_and_belongs_to_exactly_one_package() {
    const CARD: [u16; 6] = [0x8086, 0x9bc4, 3, 0, 0, 5];
    let gpu = fixture::package("intel-cometlake", 0x9bc4, (0, 5));
    let record = gpu[MATCH..MATCH + MATCH_BYTES].to_vec();
    let b = index(&gpu, GPU_CLASS, 1, &[record.clone()]);
    let list = parse(&b).unwrap();
    let entry = list.entry(0).unwrap();
    let listed = entry.driver().unwrap();
    assert_eq!(
        (listed.classes(), listed.memory()),
        (GPU_CLASS, Some(MemoryModel::Unified))
    );
    let package = driver::parse(&gpu).unwrap();
    // The line and the package answer the same about every device.
    for (bus, identity, revision) in [
        (1, CARD, Some(5)),
        (1, CARD, Some(6)),
        (1, CARD, None),
        (2, CARD, Some(5)),
        (1, [0x8086, 0x9bc5, 3, 0, 0, 5], Some(5)),
    ] {
        assert_eq!(
            listed.rules().fit(bus, identity, revision).is_some(),
            driver::matches_revision(package.manifest(), bus, identity, revision)
        );
    }
    assert!(listed.rules().fit(1, CARD, Some(5)).is_some());
    let trusted = policy(2, false, &[4, 9]);
    let trusted = PolicyDocument::parse(&trusted).unwrap();
    let verified = package.verify(&trusted.policy()).unwrap();
    assert!(entry.bind(&verified).is_ok());
    // A line that promises another device, memory or class is not about it.
    let mut other = record.clone();
    p16(&mut other, 4, 0x9bc5);
    for (memory, rules) in [
        (2, vec![record.clone()]),
        (1, vec![other.clone()]),
        (1, vec![record.clone(), other]),
    ] {
        let b = index(&gpu, GPU_CLASS, memory, &rules);
        let entry = parse(&b).unwrap().entry(0).unwrap();
        assert_eq!(entry.bind(&verified), Err(Error::Binding));
    }
}

#[test]
fn the_record_that_names_more_of_a_device_is_closer() {
    let any = [None; 6];
    let package = package("example.net", 1, 8, &[], false);
    let vendor = [Some(0x8086), None, Some(2), Some(0), None, None];
    let exact = [Some(0x8086), Some(0x10d3), Some(2), Some(0), None, None];
    let b = index(
        &package,
        8,
        0,
        &[rule(1, exact, 0), rule(1, vendor, 0), rule(2, any, 0)],
    );
    let list = parse(&b).unwrap();
    let rules = list.entry(0).unwrap().driver().unwrap().rules();
    let card = |device| [0x8086, device, 2, 0, 0, 1];
    assert_eq!(rules.fit(1, card(0x10d3), Some(1)), Some(4));
    assert_eq!(rules.fit(1, card(0x15bc), Some(1)), Some(3));
    assert_eq!(rules.fit(1, [0x10ec, 0x8168, 2, 0, 0, 1], Some(1)), None);
    assert_eq!(rules.fit(2, [1, 2, 3, 4, 5, 6], None), Some(0));
    assert_eq!(rules.fit(3, card(0x10d3), None), None);
}

#[test]
fn a_malformed_line_ends_the_whole_index() {
    let net = package("example.net", 1, 8, &[], false);
    let any = rule(1, [None; 6], 0);
    let usb = rule(2, [None; 6], 0);
    let card = rule(
        1,
        [Some(0x10de), Some(0x1e00), Some(3), None, None, None],
        0x1f7f,
    );
    assert!(parse(&index(&net, 8, 0, &[any.clone(), usb.clone()])).is_ok());
    assert!(parse(&index(&net, GPU_CLASS, 2, &[card.clone()])).is_ok());
    for (name, classes, memory, rules) in [
        ("no classes", 0, 0, vec![any.clone()]),
        ("an unknown class", 128, 0, vec![any.clone()]),
        ("graphics and input", GPU_CLASS | 1, 1, vec![card.clone()]),
        ("graphics without memory", GPU_CLASS, 0, vec![card.clone()]),
        ("memory without graphics", 8, 1, vec![any.clone()]),
        ("an unknown memory", GPU_CLASS, 3, vec![card.clone()]),
        ("graphics for any device", GPU_CLASS, 1, vec![any.clone()]),
        ("a range without graphics", 8, 0, vec![card]),
        ("no device", 8, 0, vec![]),
        ("the same twice", 8, 0, vec![any.clone(), any.clone()]),
        ("not in order", 8, 0, vec![usb, any.clone()]),
        ("an unknown bus", 8, 0, vec![rule(4, [None; 6], 0)]),
        ("a gap", 8, 0, vec![any.clone(), vec![0; 32], any.clone()]),
    ] {
        assert!(
            parse(&index(&net, classes, memory, &rules)).is_err(),
            "{name}"
        );
    }
    // Every byte that says nothing yet has to be zero.
    let good = index(&net, 8, 0, &[any]);
    for at in [RULES - 7, RULES - 1, RULES + MATCH_BYTES + 5] {
        let mut payload = good[192..].to_vec();
        payload[at - 192] = 1;
        assert!(parse(&seal(&payload)).is_err(), "byte {at}");
    }
    // A line without its devices is that of an application.
    let short = &good[192..good.len() - LISTED_BYTES];
    assert!(parse(&seal(short)).is_err());
}
