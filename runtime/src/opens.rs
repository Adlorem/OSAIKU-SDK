//! Which program opens which files, for the person whose session is open. Every
//! package says in its manifest what it opens, by the endings of file names, see
//! `osaiku_package::opens`. Where several programs open the same files the system
//! asks, or uses the one that the person has chosen for all of them.
//!
//! All of it needs `permission::FILE_PROGRAMS_WRITE`: the list names what is
//! installed. No file and no launch of a program comes with it.
pub use osaiku_package::opens::{Ending, MAX_ENDING};

pub const SYSCALL: u64 = 433;

/// The words of an ending, zeros for the first one, and a pointer to a `Kind`:
/// the next kind of file after it, in alphabetical order. One if there is one,
/// zero at the end, or an error; `BUSY` while the list is being read.
pub const NEXT: u64 = 1;
/// The words of an ending, a pointer to a `Program` and the place of a program
/// that can open such files. One, or zero behind the last.
pub const PROGRAM: u64 = 2;
/// The words of an ending and a pointer to the 32 bytes of a program's key. From
/// now on it opens all such files. Zeros: the system asks where there are several.
pub const CHOOSE: u64 = 3;

pub const KEY_BYTES: usize = 32;
const NAME_BYTES: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Program {
    pub key: [u8; KEY_BYTES],
    /// UTF-8, then zeros.
    name: [u8; NAME_BYTES],
}
impl Program {
    pub const NONE: Self = Self {
        key: [0; KEY_BYTES],
        name: [0; NAME_BYTES],
    };
    /// Too long a name ends early.
    pub fn new(key: [u8; KEY_BYTES], name: &str) -> Self {
        let mut program = Self { key, ..Self::NONE };
        let mut end = name.len().min(NAME_BYTES);
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        program.name[..end].copy_from_slice(&name.as_bytes()[..end]);
        program
    }
    pub fn name(&self) -> &str {
        let end = self.name.iter().position(|b| *b == 0);
        core::str::from_utf8(&self.name[..end.unwrap_or(NAME_BYTES)]).unwrap_or("")
    }
}
/// One kind of file.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kind {
    ending: [u8; MAX_ENDING],
    /// How many programs say that they open such files.
    pub programs: u32,
    /// The one that opens them without a question: the choice of the person, or
    /// the only one there is. `Program::NONE`: the system asks.
    pub opens: Program,
    /// It is the choice of the person.
    pub chosen: u32,
}
impl Kind {
    pub const EMPTY: Self = Self {
        ending: [0; MAX_ENDING],
        programs: 0,
        opens: Program::NONE,
        chosen: 0,
    };
    pub fn new(ending: Ending, programs: usize, opens: Program, chosen: bool) -> Self {
        Self {
            ending: ending.bytes(),
            programs: programs as u32,
            opens,
            chosen: u32::from(chosen),
        }
    }
    pub fn ending(&self) -> Option<Ending> {
        Ending::from_bytes(self.ending)
    }
}
const _: () = assert!(core::mem::size_of::<Program>() == 96 && core::mem::size_of::<Kind>() == 116);

/// As two arguments of a system call.
pub fn words(ending: Option<Ending>) -> [u64; 2] {
    let mut bytes = [0; 16];
    if let Some(ending) = ending {
        bytes[..MAX_ENDING].copy_from_slice(&ending.bytes());
    }
    let (first, second) = bytes.split_at(8);
    [first, second].map(|half| u64::from_le_bytes(half.try_into().unwrap()))
}
/// The outer none is no ending at all.
pub fn from_words(words: [u64; 2]) -> Option<Option<Ending>> {
    if words == [0; 2] {
        return Some(None);
    }
    let mut bytes = [0; MAX_ENDING];
    bytes[..8].copy_from_slice(&words[0].to_le_bytes());
    bytes[8..].copy_from_slice(&u32::try_from(words[1]).ok()?.to_le_bytes());
    Ending::from_bytes(bytes).map(Some)
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
mod calls {
    use super::*;

    fn found(answer: u64) -> Result<bool, isize> {
        match answer as isize {
            0 => Ok(false),
            1 => Ok(true),
            error => Err(error),
        }
    }
    /// The kind of file after `last`, or the first one.
    pub fn next(last: Option<Ending>) -> Result<Option<Kind>, isize> {
        let [a, b] = words(last);
        let mut kind = Kind::EMPTY;
        let arguments = [NEXT, a, b, &raw mut kind as u64, 0];
        // SAFETY: the system writes at most one record, during the call.
        let found = found(unsafe { crate::raw::syscall(SYSCALL, arguments) })?;
        Ok(found.then_some(kind))
    }
    pub fn program(ending: Ending, place: usize) -> Result<Option<Program>, isize> {
        let [a, b] = words(Some(ending));
        let mut program = Program::NONE;
        let arguments = [PROGRAM, a, b, &raw mut program as u64, place as u64];
        // SAFETY: the system writes at most one record, during the call.
        let found = found(unsafe { crate::raw::syscall(SYSCALL, arguments) })?;
        Ok(found.then_some(program))
    }
    /// None: the system asks where there are several.
    pub fn choose(ending: Ending, program: Option<&Program>) -> Result<(), isize> {
        let [a, b] = words(Some(ending));
        let key = program.map_or([0; KEY_BYTES], |program| program.key);
        // SAFETY: the system only reads the key, during the call.
        let answer =
            unsafe { crate::raw::syscall(SYSCALL, [CHOOSE, a, b, key.as_ptr() as u64, 0]) };
        found(answer).map(|_| ())
    }
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub use calls::*;

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    #[test]
    fn an_ending_fits_in_two_words() {
        for ending in ["c", "osaiku12", "abcdefghijkl"] {
            let ending = Ending::new(ending.as_bytes());
            assert!(ending.is_some());
            assert_eq!(from_words(words(ending)), Some(ending));
        }
        assert_eq!(from_words(words(None)), Some(None));
        let [a, b] = words(Ending::new(b"abcdefghijkl"));
        for wrong in [[a, b | 1 << 32], [0, b], [u64::from(b'A'), 0], [1, 0]] {
            assert_eq!(from_words(wrong), None);
        }
    }
    #[test]
    fn a_long_name_ends_between_letters() {
        let program = Program::new([7; KEY_BYTES], &"ż".repeat(40));
        assert_eq!(program.name(), "ż".repeat(32));
        let long = std::format!("a{}", "ż".repeat(40));
        assert_eq!(Program::new([7; KEY_BYTES], &long).name(), &long[..63]);
        assert_eq!(Program::NONE.name(), "");
    }
}
