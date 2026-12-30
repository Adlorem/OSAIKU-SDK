//! Operations for the local Assistant's human-enabled Remote Work tab.
//! Report offsets select bytes of one frozen snapshot.
pub const SYSCALL: u64 = 425;
pub const BEGIN: u64 = 1;
pub const STOP: u64 = 2;
pub const REPORT_OPEN: u64 = 3;
pub const REPORT_SIZE: u64 = 4;
pub const REPORT_READ: u64 = 5;
pub const REPORT_CLOSE: u64 = 6;
pub const APPLICATION: u64 = 7;
pub const LAUNCH: u64 = 8;
pub const WINDOW: u64 = 9;
pub const SHARE: u64 = 10;
pub const VIEW: u64 = 11;
pub const INPUT: u64 = 12;
/// Redeem a physical activation on a specific consent button in the conversation.
pub const ACCEPT_SHARE: u64 = 13;
pub const ACCEPT_LAUNCH: u64 = 14;
/// What the catalog says about the program with the same number as in
/// `APPLICATION`. No session and no consent: nothing of a document is in it.
pub const DETAILS: u64 = 15;
pub const MAX_REPORT: usize = 8 * 1024 * 1024 + 256 * 1024;
pub const PAGE: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct Item {
    pub key: [u8; 32],
    pub digest: [u8; 32],
    pub name: [u8; 128],
    pub window: u64,
    pub incarnation: u64,
    pub owner: u64,
}
impl Item {
    pub const EMPTY: Self = Self {
        key: [0; 32],
        digest: [0; 32],
        name: [0; 128],
        window: 0,
        incarnation: 0,
        owner: 0,
    };
    pub fn label(&self) -> &str {
        text(&self.name)
    }
}
const _: () = assert!(core::mem::size_of::<Item>() == 216);
/// A program as its package and the desktop describe it.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct Details {
    pub name: [u8; 128],
    pub version: [u8; 64],
    /// Endings of the files that it opens, with a space between them.
    pub opens: [u8; 256],
    pub release: u64,
    pub traits: u64,
    /// How many windows of it are open.
    pub windows: u64,
}
impl Details {
    pub const EMPTY: Self = Self {
        name: [0; 128],
        version: [0; 64],
        opens: [0; 256],
        release: 0,
        traits: 0,
        windows: 0,
    };
    pub fn is(&self, one: u64) -> bool {
        self.traits & one != 0
    }
}
const _: () = assert!(core::mem::size_of::<Details>() == 472);
/// `Details::traits`.
pub mod program {
    /// Comes with the system and is updated with it.
    pub const PART_OF_THE_SYSTEM: u64 = 1;
    /// Runs from the medium that the system was started from.
    pub const ON_THE_MEDIUM: u64 = 2;
    /// Its package may ask for connections to the internet.
    pub const INTERNET: u64 = 4;
    /// Its window answers questions of an agent, after consent.
    pub const ANSWERS: u64 = 8;
    /// Its window takes text of an agent that the person has approved.
    pub const CHANGES: u64 = 16;
}
/// The text of a field that ends with zeros.
pub fn text(field: &[u8]) -> &str {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    core::str::from_utf8(&field[..end]).unwrap_or("")
}
pub mod key {
    pub const CLICK: u8 = 4;
    pub const KEY: u8 = 5;
    pub const POINTER_DOWN: u8 = 7;
    pub const POINTER_MOVE: u8 = 8;
    pub const POINTER_UP: u8 = 9;
    pub const CONTEXT_CLICK: u8 = 10;
}
pub fn window_event(
    pointer: &mut osaiku_ui::input::Pointer,
    document: &osaiku_ui::Document,
    scene: &osaiku_ui::paint::Scene<'_, impl AsRef<osaiku_ui::layout::Layout>>,
    target: osaiku_ui::Identity,
    size: (u32, u32),
    operation: u8,
    a: u32,
    b: u32,
) -> Result<Option<osaiku_ui::input::Event>, &'static str> {
    use osaiku_ui::input;
    if operation == key::KEY {
        let key = match (a, b) {
            (1, 0) => input::Key::Next,
            (2, 0) => input::Key::Previous,
            (3, 0) => input::Key::Activate,
            (4, 0) => input::Key::Backspace,
            (5, 0) => input::Key::Cancel,
            (6, 0) => input::Key::PageUp,
            (7, 0) => input::Key::PageDown,
            (8, c) => input::Key::Character(
                char::from_u32(c)
                    .filter(|c| !c.is_control())
                    .ok_or("invalid-character")?,
            ),
            (9, 0) => input::Key::Edit(osaiku_ui::text_area::edit::LEFT as i32),
            (10, 0) => input::Key::Edit(osaiku_ui::text_area::edit::RIGHT as i32),
            (11, 0) => input::Key::Edit(osaiku_ui::text_area::edit::UP as i32),
            (12, 0) => input::Key::Edit(osaiku_ui::text_area::edit::DOWN as i32),
            _ => return Err("invalid-key"),
        };
        return Ok(input::key_event(document, scene, target, key));
    }
    if a >= size.0 || b >= size.1 {
        return Err("outside-window");
    }
    let (x, y) = (a as i32, b as i32);
    if operation == key::CONTEXT_CLICK {
        pointer.cancel();
        return Ok(input::secondary_event(document, scene, target, x, y)
            .or_else(|| input::context_event(document, scene, target, x, y)));
    }
    if operation == key::CLICK {
        let down = pointer.event(document, scene, target, input::PointerPhase::Press, x, y);
        let up = pointer.event(document, scene, target, input::PointerPhase::Release, x, y);
        // Actionable images use distinct press and release events. The caller
        // can issue the separate phases and observe the view between them.
        if down.is_some() && up.is_some() {
            return Err("use-down-and-up");
        }
        return Ok(down.or(up));
    }
    let phase = match operation {
        key::POINTER_DOWN => input::PointerPhase::Press,
        key::POINTER_MOVE => input::PointerPhase::Move,
        key::POINTER_UP => input::PointerPhase::Release,
        _ => return Err("unknown-command"),
    };
    Ok(pointer.event(document, scene, target, phase, x, y))
}
#[cfg(target_os = "none")]
fn call(op: u64, a: u64, b: u64, ptr: u64, len: usize) -> Result<u64, isize> {
    let code = unsafe { crate::raw::syscall(SYSCALL, [op, a, b, ptr, len as u64]) } as isize;
    if code < 0 {
        Err(code)
    } else {
        Ok(code as u64)
    }
}
#[cfg(target_os = "none")]
pub fn control(op: u64, a: u64, b: u64) -> Result<u64, isize> {
    call(op, a, b, 0, 0)
}
#[cfg(target_os = "none")]
pub fn read(ticket: u64, offset: u64, out: &mut [u8]) -> Result<usize, isize> {
    call(
        REPORT_READ,
        ticket,
        offset,
        out.as_mut_ptr() as u64,
        out.len(),
    )
    .map(|n| n as usize)
}
#[cfg(target_os = "none")]
pub fn item(op: u64, index: u64, record: &mut Item) -> Result<u64, isize> {
    call(
        op,
        index,
        0,
        record as *mut Item as u64,
        core::mem::size_of::<Item>(),
    )
}
#[cfg(target_os = "none")]
pub fn details(index: u64, record: &mut Details) -> Result<u64, isize> {
    let bytes = core::mem::size_of::<Details>();
    call(DETAILS, index, 0, record as *mut Details as u64, bytes)
}
#[cfg(target_os = "none")]
pub fn view(info: &mut crate::context::Info) -> Result<u64, isize> {
    call(
        VIEW,
        0,
        0,
        info as *mut _ as u64,
        core::mem::size_of_val(info),
    )
}
#[cfg(target_os = "none")]
pub fn input(token: u64, kind: u8, a: u32, b: u32) -> Result<u64, isize> {
    call(INPUT, token, u64::from(kind), u64::from(a), b as usize)
}
