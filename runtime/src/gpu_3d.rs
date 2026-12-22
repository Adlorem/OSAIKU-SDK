//! Optional programmable 3D passes for a Painter window, or for the pictures of
//! a card that does not show the desktop ([`Card`]).
//! Only the client owns the scene. The renderer owns all GPU objects.
//! See docs/gpu-3d.md for the sealed wire format and shader profile.
use crate::gpu_painter::Command;

const PROBE: u32 = 0x3344_3f01;
const PACKET: u32 = 0x3344_0001;
const FEATURE: u64 = 0x3341;
const INVALID: isize = -1;
const HEADER: usize = 32;
pub const CAPACITY: usize = osaiku_gpu_runtime::upload::MAX_BYTES;
pub type Result<T = ()> = core::result::Result<T, isize>;
/// Where a finished packet goes: the whole scratch area and the bytes of the
/// packet with its header, which the sink may pad with zeros.
type Out<'a> = dyn FnMut(&mut [u8], usize) -> Result + 'a;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State {
    #[default]
    Pending,
    Unsupported,
    Complete,
    Failed,
}

/// The renderer's own rule for a shader source, so that an application's test
/// finds what its user's computer would refuse: printable ASCII, no directives
/// and no loops, not even the words in a comment.
fn admitted(source: &str) -> bool {
    let plain = |b: u8| matches!(b, b'\t' | b'\n' | b'\r' | b' '..=b'~') && b != b'#' && b != b'\\';
    !source.is_empty()
        && source.len() <= 16384
        && source.bytes().all(plain)
        && !source
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|word| matches!(word, "for" | "while" | "do"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Window,
    ColorDepth(u8, u32, u32),
    Shadow(u8, u32, u32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Texture {
    Unbound,
    Map(u8),
    Target(u8),
}

/// Attributes are consecutive float vectors, per vertex then per instance.
/// Indices are little-endian u16. An empty index list selects array drawing.
#[derive(Clone, Copy)]
pub struct Mesh<'a> {
    pub attributes: &'a [u8],
    pub vertices: &'a [u8],
    pub per_instance: &'a [u8],
    pub instances: &'a [u8],
    pub indices: &'a [u8],
}

#[derive(Clone, Copy, Default)]
pub struct Draw {
    pub program: u8,
    /// Zero generates a three-vertex triangle without a vertex buffer.
    pub mesh: u8,
    pub depth_test: bool,
    pub premultiplied_alpha: bool,
    pub points: bool,
}

fn layout(sizes: &[u8], bytes: &[u8]) -> Result<(u32, u32)> {
    if sizes.is_empty() && bytes.is_empty() {
        return Ok((0, 0));
    }
    if sizes.is_empty() || sizes.len() > 8 || bytes.is_empty() {
        return Err(INVALID);
    }
    let mut stride = 0;
    let mut bits = 0;
    for (i, &n) in sizes.iter().enumerate() {
        if !(1..=4).contains(&n) {
            return Err(INVALID);
        }
        stride += usize::from(n) * 4;
        bits |= u32::from(n) << (4 * i);
    }
    let count = bytes.len() / stride;
    if bytes.len() % stride != 0 || count > 65535 {
        return Err(INVALID);
    }
    Ok((bits, count as u32))
}

pub struct Encoder<'a> {
    bytes: &'a mut [u8],
    used: usize,
    stage: [i32; 4],
    out: &'a mut Out<'a>,
    area: u64,
    pixels: u64,
    unoccluded: u64,
    /// Packets that an earlier attempt has already delivered. They are counted
    /// but not encoded again.
    skip: u32,
    pub(crate) packets: u32,
}
impl<'a> Encoder<'a> {
    fn new(bytes: &'a mut [u8], stage: [i32; 4], out: &'a mut Out<'a>, skip: u32) -> Self {
        Self {
            bytes,
            used: HEADER,
            stage,
            out,
            area: 0,
            pixels: 0,
            unoccluded: 0,
            skip,
            packets: 0,
        }
    }
    /// The passes of one frame, as the last packet before it is shown.
    fn finish(&mut self, scene: &impl Scene, wait: bool) -> Result {
        scene.frame(self)?;
        if self.used == HEADER {
            return Err(INVALID);
        }
        self.submit(4, 0, [wait.into(), 0, 0, 0])
    }
}
impl Encoder<'_> {
    fn append(&mut self, data: &[u8]) -> Result {
        let end = self.used.checked_add(data.len()).ok_or(INVALID)?;
        self.bytes
            .get_mut(self.used..end)
            .ok_or(INVALID)?
            .copy_from_slice(data);
        self.used = end;
        Ok(())
    }
    fn words(&mut self, words: &[u32]) -> Result {
        for &word in words {
            self.append(&word.to_le_bytes())?;
        }
        Ok(())
    }
    fn submit(&mut self, op: u32, id: u32, args: [u32; 4]) -> Result {
        let len = self.used;
        self.used = 0;
        self.words(&[
            u32::from_le_bytes(*b"O3D1"),
            op,
            id,
            args[0],
            args[1],
            args[2],
            args[3],
            (len - HEADER) as u32,
        ])?;
        self.used = HEADER;
        self.packets += 1;
        (self.out)(self.bytes, len)
    }
    /// Whether the next packet was delivered before. Its bytes are not needed
    /// then, only its place in the order.
    fn delivered(&mut self) -> bool {
        if self.skip == 0 {
            return false;
        }
        self.skip -= 1;
        self.packets += 1;
        true
    }

    /// The GLSL ES 3.00 version directive is supplied by the renderer.
    pub fn program(&mut self, id: u8, vertex: &str, fragment: &str) -> Result {
        if self.used != HEADER
            || !(1..=8).contains(&id)
            || ![vertex, fragment].into_iter().all(admitted)
        {
            return Err(INVALID);
        }
        if self.delivered() {
            return Ok(());
        }
        self.append(vertex.as_bytes())?;
        self.append(fragment.as_bytes())?;
        self.submit(
            1,
            id.into(),
            [vertex.len() as u32, fragment.len() as u32, 0, 0],
        )
    }
    /// Upload immutable BGRA8 texels in whole rows. Both filter options
    /// apply to the entire texture and are independent of its dimensions.
    pub fn texture(
        &mut self,
        id: u8,
        size: [u32; 2],
        pixels: &[u8],
        repeat: bool,
        mipmap: bool,
    ) -> Result {
        let [w, h] = size;
        if self.used != HEADER
            || !(1..=16).contains(&id)
            || !(1..=8192).contains(&w)
            || !(1..=8192).contains(&h)
            || w * h > 4 * 1024 * 1024
            || pixels.len() != (w * h * 4) as usize
        {
            return Err(INVALID);
        }
        let row = (w * 4) as usize;
        let chunk = (CAPACITY - HEADER) / row * row;
        let flags = u32::from(repeat) | (u32::from(mipmap) << 1);
        for (i, part) in pixels.chunks(chunk).enumerate() {
            if self.delivered() {
                continue;
            }
            self.append(part)?;
            self.submit(2, id.into(), [w, h, (i * chunk / row) as u32, flags])?;
        }
        Ok(())
    }
    pub fn mesh(&mut self, id: u8, m: Mesh<'_>) -> Result {
        if self.used != HEADER
            || !(1..=32).contains(&id)
            || m.attributes.is_empty()
            || m.attributes.len() + m.per_instance.len() > 8
            || m.indices.len() % 2 != 0
        {
            return Err(INVALID);
        }
        let (a, v) = layout(m.attributes, m.vertices)?;
        let (b, i) = layout(m.per_instance, m.instances)?;
        if m.indices
            .chunks_exact(2)
            .any(|p| u32::from(u16::from_le_bytes([p[0], p[1]])) >= v)
        {
            return Err(INVALID);
        }
        if self.delivered() {
            return Ok(());
        }
        for bytes in [m.vertices, m.instances, m.indices] {
            self.append(bytes)?;
        }
        self.submit(3, id.into(), [a, b, v, i])
    }

    // Mirror the renderer's two independent per-frame coverage limits.
    fn charge(&mut self, full: bool) -> Result {
        self.pixels += self.area;
        if full {
            self.unoccluded += self.area;
        }
        if self.area == 0 || self.pixels > 512 * 1024 * 1024 || self.unoccluded > 64 * 1024 * 1024 {
            return Err(INVALID);
        }
        Ok(())
    }
    /// Begin a cleared off-screen pass or switch back to the clipped window.
    pub fn target(&mut self, target: Target) -> Result {
        let (id, kind, w, h) = match target {
            Target::Window => {
                self.area = self.stage[2] as u64 * self.stage[3] as u64;
                return self.words(&[1, 0, 0, 0, 0, 0, 0, 0]);
            }
            Target::ColorDepth(id, w, h) => (id, 1, w, h),
            Target::Shadow(id, w, h) => (id, 2, w, h),
        };
        if !(1..=4).contains(&id)
            || !(1..=4096).contains(&w)
            || !(1..=4096).contains(&h)
            || w * h > 4096 * 1024
        {
            return Err(INVALID);
        }
        self.area = u64::from(w) * u64::from(h);
        self.charge(true)?;
        self.words(&[1, id.into(), kind, w, h, 0, 0, 0])
    }
    /// Replace a contiguous range in the per-frame vec4 uniform array u.
    pub fn constants(&mut self, first: u8, data: &[[f32; 4]]) -> Result {
        if data.is_empty() || first as usize + data.len() > 16 {
            return Err(INVALID);
        }
        self.words(&[2, first.into(), data.len() as u32, 0])?;
        for v in data {
            if !v.iter().all(|n| n.is_finite()) {
                return Err(INVALID);
            }
            self.words(&v.map(f32::to_bits))?;
        }
        Ok(())
    }
    pub fn draw(&mut self, draw: Draw, textures: &[Texture]) -> Result {
        if !(1..=8).contains(&draw.program)
            || draw.mesh > 32
            || (draw.mesh == 0 && draw.points)
            || textures.len() > 8
        {
            return Err(INVALID);
        }
        let mut slots = [0u8; 8];
        for (to, &source) in slots.iter_mut().zip(textures) {
            *to = match source {
                Texture::Unbound => 0,
                Texture::Map(id @ 1..=16) => id,
                Texture::Target(id @ 1..=4) => 16 + id,
                _ => return Err(INVALID),
            }
        }
        self.charge(draw.mesh == 0 || !draw.depth_test)?;
        let flags = u32::from(draw.depth_test)
            | (u32::from(draw.premultiplied_alpha) << 1)
            | (u32::from(draw.points) << 2);
        self.words(&[
            3,
            draw.program.into(),
            draw.mesh.into(),
            flags,
            u32::from_le_bytes(slots[..4].try_into().unwrap()),
            u32::from_le_bytes(slots[4..].try_into().unwrap()),
            0,
            0,
        ])
    }
}

pub trait Scene {
    fn load(&self, gpu: &mut Encoder<'_>) -> Result;
    fn frame(&self, gpu: &mut Encoder<'_>) -> Result;
}

static CLEAR: [u8; 4] = [0; 4];
type Send<'a> = dyn FnMut(&mut Command) -> Result + 'a;
fn serial(send: &mut Send<'_>) -> Result<Option<u16>> {
    let mut c = Command {
        op: 10,
        ..Command::EMPTY
    };
    send(&mut c)?;
    let value = c.result[3];
    Ok((value >> 48 == FEATURE).then_some((value >> 32) as u16))
}

/// A per-window scene residency and publication receipt. Invalidate before
/// replacing the scene, changing device or resetting the Painter context.
pub struct Session {
    serial: Option<u16>,
    state: State,
}
impl Session {
    pub const NEW: Self = Self {
        serial: None,
        state: State::Pending,
    };
    pub fn state(&self) -> State {
        self.state
    }
    pub fn prepare(&mut self) {
        if self.state == State::Complete {
            self.state = State::Pending;
        }
    }
    /// Append the scene immediately before DONE. Only an advanced receipt
    /// after a successful publication confirms this turn. Set wait for
    /// benchmarks that need completed GPU work before publication.
    pub fn present(
        &mut self,
        scene: &impl Scene,
        stage: [i32; 4],
        wait: bool,
        scratch: &mut [u8],
        done: &mut Command,
        mut send: impl FnMut(&mut Command) -> Result,
    ) -> Result {
        self.prepare();
        if done.op != 2
            || stage[0] < 0
            || stage[1] < 0
            || stage[2] <= 0
            || stage[3] <= 0
            || stage[2] > 4096
            || stage[3] > 4096
            || stage[0] > 4096 - stage[2]
            || stage[1] > 4096 - stage[3]
            || scratch.len() < CAPACITY
        {
            return Err(INVALID);
        }
        if matches!(self.state, State::Unsupported | State::Failed) {
            return send(done);
        }
        let old = self.serial.take();
        let before = if let Some(value) = old {
            value
        } else {
            // Transparent on an older Painter. No program, asset or pass
            // crosses the channel until the renderer advertises the version.
            send(&mut Command {
                op: 6,
                color: PROBE,
                rect: [0, 0, 1, 1],
                clip: [0, 0, 1, 1],
                params: [255, 1, 1, 0, 0, 0, 0, 0],
                data: CLEAR.as_ptr(),
                len: 4,
                ..Command::EMPTY
            })?;
            let Some(value) = serial(&mut send)? else {
                self.state = State::Unsupported;
                return send(done);
            };
            value
        };
        // A sealed Painter image transports whole rows. Only zero padding
        // follows the declared payload, even when reusing the scratch area.
        let [x, y, _, _] = stage;
        let mut image = |bytes: &mut [u8], len: usize| {
            let width = len.div_ceil(4).min(1024);
            let height = len.div_ceil(4 * width);
            let padded = 4 * width * height;
            bytes.get_mut(len..padded).ok_or(INVALID)?.fill(0);
            send(&mut Command {
                op: 6,
                color: PACKET,
                rect: [x, y, width as i32, height as i32],
                clip: stage,
                params: [255, width as u32, height as u32, 0, 0, 0, 0, 0],
                data: bytes.as_ptr(),
                len: padded,
                ..Command::EMPTY
            })
        };
        let mut gpu = Encoder::new(&mut scratch[..CAPACITY], stage, &mut image, 0);
        if old.is_none() {
            scene.load(&mut gpu)?;
        }
        gpu.finish(scene, wait)?;
        send(done)?;
        self.state = State::Failed;
        if let Ok(Some(value)) = serial(&mut send) {
            if value == before.wrapping_add(1) {
                self.serial = Some(value);
                self.state = State::Complete;
            }
        }
        Ok(())
    }
}

/// Words of the scratch area of a [`Card`].
pub const WORDS: usize = CAPACITY / 4;
/// The card has not read the last packet yet. Only inside of this module.
const WAITING: isize = -11;

/// Why a scene did not reach a card.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CardError {
    /// The scene breaks a rule of the encoder.
    Scene(isize),
    Frames(crate::gpu_frames::Error),
}

/// A packet that is finished in the scratch area and that the card has yet to
/// take: where it is, its words and its header.
#[derive(Clone, Copy)]
struct Prepared {
    address: usize,
    words: usize,
    header: [u32; HEADER / 4],
}
impl Prepared {
    fn new(packet: &[u32]) -> Option<Self> {
        Some(Self {
            address: packet.as_ptr() as usize,
            words: packet.len(),
            header: *packet.first_chunk()?,
        })
    }
    /// The packet, if this is the area that it was written to.
    fn find<'a>(&self, scratch: &'a mut [u32]) -> Option<&'a mut [u32]> {
        let here = scratch.as_ptr() as usize == self.address;
        let packet = scratch.get_mut(..self.words).filter(|_| here)?;
        (packet.first_chunk() == Some(&self.header)).then_some(packet)
    }
}
/// What the packets of a scene have cost since it began.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Traffic {
    /// Bytes that were encoded.
    pub prepared: u64,
    /// Bytes that the card took. Resources are encoded once, so apart from
    /// frames that came too early this is nearly the same.
    pub accepted: u64,
    /// How often the card had not read the packet before.
    pub waits: u32,
}

/// The same scene for a card that does not show the desktop. Its pictures
/// reach the window through [`crate::gpu_frames`], best in a layer; this
/// session only sends what they show.
///
/// Call [`Card::present`] whenever the window wants a new picture, for example
/// at each tick. It sends nothing while the card is busy and returns at once:
/// the first calls upload the resources of `Scene::load` a packet at a time,
/// later ones send the passes of `Scene::frame`.
///
/// - `Pending`: nothing new reached the card this time. Call again later.
/// - `Complete`: the card draws this frame as its next picture.
/// - `Unsupported`: the driver draws its own pictures. Show those.
/// - `Failed`: the card refused the scene. Replace the session with
///   `Card::NEW` only for another scene.
///
/// A packet that the card is not ready for stays in the scratch area until the
/// next call, so keep one area for each session and write nothing else to it.
///
/// When the card stops (`gpu_frames::Error::Unavailable`) the session starts
/// again from the beginning by itself.
pub struct Card {
    state: State,
    begun: bool,
    loaded: bool,
    /// Packets of `Scene::load` that the card has taken.
    taken: u32,
    /// The one after them, if it is encoded already.
    next: Option<Prepared>,
    traffic: Traffic,
}
impl Card {
    pub const NEW: Self = Self {
        state: State::Pending,
        begun: false,
        loaded: false,
        taken: 0,
        next: None,
        traffic: Traffic {
            prepared: 0,
            accepted: 0,
            waits: 0,
        },
    };
    pub fn state(&self) -> State {
        self.state
    }
    /// Whether the card has a place for the scene. Pictures from before that
    /// are not of it.
    pub fn begun(&self) -> bool {
        self.begun
    }
    /// Whether every resource of the scene is on the card.
    pub fn loaded(&self) -> bool {
        self.loaded
    }
    pub fn traffic(&self) -> Traffic {
        self.traffic
    }
    /// Ask the card for a place for the scene. [`Card::present`] does it too;
    /// this is for an application whose resources are not ready yet.
    pub fn begin<T: crate::gpu_frames::Transport>(
        &mut self,
        frames: &mut crate::gpu_frames::Frames<T>,
    ) -> core::result::Result<(), CardError> {
        if self.begun || matches!(self.state, State::Unsupported | State::Failed) {
            return Ok(());
        }
        let answer = frames.begin();
        self.begun = matches!(answer, Ok(crate::gpu_frames::Sent::Taken(_)));
        self.settle(answer)
    }
    /// What an answer means for the session.
    fn settle(
        &mut self,
        answer: core::result::Result<crate::gpu_frames::Sent, crate::gpu_frames::Error>,
    ) -> core::result::Result<(), CardError> {
        use crate::gpu_frames::{Error, Sent};
        match answer {
            Ok(Sent::Plain) => self.state = State::Unsupported,
            Ok(Sent::Refused) => self.state = State::Failed,
            Ok(Sent::Taken(_) | Sent::Wait) => {}
            Err(error) => {
                if error == Error::Unavailable {
                    *self = Self::NEW;
                }
                return Err(CardError::Frames(error));
            }
        }
        Ok(())
    }
    /// Send the next frame, for a picture of `size`, which also becomes the
    /// wish of `frames`. The stage of the scene is the whole picture.
    pub fn present<T: crate::gpu_frames::Transport>(
        &mut self,
        scene: &impl Scene,
        size: (u32, u32),
        frames: &mut crate::gpu_frames::Frames<T>,
        scratch: &mut [u32],
    ) -> core::result::Result<(), CardError> {
        use crate::gpu_frames::{Error, Sent};
        use core::cell::Cell;
        if self.state == State::Complete {
            self.state = State::Pending;
        }
        if matches!(self.state, State::Unsupported | State::Failed) {
            return Ok(());
        }
        let sides = 1..=4096;
        if !sides.contains(&size.0) || !sides.contains(&size.1) || scratch.len() < WORDS {
            return Err(CardError::Scene(INVALID));
        }
        frames.wish(size.0, size.1);
        self.begin(frames)?;
        if !self.begun {
            return Ok(());
        }
        if let Some(next) = self.next.take() {
            if let Some(packet) = next.find(scratch) {
                let answer = frames.scene(packet);
                match answer {
                    Ok(Sent::Taken(_)) => {
                        self.taken += 1;
                        self.traffic.accepted += size_of_val(packet) as u64;
                    }
                    _ => {
                        if answer == Ok(Sent::Wait) {
                            self.traffic.waits += 1;
                            self.next = Some(next);
                        }
                        return self.settle(answer);
                    }
                }
            }
        }
        let stage = [0, 0, size.0 as i32, size.1 as i32];
        // SAFETY: every bit pattern is a valid byte, and the view replaces the
        // words for as long as it lives.
        let bytes = unsafe {
            core::slice::from_raw_parts_mut(scratch.as_mut_ptr().cast::<u8>(), WORDS * 4)
        };
        let outcome: Cell<Option<core::result::Result<Sent, Error>>> = Cell::new(None);
        let (taken, next) = (Cell::new(0u32), Cell::new(None));
        let traffic = Cell::new(self.traffic);
        let mut card = |bytes: &mut [u8], len: usize| -> Result {
            let padded = len.next_multiple_of(4);
            let packet = bytes.get_mut(..padded).ok_or(INVALID)?;
            packet[len..].fill(0);
            // SAFETY: as above. The bytes began as words, so nothing is left
            // before or behind them.
            let (before, words, behind) = unsafe { packet.align_to_mut::<u32>() };
            if !before.is_empty() || !behind.is_empty() {
                return Err(INVALID);
            }
            let mut sum = traffic.get();
            sum.prepared += padded as u64;
            let answer = frames.scene(words);
            match answer {
                Ok(Sent::Taken(_)) => {
                    sum.accepted += padded as u64;
                    taken.set(taken.get() + 1);
                }
                Ok(Sent::Wait) => {
                    sum.waits += 1;
                    next.set(Prepared::new(words));
                }
                _ => {}
            }
            traffic.set(sum);
            match answer {
                Ok(Sent::Taken(_)) => Ok(()),
                other => {
                    outcome.set(Some(other));
                    Err(WAITING)
                }
            }
        };
        if !self.loaded {
            let loaded = scene.load(&mut Encoder::new(bytes, stage, &mut card, self.taken));
            self.taken += taken.get();
            self.traffic = traffic.get();
            match loaded {
                Ok(()) => self.loaded = true,
                Err(WAITING) => {
                    self.next = next.get();
                    return outcome.get().map_or(Ok(()), |answer| self.settle(answer));
                }
                Err(code) => return Err(CardError::Scene(code)),
            }
        }
        // A frame that has to wait is out of date the next time.
        let finished = Encoder::new(bytes, stage, &mut card, 0).finish(scene, false);
        self.traffic = traffic.get();
        match finished {
            Ok(()) => {
                self.state = State::Complete;
                Ok(())
            }
            Err(WAITING) => outcome.get().map_or(Ok(()), |answer| self.settle(answer)),
            Err(code) => Err(CardError::Scene(code)),
        }
    }
}
