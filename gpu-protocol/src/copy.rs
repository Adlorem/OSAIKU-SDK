//! Private copy queues on the existing GPU mailbox. Byte offsets are local
//! to an opaque buffer. A packet never identifies the process owning it.
use crate::{u32_at, u64_at};

pub const SELECTOR: u64 = 1;
pub const BYTES: usize = crate::channel::BYTES;
pub const HEADER: usize = 96;
/// Maximum inline data in one READ or WRITE. This is part of the mailbox ABI.
pub const MAX_BYTES: usize = 4096;
/// Maximum allocation or device-local COPY. Only metadata enters the mailbox.
pub const MAX_BUFFER_BYTES: usize = 64 * 1024;
pub const MAX_BUFFERS: usize = 4;
pub const DEPTH: usize = 4;
const _: () = assert!(
    HEADER + MAX_BYTES <= BYTES
        && MAX_BYTES <= MAX_BUFFER_BYTES
        && MAX_BUFFER_BYTES <= u32::MAX as usize
);
const REQUEST: &[u8; 8] = b"OSAGCP01";
const RESPONSE: &[u8; 8] = b"OSAGCR01";

pub mod op {
    pub const OPEN: u32 = 1;
    pub const ALLOC: u32 = 2;
    pub const WRITE: u32 = 3;
    pub const READ: u32 = 4;
    pub const COPY: u32 = 5;
    pub const POLL: u32 = 6;
    pub const FREE: u32 = 7;
    pub const CLOSE: u32 = 8;
    /// Open only the current, explicitly authorized copy adapter.
    pub const OPEN_APPROVED: u32 = 9;
    /// Permit channel reuse across completed copies on a specific device.
    pub const OPEN_PERSISTENT: u32 = 10;
    /// Permit the same reuse on the operator-approved adapter.
    pub const OPEN_APPROVED_PERSISTENT: u32 = 11;
    /// Request hardware timing for one copy on an empty standard queue.
    pub const COPY_TIMED: u32 = 12;
    /// Query the most recently accepted timed copy on this queue.
    pub const POLL_TIMED: u32 = 13;

    pub const fn is_copy(op: u32) -> bool {
        matches!(op, COPY | COPY_TIMED)
    }

    pub const fn is_poll(op: u32) -> bool {
        matches!(op, POLL | POLL_TIMED)
    }

    pub const fn is_approved(op: u32) -> bool {
        matches!(op, OPEN_APPROVED | OPEN_APPROVED_PERSISTENT)
    }

    pub const fn is_open(op: u32) -> bool {
        matches!(op, OPEN | OPEN_PERSISTENT) || is_approved(op)
    }
}

pub mod status {
    pub const OK: u32 = 0;
    pub const BUSY: u32 = 1;
    pub const INVALID: u32 = 2;
    pub const STALE: u32 = 3;
    pub const NO_SPACE: u32 = 4;
    pub const UNAVAILABLE: u32 = 5;
    pub const QUEUED: u32 = 6;
    pub const RUNNING: u32 = 7;
    pub const COMPLETE: u32 = 8;
    pub const FAILED: u32 = 9;
    pub const LOST: u32 = 10;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub op: u32,
    pub device: u64,
    pub queue: u64,
    pub buffer: u64,
    pub other: u64,
    pub fence: u64,
    pub offset: u32,
    pub other_offset: u32,
    pub length: u32,
}

fn buffer_span(offset: u32, length: u32) -> bool {
    length != 0
        && offset
            .checked_add(length)
            .is_some_and(|end| end <= MAX_BUFFER_BYTES as u32)
}

fn zero(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| b == 0)
}

impl Request {
    // Reconstruct only fields used by the selected operation. Equality
    // enforces zero in every other field, including unrelated handles.
    fn payload_len(&self) -> Option<usize> {
        let mut expected = Self {
            op: self.op,
            ..Self::default()
        };
        if op::is_open(self.op) {
            if op::is_approved(self.op) != (self.device == 0) {
                return None;
            }
            expected.device = self.device;
            return (*self == expected).then_some(0);
        }
        if self.queue == 0 {
            return None;
        }
        expected.queue = self.queue;
        match self.op {
            op::ALLOC if buffer_span(0, self.length) => expected.length = self.length,
            op::READ | op::WRITE | op::COPY | op::COPY_TIMED
                if self.buffer != 0 && buffer_span(self.offset, self.length) =>
            {
                expected.buffer = self.buffer;
                expected.offset = self.offset;
                expected.length = self.length;
                if op::is_copy(self.op) {
                    if self.other == 0
                        || self.other == self.buffer
                        || !buffer_span(self.other_offset, self.length)
                    {
                        return None;
                    }
                    expected.other = self.other;
                    expected.other_offset = self.other_offset;
                } else if self.length > MAX_BYTES as u32 {
                    // Both a WRITE payload and a successful READ reply must
                    // fit the fixed mailbox, even near the end of a large BO.
                    return None;
                }
            }
            op::POLL | op::POLL_TIMED if self.fence != 0 => expected.fence = self.fence,
            op::FREE if self.buffer != 0 => expected.buffer = self.buffer,
            op::CLOSE => (),
            _ => return None,
        }
        (*self == expected).then_some(if self.op == op::WRITE {
            self.length as usize
        } else {
            0
        })
    }

    pub fn encode(&self, bytes: &mut [u8; BYTES], payload: &[u8]) -> Option<()> {
        bytes.fill(0);
        if self.payload_len()? != payload.len() {
            return None;
        }
        bytes[..8].copy_from_slice(REQUEST);
        bytes[8..12].copy_from_slice(&self.op.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.device.to_le_bytes());
        bytes[24..32].copy_from_slice(&self.queue.to_le_bytes());
        bytes[32..40].copy_from_slice(&self.buffer.to_le_bytes());
        bytes[40..48].copy_from_slice(&self.other.to_le_bytes());
        bytes[48..56].copy_from_slice(&self.fence.to_le_bytes());
        bytes[56..60].copy_from_slice(&self.offset.to_le_bytes());
        bytes[60..64].copy_from_slice(&self.other_offset.to_le_bytes());
        bytes[64..68].copy_from_slice(&self.length.to_le_bytes());
        bytes[HEADER..HEADER + payload.len()].copy_from_slice(payload);
        Some(())
    }

    /// The kernel must still resolve both the queue and the buffer ranges
    /// against its own ledger for the current process incarnation.
    pub fn decode(bytes: &[u8; BYTES]) -> Option<Self> {
        if &bytes[..8] != REQUEST || !zero(&bytes[12..16]) || !zero(&bytes[68..HEADER]) {
            return None;
        }
        let request = Self {
            op: u32_at(bytes, 8),
            device: u64_at(bytes, 16),
            queue: u64_at(bytes, 24),
            buffer: u64_at(bytes, 32),
            other: u64_at(bytes, 40),
            fence: u64_at(bytes, 48),
            offset: u32_at(bytes, 56),
            other_offset: u32_at(bytes, 60),
            length: u32_at(bytes, 64),
        };
        zero(&bytes[HEADER + request.payload_len()?..]).then_some(request)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub status: u32,
    pub device: u64,
    pub queue: u64,
    pub buffer: u64,
    pub fence: u64,
    /// Only a successful READ returns bytes.
    pub length: u32,
    /// Elapsed nanoseconds for a completed POLL_TIMED. Zero if unavailable.
    pub elapsed_ns: u64,
}

impl Reply {
    /// The server has already filled the returned READ range at HEADER.
    /// Always erase the rest, including any previous WRITE payload.
    pub fn encode(&self, bytes: &mut [u8; BYTES]) {
        bytes[..HEADER].fill(0);
        let count = if self.status == status::OK && self.length <= MAX_BYTES as u32 {
            self.length as usize
        } else {
            0
        };
        bytes[HEADER + count..].fill(0);
        bytes[..8].copy_from_slice(RESPONSE);
        bytes[8..12].copy_from_slice(&self.status.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.device.to_le_bytes());
        bytes[24..32].copy_from_slice(&self.queue.to_le_bytes());
        bytes[32..40].copy_from_slice(&self.buffer.to_le_bytes());
        bytes[40..48].copy_from_slice(&self.fence.to_le_bytes());
        bytes[48..52].copy_from_slice(&self.length.to_le_bytes());
        bytes[56..64].copy_from_slice(&self.elapsed_ns.to_le_bytes());
    }

    pub fn decode(bytes: &[u8; BYTES], request: &Request) -> Option<Self> {
        request.payload_len()?;
        if &bytes[..8] != RESPONSE
            || !zero(&bytes[12..16])
            || !zero(&bytes[52..56])
            || !zero(&bytes[64..HEADER])
        {
            return None;
        }
        let reply = Self {
            status: u32_at(bytes, 8),
            device: u64_at(bytes, 16),
            queue: u64_at(bytes, 24),
            buffer: u64_at(bytes, 32),
            fence: u64_at(bytes, 40),
            length: u32_at(bytes, 48),
            elapsed_ns: u64_at(bytes, 56),
        };
        let mut expected = Self {
            status: reply.status,
            ..Self::default()
        };
        match reply.status {
            status::OK => {
                expected.queue = request.queue;
                match request.op {
                    kind if op::is_open(kind) && reply.queue != 0 && reply.device != 0 => {
                        expected.device = if op::is_approved(kind) {
                            reply.device
                        } else {
                            request.device
                        };
                        expected.queue = reply.queue;
                    }
                    op::ALLOC if reply.buffer != 0 => expected.buffer = reply.buffer,
                    op::COPY | op::COPY_TIMED if reply.fence != 0 => expected.fence = reply.fence,
                    op::READ => expected.length = request.length,
                    op::WRITE | op::FREE | op::CLOSE => (),
                    _ => return None,
                }
            }
            status::QUEUED | status::RUNNING | status::COMPLETE | status::FAILED | status::LOST
                if op::is_poll(request.op) && reply.queue != 0 =>
            {
                expected.queue = request.queue;
                expected.fence = request.fence;
                if request.op == op::POLL_TIMED && reply.status == status::COMPLETE {
                    expected.elapsed_ns = reply.elapsed_ns;
                }
            }
            status::BUSY
            | status::INVALID
            | status::STALE
            | status::NO_SPACE
            | status::UNAVAILABLE
            | status::FAILED
            | status::LOST => (),
            _ => return None,
        }
        (reply == expected && zero(&bytes[HEADER + expected.length as usize..])).then_some(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_modes_require_exact_device_selection_and_no_other_fields() {
        let mut bytes = [0; BYTES];
        for (kind, device) in [
            (op::OPEN, 42),
            (op::OPEN_APPROVED, 0),
            (op::OPEN_PERSISTENT, 42),
            (op::OPEN_APPROVED_PERSISTENT, 0),
        ] {
            let request = Request {
                op: kind,
                device,
                ..Request::default()
            };
            assert_eq!(request.encode(&mut bytes, &[1]), None);
            request.encode(&mut bytes, &[]).unwrap();
            assert_eq!(Request::decode(&bytes), Some(request));
            for i in [12, 24, 32, 40, 48, 56, 60, 64, 68, HEADER, BYTES - 1] {
                let mut bad = bytes;
                bad[i] = 1;
                assert_eq!(Request::decode(&bad), None, "op {kind} byte {i}");
            }
            bytes[16] ^= 42;
            assert_eq!(Request::decode(&bytes), None);
        }
    }

    #[test]
    fn persistent_open_replies_require_a_queue_and_the_correct_device() {
        let mut bytes = [0; BYTES];
        for (kind, device) in [(op::OPEN_PERSISTENT, 42), (op::OPEN_APPROVED_PERSISTENT, 0)] {
            let request = Request {
                op: kind,
                device,
                ..Request::default()
            };
            let ok = Reply {
                queue: 9,
                device: 42,
                ..Reply::default()
            };
            ok.encode(&mut bytes);
            assert_eq!(Reply::decode(&bytes, &request), Some(ok));
            for i in [32, 40, 48, HEADER] {
                let mut bad = bytes;
                bad[i] = 1;
                assert_eq!(Reply::decode(&bad, &request), None);
            }
            for bad in [
                Reply { device: 0, ..ok },
                Reply { queue: 0, ..ok },
                Reply {
                    status: status::COMPLETE,
                    ..ok
                },
                Reply {
                    status: status::UNAVAILABLE,
                    ..ok
                },
            ] {
                bad.encode(&mut bytes);
                assert_eq!(Reply::decode(&bytes, &request), None);
            }
            let other = Reply { device: 43, ..ok };
            other.encode(&mut bytes);
            assert_eq!(
                Reply::decode(&bytes, &request),
                (device == 0).then_some(other)
            );
        }
    }

    #[test]
    fn exact_request_shape_and_inline_payload_only() {
        let mut bytes = [0xff; BYTES];
        let q = Request {
            op: op::WRITE,
            queue: 9,
            buffer: 7,
            offset: 4094,
            length: 2,
            ..Request::default()
        };
        q.encode(&mut bytes, &[0x55, 0xaa]).unwrap();
        assert_eq!(Request::decode(&bytes), Some(q));
        assert_eq!(&bytes[HEADER..HEADER + 2], &[0x55, 0xaa]);
        for i in [
            0,
            8,
            12,
            16,
            24,
            32,
            40,
            48,
            60,
            68,
            95,
            HEADER + 2,
            BYTES - 1,
        ] {
            let mut bad = bytes;
            bad[i] ^= if bad[i] == 0 { 1 } else { bad[i] };
            assert_eq!(Request::decode(&bad), None, "byte {i}");
        }
        bytes[8] = op::READ as u8;
        assert!(Request::decode(&bytes).is_none());
        assert_eq!(q.encode(&mut bytes, &[1]), None);
        assert!(zero(&bytes));
    }

    #[test]
    fn reject_empty_wrapping_and_aliased_copies_from_untrusted_bytes() {
        let q = Request {
            op: op::COPY,
            queue: 5,
            buffer: 1,
            other: 2,
            length: MAX_BUFFER_BYTES as u32,
            ..Request::default()
        };
        let mut bytes = [0; BYTES];
        q.encode(&mut bytes, &[]).unwrap();
        assert_eq!(Request::decode(&bytes), Some(q));
        for (start, word) in [
            (40, 0),
            (40, 1),
            (56, u32::MAX),
            (60, 1),
            (60, u32::MAX),
            (64, 0),
            (64, MAX_BUFFER_BYTES as u32 + 1),
        ] {
            let mut bad = bytes;
            bad[start..start + 4].copy_from_slice(&word.to_le_bytes());
            assert!(Request::decode(&bad).is_none());
        }
    }

    #[test]
    fn large_alloc_and_copy_use_only_metadata() {
        let mut bytes = [0xff; BYTES];
        assert_eq!(
            (BYTES, HEADER, MAX_BYTES, MAX_BUFFER_BYTES),
            (5184, 96, 4096, 65536)
        );
        for length in [4096, 4097, 65536] {
            let alloc = Request {
                op: op::ALLOC,
                queue: 9,
                length,
                ..Request::default()
            };
            let copy = Request {
                op: op::COPY,
                buffer: 3,
                other: 4,
                offset: (65536 - length) / 2,
                other_offset: 65536 - length,
                ..alloc
            };
            for req in [
                alloc,
                copy,
                Request {
                    op: op::COPY_TIMED,
                    ..copy
                },
            ] {
                assert!(req.encode(&mut bytes, &[1]).is_none());
                req.encode(&mut bytes, &[]).unwrap();
                assert_eq!(Request::decode(&bytes), Some(req));
                assert!(zero(&bytes[HEADER..]));
                bytes[HEADER] = 1;
                assert_eq!(Request::decode(&bytes), None);
                for bad_len in [0u32, 65537, u32::MAX] {
                    bytes[HEADER] = 0;
                    bytes[64..68].copy_from_slice(&bad_len.to_le_bytes());
                    assert_eq!(Request::decode(&bytes), None);
                }
            }
        }
    }

    #[test]
    fn host_exchange_ends_at_buffer_boundary_and_fits_the_mailbox() {
        let mut bytes = [0; BYTES];
        for op in [op::READ, op::WRITE] {
            let data = [0x55; MAX_BYTES];
            for length in [1, 4096] {
                let request = Request {
                    op,
                    queue: 1,
                    buffer: 4,
                    offset: 65536 - length,
                    length,
                    ..Request::default()
                };
                let input = if op == op::WRITE {
                    &data[..length as usize]
                } else {
                    &[]
                };
                request.encode(&mut bytes, input).unwrap();
                assert_eq!(Request::decode(&bytes), Some(request));
                for (offset, len) in [
                    (request.offset + 1, length),
                    (u32::MAX, 1),
                    (0, 0),
                    (0, 4097),
                    (0, 65536),
                    (0, u32::MAX),
                ] {
                    let mut bad = bytes;
                    bad[56..60].copy_from_slice(&offset.to_le_bytes());
                    bad[64..68].copy_from_slice(&len.to_le_bytes());
                    assert_eq!(Request::decode(&bad), None);
                }
            }
        }
    }

    #[test]
    fn oversized_read_reply_cannot_expose_payload_or_index_past_mailbox() {
        let request = Request {
            op: op::READ,
            queue: 9,
            buffer: 8,
            length: MAX_BYTES as u32,
            ..Request::default()
        };
        for length in [4097, 65536, u32::MAX] {
            let mut bytes = [0x99; BYTES];
            Reply {
                queue: request.queue,
                length,
                ..Reply::default()
            }
            .encode(&mut bytes);
            assert!(zero(&bytes[HEADER..]));
            assert_eq!(Reply::decode(&bytes, &request), None);
            assert_eq!(Reply::decode(&bytes, &Request { length, ..request }), None);
        }
    }

    #[test]
    fn timed_poll_accepts_elapsed_ns_only_on_its_complete_fence() {
        let poll = Request {
            op: op::POLL_TIMED,
            queue: 9,
            fence: 7,
            ..Request::default()
        };
        let plain = Request {
            op: op::POLL,
            ..poll
        };
        let mut bytes = [0; BYTES];
        poll.encode(&mut bytes, &[]).unwrap();
        assert_eq!(u32_at(&bytes, 8), 13);
        assert_eq!(Request::decode(&bytes), Some(poll));
        for index in [16, 32, 40, 48, 56, 63, 64, HEADER] {
            let mut bad = bytes;
            bad[index] ^= if index == 48 { 7 } else { 1 };
            assert_eq!(Request::decode(&bad), None);
        }
        let complete = Reply {
            status: status::COMPLETE,
            queue: 9,
            fence: 7,
            elapsed_ns: 0x1122_3344_5566_7788,
            ..Reply::default()
        };
        complete.encode(&mut bytes);
        assert_eq!(&bytes[56..64], &complete.elapsed_ns.to_le_bytes());
        assert_eq!(Reply::decode(&bytes, &poll), Some(complete));
        assert_eq!(Reply::decode(&bytes, &plain), None);
        for index in [24, 40, 48, 52, 55, 64, 95, HEADER, BYTES - 1] {
            let mut bad = bytes;
            bad[index] ^= 1;
            assert_eq!(Reply::decode(&bad, &poll), None);
        }
        for state in [
            status::QUEUED,
            status::RUNNING,
            status::COMPLETE,
            status::FAILED,
            status::LOST,
        ] {
            let reply = Reply {
                status: state,
                elapsed_ns: 0,
                ..complete
            };
            reply.encode(&mut bytes);
            assert!(zero(&bytes[56..64]));
            assert_eq!(Reply::decode(&bytes, &poll), Some(reply));
            assert_eq!(Reply::decode(&bytes, &plain), Some(reply));
            bytes[63] = 1;
            assert_eq!(Reply::decode(&bytes, &plain), None);
            if state != status::COMPLETE {
                assert_eq!(Reply::decode(&bytes, &poll), None);
            }
        }
        Reply {
            status: status::STALE,
            ..Reply::default()
        }
        .encode(&mut bytes);
        bytes[56] = 1;
        assert_eq!(Reply::decode(&bytes, &poll), None);
    }

    #[test]
    fn timed_copy_accepts_a_fence_without_inline_data_or_early_timing() {
        let copy = Request {
            op: op::COPY_TIMED,
            queue: 9,
            buffer: 3,
            other: 4,
            length: 65536,
            ..Request::default()
        };
        let mut bytes = [0; BYTES];
        copy.encode(&mut bytes, &[]).unwrap();
        assert_eq!(u32_at(&bytes, 8), 12);
        assert_eq!(Request::decode(&bytes), Some(copy));
        for i in [40, 48, 56, 60, HEADER] {
            let mut bad = bytes;
            bad[i] = if i == 40 { 3 } else { 1 };
            assert_eq!(Request::decode(&bad), None);
        }
        let reply = Reply {
            queue: 9,
            fence: 4,
            ..Reply::default()
        };
        reply.encode(&mut bytes);
        assert_eq!(Reply::decode(&bytes, &copy), Some(reply));
        for i in [40, 48, 56, 63, HEADER] {
            let mut bad = bytes;
            bad[i] = if i == 40 { 0 } else { 1 };
            assert_eq!(Reply::decode(&bad, &copy), None);
        }
    }

    #[test]
    fn replies_preserve_only_requested_read_bytes() {
        let mut bytes = [0x33; BYTES];
        let q = Request {
            op: op::READ,
            queue: 1,
            buffer: 2,
            length: 3,
            ..Request::default()
        };
        let response = Reply {
            queue: 1,
            length: 3,
            ..Reply::default()
        };
        response.encode(&mut bytes);
        assert_eq!(Reply::decode(&bytes, &q), Some(response));
        assert_eq!(&bytes[HEADER..HEADER + 3], &[0x33; 3]);
        for i in [0, 8, 12, 16, 24, 32, 40, 48, 52, HEADER + 3, BYTES - 1] {
            let mut bad = bytes;
            bad[i] ^= 1;
            assert_eq!(Reply::decode(&bad, &q), None);
        }
        Reply {
            status: status::STALE,
            ..Reply::default()
        }
        .encode(&mut bytes);
        assert!(zero(&bytes[HEADER..]));
        assert_eq!(Reply::decode(&bytes, &q).unwrap().status, status::STALE);
        bytes[48..52].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Reply::decode(&bytes, &q), None);
    }
}
