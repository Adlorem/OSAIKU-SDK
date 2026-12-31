//! The computer around the window: its files, the person's choices in Files, the
//! private data of the application, the clock and the log.
use crate::{
    services::{fault, Services},
    Exchange, Memory,
};
use osaiku_runtime::{
    abi::*,
    address,
    fonts::{self, Entry, Kind},
    host::{self, System},
    launch::permission as p,
    packages::status,
    picker::{self as wire, OpenScope},
    pointer::Shape,
    private_data as data,
};
use osaiku_ui::{symbol, Identity};
use std::{
    collections::BTreeMap,
    string::String,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    vec::Vec,
};

/// How many file choices an application may hold at once.
const SCOPES: usize = 64;
/// Private data of a package that declares no `private_data_bytes`.
const USUAL_PRIVATE_BYTES: usize = 4 << 20;

/// What the application asks the person for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// Choose a file. With `write` the application can also save to it.
    Open { write: bool },
    /// Choose a folder for a new file, which would be called `name`.
    Save { name: String },
}

#[derive(Clone)]
struct Scope {
    sequence: u64,
    window: (u64, u64),
    token: u64,
    rights: u64,
    /// The file, or the name that a new one is going to have.
    name: String,
    creates: bool,
    version: u64,
    place: Place,
}
/// Where the person has found the file, or saves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Disk,
    /// Before the last part of a longer file counts, the system reads the file
    /// back. That part is answered with BUSY until then.
    Stick,
    ReadOnly,
}
struct Staged {
    token: u64,
    /// None while the length is not known.
    total: Option<u64>,
    bytes: Vec<u8>,
    /// How often the last part has to come again.
    again: u8,
}
struct State {
    now: u64,
    memory: Memory,
    services: Services,
    /// Version and content.
    files: BTreeMap<String, (u64, Vec<u8>)>,
    versions: u64,
    private: BTreeMap<String, Vec<u8>>,
    private_limit: usize,
    private_part: Option<(u64, String, Vec<u8>)>,
    permissions: u64,
    window: (u64, u64),
    tokens: u64,
    pending: Option<Scope>,
    scopes: Vec<Scope>,
    staged: Option<Staged>,
    full: bool,
    /// How many more changes of private data work.
    private_changes: Option<usize>,
    log: Vec<String>,
    pointer: (u32, Shape),
    fonts: Vec<(Entry, Vec<u8>)>,
    font_changes: u64,
    font_part: Option<(Entry, Vec<u8>)>,
    administrator: bool,
    browser: bool,
    /// The address in the system's question.
    address: Option<String>,
    /// One that was handed to the window, with its token.
    handed: Option<(u64, String)>,
}

/// What [`Computer::run`] gives.
#[must_use = "the computer runs only while this is kept"]
pub struct Running(#[allow(dead_code)] MutexGuard<'static, ()>);
impl Drop for Running {
    fn drop(&mut self) {
        host::install(None);
    }
}

/// Copies of this value are the same computer. It outlives a window: open the
/// next one with [`crate::Desk::on`] to see what the application finds there.
#[derive(Clone)]
pub struct Computer(Arc<Mutex<State>>);
impl Default for Computer {
    fn default() -> Self {
        Self::new()
    }
}
impl Computer {
    /// An empty computer where the application may do everything.
    pub fn new() -> Self {
        Self::with(p::KNOWN, USUAL_PRIVATE_BYTES)
    }
    /// One that grants what this `package.toml` asks for and no more: pass
    /// `include_str!("../package.toml")`. A permission that is missing there is
    /// then missing here too.
    pub fn for_package(manifest: &str) -> Self {
        let number = |key: &str| {
            manifest.lines().find_map(|line| {
                let (name, value) = line.split_once('=')?;
                let value = value.split('#').next()?.trim().replace('_', "");
                (name.trim() == key).then(|| value.parse::<u64>().expect(key))
            })
        };
        let computer = Self::with(
            number("permissions").unwrap_or(0),
            number("private_data_bytes").map_or(USUAL_PRIVATE_BYTES, |n| n as usize),
        );
        if let Some(bytes) = number("memory_bytes") {
            computer.set_memory_limit(usize::try_from(bytes).unwrap_or(usize::MAX));
        }
        computer
    }
    /// Change the budget before opening a window or while it is running.
    /// Existing buffers survive a drop in the limit.
    pub fn set_memory_limit(&self, bytes: usize) {
        self.state().memory.set_limit(bytes);
    }
    pub fn memory(&self) -> Memory {
        self.state().memory.clone()
    }
    /// Program the next network operation. Requests must match exactly.
    pub fn expect_network(&self, step: Exchange) {
        self.state().services.network.push_back(step);
    }
    /// Reject tests which missed a scripted operation or made extra requests.
    pub fn check_services(&self) {
        let s = self.state();
        assert_eq!(s.services.unexpected, 0, "unexpected network requests");
        assert!(s.services.network.is_empty(), "unused network responses");
        assert!(
            s.services.private.is_empty() && s.services.picker.is_empty(),
            "unused storage faults"
        );
    }
    pub fn fail_private(&self, operation: u64, code: u64) {
        assert_ne!(code, status::OK);
        self.state().services.private.push_back((operation, code));
    }
    pub fn fail_picker(&self, operation: u64, code: u64) {
        assert_ne!(code, status::OK);
        self.state().services.picker.push_back((operation, code));
    }
    fn with(permissions: u64, private_limit: usize) -> Self {
        Self(Arc::new(Mutex::new(State {
            now: 1_000,
            memory: Memory::new(usize::MAX),
            services: Services::default(),
            files: BTreeMap::new(),
            versions: 0,
            private: BTreeMap::new(),
            private_limit,
            private_part: None,
            permissions,
            window: (0, 0),
            tokens: 0,
            pending: None,
            scopes: Vec::new(),
            staged: None,
            full: false,
            private_changes: None,
            log: Vec::new(),
            pointer: (0, Shape::Arrow),
            fonts: Vec::new(),
            font_changes: 0,
            font_part: None,
            administrator: true,
            browser: true,
            address: None,
            handed: None,
        })))
    }
    /// Answer the calls of the program for as long as the result is kept, in a test
    /// that opens no window. The thread that calls this counts as the one of the
    /// window. A [`crate::Desk`] does it by itself.
    ///
    /// One computer runs at a time in a process: another test waits here, or while it
    /// opens its window.
    pub fn run(&self) -> Running {
        let only = Self::turn();
        self.start(only)
    }
    pub(crate) fn turn() -> MutexGuard<'static, ()> {
        static ONLY: Mutex<()> = Mutex::new(());
        ONLY.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub(crate) fn start(&self, only: MutexGuard<'static, ()>) -> Running {
        host::install(Some(Arc::new(self.clone())));
        Running(only)
    }
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Put a file where the person can choose it.
    pub fn put_file(&self, name: &str, bytes: &[u8]) {
        self.state().store(name, bytes.to_vec());
    }
    pub fn file(&self, name: &str) -> Option<Vec<u8>> {
        self.state().files.get(name).map(|(_, bytes)| bytes.clone())
    }
    /// A file in the private data of the application.
    pub fn private_file(&self, name: &str) -> Option<Vec<u8>> {
        self.state().private.get(name).cloned()
    }
    pub fn put_private_file(&self, name: &str, bytes: &[u8]) {
        self.state().private.insert(name.into(), bytes.to_vec());
    }
    /// With `true` nothing more can be saved: files answer `NO_SPACE`, private
    /// data `FAILED`.
    pub fn fill_disk(&self, full: bool) {
        self.state().full = full;
    }
    /// Only so many more changes of private data work: the power goes after the last
    /// one, between two files. `None` is the next start, when all of them work again.
    pub fn power_for(&self, changes: Option<usize>) {
        self.state().private_changes = changes;
    }
    /// Whether the person at the computer is an administrator, as they are at
    /// the beginning.
    pub fn administrator(&self, yes: bool) {
        self.state().administrator = yes;
    }
    /// A font for every program, as if an administrator had added it. The first
    /// bytes of the file have to be those of a font.
    pub fn add_font(&self, family: &str, style: &str, file: &[u8]) {
        let kind = Kind::of(file).expect("the file of a font");
        let entry = Entry::new(family, style, kind, file.len()).expect("a font with a name");
        self.state().add_font(entry, file.to_vec()).expect("room");
    }
    pub fn remove_font(&self, family: &str, style: &str) {
        let mut state = self.state();
        let same = |e: &Entry| (e.family(), e.style()) == (family, style);
        let place = state.fonts.iter().position(|(e, _)| same(e));
        state.fonts.remove(place.expect("a font of that name"));
        state.font_changes += 1;
    }
    /// The family and the style of every font, in the order in which they came.
    pub fn font_names(&self) -> Vec<(String, String)> {
        let state = self.state();
        let name = |(e, _): &(Entry, Vec<u8>)| (e.family().into(), e.style().into());
        state.fonts.iter().map(name).collect()
    }
    /// The lines that the application wrote to the log.
    pub fn log(&self) -> Vec<String> {
        self.state().log.clone()
    }
    /// The address that the program wants to have opened, see
    /// `osaiku_runtime::address`. The system asks the person about it until the test
    /// looks here.
    pub fn asked_address(&self) -> Option<String> {
        self.state().address.take()
    }
    /// Whether a program is installed that opens addresses. At first there is one.
    pub fn has_browser(&self, yes: bool) {
        self.state().browser = yes;
    }
    pub(crate) fn hand_over_address(&self, address: &str) -> address::Offer {
        let mut state = self.state();
        address::origin(address).expect("an address that the system takes");
        let (window, incarnation) = state.window;
        state.tokens += 1;
        let token = state.tokens;
        state.handed = Some((token, address.into()));
        address::Offer(OpenScope {
            sequence: token,
            window,
            incarnation,
            token,
        })
    }
    /// The pointer over the picture with this `id`.
    pub fn pointer(&self, element: &str) -> Shape {
        let (id, shape) = self.state().pointer;
        if id == symbol(element) {
            shape
        } else {
            Shape::Arrow
        }
    }
    pub fn now_ms(&self) -> u64 {
        self.state().now
    }

    /// What the application waits for in the Files window, if it does.
    pub fn asked(&self) -> Option<Asked> {
        let state = self.state();
        state.pending.as_ref().map(|ask| {
            if ask.creates {
                Asked::Save {
                    name: ask.name.clone(),
                }
            } else {
                Asked::Open {
                    write: ask.rights & p::SELECTED_FILE_WRITE != 0,
                }
            }
        })
    }
    pub(crate) fn choose(&self, name: &str, place: Place) {
        let mut state = self.state();
        let mut scope = state.pending.take().expect("nobody asks for a file");
        assert!(!scope.creates, "the application asks where to save");
        let file = state.files.get(name);
        scope.version = file.unwrap_or_else(|| panic!("no file {name}")).0;
        scope.name = name.into();
        if place == Place::ReadOnly {
            scope.rights &= !p::SELECTED_FILE_WRITE;
        }
        scope.place = place;
        state.scopes.push(scope);
    }
    pub(crate) fn save_as(&self, name: &str, place: Place) {
        let mut state = self.state();
        let mut scope = state.pending.take().expect("nobody asks where to save");
        assert!(scope.creates, "the application asks which file to open");
        // The person confirms that an existing file is replaced.
        if let Some((version, _)) = state.files.get(name) {
            scope.creates = false;
            scope.version = *version;
        }
        scope.name = name.into();
        scope.place = place;
        state.scopes.push(scope);
    }
    pub(crate) fn cancel(&self) {
        self.state().pending.take().expect("nobody asks for a file");
    }
    /// The scope of a file that Files opens with this application.
    pub(crate) fn hand_over(&self, name: &str) -> Option<OpenScope> {
        let mut state = self.state();
        // Keep room for a choice already offered in Files.
        if state.permissions & p::SELECTED_FILE_READ == 0
            || state.scopes.len() + usize::from(state.pending.is_some()) >= SCOPES
        {
            return None;
        }
        let version = state.files.get(name).expect("a file of that name").0;
        state.tokens += 1;
        let (window, token) = (state.window, state.tokens);
        let rights = p::SELECTED_FILE_READ | (state.permissions & p::SELECTED_FILE_WRITE);
        state.scopes.push(Scope {
            sequence: 0,
            window,
            token,
            rights,
            name: name.into(),
            creates: false,
            version,
            place: Place::Disk,
        });
        Some(OpenScope {
            sequence: token,
            window: window.0,
            incarnation: window.1,
            token,
        })
    }
    pub(crate) fn revoke(&self, token: u64) {
        self.state().revoke(token);
    }
    /// A new window. The choices of the last one end with it.
    pub fn opened(&self, window: Identity) {
        let mut state = self.state();
        state.window = (window.window, window.incarnation);
        state.memory = Memory::new(state.memory.usage().limit);
        state.pending = None;
        state.scopes.clear();
        state.staged = None;
        state.private_part = None;
        state.font_part = None;
        state.pointer = (0, Shape::Arrow);
    }
    pub(crate) fn permissions(&self) -> u64 {
        self.state().permissions
    }
    pub(crate) fn advance(&self, ms: u64) {
        self.state().now += ms;
    }
}

impl State {
    fn store(&mut self, name: &str, bytes: Vec<u8>) -> u64 {
        self.versions += 1;
        self.files.insert(name.into(), (self.versions, bytes));
        self.versions
    }
    fn scope(&mut self, r: &wire::Request, right: u64) -> Result<&mut Scope, u64> {
        let window = (r.window, r.incarnation);
        self.scopes
            .iter_mut()
            .find(|s| s.token == r.token && s.window == window && s.rights & right != 0)
            .ok_or(status::DENIED)
    }
    /// The chosen file, unless somebody else has replaced it since.
    fn content(&self, scope: &Scope) -> Result<&[u8], u64> {
        self.files
            .get(&scope.name)
            .filter(|(version, _)| *version == scope.version && !scope.creates)
            .map(|(_, bytes)| bytes.as_slice())
            .ok_or(status::STALE)
    }
    fn revoke(&mut self, token: u64) {
        self.staged.take_if(|s| s.token == token);
        self.scopes.retain(|s| s.token != token);
    }
    /// A new name must still be free. Replacing an existing file instead
    /// requires the exact version the person confirmed.
    fn writable(&mut self, r: &wire::Request) -> Result<Scope, u64> {
        let scope = self.scope(r, p::SELECTED_FILE_WRITE)?.clone();
        if scope.creates {
            if self.files.contains_key(&scope.name) {
                return Err(status::STALE);
            }
        } else {
            self.content(&scope)?;
        }
        Ok(scope)
    }
    fn save(&mut self, r: &wire::Request, bytes: Vec<u8>) -> Result<(), u64> {
        let scope = self.writable(r)?;
        if self.full {
            return Err(wire::NO_SPACE);
        }
        let version = self.store(&scope.name, bytes);
        let scope = self.scope(r, p::SELECTED_FILE_WRITE)?;
        (scope.version, scope.creates) = (version, false);
        Ok(())
    }
    fn picker(&mut self, r: &wire::Request, reply: &mut wire::Reply) -> Result<(), u64> {
        if (r.window, r.incarnation) != self.window || !r.canonical() {
            return Err(status::DENIED);
        }
        let bytes = &r.bytes[..r.length as usize];
        match r.operation {
            wire::OPEN | wire::CREATE => {
                let name = String::from_utf8_lossy(bytes).into_owned();
                let ask = Scope {
                    sequence: r.sequence,
                    window: self.window,
                    token: self.tokens + 1,
                    rights: r.rights,
                    name,
                    creates: r.operation == wire::CREATE,
                    version: 0,
                    place: Place::Disk,
                };
                // The same request again is the same question.
                let same = |s: &&Scope| (s.sequence, s.rights) == (ask.sequence, ask.rights);
                if let Some(known) = self.scopes.iter().find(same) {
                    reply.token = known.token;
                    return Ok(());
                }
                if let Some(known) = self.pending.as_ref().filter(same) {
                    reply.token = known.token;
                    return Err(status::BUSY);
                }
                if self.pending.is_some() || self.scopes.len() >= SCOPES {
                    return Err(status::BUSY);
                }
                if self.permissions & r.rights != r.rights {
                    return Err(status::DENIED);
                }
                self.tokens += 1;
                reply.token = self.tokens;
                self.pending = Some(ask);
                Err(status::BUSY)
            }
            wire::STATUS | wire::NAME | wire::CANCEL => {
                if self.pending.as_ref().is_some_and(|s| s.token == r.token) {
                    if r.operation == wire::CANCEL {
                        self.pending = None;
                        return Ok(());
                    }
                    return Err(status::BUSY);
                }
                let known = self.scopes.iter().position(|s| s.token == r.token);
                let known = known.ok_or(status::STALE)?;
                if r.operation == wire::NAME {
                    let name = self.scopes[known].name.as_bytes();
                    reply.bytes[..name.len()].copy_from_slice(name);
                    reply.length = name.len() as u64;
                } else if r.operation == wire::CANCEL {
                    // An unfinished save ends first, and the choice with it.
                    self.revoke(r.token);
                }
                Ok(())
            }
            wire::READ | wire::SIZE => {
                let scope = self.scope(r, p::SELECTED_FILE_READ)?.clone();
                let file = self.content(&scope)?;
                if r.operation == wire::SIZE {
                    reply.bytes[..8].copy_from_slice(&(file.len() as u64).to_le_bytes());
                    reply.length = 8;
                    return Ok(());
                }
                let rest = file.get(r.offset as usize..).ok_or(status::STALE)?;
                let part = rest.len().min(r.length as usize);
                reply.bytes[..part].copy_from_slice(&rest[..part]);
                reply.length = part as u64;
                Ok(())
            }
            wire::REPLACE => self.save(r, bytes.to_vec()),
            wire::BEGIN_REPLACE => {
                self.staged = None;
                let scope = self.writable(r)?;
                self.staged = Some(Staged {
                    again: if scope.place == Place::Stick { 3 } else { 0 },
                    token: r.token,
                    total: (r.offset != 0).then_some(r.offset),
                    bytes: Vec::new(),
                });
                Ok(())
            }
            wire::WRITE | wire::END => {
                // Anything out of order abandons the save.
                let mut part = self.staged.take().ok_or(status::STALE)?;
                self.scope(r, p::SELECTED_FILE_WRITE)?;
                let end = r.offset + r.length;
                let ends = r.operation == wire::END;
                if part.token != r.token
                    || part.bytes.len() as u64 != r.offset
                    || part.total.is_some_and(|total| end > total || ends)
                {
                    return Err(status::STALE);
                }
                if self.full {
                    return Err(wire::NO_SPACE);
                }
                if ends || part.total == Some(end) {
                    if part.again != 0 {
                        part.again -= 1;
                        self.staged = Some(part);
                        return Err(status::BUSY);
                    }
                    part.bytes.extend_from_slice(bytes);
                    return self.save(r, part.bytes);
                }
                part.bytes.extend_from_slice(bytes);
                self.staged = Some(part);
                Ok(())
            }
            // Pictures beside the chosen one are not part of this computer.
            _ => Err(status::DENIED),
        }
    }
    fn private(&mut self, r: &data::Request, reply: &mut data::Reply) -> Result<(), u64> {
        let name = String::from_utf8_lossy(r.name()).into_owned();
        let bytes = &r.bytes[..r.length as usize];
        match r.operation {
            data::READ => {
                let file = self.private.get(&name).ok_or(status::UNAVAILABLE)?;
                let rest = file.get(r.offset as usize..).unwrap_or(&[]);
                let part = rest.len().min(r.length as usize);
                reply.bytes[..part].copy_from_slice(&rest[..part]);
                reply.length = part as u64;
                Ok(())
            }
            data::REPLACE => self.keep(name, bytes.to_vec()),
            data::STAGE | data::PUBLISH => {
                let part = self.private_part.take();
                let mut part = match part.filter(|p| (p.0, &p.1) == (r.sequence, &name)) {
                    Some(part) if part.2.len() as u64 == r.offset => part,
                    None if r.offset == 0 => (r.sequence, name, Vec::new()),
                    _ => return Err(status::STALE),
                };
                part.2.extend_from_slice(bytes);
                if part.2.len() > self.private_limit {
                    return Err(status::BUSY);
                }
                if r.operation == data::PUBLISH {
                    return self.keep(part.1, part.2);
                }
                self.private_part = Some(part);
                Ok(())
            }
            data::DISCARD => {
                self.private_part = None;
                Ok(())
            }
            _ => Err(status::DENIED),
        }
    }
    fn keep(&mut self, name: String, bytes: Vec<u8>) -> Result<(), u64> {
        let old = self.private.get(&name).map(Vec::len);
        let used: usize = self.private.values().map(Vec::len).sum();
        let grows = bytes.len() >= old.unwrap_or(0);
        if (old.is_none() && self.private.len() == data::MAX_FILES)
            || (grows && used - old.unwrap_or(0) + bytes.len() > self.private_limit)
        {
            // The system answers the same as for a store that is in use.
            return Err(status::BUSY);
        }
        if self.full && !bytes.is_empty() {
            return Err(status::FAILED);
        }
        if let Some(left) = &mut self.private_changes {
            *left = left.checked_sub(1).ok_or(status::FAILED)?;
        }
        self.private.insert(name, bytes);
        Ok(())
    }
}

impl State {
    fn add_font(&mut self, mut entry: Entry, file: Vec<u8>) -> Result<(), isize> {
        self.admits(&entry)?;
        if self.full {
            return Err(SYSCALL_ERR_LIMIT_EXCEEDED);
        }
        self.font_changes += 1;
        entry.id = self.font_changes;
        self.fonts.push((entry, file));
        Ok(())
    }
    fn admits(&self, new: &Entry) -> Result<(), isize> {
        if self.fonts.iter().any(|(e, _)| e.same_style(new)) {
            Err(SYSCALL_ERR_INVALID_TARGET)
        } else if self.fonts.len() == fonts::MAX_FONTS {
            Err(SYSCALL_ERR_LIMIT_EXCEEDED)
        } else {
            Ok(())
        }
    }
    fn font(&self, id: u64) -> Result<usize, isize> {
        let place = self.fonts.iter().position(|(e, _)| e.id == id);
        place.ok_or(SYSCALL_ERR_NOT_FOUND)
    }
    fn fonts(&mut self, request: fonts::Request<'_>) -> Result<u64, isize> {
        use fonts::Request as R;
        let manages = self.administrator && self.permissions & p::FONTS_WRITE != 0;
        if !manages && matches!(request, R::Begin(_) | R::Write(..) | R::Remove(_)) {
            return Err(SYSCALL_ERR_PERMISSION_DENIED);
        }
        match request {
            R::State => Ok((self.font_changes + 1) | if manages { fonts::MANAGES } else { 0 }),
            R::List(place, out) => {
                let Some((entry, _)) = self.fonts.get(place as usize) else {
                    return Ok(0);
                };
                *out = *entry;
                Ok(1)
            }
            R::Read(id, at, out) => {
                let (_, file) = &self.fonts[self.font(id)?];
                if !(1..=fonts::PIECE).contains(&out.len()) {
                    return Err(SYSCALL_ERR_INVALID_BUFFER);
                }
                let rest = file.get(at as usize..).unwrap_or(&[]);
                let part = rest.len().min(out.len());
                out[..part].copy_from_slice(&rest[..part]);
                Ok(part as u64)
            }
            R::Begin(entry) => {
                self.font_part = None;
                if !entry.valid() {
                    return Err(SYSCALL_ERR_INVALID_BUFFER);
                }
                self.admits(entry)?;
                self.font_part = Some((*entry, Vec::new()));
                Ok(0)
            }
            R::Write(at, bytes) => {
                // Anything out of order ends the addition.
                let part = self.font_part.take();
                let (entry, mut file) = part.ok_or(SYSCALL_ERR_INVALID_STATE)?;
                let rest = entry.length - file.len() as u64;
                if at != file.len() as u64 || bytes.len() as u64 != rest.min(fonts::PIECE as u64) {
                    return Err(SYSCALL_ERR_INVALID_STATE);
                }
                if at == 0 && Kind::of(bytes) != entry.kind() {
                    return Err(SYSCALL_ERR_INVALID_BUFFER);
                }
                file.extend_from_slice(bytes);
                if file.len() as u64 == entry.length {
                    return self.add_font(entry, file).map(|()| 0);
                }
                self.font_part = Some((entry, file));
                Ok(0)
            }
            R::Remove(id) => {
                let place = self.font(id)?;
                self.fonts.remove(place);
                self.font_changes += 1;
                Ok(0)
            }
            R::Cancel => {
                self.font_part = None;
                Ok(0)
            }
        }
    }
}

impl System for Computer {
    fn open_address(&self, address: &str) -> isize {
        let mut state = self.state();
        if address::origin(address).is_none() {
            return SYSCALL_ERR_INVALID_BUFFER;
        }
        if !state.browser {
            return SYSCALL_ERR_NOT_FOUND;
        }
        if state.address.is_some() {
            return SYSCALL_ERR_BUSY;
        }
        state.address = Some(address.into());
        0
    }
    fn take_address(&self, token: u64, out: &mut [u8]) -> isize {
        let mut state = self.state();
        let Some((_, address)) = state.handed.take_if(|(own, _)| *own == token) else {
            return SYSCALL_ERR_NOT_FOUND;
        };
        out[..address.len()].copy_from_slice(address.as_bytes());
        address.len() as isize
    }
    fn network(
        &self,
        request: &osaiku_runtime::network::Message,
        bulk: Option<&mut [u8]>,
    ) -> Result<osaiku_runtime::network::Message, i64> {
        use osaiku_runtime::network::{error, op};
        let mut state = self.state();
        if state.permissions & p::INTERNET == 0
            || !matches!(
                request.operation,
                op::OPEN
                    | op::SEND
                    | op::RECEIVE
                    | op::CLOSE
                    | op::RESOLVE
                    | op::STATUS
                    | op::CANCEL
                    | op::POLL
                    | op::CAPACITY
                    | op::WAITING
                    | op::OUTBOUND_REQUEST
                    | op::OUTBOUND_RESULT
            )
        {
            return Err(error::DENIED);
        }
        state.services.network(request, bulk)
    }
    fn picker(&self, request: &wire::Request, reply: &mut wire::Reply) -> isize {
        (reply.sequence, reply.token) = (request.sequence, request.token);
        let mut s = self.state();
        if let Some(code) = fault(&mut s.services.picker, request.operation) {
            reply.status = code;
        } else if let Err(status) =
            osaiku_runtime::host::memory::unmetered(|| s.picker(request, reply))
        {
            reply.status = status;
        }
        0
    }
    fn private_data(&self, request: &data::Request, reply: &mut data::Reply) -> isize {
        reply.sequence = request.sequence;
        let mut s = self.state();
        if let Some(code) = fault(&mut s.services.private, request.operation) {
            reply.status = code;
            return 0;
        }
        reply.status = match osaiku_runtime::host::memory::unmetered(|| s.private(request, reply)) {
            Ok(()) => status::OK,
            Err(status) => status,
        };
        0
    }
    fn monotonic_ms(&self) -> Result<u64, isize> {
        Ok(self.state().now)
    }
    fn log(&self, message: &str) -> isize {
        osaiku_runtime::host::memory::unmetered(|| self.state().log.push(message.into()));
        0
    }
    fn pointer(&self, element: u32, shape: Shape) {
        self.state().pointer = (element, shape);
    }
    fn fonts(&self, request: fonts::Request<'_>) -> Result<u64, isize> {
        self.state().fonts(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{boxed::Box, vec};

    const WINDOW: Identity = Identity {
        owner: 7,
        window: 3,
        incarnation: 1,
        epoch: 1,
        revision: 0,
    };
    fn ask(computer: &Computer, change: impl FnOnce(&mut wire::Request)) -> (u64, u64, Vec<u8>) {
        let mut request = Box::new(wire::Request::EMPTY);
        (request.window, request.incarnation) = (WINDOW.window, WINDOW.incarnation);
        change(&mut request);
        let system = computer.clone();
        let reply = wire::exchange_with(&request, |r, out| System::picker(&system, r, out));
        let reply = reply.expect("a reply that the SDK accepts");
        let bytes = reply.bytes[..reply.length as usize].to_vec();
        (reply.status, reply.token, bytes)
    }
    fn opened(manifest: &str) -> Computer {
        let computer = Computer::for_package(manifest);
        computer.opened(WINDOW);
        computer
    }
    fn open(r: &mut wire::Request) {
        r.rights = p::SELECTED_FILE_READ | p::SELECTED_FILE_WRITE;
    }
    fn with(
        token: u64,
        operation: u64,
        offset: u64,
        bytes: &[u8],
    ) -> impl FnOnce(&mut wire::Request) + '_ {
        move |r| {
            (r.token, r.operation, r.offset) = (token, operation, offset);
            r.length = bytes.len() as u64;
            r.bytes[..bytes.len()].copy_from_slice(bytes);
        }
    }

    #[test]
    fn a_choice_waits_for_the_person_and_ends_with_the_window() {
        let computer = opened("permissions = 3 # files");
        computer.put_file("cat.txt", b"meow");
        let (status, token, _) = ask(&computer, open);
        assert_eq!(status, status::BUSY);
        assert_eq!(computer.asked(), Some(Asked::Open { write: true }));
        assert_eq!(ask(&computer, open), (status::BUSY, token, vec![]));
        computer.choose("cat.txt", Place::Disk);
        assert_eq!(ask(&computer, with(token, wire::STATUS, 0, &[])).0, 0);
        assert_eq!(
            ask(&computer, with(token, wire::NAME, 0, &[])).2,
            b"cat.txt"
        );
        let read = |offset| {
            ask(&computer, |r| {
                (r.token, r.operation, r.offset, r.length) = (token, wire::READ, offset, 3);
            })
        };
        assert_eq!(read(0).2, b"meo");
        assert_eq!(read(3).2, b"w");
        assert_eq!(read(4), (status::OK, token, vec![]));
        assert_eq!(read(5).0, status::STALE);
        computer.opened(WINDOW);
        assert_eq!(read(0).0, status::DENIED);
        assert_eq!(
            ask(&computer, with(token, wire::STATUS, 0, &[])).0,
            status::STALE
        );
    }
    #[test]
    fn handing_over_a_file_needs_read_permission_and_a_free_scope() {
        let denied = opened("permissions = 2");
        denied.put_file("a", b"text");
        assert!(denied.hand_over("a").is_none());

        let c = opened("permissions = 1");
        c.put_file("a", b"text");
        for _ in 0..SCOPES {
            let grant = c.hand_over("a").unwrap();
            c.revoke(grant.token);
            assert_eq!(
                ask(&c, with(grant.token, wire::STATUS, 0, &[])).0,
                status::STALE
            );
        }
        for _ in 0..SCOPES {
            assert!(c.hand_over("a").is_some());
        }
        assert!(c.hand_over("a").is_none());
    }
    #[test]
    fn creating_a_file_cannot_overwrite_a_later_arrival() {
        for staged in [false, true] {
            let c = opened("permissions = 3");
            let (_, token, _) = ask(&c, |r| {
                (r.operation, r.rights, r.length) = (wire::CREATE, p::SELECTED_FILE_WRITE, 1);
                r.bytes[0] = b'a';
            });
            c.save_as("a", Place::Disk);
            if staged {
                assert_eq!(
                    ask(&c, with(token, wire::BEGIN_REPLACE, 0, &[])).0,
                    status::OK
                );
                assert_eq!(ask(&c, with(token, wire::WRITE, 0, b"ours")).0, status::OK);
            }
            c.put_file("a", b"other");
            let result = if staged {
                ask(&c, with(token, wire::END, 4, &[]))
            } else {
                ask(&c, with(token, wire::REPLACE, 0, b"ours"))
            };
            assert_eq!(result.0, status::STALE);
            assert_eq!(
                ask(&c, with(token, wire::BEGIN_REPLACE, 0, &[])).0,
                status::STALE
            );
            assert_eq!(c.file("a").unwrap(), b"other");
        }
    }
    #[test]
    fn a_save_is_whole_or_does_not_happen() {
        let computer = opened("permissions = 3");
        computer.put_file("a", b"old");
        let (_, token, _) = ask(&computer, |r| {
            (r.operation, r.rights, r.length) = (wire::CREATE, p::SELECTED_FILE_WRITE, 1);
            r.bytes[0] = b'n';
        });
        assert_eq!(computer.asked(), Some(Asked::Save { name: "n".into() }));
        computer.save_as("a", Place::Disk);
        let step = |operation, offset, bytes: &[u8]| {
            ask(&computer, with(token, operation, offset, bytes)).0
        };
        let part = [7; 4096];
        assert_eq!(step(wire::BEGIN_REPLACE, 5000, &[]), 0);
        assert_eq!(step(wire::WRITE, 0, &part), 0);
        assert_eq!(computer.file("a").unwrap(), b"old");
        assert_eq!(step(wire::WRITE, 0, &part), status::STALE, "out of order");
        assert_eq!(step(wire::WRITE, 4096, &part[..904]), status::STALE);
        assert_eq!(step(wire::BEGIN_REPLACE, 0, &[]), 0);
        assert_eq!(step(wire::WRITE, 0, &part), 0);
        assert_eq!(step(wire::END, 4096, &[]), 0);
        assert_eq!(computer.file("a").unwrap(), part);
        computer.fail_picker(wire::WRITE, wire::NO_SPACE);
        assert_eq!(step(wire::BEGIN_REPLACE, 5000, &[]), 0);
        assert_eq!(step(wire::WRITE, 0, &part), wire::NO_SPACE);
        assert_eq!(computer.file("a").unwrap(), part);
        computer.check_services();
        computer.fill_disk(true);
        assert_eq!(step(wire::REPLACE, 0, b"new"), wire::NO_SPACE);
        computer.fill_disk(false);
        assert_eq!(step(wire::REPLACE, 0, b"new"), 0);
        // Another program saves the same file.
        computer.put_file("a", b"other");
        assert_eq!(step(wire::REPLACE, 0, b"mine"), status::STALE);
        assert_eq!(computer.file("a").unwrap(), b"other");
    }
    #[test]
    fn a_missing_permission_and_a_file_that_can_only_be_read_refuse() {
        let computer = opened("permissions = 1");
        assert_eq!(ask(&computer, open).0, status::DENIED);
        let computer = opened("permissions = 3");
        computer.put_file("a", b"old");
        let token = ask(&computer, open).1;
        computer.choose("a", Place::ReadOnly);
        assert_eq!(ask(&computer, with(token, wire::REPLACE, 0, b"x")).0, 3);
    }
    #[test]
    fn the_last_part_for_a_stick_is_sent_until_the_file_is_read_back() {
        let computer = opened("permissions = 3");
        computer.put_file("a", b"old");
        let token = ask(&computer, open).1;
        computer.choose("a", Place::Stick);
        for length in [5000u64, 0] {
            let step = |r| ask(&computer, r).0;
            assert_eq!(step(with(token, wire::BEGIN_REPLACE, length, &[])), 0);
            assert_eq!(step(with(token, wire::WRITE, 0, &[1; 4000])), 0);
            let last = || match length {
                0 => with(token, wire::END, 4000, &[]),
                _ => with(token, wire::WRITE, 4000, &[2; 1000]),
            };
            let before = computer.file("a");
            assert_eq!(step(last()), status::BUSY);
            assert_eq!(computer.file("a"), before);
            assert!((0..9).any(|_| step(last()) == 0));
            let whole = if length == 0 { 4000 } else { 5000 };
            assert_eq!(computer.file("a").unwrap().len(), whole);
        }
    }
    #[test]
    fn everybody_uses_the_fonts_and_an_administrator_with_a_permission_adds_them() {
        use fonts::Request as R;
        let file = crate::font("Ala", "Bold", 700);
        let entry = Entry::new("Ala", "Bold", Kind::TrueType, file.len()).unwrap();
        fn ask(computer: &Computer, request: R<'_>) -> Result<u64, isize> {
            System::fonts(computer, request)
        }
        let computer = opened("permissions = 0");
        computer.add_font("Ala", "Regular", &file);
        let mut first = Entry::EMPTY;
        assert_eq!(ask(&computer, R::State).unwrap() & fonts::MANAGES, 0);
        assert_eq!(ask(&computer, R::List(0, &mut first)), Ok(1));
        assert_eq!(ask(&computer, R::List(1, &mut Entry::EMPTY)), Ok(0));
        let mut part = [0; 10];
        assert_eq!(ask(&computer, R::Read(first.id, 4, &mut part)), Ok(10));
        assert_eq!(part, file[4..14]);
        let denied = Err(SYSCALL_ERR_PERMISSION_DENIED);
        assert_eq!(ask(&computer, R::Remove(first.id)), denied);
        let computer = opened("permissions = 524288");
        computer.administrator(false);
        assert_eq!(ask(&computer, R::Begin(&entry)), denied);
        computer.administrator(true);
        assert_ne!(ask(&computer, R::State).unwrap() & fonts::MANAGES, 0);
        assert_eq!(ask(&computer, R::Begin(&entry)), Ok(0));
        assert!(
            ask(&computer, R::Write(0, &file[1..])).is_err(),
            "one byte less"
        );
        assert!(
            ask(&computer, R::Write(0, &file)).is_err(),
            "the addition has ended"
        );
        for expected in [Ok(0), Err(SYSCALL_ERR_INVALID_TARGET)] {
            assert_eq!(ask(&computer, R::Begin(&entry)), expected);
            let _ = ask(&computer, R::Write(0, &file));
            assert_eq!(computer.font_names(), [("Ala".into(), "Bold".into())]);
        }
        computer.remove_font("Ala", "Bold");
        assert!(computer.font_names().is_empty());
    }
    #[test]
    fn a_program_reads_single_parts_of_a_font() {
        let mut file = crate::font("Ala", "Regular", 400);
        file.extend((file.len()..fonts::PIECE + 100).map(|i| i as u8));
        let computer = opened("permissions = 0");
        computer.add_font("Ala", "Regular", &file);
        let _running = computer.run();
        let mut entry = Entry::EMPTY;
        assert_eq!(fonts::ask(fonts::Request::List(0, &mut entry)), Ok(1));
        let mut out = vec![0; file.len()];
        // As much as one call gives, then the rest, then nothing.
        assert_eq!(fonts::read(entry.id, 0, &mut out), Ok(fonts::PIECE));
        assert_eq!(out[..fonts::PIECE], file[..fonts::PIECE]);
        assert_eq!(
            fonts::read(entry.id, fonts::PIECE as u64 + 60, &mut out),
            Ok(40)
        );
        assert_eq!(out[..40], file[fonts::PIECE + 60..]);
        assert_eq!(fonts::read(entry.id, file.len() as u64, &mut out), Ok(0));
        computer.remove_font("Ala", "Regular");
        assert_eq!(
            fonts::read(entry.id, 0, &mut out),
            Err(SYSCALL_ERR_NOT_FOUND)
        );
    }
    #[test]
    fn private_data_has_a_limit_and_no_file_is_an_answer_of_its_own() {
        let computer = opened("private_data_bytes = 10_000");
        let send = |r: &data::Request| {
            data::exchange_with(r, |r, out| System::private_data(&computer, r, out))
        };
        let put = |name: &str, bytes: &[u8]| data::replace_with(9, name.as_bytes(), bytes, send);
        let mut read = data::Request {
            sequence: 1,
            operation: data::READ,
            length: 4096,
            ..data::Request::EMPTY
        };
        read.name[0] = b'a';
        assert_eq!(send(&read).unwrap().status, status::UNAVAILABLE);
        put("a", &[1; 9000]).unwrap();
        computer.fail_private(data::PUBLISH, status::FAILED);
        assert_eq!(put("a", &[2; 9000]), Err(status::FAILED));
        assert_eq!(computer.private_file("a").unwrap(), [1; 9000]);
        computer.check_services();
        assert_eq!(send(&read).unwrap().length, 4096);
        assert_eq!(put("b", &[2; 2000]), Err(status::BUSY));
        assert_eq!(put("a", &[3; 10_001]), Err(status::BUSY));
        assert_eq!(computer.private_file("a").unwrap(), [1; 9000]);
        put("a", &[]).unwrap();
        put("b", &[2; 10_000]).unwrap();
        assert_eq!(computer.private_file("a").unwrap(), b"");
    }
}
