//! Bounded software resource policy, independent of PCI ID and panel model.
//! These are admission ceilings, not preallocated physical backing.
// Allow two active renderers to coexist with scanout, compositor and video.
// The display reservation and the kernel's physical admission still apply.
pub const GEM_PAGES: usize = 98_304; // 384 MiB shared, charged on demand
const _: () = assert!(DMA_PAGES * 4096 <= crate::platform::DMA_BYTES as usize);
// Extra shared capacity does not qualify additional display modes or enlarge
// the compositor's per-owner cap.
const COMPOSITOR_LIMIT: usize = 69_632;
pub const CLIENT_PAGES: usize = 8192; // baseline working set of an ordinary client
pub const MAX_PAINTER_PACKS: usize = 12;

/// One MiB per sealed upload pack. Keep a viewport of strips plus two packs
/// for a changing strip, toolbar assets and partially filled batch boundaries.
pub fn painter_packs(width: u32, height: u32) -> usize {
    let bytes = u64::from(width.min(4096)) * u64::from(height.min(4096)) * 4;
    (bytes.div_ceil(1024 * 1024) as usize + 2).clamp(4, MAX_PAINTER_PACKS)
}
pub const VM_TABLES: usize = 256;
pub const DMA_PAGES: usize = GEM_PAGES + 4096; // eight VMs, scratch and engine state
pub const ALLOCATION_SLOTS: usize = DMA_PAGES.div_ceil(32);
pub const DMA_MAPS: usize = DMA_PAGES * 2; // independent aliases retain separate pins
pub const CACHE_BYTES: u64 = 64 * 1024 * 1024;
pub const MESA_BYTES: u64 = 32 * 1024 * 1024;
// Each Mesa process has 256 mmap descriptors. The broker serves eight VMs;
// ordinary clients must leave one complete descriptor budget for compositord.
pub const CPU_MAPS_PER_OWNER: usize = 256;
pub const CPU_MAPS: usize = 8 * CPU_MAPS_PER_OWNER;

/// Four retained RGBA scenes and three scanouts, plus bounded foreground and
/// decoration caches and Mesa BOs. Align textures conservatively for tiling.
/// Unsupported working sets fail before starting Mesa, rather than consuming
/// all RAM or silently clipping their quota. Actual allocation still charges
/// each page and preserves the allocator's protected recovery reserve.
pub fn compositor_pages(width: u64, height: u64, stride: u64) -> Option<usize> {
    if width == 0
        || height == 0
        || width > 4096
        || height > 4096
        || stride < width * 4
        || stride % 4 != 0
        || stride > 65536
    {
        return None;
    }
    let texture = (width * 4).div_ceil(512) * 512 * height.div_ceil(32) * 32;
    let scanout = (stride * height).div_ceil(4096) * 4096;
    let bytes = texture * 4 + scanout * 3 + CACHE_BYTES * 2 + MESA_BYTES;
    let pages = usize::try_from(bytes.div_ceil(4096)).ok()?;
    (pages <= COMPOSITOR_LIMIT && pages <= GEM_PAGES).then_some(pages)
}
/// compositord's GPU window textures and their pristine chrome copies. It
/// evicts by LRU to stay within compositor_job::MAX_BYTES (also 64 MiB).
pub const COMPOSITOR_WINDOW_BYTES: u64 = 64 * 1024 * 1024;
/// The part of `compositor_pages` compositord needs to keep composing: four
/// screen textures, three scanouts and Mesa. The LRU window textures and
/// decorations grow on demand under the owner's quota, outside this guarantee.
pub fn compositor_guarantee_pages(width: u64, height: u64, stride: u64) -> Option<usize> {
    compositor_pages(width, height, stride)?;
    let texture = (width * 4).div_ceil(512) * 512 * height.div_ceil(32) * 32;
    let scanout = (stride * height).div_ceil(4096) * 4096;
    let bytes = texture * 4 + scanout * 3 + MESA_BYTES;
    usize::try_from(bytes.div_ceil(4096)).ok()
}
#[cfg(test)]
mod guarantee_tests {
    use super::*;
    #[test]
    fn guarantee_is_the_working_set_inside_the_compositor_quota() {
        for (w, h) in [(1366, 768), (1920, 1080), (2560, 1440), (3840, 2160)] {
            let (quota, guarantee) = (
                compositor_pages(w, h, w * 4),
                compositor_guarantee_pages(w, h, w * 4),
            );
            match quota {
                Some(quota) => assert!(guarantee.unwrap() < quota),
                None => assert!(guarantee.is_none()),
            }
        }
        let fhd = compositor_guarantee_pages(1920, 1080, 7680).unwrap() as u64 * 4096;
        assert_eq!(fhd, 22_427 * 4096);
        assert!(compositor_guarantee_pages(0, 1080, 7680).is_none());
    }
}
