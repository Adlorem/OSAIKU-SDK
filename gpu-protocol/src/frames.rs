//! Finished pictures of a secondary GPU, on the existing GPU mailbox call.
//! The host decides which adapter may draw them and asks for the next one
//! only after the previous one was taken. A packet never names a process, an
//! adapter or an address of the device.
use crate::{u32_at, u64_at};

/// Third argument: `BYTES`. Fourth and fifth: the pixels and their length.
pub const SELECTOR: u64 = 2;
pub const BYTES: usize = 64;
const REQUEST: &[u8; 8] = b"OSAGFQ01";
const RESPONSE: &[u8; 8] = b"OSAGFR01";

pub mod op {
    /// Copy the newest picture that this process has not seen yet.
    pub const TAKE: u32 = 1;
    /// Let another application use the pictures.
    pub const CLOSE: u32 = 2;
    /// Keep the newest picture for a drawing of this process, without a copy.
    /// The reply has its number, which [`crate::render::PICTURE`] draws. It
    /// does not change until the next request of this process.
    pub const KEEP: u32 = 3;
    /// The window of this process has a layer ([`crate::render::PICTURE`]), and
    /// the desktop shows every new picture there by itself, until another
    /// request. The reply describes the newest one.
    pub const FLOW: u32 = 4;
    /// The same layer keeps its picture. Only for another size a new one is
    /// drawn.
    pub const STILL: u32 = 5;
    /// This application draws its own scene from now on. The card forgets
    /// every program, map and mesh of an earlier one. The reply is `READY`
    /// with the number of this scene, and no picture from before is an answer
    /// to a later request. It is `PLAIN` if the driver draws its own pictures,
    /// or `WAIT` while the driver has not started yet.
    pub const BEGIN: u32 = 6;
    /// One packet of the scene in the buffer of the pixels, see
    /// [`crate::scene3d`]. `READY` took it, `WAIT` means that the card has not
    /// read the last one yet and nothing was read, `REFUSED` that the card
    /// refused one since `BEGIN`.
    pub const SCENE: u32 = 7;
    /// Ask about the caller's current scene without sending a packet or
    /// requesting a picture. READY names the scene, WAIT means a packet is
    /// outstanding, REFUSED ends it, UNAVAILABLE means it was lost.
    pub const CHECK: u32 = 8;
}

/// The longest packet of a scene, with its header.
pub const PACKET_BYTES: usize = 1 << 20;

pub mod status {
    /// The buffer holds the picture that the reply describes.
    pub const READY: u32 = 1;
    /// No newer picture yet. The buffer was not changed.
    pub const WAIT: u32 = 2;
    /// The buffer has another size than `width * height * 4`.
    pub const SIZE: u32 = 3;
    /// The adapter does not draw now, see [`crate::cards::State`]. As an answer
    /// to a packet: the card has no scene of this application (any more), so
    /// begin again.
    pub const UNAVAILABLE: u32 = 4;
    /// Another application takes the pictures now.
    pub const BUSY: u32 = 5;
    pub const CLOSED: u32 = 6;
    /// The GPU of the desktop cannot read these pictures. They can be taken.
    pub const COPY: u32 = 7;
    /// The driver draws its own pictures and takes no scene.
    pub const PLAIN: u32 = 8;
    /// The card has refused a packet of this scene. Only `op::BEGIN` starts
    /// another one.
    pub const REFUSED: u32 = 9;
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Reply {
    pub status: u32,
    /// The system device ID of the adapter that draws.
    pub device: u64,
    pub width: u32,
    pub height: u32,
    /// Grows with every picture. Zero without one.
    pub number: u64,
    /// Drawing on the device, in microseconds, as reported by its driver.
    pub draw_us: u32,
    /// The copy to the computer by the clock of the device.
    pub copy_ns: u32,
    /// From the start of the copy to the interrupt, or zero without one.
    pub signal_us: u32,
    /// How many pictures the desktop has shown in the layer of this process.
    /// Only for `op::FLOW` and `op::STILL`.
    pub shown: u64,
}

/// What an application asks for. A wish for a size goes with every request but
/// `op::CLOSE` and `op::CHECK`. A driver that draws only one size ignores it, and the reply
/// names the size that counts. Hosts before protocol 1.1 refuse a request with a wish.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub op: u32,
    /// Width and height in pixels.
    pub size: Option<(u32, u32)>,
}
impl Request {
    pub fn encode(self) -> [u8; BYTES] {
        let (width, height) = self.size.unwrap_or((0, 0));
        let mut out = [0; BYTES];
        out[..8].copy_from_slice(REQUEST);
        out[8..12].copy_from_slice(&self.op.to_le_bytes());
        out[12..16].copy_from_slice(&width.to_le_bytes());
        out[16..20].copy_from_slice(&height.to_le_bytes());
        out
    }
    pub fn decode(bytes: &[u8; BYTES]) -> Option<Self> {
        let size = (u32_at(bytes, 12), u32_at(bytes, 16));
        let request = Self {
            op: u32_at(bytes, 8),
            size: (size != (0, 0)).then_some(size),
        };
        let valid = match request {
            Self {
                op: op::TAKE | op::KEEP | op::FLOW | op::STILL | op::BEGIN | op::SCENE,
                size: Some((width, height)),
            } => width != 0 && height != 0,
            Self { op, size: None } => (op::TAKE..=op::CHECK).contains(&op),
            _ => false,
        };
        (valid && request.encode() == *bytes).then_some(request)
    }
}
/// A request without a wish.
pub fn request(op: u32) -> [u8; BYTES] {
    Request { op, size: None }.encode()
}
pub fn requested(bytes: &[u8; BYTES]) -> Option<u32> {
    Request::decode(bytes).map(|r| r.op)
}

impl Reply {
    pub fn encode(self) -> [u8; BYTES] {
        let mut out = [0; BYTES];
        out[..8].copy_from_slice(RESPONSE);
        out[8..12].copy_from_slice(&self.status.to_le_bytes());
        out[12..16].copy_from_slice(&self.width.to_le_bytes());
        out[16..20].copy_from_slice(&self.height.to_le_bytes());
        out[24..32].copy_from_slice(&self.number.to_le_bytes());
        out[32..36].copy_from_slice(&self.draw_us.to_le_bytes());
        out[36..40].copy_from_slice(&self.copy_ns.to_le_bytes());
        out[40..44].copy_from_slice(&self.signal_us.to_le_bytes());
        out[48..56].copy_from_slice(&self.device.to_le_bytes());
        out[56..64].copy_from_slice(&self.shown.to_le_bytes());
        out
    }
    pub fn decode(bytes: &[u8; BYTES]) -> Option<Self> {
        let reply = Self {
            status: u32_at(bytes, 8),
            width: u32_at(bytes, 12),
            height: u32_at(bytes, 16),
            number: u64_at(bytes, 24),
            draw_us: u32_at(bytes, 32),
            copy_ns: u32_at(bytes, 36),
            signal_us: u32_at(bytes, 40),
            device: u64_at(bytes, 48),
            shown: u64_at(bytes, 56),
        };
        let valid = match reply.status {
            status::READY => reply.size().is_some() && reply.number != 0 && reply.device != 0,
            status::SIZE => reply.size().is_some() && reply.device != 0,
            status::WAIT
            | status::UNAVAILABLE
            | status::BUSY
            | status::CLOSED
            | status::COPY
            | status::PLAIN
            | status::REFUSED => true,
            _ => false,
        };
        (valid && reply.encode() == *bytes).then_some(reply)
    }
    /// Bytes of one picture.
    pub fn size(&self) -> Option<usize> {
        let pixels = self.width.checked_mul(self.height).filter(|n| *n != 0)?;
        pixels.checked_mul(4).map(|n| n as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_have_one_exact_form() {
        for op in [
            op::TAKE,
            op::CLOSE,
            op::KEEP,
            op::FLOW,
            op::STILL,
            op::BEGIN,
            op::SCENE,
            op::CHECK,
        ] {
            assert_eq!(requested(&request(op)), Some(op));
        }
        assert_eq!(requested(&request(0)), None);
        assert_eq!(requested(&request(9)), None);
        for status in [status::PLAIN, status::REFUSED] {
            let simple = Reply {
                status,
                ..Reply::default()
            };
            assert_eq!(Reply::decode(&simple.encode()), Some(simple));
        }
        for op in [op::KEEP, op::FLOW, op::STILL, op::BEGIN, op::SCENE] {
            let size = Some((1896, 791));
            let request = Request { op, size };
            assert_eq!(Request::decode(&request.encode()), Some(request));
        }
        let wish = Request {
            op: op::TAKE,
            size: Some((1320, 517)),
        };
        assert_eq!(Request::decode(&wish.encode()), Some(wish));
        assert_eq!(requested(&wish.encode()), Some(op::TAKE));
        for at in 0..BYTES {
            let mut bytes = wish.encode();
            bytes[at] ^= 0x80;
            assert_ne!(Request::decode(&bytes), Some(wish), "{at}");
        }
        for (op, size) in [
            (op::CLOSE, (64, 64)),
            (op::CHECK, (64, 64)),
            (op::TAKE, (0, 9)),
            (op::TAKE, (9, 0)),
        ] {
            let size = Some(size);
            assert_eq!(Request::decode(&Request { op, size }.encode()), None);
        }
        let reply = Reply {
            status: status::READY,
            device: 0x1_0100,
            width: 640,
            height: 360,
            number: 7,
            draw_us: 1,
            copy_ns: 2,
            signal_us: 3,
            shown: 4,
        };
        assert_eq!(Reply::decode(&reply.encode()), Some(reply));
        assert_eq!(reply.size(), Some(921_600));
        for at in 0..BYTES {
            let mut bytes = reply.encode();
            bytes[at] ^= 0x80;
            assert_ne!(Reply::decode(&bytes), Some(reply), "{at}");
            let mut bytes = request(op::TAKE);
            bytes[at] ^= 0x80;
            assert_eq!(requested(&bytes), None, "{at}");
        }
        for bad in [
            Reply { number: 0, ..reply },
            Reply { device: 0, ..reply },
            Reply { width: 0, ..reply },
            Reply {
                height: u32::MAX,
                ..reply
            },
            Reply { status: 0, ..reply },
        ] {
            assert_eq!(Reply::decode(&bad.encode()), None);
        }
    }
}
