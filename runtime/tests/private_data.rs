use osaiku_runtime::{packages::status, private_data::*};
fn read() -> Request {
    let mut r = Request {
        sequence: 4,
        operation: READ,
        length: 64,
        ..Request::EMPTY
    };
    r.name[..8].copy_from_slice(b"settings");
    r
}
#[test]
fn private_names_are_flat_and_requests_have_no_authority_fields() {
    assert!(read().canonical());
    for name in ["", ".", "..", "../secret", "a/b", "a\\b", "C:secret", "x\n"] {
        let mut r = read();
        r.name.fill(0);
        r.name[..name.len()].copy_from_slice(name.as_bytes());
        assert!(!r.canonical(), "{name}");
    }
    let mut r = read();
    r.name[20] = b'x';
    assert!(!r.canonical());
    r = read();
    r.bytes[0] = 1;
    assert!(!r.canonical());
    r = read();
    r.length = u64::MAX;
    assert!(!r.canonical());
    r = read();
    r.offset = u64::MAX;
    assert!(!r.canonical());
}
#[test]
fn replacement_is_atomic_bounded_and_canonical_even_for_empty_file() {
    let mut r = read();
    r.operation = REPLACE;
    r.length = 0;
    assert!(r.canonical());
    r.bytes[0] = 7;
    assert!(!r.canonical());
    r.length = 1;
    assert!(r.canonical());
    r.offset = 1;
    assert!(!r.canonical());
    r.offset = 0;
    r.length = CAPACITY as u64;
    assert!(r.canonical());
}
#[test]
fn replies_reject_cross_sequence_oversize_error_payload_and_nonzero_tail() {
    let r = read();
    let mut reply = Reply {
        sequence: r.sequence,
        status: status::OK,
        length: 3,
        ..Reply::EMPTY
    };
    reply.bytes[..3].copy_from_slice(b"abc");
    assert!(reply.valid_for(&r));
    for invalid in [
        Reply {
            sequence: 5,
            ..reply
        },
        Reply {
            length: 65,
            ..reply
        },
        Reply {
            length: u64::MAX,
            ..reply
        },
        Reply {
            status: status::DENIED,
            ..reply
        },
        Reply { length: 2, ..reply },
    ] {
        assert!(!invalid.valid_for(&r));
    }
    assert!(exchange_with(&r, |_, out| {
        *out = reply;
        0
    })
    .is_ok());
    assert!(exchange_with(&r, |_, _| 0).is_err());
    assert_eq!(exchange_with(&r, |_, _| -7), Err(-7));
    let replacement = Request {
        operation: REPLACE,
        ..r
    };
    assert!(!reply.valid_for(&replacement));
}

#[test]
fn segmented_replacement_checks_boundaries_and_discards_failed_prefix() {
    for size in [0, 1, CAPACITY, CAPACITY + 1, 2 * CAPACITY, MAX_FILE_BYTES] {
        let bytes = vec![87; size];
        let mut received = Vec::new();
        replace_with(42, b"cache", &bytes, |r| {
            assert!(r.canonical());
            assert_eq!(r.offset as usize, received.len());
            assert_eq!(r.sequence, 42);
            received.extend_from_slice(&r.bytes[..r.length as usize]);
            assert_eq!(
                r.operation,
                if size <= CAPACITY {
                    REPLACE
                } else if received.len() == size {
                    PUBLISH
                } else {
                    STAGE
                }
            );
            Ok(Reply {
                sequence: r.sequence,
                status: status::OK,
                ..Reply::EMPTY
            })
        })
        .unwrap();
        assert_eq!(received, bytes);
    }
    let mut ops = Vec::new();
    assert_eq!(
        replace_with(45, b"cache", &[1; CAPACITY + 2], |r| {
            assert!(r.canonical());
            ops.push(r.operation);
            Ok(Reply {
                sequence: r.sequence,
                status: if r.operation == PUBLISH {
                    status::DENIED
                } else {
                    status::OK
                },
                ..Reply::EMPTY
            })
        }),
        Err(status::DENIED)
    );
    assert_eq!(ops, [STAGE, PUBLISH, DISCARD]);
    assert!(replace_with(
        1,
        b"cache",
        &vec![0; MAX_FILE_BYTES + 1],
        |_| unreachable!()
    )
    .is_err());
    let mut r = read();
    r.operation = STAGE;
    r.length = CAPACITY as u64;
    r.offset = MAX_FILE_BYTES as u64 - r.length;
    assert!(!r.canonical());
    r.operation = PUBLISH;
    assert!(r.canonical());
    r.offset -= 1;
    assert!(!r.canonical());
}
