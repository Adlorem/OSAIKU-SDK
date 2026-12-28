//! Pointer-free privileged composition stream. Kernel admission restricts this
//! stream to the current compositord endpoint; the backend separately checks
//! display ownership. Pixel uploads are immutable CPU input, never readback.
use crate::{
    buffer::{kind, Handle},
    render::{Error, Scope, DRAW_BYTES, HEADER_BYTES, MAX_BYTES, MAX_DRAWS, NO_ASSET},
};
/// Returned in result[3] of a successful initialization by a renderer supporting
/// retained NV12. Only a compositor that handles REPUBLISH_WINDOW may opt in.
pub const NV12_LAYER_CAPABILITY: u64 = 0x4e56_3132;
pub const ENABLE_NV12_LAYERS: u32 = 25;
/// Returned in result[2] of a successful initialization by a renderer that
/// draws [`MOVING_WINDOW`] and veils the menu of op 12. The `width` of op 12 is then the menu's opacity,
/// 1..=255 (0: opaque), and `height` how many pixels left of the right end of
/// `rect` it takes to fade in from nothing, where `rect` ends short of the
/// menu in `window`. `clip[0]` is how far, in pixels, what shows through the
/// menu is blurred (a standard deviation, 0: not at all), and `clip[1]` the
/// menu's opacity, of 255, from which only the blurred display shows through;
/// where the menu is fainter, the sharp one comes back with it. A renderer
/// without the capability ignores these fields and draws the part of the menu
/// inside `rect`.
pub const MOTION_CAPABILITY: u64 = 0x4d4f_5645;
/// The blurred scene behind a window that op 7 composes: `width` is how far it
/// is blurred, in pixels (a standard deviation), `height` the window's opacity
/// of 255 from which only the blurred scene shows through. Both are 0 for a
/// window that is not blurred behind; only for [`MOTION_CAPABILITY`].
pub const fn blur_valid(width: u32, height: u32) -> bool {
    width <= 64 && height <= 255 && (width == 0) == (height == 0)
}
/// The triangle in a window's bottom right corner: its colour as RGB and from
/// bit 24 on the size of the corner it takes, 1..=64. 0 draws none. The last
/// argument of op 7 and of [`MOVING_WINDOW`], only for a renderer that
/// answered with [`MOTION_CAPABILITY`].
pub const fn grip_valid(word: u64) -> bool {
    word == 0 || (word >> 24 >= 1 && word >> 24 <= 64)
}
/// Draw the window in `slot` on its way over the finished scene, which is not
/// changed: its picture and shadow inside `rect`, `args[0]` (in parts of
/// [`WINDOW_SCALE`]) times as large around the middle of its place `window`,
/// with the opacity `args[1]` of 255 and the shadow extent `args[2]`. A window
/// at another size than its texture is drawn with its title bar, `width`
/// pixels high, at the new width, the `height` rightmost pixels of it keeping
/// to the right; its contents keep their place, cut off or on a plain
/// background. Both fields are 0 for a window at its own size. `clip`
/// is what the window covers at rest, if it stands in the scene as the window
/// composed last: the scene under it is shown there instead. It is empty for a
/// window that is no longer in the scene. Only for a renderer that answered
/// with [`MOTION_CAPABILITY`].
pub const MOVING_WINDOW: u32 = 26;
pub const WINDOW_SCALE: u64 = 1 << 16;
/// Draw the window in `slot`, which stands against the display's right edge, on
/// its way out of that edge over the finished scene, which is not changed: the
/// part of its picture inside `rect`, with the opacity `args[0]`, 1..=255, where
/// `window` is the place of the whole picture. Both end at the same column. If
/// `rect` begins right of `window`, the picture takes its `args[1]` leftmost
/// pixels there to fade in from nothing. What shows through it is blurred as
/// op 7 does, by `width` and `height`, and `clip` is the one of
/// [`MOVING_WINDOW`]. Only for a renderer that answered with
/// [`SLIDE_CAPABILITY`]; without it the window is in its place, or gone, at once.
pub const SLIDING_WINDOW: u32 = 27;
/// Returned in result[1] of a successful initialization by a renderer that
/// draws [`SLIDING_WINDOW`].
pub const SLIDE_CAPABILITY: u64 = 0x534c_4944;
/// From here on the desktop is `width` by `height` pixels, no larger than the
/// display, and every rectangle of the later commands lies in it. The finished
/// desktop fills the display, whatever its size: enlarged in a whole number of
/// times its pixels repeat, otherwise they are blended. The next scene begins
/// with a background for all of the desktop. Textures of windows stay. Only for
/// a renderer that answered with [`SCALE_CAPABILITY`].
pub const DESKTOP_SIZE: u32 = 28;
/// Returned in result[0] of a successful initialization by a renderer that
/// knows [`DESKTOP_SIZE`]. Without it the desktop is as large as the display.
pub const SCALE_CAPABILITY: u64 = 0x5343_414c;
/// Op 14 consumed the request but could not materialize this layered publication.
/// No new revision was imported. Ask the same producer for a fresh window.
pub const REPUBLISH_WINDOW: [u64; 4] = [0, 0, u64::MAX, 0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    pub op: u32,
    pub slot: u32,
    pub width: u32,
    pub height: u32,
    pub rect: [u32; 4],
    pub clip: [u32; 4],
    pub window: [u32; 4],
    pub args: [u64; 4],
    pub asset: Handle,
    pub offset: u64,
    pub length: u64,
}
impl Command {
    pub const EMPTY: Self = Self {
        op: 0,
        slot: 0,
        width: 0,
        height: 0,
        rect: [0; 4],
        clip: [0; 4],
        window: [0; 4],
        args: [0; 4],
        asset: NO_ASSET,
        offset: 0,
        length: 0,
    };
    pub fn deferred(self) -> bool {
        matches!(
            self.op,
            6 | 7 | 8 | 9 | 12 | 13 | MOVING_WINDOW | SLIDING_WINDOW
        )
    }
    pub fn validate(self, viewport: (u32, u32)) -> Result<(), Error> {
        if self.width > 4160 || self.height > 4160 || self.slot >= 12 {
            return Err(Error::Geometry);
        }
        for r in [self.rect, self.clip, self.window] {
            if r.iter().any(|n| *n > 16384)
                || r[0].checked_add(r[2]).is_none()
                || r[1].checked_add(r[3]).is_none()
            {
                return Err(Error::Geometry);
            }
        }
        if self.op == 21 || self.op == 23 {
            if self.asset.owner as u32 == 0
                || self.asset.owner >> 32 == 0
                || self.asset.device == 0
                || self.asset.generation == 0
                || self.asset.serial == 0
                || self.asset.kind != kind::BUFFER
                || self.asset.reserved != 0
                || self.offset.checked_add(self.length).is_none()
                || self.rect[2] == 0
                || self.rect[3] == 0
                || (self.op == 21
                    && (self.length != u64::from(self.rect[2]) * u64::from(self.rect[3]) * 4
                        || self.length > 1024 * 1024))
                || (self.op == 23
                    && (self.offset != 0
                        || self.length != u64::from(self.width) * u64::from(self.height) * 4
                        || self.length > 64 * 1024 * 1024))
            {
                return Err(Error::Asset);
            }
        } else if self.asset != NO_ASSET || self.offset != 0 || self.length != 0 {
            return Err(Error::Asset);
        }
        let rectangle = |r: [u32; 4]| {
            r[2] > 0
                && r[3] > 0
                && u64::from(r[0]) + u64::from(r[2]) <= u64::from(viewport.0)
                && u64::from(r[1]) + u64::from(r[3]) <= u64::from(viewport.1)
        };
        let zero = self.rect == [0; 4] && self.clip == [0; 4] && self.window == [0; 4];
        let valid = match self.op {
            1 => {
                self.slot == 0
                    && (self.width, self.height) == viewport
                    && zero
                    && self.args == [0; 4]
            }
            ENABLE_NV12_LAYERS => {
                self == (Self {
                    op: ENABLE_NV12_LAYERS,
                    ..Self::EMPTY
                })
            }
            DESKTOP_SIZE => {
                (1..=viewport.0).contains(&self.width)
                    && (1..=viewport.1).contains(&self.height)
                    && self
                        == (Self {
                            op: DESKTOP_SIZE,
                            width: self.width,
                            height: self.height,
                            ..Self::EMPTY
                        })
            }
            6 => rectangle(self.rect) && self.args[0] <= 1 && self.args[1..] == [0; 3],
            7 => {
                self.slot < 8
                    && rectangle(self.rect)
                    && rectangle(self.clip)
                    && self.args[0] <= 1
                    && self.args[2] <= 64
                    && grip_valid(self.args[3])
                    && blur_valid(self.width, self.height)
            }
            8 | 15 | 17 | 18 => zero && self.args == [0; 4] && self.slot == 0,
            10 => zero && self.slot == 0 && self.args[0] <= 1 && self.args[1..] == [0; 3],
            9 => rectangle(self.rect) && self.args == [0; 4],
            11 => self.slot < 8 && zero && self.args == [0; 4],
            12 | 13 => rectangle(self.rect) && self.args[0] <= 64 && self.args[1..] == [0; 3],
            MOVING_WINDOW => {
                self.slot < 8
                    && ((self.width, self.height) == (0, 0)
                        || (self.width > 0
                            && self.width < self.window[3]
                            && self.height < self.window[2]))
                    && rectangle(self.rect)
                    && rectangle(self.window)
                    && (self.clip == [0; 4] || rectangle(self.clip))
                    && (WINDOW_SCALE / 2..=WINDOW_SCALE * 2).contains(&self.args[0])
                    && (1..=255).contains(&self.args[1])
                    && self.args[2] <= 64
                    && grip_valid(self.args[3])
            }
            SLIDING_WINDOW => {
                self.slot < 8
                    && rectangle(self.rect)
                    && rectangle(self.window)
                    && (self.rect[1], self.rect[3]) == (self.window[1], self.window[3])
                    && self.rect[0] >= self.window[0]
                    && self.rect[0] + self.rect[2] == self.window[0] + self.window[2]
                    && (self.clip == [0; 4] || rectangle(self.clip))
                    && blur_valid(self.width, self.height)
                    && (1..=255).contains(&self.args[0])
                    && self.args[1] <= 4096
                    && self.args[2..] == [0; 2]
            }
            14 => {
                self.slot < 8
                    && self.width > 0
                    && self.height > 0
                    && self.args[0] >> 63 == 1
                    && self.args[1] >> 63 == 1
                    && self.args[0] != self.args[1]
                    && self.args[2] > 0
                    && self.args[2] <= 65536
                    && self.args[3] == 0x34325241
            }
            16 => zero && self.slot == 0 && self.args[0] < 6 && self.args[1..] == [0; 3],
            20 | 22 => {
                self.width > 0
                    && self.height > 0
                    && zero
                    && self.args[1] <= 1
                    && self.args[2..] == [0; 2]
                    && self.texture_kind()
            }
            23 => {
                self.width > 0
                    && self.height > 0
                    && self.slot < 8
                    && self.clip == [0; 4]
                    && self.window == [0; 4]
                    && self.args[0] == 2
                    && self.args[1] <= 1
                    && self.args[2..] == [0; 2]
                    && u64::from(self.rect[0]) + u64::from(self.rect[2]) <= u64::from(self.width)
                    && u64::from(self.rect[1]) + u64::from(self.rect[3]) <= u64::from(self.height)
                    && (self.args[1] == 0 || self.rect == [0, 0, self.width, self.height])
            }
            21 => {
                self.width > 0
                    && self.height > 0
                    && self.clip == [0; 4]
                    && self.window == [0; 4]
                    && self.args[1..] == [0; 3]
                    && self.texture_kind()
                    && u64::from(self.rect[0]) + u64::from(self.rect[2]) <= u64::from(self.width)
                    && u64::from(self.rect[1]) + u64::from(self.rect[3]) <= u64::from(self.height)
            }
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err(Error::Operation)
        }
    }
    fn texture_kind(self) -> bool {
        match self.args[0] {
            2 => self.slot < 12,
            3 => self.slot < 9,
            4 => self.slot == 0 && self.width == 256 && self.height == 65,
            _ => false,
        }
    }
    fn encode(self, b: &mut [u8]) {
        for (i, n) in [self.op, self.slot, self.width, self.height]
            .into_iter()
            .chain(self.rect)
            .chain(self.clip)
            .chain(self.window)
            .enumerate()
        {
            b[i * 4..i * 4 + 4].copy_from_slice(&n.to_le_bytes());
        }
        for (i, n) in self
            .args
            .into_iter()
            .chain([
                self.asset.owner,
                self.asset.device,
                self.asset.generation,
                self.asset.serial,
            ])
            .enumerate()
        {
            b[64 + i * 8..72 + i * 8].copy_from_slice(&n.to_le_bytes());
        }
        b[128..132].copy_from_slice(&self.asset.kind.to_le_bytes());
        b[132..136].copy_from_slice(&self.asset.reserved.to_le_bytes());
        b[136..144].copy_from_slice(&self.offset.to_le_bytes());
        b[144..152].copy_from_slice(&self.length.to_le_bytes());
    }
    fn decode(b: &[u8]) -> Self {
        let a = |i| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let n = |i| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
        Self {
            op: a(0),
            slot: a(4),
            width: a(8),
            height: a(12),
            rect: core::array::from_fn(|i| a(16 + i * 4)),
            clip: core::array::from_fn(|i| a(32 + i * 4)),
            window: core::array::from_fn(|i| a(48 + i * 4)),
            args: core::array::from_fn(|i| n(64 + i * 8)),
            asset: Handle {
                owner: n(96),
                device: n(104),
                generation: n(112),
                serial: n(120),
                kind: a(128),
                reserved: a(132),
            },
            offset: n(136),
            length: n(144),
        }
    }
}
#[derive(Clone, Copy)]
pub struct Batch<'a> {
    bytes: &'a [u8],
    scope: Scope,
    viewport: (u32, u32),
    count: usize,
}
impl<'a> Batch<'a> {
    pub fn decode(bytes: &'a [u8], scope: Scope) -> Result<Self, Error> {
        if bytes.len() < HEADER_BYTES || bytes.len() > MAX_BYTES {
            return Err(Error::Length);
        }
        if &bytes[..8] != b"OSAGCB01" {
            return Err(Error::Version);
        }
        let n = |i| u64::from_le_bytes(bytes[i..i + 8].try_into().unwrap());
        let a = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        if scope.session == 0
            || scope.generation == 0
            || scope.sequence == 0
            || [n(8), n(16), n(24)] != [scope.session, scope.generation, scope.sequence]
        {
            return Err(Error::Scope);
        }
        if bytes[48..64] != [0; 16] {
            return Err(Error::Reserved);
        }
        let count = a(32) as usize;
        let viewport = (a(40), a(44));
        if count == 0
            || count > MAX_DRAWS
            || bytes.len() != a(36) as usize
            || bytes.len() != HEADER_BYTES + count * DRAW_BYTES
        {
            return Err(Error::Length);
        }
        if viewport.0 == 0 || viewport.1 == 0 || viewport.0 > 4096 || viewport.1 > 4096 {
            return Err(Error::Geometry);
        }
        let b = Self {
            bytes,
            scope,
            viewport,
            count,
        };
        for i in 0..count {
            let c = b.command(i).unwrap();
            c.validate(viewport)?;
            if count != 1 && !c.deferred() {
                return Err(Error::Operation);
            }
        }
        Ok(b)
    }
    pub fn scope(self) -> Scope {
        self.scope
    }
    pub fn viewport(self) -> (u32, u32) {
        self.viewport
    }
    pub fn len(self) -> usize {
        self.count
    }
    pub fn command(self, n: usize) -> Option<Command> {
        if n >= self.count {
            return None;
        }
        let at = HEADER_BYTES + n * DRAW_BYTES;
        Some(Command::decode(&self.bytes[at..at + DRAW_BYTES]))
    }
}
pub fn encode(
    scope: Scope,
    viewport: (u32, u32),
    commands: &[Command],
    out: &mut [u8],
) -> Result<usize, Error> {
    if commands.is_empty() || commands.len() > MAX_DRAWS {
        return Err(Error::Length);
    }
    let len = HEADER_BYTES + commands.len() * DRAW_BYTES;
    if out.len() < len {
        return Err(Error::Length);
    }
    if scope.session == 0 || scope.generation == 0 || scope.sequence == 0 {
        return Err(Error::Scope);
    }
    if viewport.0 == 0 || viewport.1 == 0 || viewport.0 > 4096 || viewport.1 > 4096 {
        return Err(Error::Geometry);
    }
    for c in commands {
        c.validate(viewport)?;
        if commands.len() != 1 && !c.deferred() {
            return Err(Error::Operation);
        }
    }
    out[..len].fill(0);
    out[..8].copy_from_slice(b"OSAGCB01");
    for (i, n) in [scope.session, scope.generation, scope.sequence]
        .into_iter()
        .enumerate()
    {
        out[8 + i * 8..16 + i * 8].copy_from_slice(&n.to_le_bytes());
    }
    for (i, n) in [commands.len() as u32, len as u32, viewport.0, viewport.1]
        .into_iter()
        .enumerate()
    {
        out[32 + i * 4..36 + i * 4].copy_from_slice(&n.to_le_bytes());
    }
    for (i, c) in commands.iter().enumerate() {
        c.encode(&mut out[HEADER_BYTES + i * DRAW_BYTES..HEADER_BYTES + (i + 1) * DRAW_BYTES]);
    }
    Ok(len)
}
