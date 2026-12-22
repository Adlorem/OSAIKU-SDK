// SPDX-License-Identifier: MIT
use super::*;
extern crate std;
use std::{vec, vec::Vec};

fn packet(op: u32, id: u32, args: [u32; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0; HEADER + payload.len() + 4];
    let n = encode(op, id, args, payload, &mut out).unwrap();
    out.truncate(n);
    out
}
fn words(all: &[u32]) -> Vec<u8> {
    all.iter().flat_map(|w| w.to_le_bytes()).collect()
}
const VERTEX: &[u8] = b"void main() { gl_Position = vec4(0.); }";
const FRAGMENT: &[u8] = b"precision highp float; out vec4 c; void main() { c = vec4(1.); }";

fn program(id: u32) -> Vec<u8> {
    let payload = [VERTEX, FRAGMENT].concat();
    let args = [VERTEX.len() as u32, FRAGMENT.len() as u32, 0, 0];
    packet(opcode::PROGRAM, id, args, &payload)
}
fn window() -> [u32; 8] {
    [1, 0, 0, 0, 0, 0, 0, 0]
}
fn draw(program: u32, mesh: u32, flags: u32, slots: [u8; 8]) -> [u32; 8] {
    let low = u32::from_le_bytes(slots[..4].try_into().unwrap());
    let high = u32::from_le_bytes(slots[4..].try_into().unwrap());
    [3, program, mesh, flags, low, high, 0, 0]
}

#[test]
fn every_packet_has_one_exact_form() {
    let p = program(1);
    assert!(matches!(
        decode(&p),
        Ok(Packet::Program {
            id: 1,
            vertex: VERTEX,
            fragment: FRAGMENT
        })
    ));
    // Padding that is not zero, a missing word, a wrong magic, a payload that
    // reaches past the end, and a whole word of padding.
    let mut bad = p.clone();
    *bad.last_mut().unwrap() = 1;
    let mut more = p.clone();
    more.extend([0; 4]);
    for wrong in [
        bad,
        p[..p.len() - 4].to_vec(),
        [b"O3D2", &p[4..]].concat(),
        more,
    ] {
        assert!(decode(&wrong).is_err());
    }
    // The words of a loop or a directive, even in a comment.
    for source in [
        &b"// for ever"[..],
        b"#version 300 es",
        b"int do_it;",
        b"\\",
    ] {
        let payload = [source, FRAGMENT].concat();
        let args = [source.len() as u32, FRAGMENT.len() as u32, 0, 0];
        let p = packet(opcode::PROGRAM, 1, args, &payload);
        assert_eq!(decode(&p).is_ok(), source == b"int do_it;", "{source:?}");
    }
    for id in [0, 9] {
        assert_eq!(decode(&program(id)), Err(Error::Invalid));
    }
    let frame = packet(opcode::FRAME, 0, [1, 0, 0, 0], &words(&window()));
    assert!(matches!(
        decode(&frame),
        Ok(Packet::Frame { wait: true, .. })
    ));
    assert!(decode(&packet(opcode::FRAME, 0, [2, 0, 0, 0], &words(&window()))).is_err());
    assert!(decode(&packet(5, 0, [0; 4], &[0; 4])).is_err());
}

#[test]
fn maps_arrive_in_whole_rows_and_in_order() {
    let mut ledger = Ledger::EMPTY;
    let rows =
        |first: u32, count: usize| packet(opcode::MAP, 3, [4, 4, first, 3], &vec![7; 16 * count]);
    for (first, count, ok) in [(0, 2, true), (3, 1, false), (2, 2, true), (2, 1, false)] {
        let p = rows(first, count);
        let p = decode(&p).unwrap();
        assert_eq!(ledger.admit(&p).is_ok(), ok, "{first}");
        if ok {
            ledger.record(&p, Units::default());
        }
    }
    assert!(ledger.complete_map(3));
    assert!(!ledger.complete_map(4));
    // A part of a row, more rows than the map has, and a map above 32 MiB.
    assert!(decode(&packet(opcode::MAP, 1, [4, 4, 0, 0], &[0; 12])).is_err());
    assert!(decode(&packet(opcode::MAP, 1, [4, 4, 3, 0], &[0; 32])).is_err());
    let mut full = Ledger::EMPTY;
    for id in 1..=2 {
        let big = Packet::Map {
            id,
            width: 4096,
            height: 1024,
            first_row: 0,
            repeat: false,
            mipmap: false,
            texels: &[],
        };
        assert_eq!(full.admit(&big), Ok(()));
        full.record(&big, Units::default());
    }
    let one = Packet::Map {
        id: 5,
        width: 1,
        height: 1,
        first_row: 0,
        repeat: false,
        mipmap: false,
        texels: &[0; 4],
    };
    assert_eq!(full.admit(&one), Err(Error::Space));
}

#[test]
fn meshes_keep_their_indices_inside() {
    let vertices: Vec<u8> = [0f32; 3 * 3].iter().flat_map(|f| f.to_le_bytes()).collect();
    let mesh = |indices: &[u16], instances: u32, layout: u32| {
        let i: Vec<u8> = indices.iter().flat_map(|n| n.to_le_bytes()).collect();
        let more = vec![0; 16 * instances as usize];
        packet(
            opcode::MESH,
            2,
            [3, layout, 3, instances],
            &[&vertices[..], &more, &i].concat(),
        )
    };
    assert!(decode(&mesh(&[0, 1, 2], 0, 0)).is_ok());
    assert!(decode(&mesh(&[0, 1, 3], 0, 0)).is_err());
    assert!(decode(&mesh(&[], 2, 4)).is_ok());
    // Instance data without instances, and nine attributes.
    assert!(decode(&mesh(&[], 0, 4)).is_err());
    assert!(decode(&mesh(&[], 2, 0x1111_1111)).is_err());
    let p = mesh(&[0, 1, 2], 0, 0);
    let p = decode(&p).unwrap();
    let mut ledger = Ledger::EMPTY;
    ledger.record(&p, Units::default());
    assert_eq!(ledger.admit(&p), Err(Error::Invalid));
}

#[test]
fn a_pass_list_needs_its_resources_and_a_picture() {
    let mut ledger = Ledger::EMPTY;
    let p = program(1);
    let p = decode(&p).unwrap();
    // Unit 0 samples a colour target, unit 1 a shadow map.
    ledger.record(
        &p,
        Units {
            samplers: 3,
            shadows: 2,
        },
    );
    // Program 2 samples nothing.
    let plain = program(2);
    ledger.record(&decode(&plain).unwrap(), Units::default());
    let size = (640, 360);
    let colour = [1, 1, 1, 64, 64, 0, 0, 0];
    let shadow = [1, 2, 2, 128, 128, 0, 0, 0];
    let constants = [2, 0, 1, 0, 0, 0, 0, 0x3f80_0000];
    let good = [
        &colour[..],
        &draw(2, 0, 0, [0; 8])[..],
        &shadow,
        &constants[..4],
        &constants[4..],
        &window(),
        &draw(1, 0, 2, [17, 18, 0, 0, 0, 0, 0, 0]),
    ]
    .concat();
    let found = ledger.passes(&words(&good), size).unwrap();
    assert_eq!(
        found[0],
        TargetSpec {
            kind: 1,
            width: 64,
            height: 64
        }
    );
    assert_eq!(found[1].kind, 2);
    for (what, list) in [
        // Nothing reaches the picture.
        (
            "off-screen only",
            [&colour[..], &draw(2, 0, 0, [0; 8])].concat(),
        ),
        // A unit that the program samples needs something.
        (
            "unbound",
            [
                &colour[..],
                &shadow,
                &window(),
                &draw(1, 0, 0, [17, 0, 0, 0, 0, 0, 0, 0]),
            ]
            .concat(),
        ),
        // Colour where the program compares depth.
        (
            "kind",
            [
                &colour[..],
                &shadow,
                &window(),
                &draw(1, 0, 0, [17, 17, 0, 0, 0, 0, 0, 0]),
            ]
            .concat(),
        ),
        // A target that the frame has not selected.
        (
            "missing",
            [&window()[..], &draw(1, 0, 0, [17, 18, 0, 0, 0, 0, 0, 0])].concat(),
        ),
        // Depth on the picture, which has none.
        ("depth", [&window()[..], &draw(2, 0, 1, [0; 8])].concat()),
        // No program 2, and no mesh 1.
        ("program", [&window()[..], &draw(3, 0, 0, [0; 8])].concat()),
        ("mesh", [&window()[..], &draw(2, 1, 0, [0; 8])].concat()),
        // A target that changes its size within a frame.
        (
            "resize",
            [
                &colour[..],
                &[1, 1, 1, 32, 64, 0, 0, 0],
                &window(),
                &draw(2, 0, 0, [0; 8]),
            ]
            .concat(),
        ),
    ] {
        assert!(ledger.passes(&words(&list), size).is_err(), "{what}");
    }
}

#[test]
fn the_budget_of_a_frame_is_that_of_the_desktop() {
    let mut ledger = Ledger::EMPTY;
    let p = program(1);
    ledger.record(&decode(&p).unwrap(), Units::default());
    // 64 MiB of pixels without a depth test, at 1920 x 1080: 32 draws pass, the
    // 33rd does not.
    let size = (1920, 1080);
    let mut list = window().to_vec();
    for _ in 0..32 {
        list.extend(draw(1, 0, 0, [0; 8]));
    }
    assert!(ledger.passes(&words(&list), size).is_ok());
    list.extend(draw(1, 0, 0, [0; 8]));
    assert!(ledger.passes(&words(&list), size).is_err());
    // More than 48 MiB of targets.
    let mut big = Vec::new();
    for slot in 1..=4 {
        big.extend([1, slot, 1, 2048, 1024, 0, 0, 0]);
    }
    big.extend(window());
    big.extend(draw(1, 0, 0, [0; 8]));
    assert_eq!(ledger.passes(&words(&big), (64, 64)), Err(Error::Space));
}

#[test]
fn constants_are_read_as_they_change() {
    let one = 1f32.to_bits();
    let list = [
        &[2, 3, 2, 0][..],
        &[one, 0, 0, 0, 0, one, 0, 0],
        &window(),
        &[2, 3, 1, 0, 0, 0, 0, one],
    ]
    .concat();
    let bytes = words(&list);
    let mut records = Records::new(&bytes);
    assert!(matches!(
        records.next(),
        Some(Ok(Record::Constants { first: 3, count: 2 }))
    ));
    assert_eq!(records.constants[3], [1., 0., 0., 0.]);
    assert_eq!(records.constants[4], [0., 1., 0., 0.]);
    assert!(matches!(
        records.next(),
        Some(Ok(Record::Target { slot: 0, .. }))
    ));
    assert!(records.next().unwrap().is_ok());
    assert_eq!(records.constants[3], [0., 0., 0., 1.]);
    assert!(records.next().is_none());
    let nan = words(&[2, 0, 1, 0, 0x7fc0_0000, 0, 0, 0]);
    assert!(Records::new(&nan).next().unwrap().is_err());
}
