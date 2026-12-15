//! Optional programmable 3D passes for a Painter window.
//! Only the client owns the scene. The renderer owns all GL objects.
//! See docs/gpu-3d.md for the sealed wire format and shader profile.
use crate::gpu_painter::Command;

const PROBE: u32 = 0x3344_3f01;
const PACKET: u32 = 0x3344_0001;
const FEATURE: u64 = 0x3341;
const INVALID: isize = -1;
const HEADER: usize = 32;
pub const CAPACITY: usize = osaiku_gpu_runtime::upload::MAX_BYTES;
pub type Result<T = ()> = core::result::Result<T, isize>;
type Send<'a> = dyn FnMut(&mut Command) -> Result + 'a;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State {
    #[default]
    Pending,
    Unsupported,
    Complete,
    Failed,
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
    send: &'a mut Send<'a>,
    area: u64,
    pixels: u64,
    unoccluded: u64,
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
        // A sealed Painter image transports whole rows. Only zero padding
        // follows the declared payload, even when reusing the scratch area.
        let width = len.div_ceil(4).min(1024);
        let height = len.div_ceil(4 * width);
        let padded = 4 * width * height;
        self.bytes.get_mut(len..padded).ok_or(INVALID)?.fill(0);
        let [x, y, _, _] = self.stage;
        (self.send)(&mut Command {
            op: 6,
            color: PACKET,
            rect: [x, y, width as i32, height as i32],
            clip: self.stage,
            params: [255, width as u32, height as u32, 0, 0, 0, 0, 0],
            data: self.bytes.as_ptr(),
            len: padded,
            ..Command::EMPTY
        })
    }

    /// The GLSL ES 3.00 version directive is supplied by the renderer.
    pub fn program(&mut self, id: u8, vertex: &str, fragment: &str) -> Result {
        if self.used != HEADER
            || !(1..=8).contains(&id)
            || [vertex, fragment]
                .iter()
                .any(|s| s.is_empty() || s.len() > 16384)
        {
            return Err(INVALID);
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
        let mut gpu = Encoder {
            bytes: &mut scratch[..CAPACITY],
            used: HEADER,
            stage,
            send: &mut send,
            area: 0,
            pixels: 0,
            unoccluded: 0,
        };
        if old.is_none() {
            scene.load(&mut gpu)?;
        }
        scene.frame(&mut gpu)?;
        if gpu.used == HEADER {
            return Err(INVALID);
        }
        gpu.submit(4, 0, [wait.into(), 0, 0, 0])?;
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
