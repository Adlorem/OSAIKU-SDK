//! Public compressed-video RPC. Addresses, DMA handles and command words never
//! cross this boundary. READ returns packed NV12 from a retired decoded picture.
pub const MAGIC: &[u8; 8] = b"OSAVP901";
pub const HEADER: usize = 64;
pub const CHUNK: usize = super::backend::MAX_PAYLOAD - HEADER;
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
pub const STREAMS: usize = 2;
/// Maximum live picture leases on a backend, including closed streams.
pub const PICTURE_LEASES: usize = 64;
pub const MAX_WIDTH: u32 = 1920;
pub const MAX_HEIGHT: u32 = 1088;
/// OPEN selects one of these driver-owned pipelines. AVC WRITE carries one
/// Annex B access unit, including its SPS and PPS on the first IDR after RESET.
/// A successful START returns a retired NV12 picture in decode order.
pub mod codec {
    pub const VP9: u32 = 0;
    pub const AVC: u32 = 1;
    pub const NV12: u32 = 2;
}
pub mod op {
    pub const OPEN: u32 = 1;
    pub const WRITE: u32 = 2;
    pub const DECODE: u32 = 3;
    pub const READ: u32 = 4;
    pub const RESET: u32 = 5;
    pub const CLOSE: u32 = 6;
    /// Register the stream's CPU-only NV12 output mapping.
    pub const OUTPUT: u32 = 7;
    /// Decode one sample. A backend can park this CALL until the final picture
    /// receipt. Older backends reply with status 2 and accept a later POLL.
    pub const START: u32 = 8;
    pub const POLL: u32 = 9;
    /// Release one retired picture, including after decoder close or reset.
    pub const RELEASE_PICTURE: u32 = 10;
    /// Explicit pixel access for software painting and canvas capture.
    pub const READ_PICTURE: u32 = 11;
    /// Make one retired picture of this stream its currently shown picture.
    /// A desktop compositor importing a window layer from this stream uses the
    /// newest shown picture, so a player can replace the movie frame without
    /// republishing its window. Backends without the operation refuse it.
    pub const SHOW_PICTURE: u32 = 12;
    /// Queue one retired picture of this stream for the display time in
    /// args[1..3] (low and high half, milliseconds of the system clock). A
    /// compositor importing a window layer of this stream uses the newest
    /// queued picture due by the target refresh of the scene. When a repaint
    /// has no target, only elapsed display times qualify. Queue in display order.
    pub const QUEUE_PICTURE: u32 = 13;
    /// Forget queued pictures: later imports use the window's own picture.
    pub const FLUSH_PICTURES: u32 = 14;
}
/// A START may wait for a free destination. Access to an already returned
/// picture must be able to finish in the meantime. Only one such request
/// may accompany a START. All stream mutations (including RESET and CLOSE)
/// remain exclusive, and picture operations stay ordered with each other.
/// Callers still have to validate the full Record and authenticate its owner.
pub const fn may_overlap(a: u32, b: u32) -> bool {
    use op::*;
    const fn picture(op: u32) -> bool {
        matches!(
            op,
            RELEASE_PICTURE | READ_PICTURE | SHOW_PICTURE | QUEUE_PICTURE | FLUSH_PICTURES
        )
    }
    (a == START && picture(b)) || (b == START && picture(a))
}

/// The compositor begins a movie scene this long before the display refresh
/// that shows it.
pub const QUEUE_LEAD_MS: u64 = 28;
/// Pictures of one stream waiting for their display time.
pub const QUEUE_PICTURES: usize = 4;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_message_has_no_command_or_address_fields() {
        let mut b = [0; HEADER + 2];
        let mut m = Record::new(op::WRITE, 9);
        m.args[..2].copy_from_slice(&[0, 2]);
        m.encode(&mut b);
        assert_eq!(Record::request(&b), Some(m));
        m.args[0] = 1;
        m.encode(&mut b);
        assert!(Record::request(&b).is_none());
        b[..8].copy_from_slice(b"CMLRPC01");
        assert!(Record::request(&b).is_none());
        m = Record::new(op::READ, 9);
        m.args[1] = CHUNK as u32 + 1;
        m.encode(&mut b);
        assert!(Record::request(&b[..HEADER]).is_none());
        m = Record::new(op::OPEN, 0);
        m.args[..2].copy_from_slice(&[1920, 1080]);
        m.encode(&mut b);
        assert_eq!(Record::request(&b[..HEADER]), Some(m));
        assert!(Record::request(&b).is_none());
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Record {
    pub op: u32,
    pub error: u32,
    pub stream: u64,
    pub args: [u32; 6],
}
impl Record {
    pub fn new(op: u32, stream: u64) -> Self {
        Self {
            op,
            stream,
            ..Self::default()
        }
    }
    pub fn encode(self, dst: &mut [u8]) {
        let b = &mut dst[..HEADER];
        b.fill(0);
        b[..8].copy_from_slice(MAGIC);
        b[8..12].copy_from_slice(&self.op.to_le_bytes());
        b[12..16].copy_from_slice(&self.error.to_le_bytes());
        b[16..24].copy_from_slice(&self.stream.to_le_bytes());
        for (slot, word) in b[24..48].chunks_exact_mut(4).zip(self.args) {
            slot.copy_from_slice(&word.to_le_bytes());
        }
    }
    pub fn decode(b: &[u8]) -> Option<Self> {
        if b.len() < HEADER || b.get(..8)? != MAGIC || b[48..HEADER].iter().any(|&v| v != 0) {
            return None;
        }
        let word = |i| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        Some(Self {
            op: word(8),
            error: word(12),
            stream: u64::from_le_bytes(b[16..24].try_into().ok()?),
            args: core::array::from_fn(|i| word(24 + 4 * i)),
        })
    }
    pub fn request(b: &[u8]) -> Option<Self> {
        let m = Self::decode(b)?;
        let [a, n, ..] = m.args;
        if m.error != 0 || (m.op == op::OPEN) != (m.stream == 0) {
            return None;
        }
        let used = match m.op {
            op::OPEN
                if (1..=MAX_WIDTH).contains(&a)
                    && (1..=MAX_HEIGHT).contains(&n)
                    && m.args[2] <= 1
                    && (m.args[3] == 0 || (m.args[2] == 1 && matches!(m.args[3], 1 | 2 | 5)))
                    && match m.args[4] {
                        codec::VP9 => m.args[5] == 0,
                        codec::AVC | codec::NV12 => {
                            m.args[2] == 1 && a % 2 == 0 && n % 2 == 0 && m.args[5] <= 1
                        }
                        _ => false,
                    } =>
            {
                6
            }
            op::WRITE
                if b.len() > HEADER
                    && b.len() - HEADER <= CHUNK
                    && n > 0
                    && n as usize <= MAX_FRAME
                    && (a as usize).checked_add(b.len() - HEADER)? <= n as usize =>
            {
                2
            }
            op::DECODE
            | op::RESET
            | op::CLOSE
            | op::OUTPUT
            | op::START
            | op::POLL
            | op::FLUSH_PICTURES => 0,
            op::RELEASE_PICTURE | op::SHOW_PICTURE if a != 0 => 1,
            op::QUEUE_PICTURE if a != 0 && (n, m.args[2]) != (0, 0) => 3,
            op::READ_PICTURE if a != 0 && m.args[2] != 0 && m.args[2] as usize <= CHUNK => 3,
            op::READ if n != 0 && n as usize <= CHUNK => 2,
            _ => return None,
        };
        (m.args[used..].iter().all(|&v| v == 0) && (m.op == op::WRITE || b.len() == HEADER))
            .then_some(m)
    }
}

#[cfg(test)]
mod surface_tests {
    use super::*;
    #[test]
    fn surface_open_and_retained_picture_requests_keep_their_own_bounds() {
        let mut wire = [0; HEADER];
        let accepts = |op, stream, args| {
            let mut r = Record::new(op, stream);
            r.args = args;
            r
        };
        for (r, valid) in [
            (accepts(op::OPEN, 0, [640, 360, 1, 2, 0, 0]), true),
            (accepts(op::OPEN, 0, [640, 360, 1, 1, codec::AVC, 1]), true),
            (accepts(op::OPEN, 0, [640, 360, 1, 2, codec::NV12, 0]), true),
            (accepts(op::OPEN, 0, [639, 360, 1, 1, codec::AVC, 1]), false),
            (
                accepts(op::OPEN, 0, [640, 360, 0, 0, codec::NV12, 0]),
                false,
            ),
            (accepts(op::OPEN, 0, [640, 360, 1, 1, 8, 0]), false),
            (accepts(op::OPEN, 0, [640, 360, 1, 1, 0, 1]), false),
            (accepts(op::OPEN, 0, [640, 360, 1, 9, 0, 0]), false),
            (accepts(op::OPEN, 0, [640, 360, 0, 2, 0, 0]), false),
            (accepts(op::RELEASE_PICTURE, 3, [1, 0, 0, 0, 0, 0]), true),
            (accepts(op::SHOW_PICTURE, 3, [1, 0, 0, 0, 0, 0]), true),
            (accepts(op::SHOW_PICTURE, 3, [0, 0, 0, 0, 0, 0]), false),
            (accepts(op::SHOW_PICTURE, 3, [1, 1, 0, 0, 0, 0]), false),
            (accepts(op::QUEUE_PICTURE, 3, [1, 41708, 0, 0, 0, 0]), true),
            (accepts(op::QUEUE_PICTURE, 3, [1, 0, 1, 0, 0, 0]), true),
            (accepts(op::QUEUE_PICTURE, 3, [1, 0, 0, 0, 0, 0]), false),
            (accepts(op::QUEUE_PICTURE, 3, [0, 41708, 0, 0, 0, 0]), false),
            (accepts(op::QUEUE_PICTURE, 3, [1, 41708, 0, 1, 0, 0]), false),
            (accepts(op::QUEUE_PICTURE, 0, [1, 41708, 0, 0, 0, 0]), false),
            (accepts(op::FLUSH_PICTURES, 3, [0; 6]), true),
            (accepts(op::FLUSH_PICTURES, 3, [1, 0, 0, 0, 0, 0]), false),
            (
                accepts(op::READ_PICTURE, 3, [1, 0, CHUNK as u32, 0, 0, 0]),
                true,
            ),
            (
                accepts(op::READ_PICTURE, 3, [1, 0, CHUNK as u32 + 1, 0, 0, 0]),
                false,
            ),
            (accepts(op::READ_PICTURE, 3, [0, 0, 1, 0, 0, 0]), false),
        ] {
            r.encode(&mut wire);
            assert_eq!(Record::request(&wire).is_some(), valid);
        }
    }
}
