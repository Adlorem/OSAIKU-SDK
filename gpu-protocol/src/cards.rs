//! The graphics cards of the computer, on the existing GPU mailbox call. An
//! application learns which ones there are, which of them can draw now and why
//! another one cannot. The answer opens no device and is no grant.
use crate::{u32_at, u64_at};

/// Third argument: `BYTES`. The request and its answer share the buffer.
pub const SELECTOR: u64 = 3;
/// More cards than this are left out, see [`Cards::more`].
pub const MAX: usize = 8;
pub const NAME: usize = 48;
const CARD: usize = 16 + NAME;
pub const BYTES: usize = 16 + MAX * CARD;
const REQUEST: &[u8; 8] = b"OSAGLQ01";
const RESPONSE: &[u8; 8] = b"OSAGLR01";
const DESKTOP: u8 = 1;

/// Whose memory the card draws in. Its driver says so, not its place.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Kind {
    #[default]
    Unknown,
    /// The memory of the computer.
    Integrated,
    Dedicated,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum State {
    /// There is a driver, but it does not use this card now.
    #[default]
    Idle,
    /// The card of the desktop draws through [`crate::render`], another one
    /// through [`crate::frames`].
    Ready,
    Starting,
    /// Somebody has switched the card off.
    Off,
    Failed,
    NoDriver,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Card {
    /// The system device ID, as in the answers about drawing.
    pub device: u64,
    pub kind: Kind,
    pub state: State,
    /// This card shows the desktop.
    pub desktop: bool,
    name: [u8; NAME],
}
impl Card {
    /// A name that does not fit is left out, never cut.
    pub const fn new(device: u64, kind: Kind, state: State, desktop: bool, name: &str) -> Self {
        let mut bytes = [0; NAME];
        if name.len() <= NAME {
            let (room, _) = bytes.split_at_mut(name.len());
            room.copy_from_slice(name.as_bytes());
        }
        Self {
            device,
            kind,
            state,
            desktop,
            name: bytes,
        }
    }
    /// For people, and empty if nobody knows it. Never select by it.
    pub fn name(&self) -> &str {
        let end = self.name.iter().position(|b| *b == 0).unwrap_or(NAME);
        core::str::from_utf8(&self.name[..end]).unwrap_or("")
    }
    fn encode(&self, out: &mut [u8]) {
        out[..8].copy_from_slice(&self.device.to_le_bytes());
        out[8] = match self.kind {
            Kind::Unknown => 0,
            Kind::Integrated => 1,
            Kind::Dedicated => 2,
        };
        out[9] = match self.state {
            State::Idle => 0,
            State::Ready => 1,
            State::Starting => 2,
            State::Off => 3,
            State::Failed => 4,
            State::NoDriver => 5,
        };
        out[10] = if self.desktop { DESKTOP } else { 0 };
        out[16..CARD].copy_from_slice(&self.name);
    }
    /// A later system may know more kinds and states than this release.
    fn decode(b: &[u8]) -> Option<Self> {
        let name: [u8; NAME] = b[16..CARD].try_into().ok()?;
        let end = name.iter().position(|b| *b == 0).unwrap_or(NAME);
        core::str::from_utf8(&name[..end]).ok()?;
        let device = u64_at(b, 0);
        (device != 0).then_some(Self {
            device,
            kind: match b[8] {
                1 => Kind::Integrated,
                2 => Kind::Dedicated,
                _ => Kind::Unknown,
            },
            state: match b[9] {
                1 => State::Ready,
                2 => State::Starting,
                3 => State::Off,
                4 => State::Failed,
                5 => State::NoDriver,
                _ => State::Idle,
            },
            desktop: b[10] & DESKTOP != 0,
            name,
        })
    }
}

/// In the order of their places in the computer, which does not change while
/// it runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cards {
    cards: [Card; MAX],
    len: usize,
    /// The computer has more cards than this answer can name.
    pub more: bool,
}
impl Cards {
    pub fn new(cards: impl IntoIterator<Item = Card>) -> Self {
        let mut all = cards.into_iter();
        let mut result = Self {
            cards: [Card::new(0, Kind::Unknown, State::Idle, false, ""); MAX],
            len: 0,
            more: false,
        };
        for (slot, card) in result.cards.iter_mut().zip(&mut all) {
            *slot = card;
            result.len += 1;
        }
        result.more = result.len == MAX && all.next().is_some();
        result
    }
    pub fn as_slice(&self) -> &[Card] {
        &self.cards[..self.len]
    }
    pub fn encode(&self) -> [u8; BYTES] {
        let mut out = [0; BYTES];
        out[..8].copy_from_slice(RESPONSE);
        out[8..12].copy_from_slice(&(self.len as u32).to_le_bytes());
        out[12] = u8::from(self.more);
        for (card, room) in self.as_slice().iter().zip(out[16..].chunks_exact_mut(CARD)) {
            card.encode(room);
        }
        out
    }
    pub fn decode(bytes: &[u8; BYTES]) -> Option<Self> {
        let len = u32_at(bytes, 8) as usize;
        if bytes[..8] != *RESPONSE || len > MAX {
            return None;
        }
        let mut result = Self::new(None);
        for (slot, b) in result.cards[..len]
            .iter_mut()
            .zip(bytes[16..].chunks_exact(CARD))
        {
            *slot = Card::decode(b)?;
        }
        (result.len, result.more) = (len, bytes[12] & 1 != 0);
        Some(result)
    }
}

pub fn request() -> [u8; BYTES] {
    let mut out = [0; BYTES];
    out[..8].copy_from_slice(REQUEST);
    out
}
pub fn requested(bytes: &[u8; BYTES]) -> bool {
    *bytes == request()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(device: u64) -> Card {
        Card::new(device, Kind::Dedicated, State::Ready, false, "NVIDIA")
    }

    #[test]
    fn a_list_arrives_as_it_was_sent() {
        use {Kind::*, State::*};
        let kinds = [Unknown, Integrated, Dedicated];
        let states = [Idle, Ready, Starting, Off, Failed, NoDriver];
        for (i, state) in states.into_iter().enumerate() {
            let first = Card::new(0x1_0010, kinds[i % 3], state, i % 2 == 0, "Iris 5 (Ćma)");
            let list = Cards::new([first, card(0x1_0100)]);
            assert_eq!(Cards::decode(&list.encode()), Some(list));
            assert_eq!(list.as_slice()[0].name(), "Iris 5 (Ćma)");
            assert!(!list.more);
        }
        assert_eq!(Cards::decode(&Cards::new([]).encode()).unwrap().len, 0);
    }

    #[test]
    fn a_computer_with_many_cards_says_that_some_are_missing() {
        let list = |n| Cards::new((1..=n).map(card));
        assert_eq!((list(8).len, list(8).more), (8, false));
        assert_eq!((list(9).len, list(9).more), (8, true));
        assert_eq!(Cards::decode(&list(9).encode()), Some(list(9)));
    }

    #[test]
    fn a_long_name_is_left_out_and_a_broken_answer_is_refused() {
        let long = Card::new(1, Kind::Unknown, State::Idle, false, &"x".repeat(49));
        assert_eq!(long.name(), "");
        let full = "x".repeat(48);
        let long = Card::new(1, Kind::Unknown, State::Idle, false, &full);
        assert_eq!(long.name(), full);
        let good = Cards::new([card(7)]).encode();
        for (at, value) in [(0, b'x'), (8, 9), (16, 0), (32, 0xff)] {
            let mut bad = good;
            bad[at] = value;
            assert_eq!(Cards::decode(&bad), None, "{at}");
        }
        // More than this release knows is no reason to lose the whole list.
        let mut later = good;
        (later[24], later[25]) = (9, 9);
        let seen = Cards::decode(&later).unwrap().cards[0];
        assert_eq!((seen.kind, seen.state), (Kind::Unknown, State::Idle));
    }

    #[test]
    fn no_other_packet_of_this_call_has_the_same_mark() {
        // The call carries copies, pictures and this list. Only its selector
        // tells them apart, so a mix-up has to be visible in the packet.
        let own = [&request()[..8], &Cards::new([]).encode()[..8]].map(<[u8]>::to_vec);
        assert_ne!(own[0], own[1]);
        for source in [include_str!("copy.rs"), include_str!("frames.rs")] {
            for mark in &own {
                assert!(!source.contains(core::str::from_utf8(mark).unwrap()));
            }
        }
    }

    #[test]
    fn only_the_exact_request_gets_an_answer() {
        assert!(requested(&request()));
        for at in [0, 7, 8, BYTES - 1] {
            let mut bytes = request();
            bytes[at] ^= 1;
            assert!(!requested(&bytes));
        }
    }
}
