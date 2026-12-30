//! Checked big-endian reads. Every offset may lie outside the file.

#[derive(Clone, Copy, Default)]
pub(crate) struct Data<'a>(pub &'a [u8]);

impl<'a> Data<'a> {
    fn bytes<const N: usize>(self, at: usize) -> Option<[u8; N]> {
        self.0.get(at..at.checked_add(N)?)?.try_into().ok()
    }

    pub fn u8(self, at: usize) -> Option<u8> {
        self.0.get(at).copied()
    }

    pub fn u16(self, at: usize) -> Option<u16> {
        self.bytes(at).map(u16::from_be_bytes)
    }

    pub fn i16(self, at: usize) -> Option<i16> {
        self.bytes(at).map(i16::from_be_bytes)
    }

    pub fn u32(self, at: usize) -> Option<u32> {
        self.bytes(at).map(u32::from_be_bytes)
    }

    pub fn tag(self, at: usize) -> Option<[u8; 4]> {
        self.bytes(at)
    }

    /// Everything from an offset on.
    pub fn from(self, at: usize) -> Option<Self> {
        self.0.get(at..).map(Self)
    }

    pub fn part(self, at: usize, len: usize) -> Option<Self> {
        self.0.get(at..at.checked_add(len)?).map(Self)
    }

    /// The table that a 16-bit offset field points to. Zero means none.
    pub fn link(self, at: usize) -> Option<Self> {
        match self.u16(at)? {
            0 => None,
            to => self.from(usize::from(to)),
        }
    }
}

/// The first of `count` sorted records whose key is not below `key`.
pub(crate) fn search<K: Ord>(
    count: usize,
    key: K,
    get: impl Fn(usize) -> Option<K>,
) -> Option<usize> {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = low + (high - low) / 2;
        if get(middle)? < key {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    (low < count).then_some(low)
}
