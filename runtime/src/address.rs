//! Addresses of the web. A program that shows one, such as a link in a document,
//! gives it to [`open`]. The system shows the address and the browsers over the
//! desktop, and the person chooses one or takes it back. That happens every time, so
//! nothing leaves a program this way that the person has not seen. The program does
//! not learn what they chose.
//!
//! A browser has `https` under `[opens]` in its `package.toml`. Its window gets each
//! address as an [`Offer`] in `host_message`.
use crate::picker::OpenScope;

pub const SYSCALL: u64 = 444;
/// In rdi.
pub mod op {
    /// Ask the person about the address of rdx bytes at rsi.
    pub const OPEN: u64 = 1;
    /// For the window that the person chose, once: the address of the token in rsi,
    /// for which there is room for r8 bytes at rdx. The answer is its length.
    pub const TAKE: u64 = 2;
}
/// The longest address.
pub const MAX_BYTES: usize = 2048;
const SCHEMES: [&str; 2] = ["https://", "http://"];

/// Where the host and the port of an address end, if the system takes it: `https` or
/// `http`, a host of ASCII letters and digits, and printable ASCII without spaces.
/// A user name before the host only serves to deceive, so there may be none.
pub fn origin(address: &str) -> Option<&str> {
    let scheme = SCHEMES.iter().find(|s| address.starts_with(**s))?;
    let rest = &address[scheme.len()..];
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, port) = match rest[..end].split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (&rest[..end], None),
    };
    let label = |l: &str| {
        !l.is_empty()
            && l.len() <= 63
            && (l.bytes()).all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    };
    let host = host.len() <= 253 && host.split('.').all(label);
    let port = port.is_none_or(|p| {
        p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok_and(|p| p != 0)
    });
    let plain = address.len() <= MAX_BYTES && address.bytes().all(plain);
    (host && port && plain).then_some(&address[..scheme.len() + end])
}
fn plain(byte: u8) -> bool {
    byte.is_ascii_graphic() && !b"\"<>\\^`{|}".contains(&byte)
}

/// Why nobody was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// It is no address of the web, or none that the system can show honestly.
    Address,
    /// No program on this computer opens addresses.
    NoBrowser,
    /// Not now: the window has no focus, or another address is on its way.
    Busy,
}

/// An address that the system takes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Address {
    bytes: [u8; MAX_BYTES],
    length: usize,
}
impl Address {
    /// The text of a link as a browser takes it: other characters than ASCII, and
    /// spaces, are written with `%` behind the host. None: no address of the web.
    pub fn of(text: &str) -> Option<Self> {
        let text = text.trim();
        let same = |s: &&&str| (text.get(..s.len())).is_some_and(|t| t.eq_ignore_ascii_case(s));
        let scheme = SCHEMES.iter().find(same)?;
        let mut address = Self {
            bytes: [0; MAX_BYTES],
            length: 0,
        };
        address.add(scheme.as_bytes())?;
        for byte in text[scheme.len()..].bytes() {
            let digit = |n: u8| b"0123456789ABCDEF"[usize::from(n)];
            match byte {
                _ if plain(byte) => address.add(&[byte])?,
                _ if byte.is_ascii_control() => return None,
                _ => address.add(&[b'%', digit(byte >> 4), digit(byte & 15)])?,
            }
        }
        origin(address.as_str())?;
        Some(address)
    }
    fn add(&mut self, bytes: &[u8]) -> Option<()> {
        let end = self.length + bytes.len();
        (self.bytes.get_mut(self.length..end)?).copy_from_slice(bytes);
        self.length = end;
        Some(())
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.length]).unwrap_or("")
    }
}
impl core::fmt::Debug for Address {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.as_str().fmt(f)
    }
}

/// Let the person open this address in a browser. Call it as the answer to a press in
/// the window: only the window with the focus can ask.
#[cfg(not(target_os = "uefi"))]
pub fn open(text: &str) -> Result<(), Refused> {
    use crate::abi::{SYSCALL_ERR_INVALID_BUFFER, SYSCALL_ERR_NOT_FOUND};
    let address = Address::of(text).ok_or(Refused::Address)?;
    match call::open(address.as_str()) {
        0 => Ok(()),
        SYSCALL_ERR_INVALID_BUFFER => Err(Refused::Address),
        SYSCALL_ERR_NOT_FOUND => Err(Refused::NoBrowser),
        _ => Err(Refused::Busy),
    }
}

/// The host of the desktop has an address for a window: the person has chosen its
/// program for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Offer(pub OpenScope);
impl Offer {
    const MAGIC: [u8; 8] = *b"OSWEBAD1";
    pub fn encode(self) -> [u8; 40] {
        let mut bytes = self.0.encode();
        bytes[..8].copy_from_slice(&Self::MAGIC);
        bytes
    }
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut scope: [u8; 40] = bytes.try_into().ok()?;
        if scope[..8] != Self::MAGIC {
            return None;
        }
        scope[..8].copy_from_slice(&OpenScope::MAGIC.to_le_bytes());
        OpenScope::decode(&scope).map(Self)
    }
    /// The address, which can be asked for once. None: the person has logged out, or
    /// it took too long.
    #[cfg(not(target_os = "uefi"))]
    pub fn take(&self) -> Option<Address> {
        let mut bytes = [0; MAX_BYTES];
        let length = usize::try_from(call::take(self.0.token, &mut bytes)).ok()?;
        let address = Address { bytes, length };
        (length <= MAX_BYTES && origin(address.as_str()).is_some()).then_some(address)
    }
    /// The answer of `host_message`. Refuse what cannot be shown now: the person then
    /// reads that the program did not take the address.
    pub fn answer(self, accepted: bool, reply: &mut [u8]) -> Option<usize> {
        let answer = self.0.reply(accepted);
        reply.get_mut(..answer.len())?.copy_from_slice(&answer);
        Some(answer.len())
    }
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
mod call {
    use super::{op, SYSCALL};
    fn call(arguments: [u64; 4]) -> isize {
        let [op, a, b, c] = arguments;
        // SAFETY: the callers lend the bytes for the call; the kernel checks them
        // and keeps no pointer.
        unsafe { crate::raw::syscall(SYSCALL, [op, a, b, c, 0]) as isize }
    }
    pub fn open(address: &str) -> isize {
        call([op::OPEN, address.as_ptr() as u64, address.len() as u64, 0])
    }
    pub fn take(token: u64, out: &mut [u8]) -> isize {
        call([op::TAKE, token, out.as_mut_ptr() as u64, out.len() as u64])
    }
}
#[cfg(not(any(target_os = "none", target_os = "uefi")))]
mod call {
    use crate::host::system;
    pub fn open(address: &str) -> isize {
        system().map_or_else(|code| code, |s| s.open_address(address))
    }
    pub fn take(token: u64, out: &mut [u8]) -> isize {
        system().map_or_else(|code| code, |s| s.take_address(token, out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_honest_addresses_of_the_web_are_taken() {
        for (address, end) in [
            ("https://example.com", 19),
            ("https://example.com/a?b=c#d", 19),
            ("http://192.168.1.1:8080/x@y", 23),
            ("https://xn--w-uga1v8h.pl?q", 24),
        ] {
            assert_eq!(origin(address), Some(&address[..end]), "{address}");
        }
        let mut long = [b'a'; MAX_BYTES + 1];
        long[..20].copy_from_slice(b"https://example.com/");
        let long = core::str::from_utf8(&long).unwrap();
        assert!(origin(&long[..MAX_BYTES]).is_some() && origin(long).is_none());
        for address in [
            "",
            "https://",
            "example.com",
            "ftp://example.com",
            "javascript:alert(1)",
            "file:///C:/a",
            "HTTPS://example.com",
            "https://bank.com@evil.com/",
            "https://bank.com:x@evil.com/",
            "https://example..com",
            "https://example.com:0",
            "https://example.com:+80",
            "https://example.com:70000",
            "https://example.com/a b",
            "https://example.com/\u{202e}",
            "https://example.com\\@evil.com",
            "https://żółw.pl/",
            "https://[::1]/",
        ] {
            assert_eq!(origin(address), None, "{address}");
        }
    }
    #[test]
    fn a_link_of_a_document_is_written_as_a_browser_takes_it() {
        for (text, address) in [
            (
                " HTTPS://Example.com/Żółw i%20kot ",
                "https://Example.com/%C5%BB%C3%B3%C5%82w%20i%20kot",
            ),
            ("http://a.pl/{x}|y", "http://a.pl/%7Bx%7D%7Cy"),
        ] {
            assert_eq!(Address::of(text).unwrap().as_str(), address);
        }
        for text in [
            "mailto:a@b.pl",
            "https://żółw.pl",
            "https://a.pl/\nb",
            "ż",
            "https:/",
        ] {
            assert_eq!(Address::of(text), None, "{text}");
        }
    }
    #[test]
    fn an_offer_is_not_a_file() {
        let scope = OpenScope {
            sequence: 1,
            window: 2,
            incarnation: 3,
            token: 4,
        };
        let offer = Offer(scope);
        assert_eq!(Offer::decode(&offer.encode()), Some(offer));
        assert_eq!(OpenScope::decode(&offer.encode()), None);
        assert_eq!(Offer::decode(&scope.encode()), None);
        let mut reply = [0; 30];
        assert_eq!(offer.answer(true, &mut reply), Some(24));
        assert!(scope.accepted(&reply[..24]) && offer.answer(true, &mut [0; 8]).is_none());
    }
}
