//! The people who may use this computer, for the application of an administrator.
//!
//! Every call needs `permission::ACCOUNTS_WRITE` and the open session of an
//! administrator. An application only asks. Before an account gains or loses
//! anything, the system asks the person on a page of its own, and a new person
//! draws a signature on such a page too. No signature, no recovery code and
//! nobody's documents ever reach an application.

pub const SYSCALL: u64 = 432;

/// Copy the `List` to a buffer: its address and `List::BYTES`.
pub const READ: u64 = 1;
/// Ask for a change: the address of a `Message` and `Message::BYTES`. Zero means
/// that the system works on it; ask for the `OUTCOME`. INVALID_STATE means that
/// nothing can be asked now, because the computer is locked or the last request
/// is not done.
pub const ASK: u64 = 2;
/// How the last request ended, see `Outcome`, or `WAIT` before that.
pub const OUTCOME: u64 = 3;
pub const WAIT: u64 = 1 << 32;

/// So many accounts fit on one computer.
pub const ACCOUNTS: usize = 16;
pub const NAME_BYTES: usize = 48;

/// Drawn at random for every account and never used again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Id(pub [u8; 16]);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Role {
    /// Manages accounts, packages, drivers and the settings of the computer.
    /// Not the documents of other people.
    Administrator = 1,
    User = 2,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum State {
    /// Its owner has not drawn a signature yet.
    Waiting = 1,
    Active = 2,
    /// Nobody can log in to it. The documents stay.
    Disabled = 3,
}
impl Role {
    fn from_wire(value: u8) -> Option<Self> {
        [Self::Administrator, Self::User]
            .into_iter()
            .find(|role| *role as u8 == value)
    }
}
impl State {
    fn from_wire(value: u8) -> Option<Self> {
        [Self::Waiting, Self::Active, Self::Disabled]
            .into_iter()
            .find(|state| *state as u8 == value)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Account<'a> {
    pub id: Id,
    pub name: &'a str,
    pub role: Role,
    pub state: State,
    /// It belongs to the person whose session is open. Only its name can be
    /// changed.
    pub own: bool,
}

/// Every account in the order it was made. An entry has 72 bytes: identity, name
/// and its length, role, state, whether it is the person's own, zeros.
#[derive(Clone, Eq, PartialEq)]
pub struct List([u8; Self::BYTES]);
impl List {
    const ENTRY: usize = 72;
    pub const BYTES: usize = ACCOUNTS * Self::ENTRY;
    pub const EMPTY: Self = Self([0; Self::BYTES]);

    pub fn accounts(&self) -> impl Iterator<Item = Account<'_>> {
        self.0.chunks_exact(Self::ENTRY).map_while(|entry| {
            let (id, name) = subject(entry)?;
            Some(Account {
                id,
                name,
                role: Role::from_wire(entry[65])?,
                state: State::from_wire(entry[66])?,
                own: entry[67] != 0,
            })
        })
    }
    /// For the system: `false` when the list is full or the name too long.
    pub fn push(&mut self, account: Account<'_>) -> bool {
        let free = |entry: &&mut [u8]| entry.iter().all(|byte| *byte == 0);
        let Some(entry) = self.0.chunks_exact_mut(Self::ENTRY).find(free) else {
            return false;
        };
        if !put_subject(entry, account.id, account.name) {
            return false;
        }
        entry[65..68].copy_from_slice(&[
            account.role as u8,
            account.state as u8,
            u8::from(account.own),
        ]);
        true
    }
    pub fn bytes(&self) -> &[u8; Self::BYTES] {
        &self.0
    }
}
/// The identity and the name, at the same place in both records.
fn subject(bytes: &[u8]) -> Option<(Id, &str)> {
    let name = bytes.get(16..16 + NAME_BYTES)?;
    let name = core::str::from_utf8(name.get(..usize::from(bytes[64]))?).ok()?;
    let id = Id(bytes[..16].try_into().ok()?);
    (id != Id([0; 16]) || !name.is_empty()).then_some((id, name))
}
fn put_subject(bytes: &mut [u8], id: Id, name: &str) -> bool {
    if name.len() > NAME_BYTES {
        return false;
    }
    bytes[..16].copy_from_slice(&id.0);
    bytes[16..16 + name.len()].copy_from_slice(name.as_bytes());
    bytes[64] = name.len() as u8;
    true
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Request<'a> {
    /// The computer is locked afterwards, for its owner to draw a signature.
    Add {
        name: &'a str,
        role: Role,
    },
    /// Lock the computer for the owner of a waiting account.
    HandOver(Id),
    /// The only change without a question of the system.
    Rename {
        id: Id,
        name: &'a str,
    },
    Role(Id, Role),
    Enabled(Id, bool),
    /// The account with the documents, settings and application data of its
    /// owner. Nobody can bring them back.
    Remove(Id),
}
/// A `Request` as the system reads it: identity, name and its length, operation,
/// value, zeros.
#[derive(Clone, Eq, PartialEq)]
pub struct Message([u8; Self::BYTES]);
impl Message {
    pub const BYTES: usize = 72;
    /// None for a name that is too long.
    pub fn new(request: Request<'_>) -> Option<Self> {
        let nobody = Id([0; 16]);
        let (id, name, operation, value) = match request {
            Request::Add { name, role } => (nobody, name, 1, role as u8),
            Request::HandOver(id) => (id, "", 2, 0),
            Request::Rename { id, name } => (id, name, 3, 0),
            Request::Role(id, role) => (id, "", 4, role as u8),
            Request::Enabled(id, enabled) => (id, "", 5, u8::from(enabled)),
            Request::Remove(id) => (id, "", 6, 0),
        };
        let mut bytes = [0; Self::BYTES];
        put_subject(&mut bytes, id, name).then(|| {
            (bytes[65], bytes[66]) = (operation, value);
            Self(bytes)
        })
    }
    pub fn from_bytes(bytes: [u8; Self::BYTES]) -> Self {
        Self(bytes)
    }
    pub fn bytes(&self) -> &[u8; Self::BYTES] {
        &self.0
    }
    /// None for anything that `new` does not write.
    pub fn request(&self) -> Option<Request<'_>> {
        let (id, name) = subject(&self.0)?;
        let value = self.0[66];
        let request = match self.0[65] {
            1 => Request::Add {
                name,
                role: Role::from_wire(value)?,
            },
            2 => Request::HandOver(id),
            3 => Request::Rename { id, name },
            4 => Request::Role(id, Role::from_wire(value)?),
            5 => Request::Enabled(id, value != 0),
            6 => Request::Remove(id),
            _ => return None,
        };
        (Self::new(request)? == *self).then_some(request)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub enum Outcome {
    /// Also when the owner of a new account has not drawn a signature.
    Done = 0,
    /// The person did not agree on the page of the system.
    Declined = 1,
    /// Empty, too long, or with a character that is not a letter, a digit, a
    /// space or ASCII punctuation.
    BadName = 2,
    NameTaken = 3,
    Full = 4,
    /// The computer would be left without an active administrator.
    LastAdministrator = 5,
    /// The account does not exist any more.
    Unknown = 6,
    /// The account does not allow this, for example the person's own.
    NotPossible = 7,
    /// Nothing was saved.
    Failed = 8,
    /// The disk is encrypted, and no other administrator has a recovery code.
    LastCode = 9,
}
impl Outcome {
    pub fn from_wire(value: u64) -> Option<Self> {
        [
            Self::Done,
            Self::Declined,
            Self::BadName,
            Self::NameTaken,
            Self::Full,
            Self::LastAdministrator,
            Self::Unknown,
            Self::NotPossible,
            Self::Failed,
            Self::LastCode,
        ]
        .into_iter()
        .find(|outcome| *outcome as u64 == value)
    }
}

#[cfg(all(target_arch = "x86_64", target_os = "none"))]
mod calls {
    use super::*;

    fn result(answer: u64) -> Result<(), isize> {
        match answer as isize {
            0 => Ok(()),
            error => Err(error),
        }
    }
    /// PERMISSION_DENIED unless an administrator uses the computer.
    pub fn read(list: &mut List) -> Result<(), isize> {
        let arguments = [READ, list.0.as_mut_ptr() as u64, List::BYTES as u64, 0, 0];
        // SAFETY: the system writes at most the given length into the list, which
        // accepts any bytes.
        result(unsafe { crate::raw::syscall(SYSCALL, arguments) })
    }
    pub fn ask(message: &Message) -> Result<(), isize> {
        let arguments = [ASK, message.0.as_ptr() as u64, Message::BYTES as u64, 0, 0];
        // SAFETY: the system only reads the given bytes, during the call.
        result(unsafe { crate::raw::syscall(SYSCALL, arguments) })
    }
    /// None while the system still works on the request, or the person has not
    /// answered.
    pub fn outcome() -> Option<Outcome> {
        // SAFETY: there are no pointers.
        let answer = unsafe { crate::raw::syscall(SYSCALL, [OUTCOME, 0, 0, 0, 0]) };
        (answer != WAIT).then(|| Outcome::from_wire(answer).unwrap_or(Outcome::Failed))
    }
}
#[cfg(all(target_arch = "x86_64", target_os = "none"))]
pub use calls::*;

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    const ID: Id = Id([7; 16]);

    #[test]
    fn a_list_keeps_every_account_and_its_order() {
        let mut list = List::EMPTY;
        assert_eq!(list.accounts().count(), 0);
        let account = |n: u8, name| Account {
            id: Id([n; 16]),
            name,
            role: if n == 1 {
                Role::Administrator
            } else {
                Role::User
            },
            state: State::Waiting,
            own: n == 1,
        };
        for n in 1..=ACCOUNTS as u8 {
            assert!(list.push(account(n, "Łucja")));
        }
        assert!(!list.push(account(17, "Ola")));
        let all: Vec<_> = list.accounts().collect();
        assert_eq!(all.len(), ACCOUNTS);
        assert_eq!(
            (all[0], all[15]),
            (account(1, "Łucja"), account(16, "Łucja"))
        );
        assert!(!List::EMPTY.push(account(1, &"a".repeat(NAME_BYTES + 1))));
    }

    #[test]
    fn a_request_has_exactly_one_form() {
        let name = "Nowa Osoba";
        let all = [
            Request::Add {
                name,
                role: Role::User,
            },
            Request::HandOver(ID),
            Request::Rename { id: ID, name },
            Request::Role(ID, Role::Administrator),
            Request::Enabled(ID, false),
            Request::Enabled(ID, true),
            Request::Remove(ID),
        ];
        for request in all {
            let message = Message::new(request).unwrap();
            assert_eq!(message.request(), Some(request));
            for at in 0..Message::BYTES {
                let mut bytes = *message.bytes();
                bytes[at] ^= 0x80;
                assert_ne!(Message::from_bytes(bytes).request(), Some(request));
            }
            let mut stray = *message.bytes();
            stray[Message::BYTES - 1] = 1;
            assert_eq!(Message::from_bytes(stray).request(), None);
        }
        assert!(Message::new(Request::Rename {
            id: ID,
            name: &"a".repeat(NAME_BYTES + 1)
        })
        .is_none());
        assert_eq!(Message::from_bytes([0; Message::BYTES]).request(), None);
    }

    #[test]
    fn an_outcome_is_never_mistaken_for_waiting_or_an_error() {
        for value in 0..=8 {
            assert_eq!(Outcome::from_wire(value).map(|o| o as u64), Some(value));
        }
        assert_eq!(Outcome::from_wire(9), Some(Outcome::LastCode));
        for value in [10, WAIT, u64::MAX] {
            assert_eq!(Outcome::from_wire(value), None);
        }
    }
}
