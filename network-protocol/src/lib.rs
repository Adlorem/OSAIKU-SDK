#![no_std]
//! Versioned, copied network service requests. Handles never contain addresses.
pub const SYSCALL: u64 = 408;
pub const BYTES: usize = 1152;
pub const PAYLOAD: usize = 1024;
/// A physically enabled Assistant may answer solicited datagrams on this LAN port.
pub const REMOTE_WORK_PORT: u16 = 47622;
pub const MAGIC: u64 = 0x3154454e4941534f;
/// Out-of-line TCP SEND/RECEIVE limit. The fixed message stays BYTES long;
/// the bulk form of SYSCALL passes `[0, message, BYTES, buffer, capacity]`
/// and the kernel copies at most this many bytes through its own bounded
/// per-request staging. Buffers are never forwarded as addresses.
pub const BULK: usize = 32 * 1024;
/// Storage bound shared by the broker and IPv4 service, not a concurrency target.
pub const CLIENT_SLOTS: usize = 32;
/// Lasting connections (`control::lasting`) share those slots. These bounds
/// keep room for ordinary transfers of every application.
pub const LASTING_SLOTS: usize = 12;
pub const LASTING_PER_APPLICATION: usize = 8;
/// Submissions the broker holds at once: one for each handle, and a second one
/// for a lasting connection, which reads and writes side by side.
pub const RECEIPTS: usize = CLIENT_SLOTS + LASTING_SLOTS;
pub const TCP_WINDOW: usize = 8 * 1024 * 1024;
/// Flags are operation-specific. Applications may only opt into independent submission.
pub mod flag {
    /// Opt in per submission. Independent handles may finish in any order.
    /// Consumed by the broker, never forwarded to the service.
    pub const INDEPENDENT: u64 = 1 << 61;
    /// TAKE/COMPLETE: the request's bytes travel in the bulk buffer, not `data`.
    pub const BULK: u64 = 1 << 62;
}
pub mod control;
pub mod op {
    pub const CONFIGURE: u64 = 1;
    pub const GRANT: u64 = 2;
    pub const REVOKE: u64 = 3;
    pub const OPEN: u64 = 4;
    pub const SEND: u64 = 5;
    pub const RECEIVE: u64 = 6;
    pub const CLOSE: u64 = 7;
    pub const RESOLVE: u64 = 8;
    pub const STATUS: u64 = 9;
    pub const CANCEL: u64 = 10;
    pub const POLL: u64 = 11;
    /// Suggested maximum (budget) and initial parallelism (kind).
    pub const CAPACITY: u64 = 12;
    /// Snapshot of this endpoint's still waiting receipt IDs. Does not consume them.
    pub const WAITING: u64 = 13;
    pub const TAKE: u64 = 20;
    pub const COMPLETE: u64 = 21;
    pub const CONFIGURATION: u64 = 22;
    pub const VALIDATE: u64 = 23;
    pub const LINK_STATE: u64 = 24;
    /// Network service only. Eight little-endian Unix UTC microseconds for the applied epoch.
    pub const PUBLISH_UTC: u64 = 25;
    pub const OVERVIEW: u64 = 30;
    pub const PUBLISH_STATE: u64 = 31;
    pub const CONTROL: u64 = 32;
    pub const POLICY_TAKE: u64 = 33;
    pub const POLICY_DECIDE: u64 = 34;
    pub const CONTROL_POLL: u64 = 35;
    pub const OUTBOUND_REQUEST: u64 = 36;
    pub const OUTBOUND_ROW: u64 = 37;
    pub const OUTBOUND_DECIDE: u64 = 38;
    pub const OUTBOUND_RESULT: u64 = 39;
    pub const OUTBOUND_REVOKE: u64 = 40;
    pub const OUTBOUND_LIST: u64 = 41;
}
pub mod kind {
    pub const UDP: u64 = 1;
    pub const TCP: u64 = 2;
    pub const DNS: u64 = 3;
    /// Minted only by the protected Assistant's physical share action.
    pub const REMOTE_WORK: u64 = 4;
}
pub mod mode {
    pub const OFFLINE: u64 = 0;
    pub const STATIC: u64 = 1;
    pub const DHCP: u64 = 2;
}
/// Stable STATUS values; independent of the IP stack's internal state enum.
pub mod state {
    pub const CLOSED: u64 = 0;
    pub const CONNECTING: u64 = 1;
    pub const CONNECTED: u64 = 2;
    pub const CLOSING: u64 = 3;
}
pub mod error {
    pub const INVALID: i64 = -5;
    pub const DENIED: i64 = -8;
    pub const LIMIT: i64 = -10;
    pub const UNSUPPORTED: i64 = -11;
    pub const STALE: i64 = -12;
    pub const BUSY: i64 = -13;
    pub const TIMEOUT: i64 = -14;
    pub const OFFLINE: i64 = -15;
    /// The peer has said all it wanted, or nobody listens to it any more.
    pub const CLOSED: i64 = -16;
    /// RECEIVE: the connection broke before the peer had said all it wanted.
    pub const RESET: i64 = -17;
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Message {
    pub operation: u64,
    pub id: u64,
    pub owner: u64,
    pub handle: u64,
    pub epoch: u64,
    pub deadline: u64,
    pub budget: u64,
    pub kind: u64,
    pub address: u64,
    pub port: u64,
    pub flags: u64,
    pub length: u64,
    pub result: i64,
    pub data: [u8; PAYLOAD],
}
impl Message {
    pub const fn new(operation: u64) -> Self {
        Self {
            operation,
            id: 0,
            owner: 0,
            handle: 0,
            epoch: 0,
            deadline: 0,
            budget: 0,
            kind: 0,
            address: 0,
            port: 0,
            flags: 0,
            length: 0,
            result: 0,
            data: [0; PAYLOAD],
        }
    }
    pub fn encode(&self) -> [u8; BYTES] {
        let mut b = [0; BYTES];
        for (i, n) in [
            MAGIC,
            1,
            self.operation,
            self.id,
            self.owner,
            self.handle,
            self.epoch,
            self.deadline,
            self.budget,
            self.kind,
            self.address,
            self.port,
            self.flags,
            self.length,
            self.result as u64,
            0,
        ]
        .into_iter()
        .enumerate()
        {
            b[i * 8..i * 8 + 8].copy_from_slice(&n.to_le_bytes());
        }
        b[128..].copy_from_slice(&self.data);
        b
    }
    pub fn decode(b: &[u8]) -> Result<Self, i64> {
        Self::decode_with_bulk(b, 0)
    }
    /// Only TCP data messages can describe bytes in a separate syscall buffer.
    /// TAKE and POLL replies retain the original SEND or RECEIVE operation.
    pub fn decode_with_bulk(b: &[u8], capacity: usize) -> Result<Self, i64> {
        if b.len() != BYTES || capacity > BULK {
            return Err(error::INVALID);
        }
        let n = |i: usize| u64::from_le_bytes(b[i * 8..i * 8 + 8].try_into().unwrap());
        let operation = n(2);
        let limit = if capacity != 0 && matches!(operation, op::SEND | op::RECEIVE | op::COMPLETE) {
            capacity
        } else {
            PAYLOAD
        };
        if n(0) != MAGIC
            || n(1) != 1
            || n(15) != 0
            || n(13) > limit as u64
            || !matches!(operation,1..=13|20..=25|30..=41)
        {
            return Err(error::INVALID);
        }
        let mut m = Self {
            operation,
            id: n(3),
            owner: n(4),
            handle: n(5),
            epoch: n(6),
            deadline: n(7),
            budget: n(8),
            kind: n(9),
            address: n(10),
            port: n(11),
            flags: n(12),
            length: n(13),
            result: n(14) as i64,
            data: [0; PAYLOAD],
        };
        m.data.copy_from_slice(&b[128..]);
        Ok(m)
    }
    pub fn payload(&self) -> Result<&[u8], i64> {
        self.data.get(..self.length as usize).ok_or(error::INVALID)
    }
}
/// Network-order IPv4 bytes in a portable integer, never a native sockaddr.
pub fn ipv4(bytes: [u8; 4]) -> u64 {
    u32::from_be_bytes(bytes) as u64
}
pub fn unicast(address: u64) -> bool {
    address <= u32::MAX as u64 && !matches!((address >> 24) as u8, 0 | 127 | 224..=255)
}
/// Addresses that lead to devices nearby and never to the internet: private
/// networks, link-local ones and the shared range of an operator.
pub fn private(address: u64) -> bool {
    let within = |[a, b]: [u8; 2], bits: u32| {
        address <= u32::MAX as u64 && (address ^ ipv4([a, b, 0, 0])) >> (32 - bits) == 0
    };
    within([10, 0], 8)
        || within([172, 16], 12)
        || within([192, 168], 16)
        || within([169, 254], 16)
        || within([100, 64], 10)
}
pub fn hostname(name: &[u8]) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split(|b| *b == b'.').all(|s| {
            !s.is_empty()
                && s.len() <= 63
                && s[0].is_ascii_alphanumeric()
                && s[s.len() - 1].is_ascii_alphanumeric()
                && s.iter()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        })
}
