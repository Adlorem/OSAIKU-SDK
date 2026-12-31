//! Human-selected file scopes. OPEN asks for a chooser; it grants no file.
//! Read/replace use only the opaque returned token, never paths or object IDs.
//!
//! `files.rs` of the paint example is a client to copy. In short: OPEN or CREATE
//! with a new sequence answers BUSY and a token. Poll STATUS with it, about ten
//! times a second, for nothing wakes the window after the choice: BUSY while the
//! person chooses, STALE after a cancel, OK when the token is a scope. NAME, SIZE
//! and READ, or REPLACE and the staged operations, then work on that one file until
//! CANCEL or the end of the window. Any thread may call.
//!
//! [`Reply::status`] has the numbers of [`packages::status`](crate::packages::status)
//! and [`NO_SPACE`]. DENIED means no permission, or a file that can only be read;
//! STALE that the file is another one now. A request that got BUSY can be sent again
//! as it is, also a part of a staged replacement.
pub const SYSCALL: u64 = 398;
pub const OPEN: u64 = 1;
pub const STATUS: u64 = 2;
pub const CANCEL: u64 = 3;
pub const READ: u64 = 4;
pub const REPLACE: u64 = 5;
/// Ask for a place to save. The payload is a proposed file name, never a path;
/// the person chooses the folder and may choose another name, also that of an
/// existing file after a question whether to replace it. The scope only writes.
/// After the first save it is an ordinary scope for writing to that file.
pub const CREATE: u64 = 6;
/// Retired model chooser operation; always refused.
pub const OPEN_MODEL: u64 = 7;
/// Start replacing the scope's file with more than one request holds:
/// `offset` is the replacement's whole length (over CAPACITY, at most
/// MAX_REPLACE), with no bytes. Zero stands for a length that is not known yet:
/// END then says where the file ends. Any earlier staged replacement of the same
/// application is abandoned. The system keeps two of different applications at a
/// time and answers BUSY to a third.
pub const BEGIN_REPLACE: u64 = 8;
/// The next part of a staged replacement at `offset`, the bytes written so
/// far. The part that completes the declared length commits the file at once,
/// as one REPLACE would; a part out of order abandons it. CANCEL of the token
/// abandons it too, and leaves the file as it was.
///
/// On a stick or another disk the system reads the file back before it commits.
/// Until then the last part, and END, get BUSY: send the same one again.
pub const WRITE: u64 = 9;
/// The chosen file's name (at most 64 bytes) for a live scope, so an editor
/// can title its tab. A pending choice answers 1; it names no path.
pub const NAME: u64 = 10;
/// Size of the selected file revision. A successful reply holds its u64
/// byte length in little-endian order and requires the same scope as READ.
pub const SIZE: u64 = 11;
/// A picture beside the file of a live READ scope: in its folder, in the order
/// Files lists it. `offset` is one of `beside`. The answer is a READ scope of its
/// own for that picture, or the same token where the folder ends, and 16 bytes:
/// the number of that picture from one, and how many there are (u64,
/// little-endian). Needs `permission::FOLDER_PICTURES_READ`.
pub const BESIDE: u64 = 12;
/// Commit a staged replacement without a declared length: `offset` is the bytes
/// written so far, at least one.
pub const END: u64 = 13;
/// A status of the operations that write: the volume has no room for the file.
/// The replacement is abandoned and the old file stays as it was.
pub const NO_SPACE: u64 = 7;
pub mod beside {
    pub const HERE: u64 = 0;
    pub const NEXT: u64 = 1;
    pub const PREVIOUS: u64 = 2;
}
/// The names that BESIDE takes for pictures, by their endings.
pub fn picture(name: &[u8]) -> bool {
    const ENDINGS: [&[u8]; 9] = [
        b"jpg", b"jpeg", b"jfif", b"png", b"bmp", b"gif", b"webp", b"tif", b"tiff",
    ];
    let ending = name.rsplit(|b| *b == b'.').next().unwrap_or(&[]);
    ending.len() < name.len() && ENDINGS.iter().any(|e| ending.eq_ignore_ascii_case(e))
}
/// The most bytes in one request or reply.
pub const CAPACITY: usize = 4096;
/// The parts go straight to the volume, so only its free space matters to the
/// host. A writer that has to hold its file sets a lower limit of its own.
pub const MAX_REPLACE: u64 = 64 << 30;
/// Authenticated host delivery of the selected file. A native editor with
/// selected-file WRITE permission can also save through this scope.
/// Receiving these bytes from another app never authorizes an open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenScope {
    pub sequence: u64,
    pub window: u64,
    pub incarnation: u64,
    pub token: u64,
}
impl OpenScope {
    pub(crate) const MAGIC: u64 = 0x31504f43534e504f;
    pub fn encode(self) -> [u8; 40] {
        let mut b = [0; 40];
        for (v, c) in [
            Self::MAGIC,
            self.sequence,
            self.window,
            self.incarnation,
            self.token,
        ]
        .iter()
        .zip(b.chunks_exact_mut(8))
        {
            c.copy_from_slice(&v.to_le_bytes());
        }
        b
    }
    pub fn decode(b: &[u8]) -> Option<Self> {
        if b.len() != 40 {
            return None;
        }
        let mut w = [0; 5];
        for (v, c) in w.iter_mut().zip(b.chunks_exact(8)) {
            *v = u64::from_le_bytes(c.try_into().ok()?);
        }
        (w[0] == Self::MAGIC && w[1..].iter().all(|v| *v != 0)).then_some(Self {
            sequence: w[1],
            window: w[2],
            incarnation: w[3],
            token: w[4],
        })
    }
    pub fn reply(self, accepted: bool) -> [u8; 24] {
        let mut b = [0; 24];
        b[..8].copy_from_slice(&Self::MAGIC.to_le_bytes());
        b[8..16].copy_from_slice(&self.sequence.to_le_bytes());
        b[16..].copy_from_slice(&u64::from(accepted).to_le_bytes());
        b
    }
    pub fn accepted(self, b: &[u8]) -> bool {
        b == self.reply(true)
    }
}
pub fn valid_name(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes != b"."
        && bytes != b".."
        && core::str::from_utf8(bytes).is_ok_and(|s| {
            !s.chars()
                .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
                && !s.ends_with([' ', '.'])
        })
}
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub version: u64,
    pub sequence: u64,
    pub operation: u64,
    pub window: u64,
    pub incarnation: u64,
    pub token: u64,
    pub rights: u64,
    pub offset: u64,
    pub length: u64,
    pub bytes: [u8; CAPACITY],
}
impl Request {
    pub const EMPTY: Self = Self {
        version: 1,
        sequence: 1,
        operation: OPEN,
        window: 0,
        incarnation: 0,
        token: 0,
        rights: 0,
        offset: 0,
        length: 0,
        bytes: [0; CAPACITY],
    };
    pub fn canonical(&self) -> bool {
        use crate::launch::permission as p;
        let selected = p::SELECTED_FILE_READ | p::SELECTED_FILE_WRITE;
        self.version == 1
            && self.sequence != 0
            && self.window != 0
            && self.incarnation != 0
            && self.length <= CAPACITY as u64
            && match self.operation {
                CREATE => {
                    self.token == 0
                        && self.rights == p::SELECTED_FILE_WRITE
                        && self.offset == 0
                        && valid_name(&self.bytes[..self.length as usize])
                        && self.bytes[self.length as usize..].iter().all(|b| *b == 0)
                }
                OPEN => {
                    self.token == 0
                        && self.rights != 0
                        && self.rights & !selected == 0
                        && self.offset == 0
                        && self.length == 0
                        && self.bytes == [0; CAPACITY]
                }
                STATUS | CANCEL | NAME | SIZE => {
                    self.token != 0
                        && self.rights == 0
                        && self.offset == 0
                        && self.length == 0
                        && self.bytes == [0; CAPACITY]
                }
                BESIDE => {
                    self.token != 0
                        && self.rights == 0
                        && self.offset <= beside::PREVIOUS
                        && self.length == 0
                        && self.bytes == [0; CAPACITY]
                }
                READ => {
                    self.token != 0
                        && self.rights == 0
                        && self.length != 0
                        && self.bytes == [0; CAPACITY]
                }
                REPLACE => {
                    self.token != 0
                        && self.rights == 0
                        && self.offset == 0
                        && self.bytes[self.length as usize..].iter().all(|b| *b == 0)
                }
                BEGIN_REPLACE => {
                    self.token != 0
                        && self.rights == 0
                        && (self.offset == 0
                            || (self.offset > CAPACITY as u64 && self.offset <= MAX_REPLACE))
                        && self.length == 0
                        && self.bytes == [0; CAPACITY]
                }
                END => {
                    self.token != 0
                        && self.rights == 0
                        && self.offset != 0
                        && self.offset <= MAX_REPLACE
                        && self.length == 0
                        && self.bytes == [0; CAPACITY]
                }
                WRITE => {
                    self.token != 0
                        && self.rights == 0
                        && self.length != 0
                        && self.offset < MAX_REPLACE
                        && self.bytes[self.length as usize..].iter().all(|b| *b == 0)
                }
                _ => false,
            }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply {
    pub version: u64,
    pub sequence: u64,
    pub token: u64,
    pub status: u64,
    pub length: u64,
    pub bytes: [u8; CAPACITY],
}
impl Reply {
    pub const EMPTY: Self = Self {
        version: 1,
        sequence: 0,
        token: 0,
        status: 0,
        length: 0,
        bytes: [0; CAPACITY],
    };
    pub fn valid_for(&self, r: &Request) -> bool {
        let moved = r.operation == BESIDE && self.status == 0;
        r.canonical()
            && self.version == r.version
            && self.sequence == r.sequence
            && self.status <= NO_SPACE
            && (matches!(r.operation, OPEN | CREATE)
                || self.token == r.token
                || (moved && self.token != 0))
            && self.length <= CAPACITY as u64
            && self.bytes[self.length as usize..].iter().all(|b| *b == 0)
            && (self.status == 0 || self.length == 0)
            && ((r.operation == READ && self.length <= r.length)
                || (r.operation == NAME && self.length <= 64)
                || (r.operation == SIZE && self.status == 0 && self.length == 8)
                || (moved && self.length == 16)
                || (self.length == 0
                    && (!matches!(r.operation, SIZE | BESIDE) || self.status != 0)))
    }
}
/// Borrowed wire workspace for small-stack native applications. No payload
/// array is allocated by this function; the caller may retain it in its image.
pub fn exchange_into_with(
    r: &Request,
    out: &mut Reply,
    mut f: impl FnMut(&Request, &mut Reply) -> isize,
) -> Result<(), isize> {
    *out = Reply::EMPTY;
    if !r.canonical() {
        return Err(crate::abi::SYSCALL_ERR_INVALID_STATE);
    }
    let code = f(r, out);
    if code != 0 || !out.valid_for(r) {
        *out = Reply::EMPTY;
        return Err(if code != 0 {
            code
        } else {
            crate::abi::SYSCALL_ERR_INVALID_STATE
        });
    }
    Ok(())
}
pub fn exchange_with(
    r: &Request,
    f: impl FnMut(&Request, &mut Reply) -> isize,
) -> Result<Reply, isize> {
    let mut out = Reply::EMPTY;
    exchange_into_with(r, &mut out, f)?;
    Ok(out)
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub fn exchange_into(r: &Request, out: &mut Reply) -> Result<(), isize> {
    exchange_into_with(r, out, |r, out| {
        let code: isize;
        unsafe {
            core::arch::asm!("int 0x80",inlateout("rax") SYSCALL as isize=>code,in("rdi")r as *const Request,in("rsi")out as *mut Reply,in("rdx")0u64,in("r8")0u64,in("r9")0u64,options(nostack));
        }
        code
    })
}
#[cfg(not(any(target_os = "none", target_os = "uefi")))]
pub fn exchange_into(r: &Request, out: &mut Reply) -> Result<(), isize> {
    let system = crate::host::system()?;
    exchange_into_with(r, out, |r, out| system.picker(r, out))
}
#[cfg(not(target_os = "uefi"))]
pub fn exchange(r: &Request) -> Result<Reply, isize> {
    let mut out = Reply::EMPTY;
    exchange_into(r, &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::boxed::Box;

    fn request(operation: u64) -> Box<Request> {
        let mut r = Box::new(Request::EMPTY);
        r.operation = operation;
        r.window = 4;
        r.incarnation = 2;
        r.token = 9;
        r.rights = 0;
        r
    }
    #[test]
    fn staged_replacement_parts_have_one_shape() {
        let mut begin = request(BEGIN_REPLACE);
        begin.offset = CAPACITY as u64 + 1;
        assert!(begin.canonical());
        // A replacement one request holds uses REPLACE; bytes and lengths
        // never ride along with BEGIN_REPLACE.
        begin.offset = CAPACITY as u64;
        assert!(!begin.canonical());
        begin.offset = MAX_REPLACE + 1;
        assert!(!begin.canonical());
        begin.offset = MAX_REPLACE;
        begin.length = 1;
        assert!(!begin.canonical());
        // A length nobody knows yet, and the end that then has to name it.
        begin.length = 0;
        begin.offset = 0;
        assert!(begin.canonical());
        let mut end = request(END);
        assert!(!end.canonical(), "an empty file is one REPLACE");
        end.offset = 10;
        assert!(end.canonical());
        end.length = 1;
        assert!(!end.canonical());
        let mut part = request(WRITE);
        part.offset = 8192;
        part.length = 3;
        part.bytes[..3].copy_from_slice(b"abc");
        assert!(part.canonical());
        part.length = 0;
        assert!(!part.canonical());
        part.length = 2;
        assert!(!part.canonical(), "bytes past the length");
        part.length = 3;
        part.token = 0;
        assert!(!part.canonical());
    }
    #[test]
    fn a_neighbour_has_a_token_of_its_own_and_a_place() {
        let mut r = request(BESIDE);
        for way in [beside::HERE, beside::NEXT, beside::PREVIOUS] {
            r.offset = way;
            assert!(r.canonical());
        }
        let mut reply = Box::new(Reply::EMPTY);
        reply.sequence = r.sequence;
        reply.length = 16;
        for token in [r.token, r.token + 1] {
            reply.token = token;
            assert!(reply.valid_for(&r));
            assert_eq!(reply.valid_for(&request(NAME)), token == r.token);
        }
        reply.length = 0;
        assert!(!reply.valid_for(&r), "a place is part of the answer");
        // A refusal names the scope that was asked about, and no place.
        reply.status = 3;
        assert!(!reply.valid_for(&r));
        reply.token = r.token;
        assert!(reply.valid_for(&r));
        r.offset = beside::PREVIOUS + 1;
        assert!(!r.canonical());
    }
    #[test]
    fn pictures_are_known_by_their_endings() {
        for name in ["a.jpg", "A.JPEG", "b.c.png", "d.tiff", "e.WebP", ".gif"] {
            assert!(picture(name.as_bytes()), "{name}");
        }
        for name in ["", "jpg", "a.txt", "a.jpg.txt", "a.jpg ", "a."] {
            assert!(!picture(name.as_bytes()), "{name}");
        }
    }
    #[test]
    fn a_name_reply_carries_at_most_a_name() {
        let r = request(NAME);
        assert!(r.canonical());
        let mut reply = Box::new(Reply::EMPTY);
        reply.sequence = r.sequence;
        reply.token = r.token;
        reply.length = 11;
        reply.bytes[..11].copy_from_slice(b"notatka.txt");
        assert!(reply.valid_for(&r));
        reply.length = 65;
        assert!(!reply.valid_for(&r));
        // Other operations still answer without bytes.
        let status = request(STATUS);
        reply.length = 11;
        assert!(!reply.valid_for(&status));
    }
}
