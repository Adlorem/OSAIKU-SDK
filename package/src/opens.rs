//! Which files an application opens, by the ending of their names.
//!
//! The list is signed with the package and shown before it is installed. It
//! grants nothing: the application still gets only the file that the person
//! opened, and needs `permission::SELECTED_FILE_READ` for it.
use crate::Error;

/// All endings of one application, with a space between them.
pub const MAX_BYTES: usize = 256;
/// The longest ending.
pub const MAX_ENDING: usize = 12;
/// Not an ending of files: the application opens addresses of the web, `http` ones as
/// well. The system asks the person about each address.
pub const ADDRESSES: &str = "https";
/// Files that the system itself opens. No application can take them over.
pub const SYSTEM: [&str; 7] = ["app", "osadrv", "osakey", "osap", "osapp", "osasrc", "pkg"];

/// The ending of a file name: what stands behind its last dot, in lower case.
/// Names without one, such as `README` and `.profile`, have none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ending {
    bytes: [u8; MAX_ENDING],
    length: u8,
}
impl Ending {
    pub fn of(name: &[u8]) -> Option<Self> {
        let dot = name.iter().rposition(|b| *b == b'.')?;
        if dot == 0 {
            return None;
        }
        Self::new(&name[dot + 1..]).filter(|ending| ending.as_str() != ADDRESSES)
    }
    /// What stands for [`ADDRESSES`] in the lists.
    pub fn addresses() -> Self {
        Self::new(ADDRESSES.as_bytes()).expect("a word of letters")
    }
    /// ASCII letters and digits. Capitals count as small letters.
    pub fn new(ending: &[u8]) -> Option<Self> {
        let mut bytes = [0; MAX_ENDING];
        let out = bytes.get_mut(..ending.len())?;
        if ending.is_empty() || !ending.iter().all(u8::is_ascii_alphanumeric) {
            return None;
        }
        out.copy_from_slice(ending);
        out.make_ascii_lowercase();
        Some(Self {
            bytes,
            length: ending.len() as u8,
        })
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..usize::from(self.length)]).unwrap_or("")
    }
    /// Zeros behind the ending, which has none itself.
    pub fn bytes(&self) -> [u8; MAX_ENDING] {
        self.bytes
    }
    pub fn from_bytes(bytes: [u8; MAX_ENDING]) -> Option<Self> {
        let length = bytes.iter().position(|b| *b == 0).unwrap_or(MAX_ENDING);
        let ending = Self::new(&bytes[..length])?;
        (ending.bytes == bytes).then_some(ending)
    }
}

/// The checked list of one application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opens<'a>(&'a str);
impl<'a> Opens<'a> {
    pub const NONE: Opens<'static> = Opens("");
    /// Small letters and digits, one space between endings, in alphabetical
    /// order and each only once, so one list has one form.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_BYTES {
            return Err(Error::Limit);
        }
        let list = Self(core::str::from_utf8(bytes).map_err(|_| Error::Manifest)?);
        let mut previous = "";
        for ending in list.0.split(' ') {
            if Ending::new(ending.as_bytes()).is_none_or(|e| e.as_str() != ending)
                || ending <= previous
                || SYSTEM.contains(&ending)
            {
                return Err(Error::Manifest);
            }
            previous = ending;
        }
        Ok(list)
    }
    pub fn as_str(&self) -> &'a str {
        self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = &'a str> {
        self.0.split(' ').filter(|ending| !ending.is_empty())
    }
    pub fn contains(&self, ending: Ending) -> bool {
        self.iter().any(|e| e == ending.as_str())
    }
}

/// A copy of a checked list, for who needs it longer than the package.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kept {
    bytes: [u8; MAX_BYTES],
    length: u16,
}
impl Kept {
    pub const NONE: Self = Self {
        bytes: [0; MAX_BYTES],
        length: 0,
    };
    pub fn list(&self) -> Opens<'_> {
        Opens(core::str::from_utf8(&self.bytes[..usize::from(self.length)]).unwrap_or(""))
    }
}
impl From<Opens<'_>> for Kept {
    fn from(list: Opens<'_>) -> Self {
        let mut kept = Self::NONE;
        kept.bytes[..list.0.len()].copy_from_slice(list.0.as_bytes());
        kept.length = list.0.len() as u16;
        kept
    }
}
