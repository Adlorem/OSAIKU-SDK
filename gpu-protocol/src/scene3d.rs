//! Packets of a scene that an application sends to a card that does not show
//! the desktop: the format of `docs/gpu-3d.md`, without the rows of a Painter
//! image. A packet is the 32-byte header, its payload, and zeros up to the
//! next multiple of four bytes.
//!
//! The rules are those of the desktop renderer, so that a scene that one card
//! takes is taken by every other. Nothing here knows a device: a driver keeps a
//! [`Ledger`] of what it has accepted and asks it before it uses a packet.
use crate::u32_at;

pub const MAGIC: [u8; 4] = *b"O3D1";
pub const HEADER: usize = 32;
const MIB: u64 = 1 << 20;

pub mod opcode {
    pub const PROGRAM: u32 = 1;
    pub const MAP: u32 = 2;
    pub const MESH: u32 = 3;
    pub const FRAME: u32 = 4;
}

pub const PROGRAMS: usize = 8;
pub const MAPS: usize = 16;
pub const MESHES: usize = 32;
pub const TARGETS: usize = 4;
/// Bytes of the base levels of all maps, and of all targets.
pub const MAP_BYTES: u64 = 32 * MIB;
pub const TARGET_BYTES: u64 = 48 * MIB;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The bytes are no packet of this format.
    Form,
    /// A packet that the rules refuse.
    Invalid,
    /// More than the limits allow.
    Space,
}

/// Component counts of up to eight float attributes, from the low nibble up.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Layout(pub u32);
impl Layout {
    /// Bytes of one element and the number of attributes, or `None`.
    pub fn stride(self) -> Option<(u32, u32)> {
        let (mut bytes, mut count, mut rest) = (0, 0, self.0);
        while rest != 0 {
            let n = rest & 15;
            if !(1..=4).contains(&n) || count == 8 {
                return None;
            }
            bytes += 4 * n;
            count += 1;
            rest >>= 4;
        }
        Some((bytes, count))
    }
    pub fn sizes(self) -> impl Iterator<Item = u32> {
        let mut rest = self.0;
        core::iter::from_fn(move || {
            let n = rest & 15;
            rest >>= 4;
            (n != 0).then_some(n)
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Packet<'a> {
    /// GLSL ES 3.00 sources without the version directive.
    Program {
        id: u8,
        vertex: &'a [u8],
        fragment: &'a [u8],
    },
    /// Whole rows of BGRA8 texels from `first_row` on.
    Map {
        id: u8,
        width: u32,
        height: u32,
        first_row: u32,
        repeat: bool,
        mipmap: bool,
        texels: &'a [u8],
    },
    Mesh {
        id: u8,
        vertex: Layout,
        instance: Layout,
        vertices: u32,
        /// Zero draws once.
        instances: u32,
        vertex_bytes: &'a [u8],
        instance_bytes: &'a [u8],
        indices: &'a [u8],
    },
    Frame {
        wait: bool,
        passes: &'a [u8],
    },
}

/// The source rule of the renderer: printable ASCII, tabs and line breaks, no
/// directive, no line splice and no loop, not even in a comment.
pub fn admitted_source(s: &[u8]) -> bool {
    if s.is_empty() || s.len() > 16384 {
        return false;
    }
    let plain = |c: u8| matches!(c, b'\t' | b'\n' | b'\r' | b' '..=b'~') && c != b'#' && c != b'\\';
    s.iter().all(|&c| plain(c))
        && !s
            .split(|c| !c.is_ascii_alphanumeric() && *c != b'_')
            .any(|word| matches!(word, b"for" | b"while" | b"do"))
}

/// Read one packet. Its form only: whether the card can use it decides the
/// [`Ledger`].
pub fn decode(bytes: &[u8]) -> Result<Packet<'_>, Error> {
    if bytes.len() < HEADER || bytes.len() % 4 != 0 || bytes.len() > crate::frames::PACKET_BYTES {
        return Err(Error::Form);
    }
    if bytes[..4] != MAGIC {
        return Err(Error::Form);
    }
    let word = |i: usize| u32_at(bytes, 4 * i);
    let (op, id, args, size) = (
        word(1),
        word(2),
        [word(3), word(4), word(5), word(6)],
        word(7),
    );
    let size = size as usize;
    if HEADER + size > bytes.len() || bytes.len() - HEADER - size >= 4 {
        return Err(Error::Form);
    }
    if bytes[HEADER + size..].iter().any(|&b| b != 0) {
        return Err(Error::Form);
    }
    let data = &bytes[HEADER..HEADER + size];
    let small = |most: usize| (1..=most).contains(&(id as usize)).then_some(id as u8);
    match op {
        opcode::PROGRAM => {
            let id = small(PROGRAMS).ok_or(Error::Invalid)?;
            let [v, f, a, b] = args.map(|n| n as usize);
            if a != 0 || b != 0 || v > size || f != size - v {
                return Err(Error::Invalid);
            }
            let (vertex, fragment) = data.split_at(v);
            if !admitted_source(vertex) || !admitted_source(fragment) {
                return Err(Error::Invalid);
            }
            Ok(Packet::Program {
                id,
                vertex,
                fragment,
            })
        }
        opcode::MAP => {
            let id = small(MAPS).ok_or(Error::Invalid)?;
            let [width, height, first_row, flags] = args;
            let row = width as usize * 4;
            let sides = 1..=8192;
            if !sides.contains(&width)
                || !sides.contains(&height)
                || u64::from(width) * u64::from(height) > 4 * MIB
                || first_row >= height
                || size == 0
                || size % row != 0
                || (size / row) as u64 > u64::from(height - first_row)
                || flags > 3
            {
                return Err(Error::Invalid);
            }
            Ok(Packet::Map {
                id,
                width,
                height,
                first_row,
                repeat: flags & 1 != 0,
                mipmap: flags & 2 != 0,
                texels: data,
            })
        }
        opcode::MESH => {
            let id = small(MESHES).ok_or(Error::Invalid)?;
            let [v, i, vertices, instances] = args;
            let (vertex, instance) = (Layout(v), Layout(i));
            let (Some((vs, vn)), Some((is, in_))) = (vertex.stride(), instance.stride()) else {
                return Err(Error::Invalid);
            };
            if vs == 0
                || vn + in_ > 8
                || !(1..=65535).contains(&vertices)
                || instances > 65535
                || (i != 0) != (instances != 0)
            {
                return Err(Error::Invalid);
            }
            let vbytes = (vs * vertices) as usize;
            let ibytes = (is * instances) as usize;
            if vbytes + ibytes > size || size % 2 != 0 {
                return Err(Error::Invalid);
            }
            let (vertex_bytes, rest) = data.split_at(vbytes);
            let (instance_bytes, indices) = rest.split_at(ibytes);
            if indices
                .chunks_exact(2)
                .any(|p| u32::from(u16::from_le_bytes([p[0], p[1]])) >= vertices)
            {
                return Err(Error::Invalid);
            }
            Ok(Packet::Mesh {
                id,
                vertex,
                instance,
                vertices,
                instances,
                vertex_bytes,
                instance_bytes,
                indices,
            })
        }
        opcode::FRAME => {
            if id != 0 || args[0] > 1 || args[1..] != [0; 3] || size == 0 {
                return Err(Error::Invalid);
            }
            Ok(Packet::Frame {
                wait: args[0] == 1,
                passes: data,
            })
        }
        _ => Err(Error::Invalid),
    }
}

/// What a program reads: a bit for each texture unit, and which of them
/// compare depth.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Units {
    pub samplers: u8,
    pub shadows: u8,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct MapState {
    width: u32,
    height: u32,
    rows: u32,
    flags: u32,
}
impl MapState {
    fn bytes(&self) -> u64 {
        4 * u64::from(self.width) * u64::from(self.height)
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct MeshState {
    vertices: u32,
    indices: u32,
    /// At least one.
    instances: u32,
}

/// An off-screen target of a frame: 1 is colour with depth, 2 a shadow map.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TargetSpec {
    pub kind: u32,
    pub width: u32,
    pub height: u32,
}
impl TargetSpec {
    pub fn bytes(&self) -> u64 {
        let per = if self.kind == 1 { 8 } else { 4 };
        per * u64::from(self.width) * u64::from(self.height)
    }
}

/// One entry of a pass list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Record {
    /// Slot zero is the picture.
    Target {
        slot: u32,
        kind: u32,
        width: u32,
        height: u32,
    },
    Constants {
        first: u32,
        count: u32,
    },
    Draw {
        program: u32,
        mesh: u32,
        depth_test: bool,
        blend: bool,
        points: bool,
        /// Zero, a map 1 to 16, or a target 17 to 20, for each unit.
        slots: [u8; 8],
    },
}

/// The entries of a pass list, with the constants of each moment.
pub struct Records<'a> {
    data: &'a [u8],
    pub constants: [[f32; 4]; 16],
}
impl<'a> Records<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            constants: [[0.; 4]; 16],
        }
    }
}
impl Iterator for Records<'_> {
    type Item = Result<Record, Error>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.data.is_empty() {
            return None;
        }
        let fail = |s: &mut Self| {
            s.data = &[];
            Some(Err(Error::Invalid))
        };
        if self.data.len() < 32 {
            return fail(self);
        }
        let a: [u32; 8] = core::array::from_fn(|i| u32_at(self.data, 4 * i));
        let (record, length) = match a[0] {
            1 => (
                Record::Target {
                    slot: a[1],
                    kind: a[2],
                    width: a[3],
                    height: a[4],
                },
                32,
            ),
            2 => {
                let (first, count) = (a[1], a[2]);
                if first >= 16 || count == 0 || count > 16 - first || a[3] != 0 {
                    return fail(self);
                }
                let length = 16 + 16 * count as usize;
                if length > self.data.len() {
                    return fail(self);
                }
                for (i, v) in (first as usize..).zip(self.data[16..length].chunks_exact(16)) {
                    for (k, value) in self.constants[i].iter_mut().enumerate() {
                        *value = f32::from_bits(u32_at(v, 4 * k));
                    }
                    if !self.constants[i].iter().all(|n| n.is_finite()) {
                        return fail(self);
                    }
                }
                (Record::Constants { first, count }, length)
            }
            3 => {
                let mut slots = [0; 8];
                for (i, slot) in slots.iter_mut().enumerate() {
                    *slot = (a[4 + i / 4] >> (8 * (i % 4))) as u8;
                }
                (
                    Record::Draw {
                        program: a[1],
                        mesh: a[2],
                        depth_test: a[3] & 1 != 0,
                        blend: a[3] & 2 != 0,
                        points: a[3] & 4 != 0,
                        slots,
                    },
                    32,
                )
            }
            _ => return fail(self),
        };
        // The fields that the record does not use are zero.
        let unused = match record {
            Record::Target { .. } => a[5..] != [0; 3],
            Record::Draw { .. } => a[3] > 7 || a[6..] != [0; 2],
            Record::Constants { .. } => false,
        };
        if unused {
            return fail(self);
        }
        self.data = &self.data[length..];
        Some(Ok(record))
    }
}

/// What a card has accepted of the scene of one application.
#[derive(Clone, Copy, Debug)]
pub struct Ledger {
    programs: [Option<Units>; PROGRAMS],
    maps: [Option<MapState>; MAPS],
    meshes: [Option<MeshState>; MESHES],
}
impl Default for Ledger {
    fn default() -> Self {
        Self::EMPTY
    }
}
impl Ledger {
    pub const EMPTY: Self = Self {
        programs: [None; PROGRAMS],
        maps: [None; MAPS],
        meshes: [None; MESHES],
    };

    /// Whether this packet may follow what is there: a program, a mesh and the
    /// first rows of a map only once, the rows of a map in order. A frame is
    /// checked by [`Ledger::passes`].
    pub fn admit(&self, packet: &Packet<'_>) -> Result<(), Error> {
        match *packet {
            Packet::Program { id, .. } => match self.programs[id as usize - 1] {
                None => Ok(()),
                Some(_) => Err(Error::Invalid),
            },
            Packet::Map {
                id,
                width,
                height,
                first_row,
                repeat,
                mipmap,
                ..
            } => {
                let flags = u32::from(repeat) | u32::from(mipmap) << 1;
                match (self.maps[id as usize - 1], first_row) {
                    (None, 0) => {
                        let used: u64 = self.maps.iter().flatten().map(MapState::bytes).sum();
                        let more = 4 * u64::from(width) * u64::from(height);
                        (used + more <= MAP_BYTES).then_some(()).ok_or(Error::Space)
                    }
                    (Some(m), y) if y != 0 => {
                        let same =
                            (m.width, m.height, m.rows, m.flags) == (width, height, y, flags);
                        same.then_some(()).ok_or(Error::Invalid)
                    }
                    _ => Err(Error::Invalid),
                }
            }
            Packet::Mesh { id, .. } => match self.meshes[id as usize - 1] {
                None => Ok(()),
                Some(_) => Err(Error::Invalid),
            },
            Packet::Frame { .. } => Ok(()),
        }
    }
    /// The card has taken this packet. A program says which units it reads.
    pub fn record(&mut self, packet: &Packet<'_>, units: Units) {
        match *packet {
            Packet::Program { id, .. } => self.programs[id as usize - 1] = Some(units),
            Packet::Map {
                id,
                width,
                height,
                repeat,
                mipmap,
                texels,
                ..
            } => {
                let rows = (texels.len() / (4 * width as usize)) as u32;
                let flags = u32::from(repeat) | u32::from(mipmap) << 1;
                let m = self.maps[id as usize - 1].get_or_insert(MapState {
                    width,
                    height,
                    rows: 0,
                    flags,
                });
                m.rows += rows;
            }
            Packet::Mesh {
                id,
                vertices,
                instances,
                indices,
                ..
            } => {
                self.meshes[id as usize - 1] = Some(MeshState {
                    vertices,
                    indices: (indices.len() / 2) as u32,
                    instances: instances.max(1),
                })
            }
            Packet::Frame { .. } => {}
        }
    }
    pub fn program(&self, id: u32) -> Option<Units> {
        *self.programs.get((id as usize).checked_sub(1)?)?
    }
    /// A map whose rows are all there.
    pub fn complete_map(&self, id: u32) -> bool {
        let found = self
            .maps
            .get((id as usize).wrapping_sub(1))
            .copied()
            .flatten();
        found.is_some_and(|m| m.rows == m.height)
    }

    /// Check a whole pass list for a picture of this size, as the desktop
    /// renderer does, and return the targets that it needs.
    pub fn passes(&self, data: &[u8], picture: (u32, u32)) -> Result<[TargetSpec; TARGETS], Error> {
        let mut required = [TargetSpec::default(); TARGETS];
        let (mut target, mut commands, mut draws, mut switches) = (5u32, 0u32, 0u32, 0u32);
        let mut painted = false;
        let (mut vertices, mut area, mut total, mut unoccluded) = (0u64, 0u64, 0u64, 0u64);
        let mut charge = |area: u64, full: bool| {
            total += area;
            if full {
                unoccluded += area;
            }
            total <= 512 * MIB && unoccluded <= 64 * MIB
        };
        for record in Records::new(data) {
            commands += 1;
            if commands > 1024 {
                return Err(Error::Invalid);
            }
            match record? {
                Record::Target {
                    slot,
                    kind,
                    width,
                    height,
                } => {
                    target = slot;
                    switches += 1;
                    if slot > 4 || switches > 64 {
                        return Err(Error::Invalid);
                    }
                    if slot == 0 {
                        if kind != 0 || width != 0 || height != 0 {
                            return Err(Error::Invalid);
                        }
                        area = u64::from(picture.0) * u64::from(picture.1);
                        continue;
                    }
                    let sides = 1..=4096;
                    if !(kind == 1 || kind == 2)
                        || !sides.contains(&width)
                        || !sides.contains(&height)
                        || u64::from(width) * u64::from(height) > 4 * MIB
                    {
                        return Err(Error::Invalid);
                    }
                    let spec = &mut required[slot as usize - 1];
                    if spec.kind != 0
                        && (spec.kind, spec.width, spec.height) != (kind, width, height)
                    {
                        return Err(Error::Invalid);
                    }
                    *spec = TargetSpec {
                        kind,
                        width,
                        height,
                    };
                    area = u64::from(width) * u64::from(height);
                    if !charge(area, true) {
                        return Err(Error::Invalid);
                    }
                }
                Record::Constants { .. } => {}
                Record::Draw {
                    program,
                    mesh,
                    depth_test,
                    points,
                    slots,
                    ..
                } => {
                    draws += 1;
                    if target > 4
                        || !(1..=8).contains(&program)
                        || mesh > 32
                        || (target == 0 && depth_test)
                        || draws > 256
                    {
                        return Err(Error::Invalid);
                    }
                    let units = self.program(program).ok_or(Error::Invalid)?;
                    for (i, &slot) in slots.iter().enumerate() {
                        let slot = u32::from(slot);
                        if slot == 0 && units.samplers & (1 << i) == 0 {
                            continue;
                        }
                        if slot == 0 || slot > 20 {
                            return Err(Error::Invalid);
                        }
                        let shadow = units.shadows & (1 << i) != 0;
                        if slot <= 16 {
                            if shadow || !self.complete_map(slot) {
                                return Err(Error::Invalid);
                            }
                        } else if slot - 16 == target
                            || required[slot as usize - 17].kind != if shadow { 2 } else { 1 }
                        {
                            return Err(Error::Invalid);
                        }
                    }
                    if mesh != 0 {
                        let m = self.meshes[mesh as usize - 1].ok_or(Error::Invalid)?;
                        let n = u64::from(if m.indices != 0 {
                            m.indices
                        } else {
                            m.vertices
                        });
                        if !points && n % 3 != 0 {
                            return Err(Error::Invalid);
                        }
                        vertices += n * u64::from(m.instances);
                    } else {
                        if points {
                            return Err(Error::Invalid);
                        }
                        vertices += 3;
                    }
                    if vertices > 96 * MIB || !charge(area, mesh == 0 || !depth_test) {
                        return Err(Error::Invalid);
                    }
                    painted |= target == 0;
                }
            }
        }
        let bytes: u64 = required.iter().map(TargetSpec::bytes).sum();
        if bytes > TARGET_BYTES {
            return Err(Error::Space);
        }
        painted.then_some(required).ok_or(Error::Invalid)
    }
}

/// A packet for tests and for hosts: header, payload and zeros to four bytes.
pub fn encode(op: u32, id: u32, args: [u32; 4], payload: &[u8], out: &mut [u8]) -> Option<usize> {
    let length = (HEADER + payload.len()).next_multiple_of(4);
    let out = out.get_mut(..length)?;
    let header = [
        u32::from_le_bytes(MAGIC),
        op,
        id,
        args[0],
        args[1],
        args[2],
        args[3],
        payload.len() as u32,
    ];
    for (at, word) in out.chunks_exact_mut(4).zip(header) {
        at.copy_from_slice(&word.to_le_bytes());
    }
    out[HEADER..HEADER + payload.len()].copy_from_slice(payload);
    out[HEADER + payload.len()..].fill(0);
    Some(length)
}

#[cfg(test)]
#[path = "scene3d_tests.rs"]
mod tests;
