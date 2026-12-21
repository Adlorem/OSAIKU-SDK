//! CPU rendering directly into a retained window pool. The kernel revokes write
//! access at seal; old displayed generations remain pinned. So one buffer is on
//! screen, another one on its way there, and a window that keeps moving draws
//! into a third one meanwhile.
use super::RasterError;
use crate::{abi::*, surface::*, window_buffer::Buffer};
/// Pixel buffers of one window. Without two of them it cannot change at all.
const NEEDED: usize = 2;
const MOST: usize = 3;
/// A window whose buffers are all in use waits a moment. As a failure it made
/// the host and the application repeat the request without a pause.
fn refusal(code: isize) -> RasterError {
    match code {
        SYSCALL_ERR_BUSY => RasterError::Deferred,
        code => RasterError::Publish(PublishError::Transport(code)),
    }
}
struct Slot {
    target: Target,
    buffer: Buffer,
    used: u64,
    // Changes since this particular buffer last held the sealed frame.
    // None means it must be completely initialized before reuse.
    pending: Option<Rect>,
}
pub(super) struct Pool {
    slots: [Option<Slot>; 8],
    clock: u64,
    last_wire: [u8; osaiku_ui::MAX_WIRE],
    wire_len: usize,
}
impl Pool {
    pub const fn new() -> Self {
        Self {
            slots: [const { None }; 8],
            clock: 0,
            last_wire: [0; osaiku_ui::MAX_WIRE],
            wire_len: 0,
        }
    }
    fn acquire(&mut self, target: Target, bytes: usize) -> Result<usize, isize> {
        self.clock = self.clock.saturating_add(1);
        let mut chosen = None;
        // Resize retires obsolete producer slots immediately. Displayed pins
        // keep old pixels alive, but unused old sizes must not exhaust quota.
        for slot in &mut self.slots {
            if slot
                .as_ref()
                .is_some_and(|s| s.target == target && s.buffer.len() != bytes)
            {
                let old = slot.take().unwrap();
                if let Err(buffer) = old.buffer.release() {
                    *slot = Some(Slot { buffer, ..old });
                    return Err(-5);
                }
            }
        }
        for i in 0..self.slots.len() {
            if let Some(s) = self.slots[i]
                .as_mut()
                .filter(|s| s.target == target && s.buffer.len() == bytes)
            {
                match s.buffer.write() {
                    Ok(()) => {
                        chosen = Some(i);
                        break;
                    }
                    Err(SYSCALL_ERR_BUSY) => (),
                    Err(e) => return Err(e),
                }
            }
        }
        let n = if let Some(n) = chosen {
            n
        } else {
            let held = self
                .slots
                .iter()
                .flatten()
                .filter(|s| s.target == target && s.buffer.len() == bytes)
                .count();
            let vacant = self.slots.iter().position(Option::is_none);
            // The last buffer never takes the place of another window.
            if held >= MOST || held >= NEEDED && vacant.is_none() {
                return Err(SYSCALL_ERR_BUSY);
            }
            let n = vacant
                .or_else(|| {
                    self.slots
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, s)| s.as_ref().unwrap().used)
                        .map(|(i, _)| i)
                })
                .ok_or(-10isize)?;
            if let Some(old) = self.slots[n].take() {
                if let Err(buffer) = old.buffer.release() {
                    self.slots[n] = Some(Slot { buffer, ..old });
                    return Err(-5);
                }
            }
            self.slots[n] = Some(Slot {
                target,
                // Without memory for a spare one the window waits for its own.
                buffer: Buffer::create(bytes).map_err(|code| match held {
                    0..NEEDED => code,
                    _ => SYSCALL_ERR_BUSY,
                })?,
                used: self.clock,
                pending: None,
            });
            n
        };
        let s = self.slots[n].as_mut().unwrap();
        s.used = self.clock;
        Ok(n)
    }
}
fn data<T>(v: &mut T) -> &mut [u8] {
    unsafe { core::slice::from_raw_parts_mut((v as *mut T).cast(), core::mem::size_of::<T>()) }
}
pub(super) fn publish<L: AsRef<osaiku_ui::layout::Layout>>(
    pool: &mut Pool,
    scene: &osaiku_ui::paint::Scene<'_, L>,
    offer: FrameOffer,
    wire: &[u8],
    image_damage: Option<Rect>,
    metadata: &mut Publication,
    tracker: &mut DirtyTracker,
    exchange: &mut impl FnMut(&Request, &mut [u8], &mut Receipt) -> isize,
    checkpoint: &mut impl FnMut() -> Result<(), isize>,
) -> Result<Handle, RasterError> {
    let error = |e| RasterError::Publish(PublishError::Transport(e));
    let extent = offer
        .geometry
        .content_extent()
        .map_err(|e| RasterError::Publish(PublishError::Content(e)))?;
    let bytes = extent
        .bytes()
        .map_err(|e| RasterError::Publish(PublishError::Content(e)))? as usize;
    let slot_index = pool
        .acquire(offer.geometry.target, bytes)
        .map_err(refusal)?;
    // Only now, so that a frame that has to wait keeps the last one as its base.
    let previous = tracker.base.take().filter(|p| {
        p.frame.geometry == offer.geometry && p.handle.revision < offer.request.revision
    });
    metadata
        .prepare(
            scene,
            Handle {
                target: offer.geometry.target,
                revision: offer.request.revision,
                serial: 1,
            },
            &[],
        )
        .map_err(|e| RasterError::Publish(PublishError::Content(e)))?;
    metadata.source_hash = osaiku_ui::wire_hash(wire);
    metadata.damage.fill(Rect::default());
    metadata.damage_count = 0;
    let full = Rect {
        x: 0,
        y: 0,
        width: extent.width,
        height: extent.height,
    };
    let hinted = image_damage.filter(|r| {
        previous.is_some()
            && wire == &pool.last_wire[..pool.wire_len]
            && (*r == Rect::default() || r.within(extent))
    });
    let slot = pool.slots[slot_index].as_mut().unwrap();
    // Repair a skipped revision separately. Two small changes at opposite
    // corners should not make us paint the rectangle between them.
    let repaint = match slot.pending.take().zip(hinted) {
        Some((missed, next)) if !missed.overlaps(next) => [missed, next],
        Some((missed, next)) => [Rect::default(), missed.union(next)],
        None => [Rect::default(), full],
    };
    let buffer = &mut slot.buffer;
    let mut timing = crate::gpu_timing::Accumulator::EMPTY;
    let stride = extent.stride as usize;
    let rows = (MAX_TRANSFER / stride).min(crate::surface::dirty::ROWS as usize);
    for y in (0..extent.height as usize).step_by(rows) {
        let count = rows.min(extent.height as usize - y);
        let bytes = &mut buffer.bytes_mut()[y * stride..(y + count) * stride];
        let mut painted = false;
        for rect in repaint {
            let top = y.max(rect.y as usize);
            let bottom = (y + count).min((rect.y + rect.height) as usize);
            if top >= bottom || rect.width == 0 {
                continue;
            }
            let start = crate::gpu_timing::stamp();
            osaiku_ui::raster::columns(
                scene,
                top as u32,
                rect.x,
                rect.width,
                &mut bytes[(top - y) * stride..(bottom - y) * stride],
            )
            .map_err(|e| RasterError::Publish(PublishError::Content(e)))?;
            timing.add(
                start,
                crate::gpu_timing::stamp(),
                (bottom - top) * rect.width as usize * 4,
            );
            painted = true;
        }
        if !painted {
            continue;
        }
        // A reused back buffer may also need repairs from an earlier frame.
        // Compare with the last seal, not the contents of this alternating slot.
        // Window patches carry complete scanlines. Keep disjoint runs separate
        // until the transport's fixed damage table fills up.
        let scan = hinted.unwrap_or(full);
        let top = y.max(scan.y as usize);
        let bottom = (y + count).min((scan.y + scan.height) as usize);
        for row in top..bottom {
            let start = (row - y) * stride;
            let hash = crate::surface::dirty::fingerprint(&bytes[start..start + stride]);
            if previous.is_some() && !tracker.changed(row, hash) {
                continue;
            }
            tracker.record(row, hash);
            let n = metadata.damage_count as usize;
            let row = row as u32;
            if n > 0
                && (metadata.damage[n - 1].y + metadata.damage[n - 1].height == row
                    || n == MAX_DAMAGE)
            {
                metadata.damage[n - 1].height = row + 1 - metadata.damage[n - 1].y;
            } else {
                metadata.damage[n] = Rect {
                    x: 0,
                    y: row,
                    width: extent.width,
                    height: 1,
                };
                metadata.damage_count += 1;
            }
        }
        checkpoint().map_err(RasterError::Checkpoint)?;
    }
    let h = buffer.seal().map_err(error)?;
    let mut shared = SharedOffer {
        frame: offer,
        buffer: h,
        base: previous.map_or(Handle::default(), |p| p.handle),
    };
    let mut request = Request {
        version: REQUEST_VERSION,
        operation: BEGIN_SHARED,
        handle: Handle {
            target: offer.geometry.target,
            serial: 0,
            revision: offer.request.revision,
        },
        extent,
        ..Request::default()
    };
    let mut receipt = Receipt::default();
    let mut retries = 32;
    loop {
        let code = exchange(&request, data(&mut shared), &mut receipt);
        if code == SYSCALL_ERR_STALE_ENDPOINT && shared.base != Handle::default() {
            shared.base = Handle::default();
            metadata.damage.fill(Rect::default());
            metadata.damage[0] = Rect {
                x: 0,
                y: 0,
                width: extent.width,
                height: extent.height,
            };
            metadata.damage_count = 1;
            continue;
        }
        if code == SYSCALL_ERR_BUSY && retries > 0 {
            retries -= 1;
            checkpoint().map_err(RasterError::Checkpoint)?;
            continue;
        }
        if code != SYSCALL_OK {
            return Err(error(code));
        }
        break;
    }
    if receipt.epoch != offer.geometry.target.epoch
        || receipt.handle.target != request.handle.target
        || receipt.handle.revision != request.handle.revision
        || receipt.handle.serial == 0
    {
        return Err(RasterError::Publish(PublishError::Receipt));
    }
    request.handle = receipt.handle;
    metadata.handle = receipt.handle;
    request.operation = SEAL;
    let result = loop {
        let code = exchange(&request, data(metadata), &mut receipt);
        if code == SYSCALL_ERR_BUSY && retries > 0 {
            retries -= 1;
            if let Err(e) = checkpoint() {
                break Err(RasterError::Checkpoint(e));
            }
            continue;
        }
        if code != SYSCALL_OK {
            break Err(error(code));
        }
        if receipt.handle != request.handle || receipt.epoch != offer.geometry.target.epoch {
            break Err(RasterError::Publish(PublishError::Receipt));
        }
        break Ok(request.handle);
    };
    if result.is_err() {
        request.operation = CANCEL;
        let code = exchange(&request, &mut [], &mut receipt);
        if code != SYSCALL_OK && code != SYSCALL_ERR_STALE_ENDPOINT {
            return Err(RasterError::Publish(PublishError::Cleanup {
                handle: request.handle,
                code,
            }));
        }
    }
    if let Ok(handle) = result {
        // A newly allocated or stale slot has now been filled completely,
        // even when BEGIN_SHARED had to retry without its original base.
        for (i, slot) in pool.slots.iter_mut().enumerate() {
            if let Some(s) = slot.as_mut().filter(|s| s.target == handle.target) {
                s.pending = if i == slot_index {
                    Some(Rect::default())
                } else {
                    s.pending.zip(hinted).map(|(old, next)| old.union(next))
                };
            }
        }
        if wire.len() <= pool.last_wire.len() {
            if &pool.last_wire[..pool.wire_len] != wire {
                pool.last_wire[..wire.len()].copy_from_slice(wire);
                pool.wire_len = wire.len();
            }
        } else {
            pool.wire_len = 0;
        }
        tracker.base = Some(FrameSnapshot {
            handle,
            frame: offer,
        });
        crate::gpu_timing::emit(timing.record(0));
    }
    result
}
