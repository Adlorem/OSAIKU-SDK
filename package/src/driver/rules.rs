//! Which devices a driver is for. A package and the line about it in an index
//! carry the same records, so that a computer finds the drivers for its devices
//! before it has any of them.
use super::*;
use gpu_protocol::MemoryModel;

/// The match records of one driver.
#[derive(Clone, Copy, Debug)]
pub struct Rules<'a> {
    records: &'a [u8],
    gpu: bool,
}
impl<'a> Rules<'a> {
    pub fn of(m: &Manifest<'a>) -> Self {
        let b = m.raw_metadata();
        if m.domain() != Domain::Driver {
            return Self {
                records: &[],
                gpu: false,
            };
        }
        let start = (512 + usize::from(u16_at(b, 60)) + 7) & !7;
        Self {
            records: &b[start..start + usize::from(u16_at(b, 470)) * MATCH_BYTES],
            gpu: gpu_format(b),
        }
    }
    /// How many fields of the identity the closest record names, or nothing
    /// where no record fits. Identity and revision come from the owner of the
    /// bus, and a graphics driver fits nothing without the revision.
    pub fn fit(&self, bus: u16, identity: [u16; 6], revision: Option<u8>) -> Option<usize> {
        let fits = |r: &&[u8]| {
            u16_at(r, 0) == bus
                && (!self.gpu || revision.is_some_and(|v| (r[14]..=r[15]).contains(&v)))
                && identity.iter().enumerate().all(|(i, v)| {
                    let expected = u16_at(r, 2 + i * 2);
                    // Zero in every format without ranges.
                    let last = if i == 1 { u16_at(r, 16) } else { 0 };
                    expected == 0xffff || (expected..=last.max(expected)).contains(v)
                })
        };
        let named = |r: &[u8]| (0..6).filter(|i| u16_at(r, 2 + i * 2) != 0xffff).count();
        let records = self.records.chunks_exact(MATCH_BYTES).filter(fits);
        records.map(named).max()
    }
}

/// A sorted set of records without repetitions.
pub(super) fn validate(records: &[u8], gpu: bool) -> Result<(), Error> {
    let mut previous: Option<&[u8]> = None;
    for r in records.chunks_exact(MATCH_BYTES) {
        if !matches!(u16_at(r, 0), 1 | 2 | 3) || previous.is_some_and(|p| p >= r) {
            return Err(Error::Manifest);
        }
        if gpu {
            // GPU matches require an exact PCI vendor and display class, and
            // one device or a bounded range of them, never a wildcard.
            // Revision is independent of the interface/wildcard field.
            let (first, last) = (u16_at(r, 4), u16_at(r, 16));
            if u16_at(r, 0) != 1
                || u16_at(r, 2) == 0xffff
                || first == 0xffff
                || u16_at(r, 6) != 3
                || r[14] > r[15]
                || last != 0 && (last == 0xffff || last <= first || last - first >= MAX_DEVICES)
            {
                return Err(Error::Manifest);
            }
            zero(&r[18..])?;
        } else {
            zero(&r[14..])?;
        }
        previous = Some(r);
    }
    Ok(())
}

/// What an index says about a driver beside what it says about any package:
/// its classes, whose memory a graphics driver uses, and its match records.
pub const LISTED_BYTES: usize = 16 + MAX_MATCHES * MATCH_BYTES;
#[derive(Clone, Copy, Debug)]
pub struct Listed<'a>(&'a [u8]);
impl<'a> Listed<'a> {
    pub fn parse(b: &'a [u8]) -> Result<Self, Error> {
        if b.len() != LISTED_BYTES {
            return Err(Error::Length);
        }
        let listed = Self(b);
        let (classes, records) = (listed.classes(), &b[16..]);
        let graphics = classes == GPU_CLASS;
        if classes == 0
            || classes & !CLASSES != 0
            || (classes & GPU_CLASS != 0) != graphics
            || listed.memory().is_some() != graphics
            || (!graphics && b[8] != 0)
        {
            return Err(Error::Manifest);
        }
        zero(&b[9..16])?;
        let used = listed.records().len();
        if used == 0 {
            return Err(Error::Manifest);
        }
        zero(&records[used..])?;
        validate(&records[..used], graphics)?;
        Ok(listed)
    }
    fn records(&self) -> &'a [u8] {
        let records = &self.0[16..];
        let used = records
            .chunks_exact(MATCH_BYTES)
            .take_while(|r| u16_at(r, 0) != 0);
        &records[..used.count() * MATCH_BYTES]
    }
    pub fn classes(&self) -> u64 {
        u64_at(self.0, 0)
    }
    pub fn memory(&self) -> Option<MemoryModel> {
        match self.0[8] {
            1 => Some(MemoryModel::Unified),
            2 => Some(MemoryModel::DeviceLocal),
            _ => None,
        }
    }
    pub fn rules(&self) -> Rules<'a> {
        Rules {
            records: self.records(),
            gpu: self.classes() == GPU_CLASS,
        }
    }
    /// The package says the same about itself.
    pub fn agrees(&self, m: &Manifest<'_>) -> Result<bool, Error> {
        Ok(classes(m)? == self.classes()
            && gpu(m)?.map(|gpu| gpu.memory) == self.memory()
            && Rules::of(m).records == self.records())
    }
}
