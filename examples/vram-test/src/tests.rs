use super::*;

// Model the byte-level mailbox independently of Request and Reply. A single
// fence spans 64 KiB, while every host exchange remains 4096 bytes.
struct Peer {
    src: [u8; SIZE],
    dst: [u8; SIZE],
    allocated: usize,
    uploads: usize,
    accepted: usize,
    reads: usize,
    polls: usize,
    frees: usize,
    closes: usize,
    submit_busy: bool,
    read_busy: bool,
    corrupt: Option<(usize, usize)>,
    stamps: [u64; SAMPLES],
}

impl Peer {
    fn new() -> Self {
        Self {
            src: [0; SIZE],
            dst: [0; SIZE],
            allocated: 0,
            uploads: 0,
            accepted: 0,
            reads: 0,
            polls: 0,
            frees: 0,
            closes: 0,
            submit_busy: true,
            read_busy: true,
            corrupt: None,
            stamps: [1000, 2000, 3000],
        }
    }

    fn exchange(&mut self, b: &mut [u8; 5184]) -> isize {
        assert_eq!(&b[..8], b"OSAGCP01");
        let field = |n: usize| u32::from_le_bytes(b[n..n + 4].try_into().unwrap()) as usize;
        let (op, from, to, length) = (field(8), field(56), field(60), field(64));
        let (buffer, other, fence) = (field(32), field(40), field(48));
        if op == 3 {
            assert_eq!(self.allocated, 2);
            assert_eq!(self.reads, self.accepted * SIZE);
            assert_eq!((buffer, from, length), (1, self.uploads % SIZE, WINDOW));
            let chunk = &b[96..96 + length];
            if self.accepted > 0 {
                // A skipped DMA must be detected even on a previously good target.
                let old = &self.src[from..from + length];
                assert!(old.iter().zip(chunk).all(|(prev, next)| prev != next));
            }
            self.src[from..from + length].copy_from_slice(chunk);
            self.uploads += length;
        }
        b.fill(0);
        b[..8].copy_from_slice(b"OSAGCR01");
        b[24] = 9;
        match op {
            9 => b[16] = 55,
            2 => {
                self.allocated += 1;
                assert_eq!(length, 65536);
                b[32] = self.allocated as u8;
            }
            3 => (),
            12 if self.submit_busy => {
                self.submit_busy = false;
                b[8] = 1;
                b[24] = 0;
            }
            5 | 12 => {
                assert_eq!(op, if self.accepted == 0 { 5 } else { 12 });
                assert_eq!(self.uploads, (self.accepted + 1) * SIZE);
                assert_eq!(self.reads, self.accepted * SIZE);
                assert_eq!((buffer, other, from, to, length), (1, 2, 0, 0, 65536));
                self.dst.copy_from_slice(&self.src);
                if let Some((round, index)) = self.corrupt {
                    if round == self.accepted {
                        self.dst[index] ^= 1;
                    }
                }
                self.accepted += 1;
                b[40] = self.accepted as u8;
            }
            6 | 13 => {
                assert_eq!(fence, self.accepted);
                assert_eq!(op, if fence == 1 { 6 } else { 13 });
                b[40] = fence as u8;
                b[8] = [6, 7, 8][self.polls % 3];
                self.polls += 1;
                if b[8] == 8 && op == 13 {
                    b[56..64].copy_from_slice(&self.stamps[fence - 2].to_le_bytes());
                }
            }
            4 if self.read_busy => {
                self.read_busy = false;
                b[8] = 1;
                b[24] = 0;
            }
            4 => {
                assert_eq!(self.polls, self.accepted * 3);
                assert_eq!((buffer, from, length), (2, self.reads % SIZE, WINDOW));
                b[48..52].copy_from_slice(&(WINDOW as u32).to_le_bytes());
                b[96..96 + length].copy_from_slice(&self.dst[from..from + length]);
                self.reads += length;
            }
            7 => {
                assert_eq!(self.reads, COUNT * SIZE);
                self.frees += 1;
                assert_eq!(buffer, self.frees);
            }
            8 => self.closes += 1,
            _ => panic!("unexpected operation {op}"),
        }
        0
    }
}

fn drive(peer: &mut Peer) -> Result<Measurement, Failure> {
    let mut run = Run::open(|b: &mut [u8; 5184]| peer.exchange(b), 10)?;
    let mut scratch = [0; WINDOW];
    for ms in 10..500 {
        assert_eq!(run.results(), None);
        match run.poll(ms, &mut scratch) {
            Ok(false) => (),
            Ok(true) => {
                assert_eq!(TOTAL, 262144);
                assert_eq!((run.done, run.copied()), (4, TOTAL));
                assert_eq!(run.poll(ms + 1, &mut scratch), Ok(true));
                return Ok(run.results().unwrap());
            }
            Err(error) => {
                assert_eq!(run.results(), None);
                run.stop().unwrap();
                return Err(error);
            }
        }
    }
    panic!("copy test did not finish")
}

#[test]
fn one_warmup_and_three_timed_copies_verify_every_byte_before_release() {
    let mut peer = Peer::new();
    let results = drive(&mut peer).unwrap();
    assert_eq!((peer.allocated, peer.accepted, peer.polls), (2, 4, 12));
    assert_eq!((peer.uploads, peer.reads), (262144, 262144));
    assert_eq!((peer.frees, peer.closes), (2, 1));
    assert_eq!(results.ce_ns, Some(6000));
    // Three polls each. Upload, refused submission, warmup and readback
    // are outside the measured interval.
    assert_eq!(results.host_ms, Some(9));
    assert_eq!(results.ce_kib_s(), Some(32_000_000));
    assert_eq!(results.host_kib_s(), Some(21_333));
}

#[test]
fn corruption_in_any_pass_invalidates_all_results_and_stops_submission() {
    for (round, bad) in [0, WINDOW - 1, 8192, SIZE - 1].into_iter().enumerate() {
        let mut peer = Peer::new();
        peer.corrupt = Some((round, bad));
        assert_eq!(drive(&mut peer), Err(Failure::Mismatch(bad)));
        assert_eq!((peer.accepted, peer.frees, peer.closes), (round + 1, 0, 1));
    }
}

#[test]
fn invalid_sample_discards_the_entire_engine_rate_but_preserves_host_time() {
    for invalid in [0, 4_000_001, u64::MAX] {
        let mut peer = Peer::new();
        peer.stamps[1] = invalid;
        let result = drive(&mut peer).unwrap();
        assert_eq!((result.ce_ns, result.ce_kib_s()), (None, None));
        assert_eq!(result.host_ms, Some(9));
    }
    let mut boundary = Peer::new();
    boundary.stamps[1] = 4_000_000;
    assert_eq!(drive(&mut boundary).unwrap().ce_ns, Some(4_004_000));
}

#[test]
fn timing_refuses_zero_durations_and_unrepresentable_sums() {
    let mut zero = Measurement::EMPTY;
    assert_eq!((zero.ce_kib_s(), zero.host_kib_s()), (None, None));
    zero.record(0, Some(1));
    zero.record(10, Some(100));
    assert_eq!((zero.ce_ns, zero.host_ms), (None, None));
    let mut overflow = Measurement {
        ce_ns: Some(u64::MAX),
        host_ms: Some(u64::MAX),
    };
    overflow.record(1, Some(1));
    assert_eq!((overflow.ce_ns, overflow.host_ms), (None, None));
    let mut limit = Measurement::EMPTY;
    limit.record(u64::MAX, Some(1));
    assert_eq!(limit.ce_ns, None);
}

#[test]
fn cancellation_timeout_and_regressing_clock_never_replay_an_accepted_copy() {
    for failure in [None, Some(Failure::Clock), Some(Failure::Timeout)] {
        let mut peer = Peer::new();
        {
            let mut run = Run::open(|b: &mut [u8; 5184]| peer.exchange(b), 0).unwrap();
            let mut scratch = [0; WINDOW];
            for now in 0..50 {
                assert_eq!(run.poll(now, &mut scratch), Ok(false));
                if matches!(run.phase, Phase::Wait(..)) {
                    break;
                }
            }
            assert!(matches!(run.phase, Phase::Wait(..)));
            if let Some(error) = failure {
                let ms = if error == Failure::Clock { 7 } else { 300_000 };
                assert_eq!(run.poll(ms, &mut scratch), Err(error));
            }
            run.stop().unwrap();
            assert!(run.poll(300_001, &mut scratch).is_err());
            assert_eq!(run.results(), None);
        }
        assert_eq!((peer.accepted, peer.polls, peer.closes), (1, 0, 1));
    }
}

#[test]
fn unavailable_queue_and_missing_permission_fail_before_allocation() {
    for denied in [false, true] {
        let mut calls = 0;
        let err = Run::open(
            |packet: &mut [u8; 5184]| {
                calls += 1;
                assert_eq!(&packet[..8], b"OSAGCP01");
                assert_eq!(u32::from_le_bytes(packet[8..12].try_into().unwrap()), 9);
                assert!(packet[16..].iter().all(|&b| b == 0));
                if denied {
                    return osaiku_runtime::abi::SYSCALL_ERR_PERMISSION_DENIED;
                }
                packet.fill(0);
                packet[..8].copy_from_slice(b"OSAGCR01");
                packet[8] = 5; // No approved copy adapter.
                0
            },
            100,
        )
        .err();
        let kind = if denied {
            Error::PermissionDenied
        } else {
            Error::Unavailable
        };
        assert_eq!(err, Some(Failure::Open(kind)));
        assert_ne!(err, Some(Failure::Gpu(kind)));
        assert_eq!(calls, 1);
    }
}

#[test]
fn bilingual_window_fits_both_rate_cards_and_admission_hints() {
    use osaiku_ui::{
        font::ui_font_text_width,
        language::{EN, PL},
        layout::Layout,
        symbol, Document, MAX_NODES,
    };
    #[allow(dead_code)]
    mod messages {
        include!(concat!(env!("OUT_DIR"), "/messages.rs"));
    }
    let template =
        Document::decode(include_bytes!(concat!(env!("OUT_DIR"), "/test.ui.bin"))).unwrap();
    let layout = Layout::compute(&template, 620, 464, &[0; MAX_NODES]).unwrap();
    for tag in [EN, PL] {
        let catalog = messages::DOMAIN.for_tag(tag);
        for (i, node) in template.nodes[..layout.len].iter().enumerate() {
            let at = &layout.nodes[i];
            assert_eq!(at.bounds, at.clip, "clipped node {i}");
            let style = layout.style(&template, i);
            let area = at.bounds.inset(template.insets(style));
            let check = |text: &str| {
                let w = ui_font_text_width(text, style.font_size);
                assert!(w <= area.width, "{text}: need {w} px in {}", area.width);
            };
            if let Some(text) = catalog.text(node.bindings[0]) {
                check(text);
            }
            if node.id == symbol("note") {
                for message in [
                    messages::PERMISSION,
                    messages::NOTE,
                    messages::INCOMPLETE,
                    messages::CHECKED,
                    messages::SAMPLING,
                ] {
                    check(message.for_tag(tag));
                }
            }
            if node.id == symbol("ce-rate") || node.id == symbol("host-rate") {
                check("64000000000 KiB/s");
                check(messages::NO_RATE.for_tag(tag));
            }
            if node.id == symbol("ce-detail") || node.id == symbol("host-detail") {
                check("192 KiB  ·  300003000000 ns");
                check(messages::HOST_HINT.for_tag(tag));
            }
        }
    }
}
