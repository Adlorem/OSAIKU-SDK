//! Copied Ethernet frames in the negotiated CPU-only Wi-Fi exchange pages.
use crate::{
    direct::{Message, MAX_BATCH, PAGE},
    Error,
};

pub const TX: u64 = 13;
pub const RX: u64 = 14;
pub const DONE: u64 = 15;
pub const SLOTS: usize = 256;
pub const MAX_FRAME: usize = 1514;

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
pub struct Frame {
    pub token: u16,
    pub length: u16,
    pub status: u16,
}
impl Frame {
    fn validate(self) -> Result<(), Error> {
        if usize::from(self.token) >= SLOTS
            || !(14..=MAX_FRAME).contains(&usize::from(self.length))
            || self.status > 1
        {
            return Err(Error::Range);
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct Batch {
    frames: [Frame; MAX_BATCH],
    count: usize,
}
impl Batch {
    pub fn frames(&self) -> &[Frame] {
        &self.frames[..self.count]
    }
    pub fn push(&mut self, frame: Frame) -> Result<(), Error> {
        frame.validate()?;
        *self.frames.get_mut(self.count).ok_or(Error::Size)? = frame;
        self.count += 1;
        Ok(())
    }
    /// TX rows refer to consecutive bytes in the client TX page. No peer
    /// pointer, offset, or partially accepted prefix travels across the ABI.
    pub fn tx_request(m: &Message) -> Result<Self, Error> {
        let n = usize::try_from(m.length).map_err(|_| Error::Size)?;
        if !(1..=MAX_BATCH).contains(&n) || m.data[n * 24..].iter().any(|&b| b != 0) {
            return Err(Error::Size);
        }
        let mut batch = Self::default();
        let mut bytes = 0;
        for row in m.data[..n * 24].chunks_exact(24) {
            let word = |i: usize| u64::from_le_bytes(row[i..i + 8].try_into().unwrap());
            if word(0) != TX {
                return Err(Error::Kind);
            }
            let token = u16::try_from(word(8)).map_err(|_| Error::Range)?;
            let length = u16::try_from(word(16)).map_err(|_| Error::Range)?;
            if batch.frames().iter().any(|f| f.token == token) {
                return Err(Error::Range);
            }
            batch.push(Frame {
                token,
                length,
                status: 0,
            })?;
            bytes += u64::from(length);
        }
        if bytes > PAGE {
            return Err(Error::Size);
        }
        Ok(batch)
    }
    /// RX and TX-done responses use compact, fixed-width rows. A mailbox
    /// response retains the request's length and sequence.
    pub fn reply(&self, m: &mut Message) {
        m.data.fill(0);
        m.data[0] = self.count as u8;
        for (f, row) in self.frames().iter().zip(m.data[1..].chunks_exact_mut(6)) {
            row[..2].copy_from_slice(&f.token.to_le_bytes());
            row[2..4].copy_from_slice(&f.length.to_le_bytes());
            row[4..6].copy_from_slice(&f.status.to_le_bytes());
        }
    }
    pub fn read_reply(m: &Message, kind: u64) -> Result<Self, Error> {
        Self::read_reply_bounded(m, kind, PAGE as usize)
    }
    pub fn read_reply_bounded(m: &Message, kind: u64, rx_bytes: usize) -> Result<Self, Error> {
        let n = usize::from(m.data[0]);
        if !matches!(kind, RX | DONE)
            || n > MAX_BATCH
            || m.data[1 + n * 6..].iter().any(|&b| b != 0)
        {
            return Err(Error::Size);
        }
        let mut batch = Self::default();
        let mut bytes = 0;
        for row in m.data[1..1 + n * 6].chunks_exact(6) {
            let word = |i: usize| u16::from_le_bytes([row[i], row[i + 1]]);
            let f = Frame {
                token: word(0),
                length: word(2),
                status: word(4),
            };
            if kind == RX && (f.token != 0 || f.status != 0)
                || kind == DONE && batch.frames().iter().any(|p| p.token == f.token)
            {
                return Err(Error::Range);
            }
            bytes += u64::from(f.length);
            batch.push(f)?;
        }
        if kind == RX && bytes > (rx_bytes as u64).min(crate::direct::BATCH_COPY_BYTES - PAGE) {
            return Err(Error::Size);
        }
        Ok(batch)
    }
}
