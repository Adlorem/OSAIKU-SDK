//! The Assistant's window wants the desktop to show a window that the person has
//! asked it for: one of the system's own tools, or a program's window that is
//! open. A program may only answer the desktop, so the desktop asks after each
//! new view of the window. It checks who answers and what is there. Nothing here
//! starts a program: that takes a press in the Start menu.
use crate::process::ProcessEndpoint;

const MAGIC: u64 = u64::from_le_bytes(*b"OSAIOPN1");
pub const BYTES: usize = 40;

/// A tool of the system with a window of its own.
#[repr(u64)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Files = 1,
    Packages = 2,
    Devices = 3,
    Network = 4,
    Updates = 5,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    Tool(Tool),
    /// As `remote_work` names it.
    Window {
        window: u64,
        incarnation: u64,
        owner: ProcessEndpoint,
    },
}
/// What the desktop asks with. It is also the answer that nothing is wanted.
pub const ASK: [u8; BYTES] = {
    let (magic, mut out, mut i) = (MAGIC.to_le_bytes(), [0; BYTES], 0);
    while i < 8 {
        (out[i], out[8 + i]) = (magic[i], u8::MAX);
        i += 1;
    }
    out
};
/// What the window wants shown, until the desktop asks.
pub struct Pending(Option<(Open, u64)>);
impl Pending {
    pub const NONE: Self = Self(None);
    /// A window that comes much later than its question would only surprise.
    pub const MS: u64 = 5_000;
    pub fn want(&mut self, open: Open, now: u64) {
        self.0 = Some((open, now));
    }
    /// The answer to the desktop, once. None if this is another message.
    pub fn answer(&mut self, bytes: &[u8], now: Option<u64>) -> Option<[u8; BYTES]> {
        if bytes != ASK {
            return None;
        }
        let fresh = |at: u64| now.is_some_and(|now| now >= at && now - at < Self::MS);
        let open = self.0.take().filter(|(_, at)| fresh(*at));
        Some(open.map_or(ASK, |(open, _)| open.encode()))
    }
}
impl Open {
    pub fn encode(self) -> [u8; BYTES] {
        let words = match self {
            Self::Tool(tool) => [MAGIC, tool as u64, 0, 0, 0],
            Self::Window {
                window,
                incarnation,
                owner,
            } => [MAGIC, 0, window, incarnation, owner.encode()],
        };
        let mut out = [0; BYTES];
        for (to, word) in out.chunks_exact_mut(8).zip(words) {
            to.copy_from_slice(&word.to_le_bytes());
        }
        out
    }
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let bytes: &[u8; BYTES] = bytes.try_into().ok()?;
        let word = |i: usize| u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap());
        let tool = match (word(0), word(1)) {
            (MAGIC, 0) => {
                let owner = ProcessEndpoint::decode(word(4));
                let named = word(2) != 0 && word(3) != 0 && owner.names_instance();
                return named.then_some(Self::Window {
                    window: word(2),
                    incarnation: word(3),
                    owner,
                });
            }
            (MAGIC, 1) => Tool::Files,
            (MAGIC, 2) => Tool::Packages,
            (MAGIC, 3) => Tool::Devices,
            (MAGIC, 4) => Tool::Network,
            (MAGIC, 5) => Tool::Updates,
            _ => return None,
        };
        (word(2) | word(3) | word(4) == 0).then_some(Self::Tool(tool))
    }
}
