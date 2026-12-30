//! Aligned storage for encoded images, decoder scratch space and pixel planes.
//! A worker can allocate and release it independently of the window thread.

#[cfg(target_os = "none")]
type Region = crate::private_memory::PrivateMemory;
#[cfg(not(target_os = "none"))]
extern crate alloc;
#[cfg(not(target_os = "none"))]
type Region = alloc::vec::Vec<u128>;

/// One zeroed allocation. Views omit page padding and partial words.
pub struct ImageBuffer {
    region: Region,
    size: usize,
}
impl ImageBuffer {
    /// Maximum size of one image allocation, independent of the process budget:
    /// enough for 128 megapixels of four `f32` channels.
    pub const MAX_BYTES: usize = 2048 * 1024 * 1024;

    /// Returns None for zero length, oversized requests or allocation failure.
    pub fn new(len: usize) -> Option<Self> {
        if len == 0 || len > Self::MAX_BYTES {
            return None;
        }
        #[cfg(target_os = "none")]
        let region = Region::new(len).ok()?;
        #[cfg(not(target_os = "none"))]
        let region = {
            let mut v = Region::new();
            v.try_reserve_exact(len.div_ceil(16)).ok()?;
            v.resize(len.div_ceil(16), 0);
            v
        };
        Some(Self { region, size: len })
    }

    pub fn len(&self) -> usize {
        self.size
    }
    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    /// Shorten all views together without copying or exposing page padding.
    pub fn truncate(&mut self, len: usize) {
        self.size = self.size.min(len);
    }

    pub fn bytes(&self) -> &[u8] {
        #[cfg(target_os = "none")]
        {
            &self.region.bytes()[..self.size]
        }
        #[cfg(not(target_os = "none"))]
        // SAFETY: the aligned Vec<u128> owns at least `size` initialized bytes.
        unsafe {
            core::slice::from_raw_parts(self.region.as_ptr().cast(), self.size)
        }
    }
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        #[cfg(target_os = "none")]
        {
            &mut self.region.bytes_mut()[..self.size]
        }
        #[cfg(not(target_os = "none"))]
        // SAFETY: as above, with the exclusive borrow of the storage.
        unsafe {
            core::slice::from_raw_parts_mut(self.region.as_mut_ptr().cast(), self.size)
        }
    }
    pub fn pixels(&self) -> &[u32] {
        // SAFETY: both the pages and the host's buffer are aligned for u32, for
        // which all bytes are a value.
        unsafe { core::slice::from_raw_parts(self.bytes().as_ptr().cast(), self.size / 4) }
    }
    pub fn pixels_mut(&mut self) -> &mut [u32] {
        let n = self.size / 4;
        // SAFETY: as above, with the exclusive borrow of the storage.
        unsafe { core::slice::from_raw_parts_mut(self.bytes_mut().as_mut_ptr().cast(), n) }
    }
    pub fn words(&self) -> &[u16] {
        // SAFETY: as for `pixels`.
        unsafe { core::slice::from_raw_parts(self.bytes().as_ptr().cast(), self.size / 2) }
    }
    pub fn words_mut(&mut self) -> &mut [u16] {
        let n = self.size / 2;
        // SAFETY: as for `pixels_mut`.
        unsafe { core::slice::from_raw_parts_mut(self.bytes_mut().as_mut_ptr().cast(), n) }
    }
}

#[cfg(test)]
mod tests {
    use super::ImageBuffer;

    #[test]
    fn exact_aligned_views_share_one_allocation() {
        assert!(ImageBuffer::new(0).is_none());
        assert!(ImageBuffer::new(ImageBuffer::MAX_BYTES + 1).is_none());
        let mut data = ImageBuffer::new(4099).unwrap();
        assert_eq!(data.bytes(), &[0; 4099]);
        assert_eq!(data.bytes().as_ptr().align_offset(16), 0);
        assert_eq!(data.pixels().len(), 1024);
        assert_eq!(data.words().len(), 2049);
        data.pixels_mut()[0] = u32::from_ne_bytes([1, 2, 3, 4]);
        data.words_mut()[2] = u16::from_ne_bytes([5, 6]);
        data.truncate(7);
        data.truncate(usize::MAX);
        assert_eq!(data.bytes(), &[1, 2, 3, 4, 5, 6, 0]);
        assert_eq!(data.pixels().len(), 1);
        assert_eq!(data.words().len(), 3);
        data.truncate(0);
        assert!(data.is_empty() && data.pixels().is_empty() && data.words().is_empty());
    }
}
