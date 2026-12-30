use super::RasterError;
use crate::{
    abi::*,
    gpu_painter::{self as gpu, Command, GpuPainter},
    graphics::{self, Negotiation},
    surface::*,
};
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
static FAILED: AtomicBool = AtomicBool::new(false);
static RECOVERED: AtomicBool = AtomicBool::new(false);
static FRAME_IN_USE: AtomicBool = AtomicBool::new(false);
static DISCARD_FRAME: AtomicBool = AtomicBool::new(false);
static FAILURE: AtomicU32 = AtomicU32::new(0);
static DEVICE: AtomicU64 = AtomicU64::new(0);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static VIDEO_PAGE: AtomicU64 = AtomicU64::new(0);
static VIDEO_WIRE: AtomicU64 = AtomicU64::new(0);
static VIDEO_SIZE: AtomicU64 = AtomicU64::new(0);
static VIDEO_THEME: AtomicU64 = AtomicU64::new(0);
static SEALED_FRAMES: AtomicU64 = AtomicU64::new(0);
#[cfg(target_os = "none")]
static LOGGED_VIDEO_LAYERS: AtomicU32 = AtomicU32::new(0);
/// Successful GPU-backed window seals in this process. Video decode and
/// scanout have separate owners and completion receipts.
pub fn gpu_window_frames() -> u64 {
    SEALED_FRAMES.load(Ordering::Relaxed)
}
fn log(reason: u32, frames: u64, glyphs: u64, images: u64) {
    #[cfg(target_os = "none")]
    {
        use core::fmt::Write;
        struct Log {
            b: [u8; 160],
            n: usize,
        }
        impl Write for Log {
            fn write_str(&mut self, s: &str) -> core::fmt::Result {
                let end = self.n + s.len();
                self.b
                    .get_mut(self.n..end)
                    .ok_or(core::fmt::Error)?
                    .copy_from_slice(s.as_bytes());
                self.n = end;
                Ok(())
            }
        }
        let mut l = Log { b: [0; 160], n: 0 };
        let _=writeln!(l,"sdk-gpu:v1;app={};renderer={};reason={reason};frames={frames};glyph_uploads={glyphs};image_uploads={images};readback=0",gpu::application(),u8::from(reason==0));
        if let Ok(s) = core::str::from_utf8(&l.b[..l.n]) {
            crate::log_write(s);
        }
    }
    #[cfg(not(target_os = "none"))]
    let _ = (reason, frames, glyphs, images);
}
fn bytes<T>(value: &mut T) -> &mut [u8] {
    unsafe { core::slice::from_raw_parts_mut((value as *mut T).cast(), core::mem::size_of::<T>()) }
}
pub(super) fn publish<L: AsRef<osaiku_ui::layout::Layout>>(
    scene: &osaiku_ui::paint::Scene<'_, L>,
    offer: FrameOffer,
    wire: &[u8],
    prefer_shared: bool,
    defer_video: bool,
    metadata: &mut Publication,
    commands: &mut [Command; gpu::COMMAND_CAPACITY],
    letters: &mut [u8],
    exchange: &mut impl FnMut(&Request, &mut [u8], &mut Receipt) -> isize,
    checkpoint: &mut impl FnMut() -> Result<(), isize>,
) -> Result<Option<Handle>, RasterError> {
    if !gpu::available() {
        return Ok(None);
    }
    if FRAME_IN_USE.swap(true, Ordering::Acquire) {
        // Another publisher owns the layer callbacks as well as the renderer.
        return Err(RasterError::Deferred);
    }
    struct PublicationGuard;
    impl Drop for PublicationGuard {
        fn drop(&mut self) {
            FRAME_IN_USE.store(false, Ordering::Release);
        }
    }
    let _frame_guard = PublicationGuard;
    let layers = gpu::video_layers();
    let page = layers.iter().flatten().next().copied();
    // BEGIN_GPU always imports a complete target. A retained bitmap already
    // has pixels, so let BEGIN_SHARED carry its damage to the compositor.
    let shared = prefer_shared && page.is_none();
    // A seek or close can remove the last layer before the deferred
    // renderer target is released. Drain it on the next authorized draw.
    if shared && (!DISCARD_FRAME.load(Ordering::Acquire) || FAILED.load(Ordering::Acquire)) {
        return Ok(None);
    }
    let mut query = Negotiation::gpu_default(graphics::capability::UI_RENDERER);
    if FAILED.load(Ordering::Acquire) {
        query.policy = graphics::policy::DIAGNOSTIC_CPU;
    }
    let wait = defer_video && page.is_some();
    let fallback = |reason| {
        if wait && matches!(reason, gpu::CHANNEL_BUSY | gpu::CLIENT_CONTENDED) {
            return Err(RasterError::Deferred);
        }
        log(reason, 0, 0, 0);
        Ok(None)
    };
    let selected = match graphics::negotiate_with(query, &mut *exchange) {
        Err(PublishError::Transport(SYSCALL_ERR_BUSY)) if page.is_some() => {
            return fallback(gpu::CHANNEL_BUSY)
        }
        other => other.map_err(RasterError::Publish)?,
    };
    if selected.renderer == 0 {
        log(
            if FAILED.load(Ordering::Acquire) {
                FAILURE.load(Ordering::Acquire)
            } else {
                selected.fallback as u32
            },
            0,
            0,
            0,
        );
        return Ok(None);
    }
    // A previous draw may have stopped halfway through a frame. Discard its
    // target before BEGIN. A contended client has not accepted the discard.
    if DISCARD_FRAME.load(Ordering::Acquire) {
        match gpu::call(&mut Command {
            op: 7,
            ..Command::EMPTY
        }) {
            Ok(()) => DISCARD_FRAME.store(false, Ordering::Release),
            Err(e) => {
                if !matches!(e, gpu::CHANNEL_BUSY | gpu::CLIENT_CONTENDED) {
                    FAILURE.store(e, Ordering::Release);
                    FAILED.store(true, Ordering::Release);
                }
                return fallback(e);
            }
        }
    }
    if shared {
        return Ok(None);
    }
    let previous = DEVICE.swap(selected.device, Ordering::AcqRel);
    let generation = GENERATION.swap(selected.generation, Ordering::AcqRel);
    if previous != 0 && (previous != selected.device || generation != selected.generation) {
        if let Err(e) = gpu::call(&mut Command {
            op: 8,
            ..Command::EMPTY
        }) {
            if matches!(e, gpu::CHANNEL_BUSY | gpu::CLIENT_CONTENDED) {
                DEVICE.store(previous, Ordering::Release);
                GENERATION.store(generation, Ordering::Release);
            } else {
                FAILURE.store(e, Ordering::Release);
                FAILED.store(true, Ordering::Release);
            }
            return fallback(e);
        }
    }
    let viewport = scene.layout().viewport;
    let mut begin = Command {
        op: 1,
        rect: [0, 0, viewport.width as i32, viewport.height as i32],
        ..Command::EMPTY
    };
    let extent = (u64::from(viewport.width) << 32) | u64::from(viewport.height);
    let fingerprint = if page.is_some() {
        osaiku_ui::wire_hash(wire)
    } else {
        0
    };
    let mut reuse = page.is_some_and(|v| {
        v.page_revision != 0
            && v.page_revision == VIDEO_PAGE.load(Ordering::Acquire)
            && previous == selected.device
            && generation == selected.generation
            && VIDEO_SIZE.load(Ordering::Relaxed) == extent
            && VIDEO_THEME.load(Ordering::Relaxed) == offer.geometry.theme as u64
            && VIDEO_WIRE.load(Ordering::Relaxed) == fingerprint
    });
    VIDEO_PAGE.store(0, Ordering::Release);
    let mut render = |reuse: bool| {
        gpu::call(&mut begin)?;
        let mut painter = GpuPainter::new(viewport, commands, gpu::call).with_letters(letters);
        if let Some(v) = page {
            painter.page_with_video(v.page);
        }
        if !reuse {
            scene.paint(&mut painter);
        }
        for &layer in layers.iter().flatten() {
            painter.video(layer, reuse);
        }
        painter.finish()?;
        let mut done = Command {
            op: 2,
            result: [offer.geometry.target.owner, 0, 0, 0],
            ..Command::EMPTY
        };
        gpu::call(&mut done)?;
        Ok::<_, u32>(done.result)
    };
    let mut rendered = render(reuse);
    let no_space = osaiku_gpu_protocol::channel::FRAME_NO_SPACE[0] as u32;
    if rendered.as_ref().is_err_and(|e| {
        *e != no_space
            && !matches!(
                *e,
                gpu::CHANNEL_BUSY | gpu::CLIENT_CONTENDED | gpu::NO_RENDERER
            )
    }) && !RECOVERED.swap(true, Ordering::AcqRel)
    {
        log(rendered.as_ref().err().copied().unwrap_or(5), 0, 0, 0);
        if gpu::call(&mut Command {
            op: 8,
            ..Command::EMPTY
        })
        .is_ok()
        {
            reuse = false;
            rendered = render(reuse);
        }
    }
    let result = match rendered {
        Ok(r) => {
            #[cfg(all(target_os = "none", target_arch = "x86_64"))]
            if page.is_some() {
                super::delivery::published();
            }
            RECOVERED.store(false, Ordering::Release);
            r
        }
        Err(e @ (gpu::CHANNEL_BUSY | gpu::CLIENT_CONTENDED)) => {
            DISCARD_FRAME.store(true, Ordering::Release);
            return fallback(e);
        }
        // No frame was begun in either case. The processor draws this one.
        Err(e) if e == no_space || e == gpu::NO_RENDERER => {
            log(e, 0, 0, 0);
            return Ok(None);
        }
        Err(e) => {
            // Stop calling a potentially poisoned context. CPU event loop stays alive.
            let _ = gpu::call(&mut Command {
                op: 8,
                ..Command::EMPTY
            });
            FAILURE.store(e, Ordering::Release);
            FAILED.store(true, Ordering::Release);
            log(e, 0, 0, 0);
            return Ok(None);
        }
    };
    if let Some(v) = page {
        VIDEO_WIRE.store(fingerprint, Ordering::Relaxed);
        VIDEO_SIZE.store(extent, Ordering::Relaxed);
        VIDEO_THEME.store(offer.geometry.theme as u64, Ordering::Relaxed);
        VIDEO_PAGE.store(v.page_revision, Ordering::Release);
    }
    let mut gpu_offer = GpuOffer {
        frame: offer,
        data: result[0],
        fence: result[1],
        stride: result[2],
        format: result[3],
    };
    let mut request = Request {
        version: REQUEST_VERSION,
        operation: BEGIN_GPU,
        handle: Handle {
            target: offer.geometry.target,
            serial: 0,
            revision: offer.request.revision,
        },
        extent: offer
            .geometry
            .content_extent()
            .map_err(|e| RasterError::Publish(PublishError::Content(e)))?,
        ..Request::default()
    };
    let mut handle = None;
    let publication = (|| {
        let mut receipt = Receipt::default();
        let mut retries = 32;
        loop {
            let code = exchange(&request, bytes(&mut gpu_offer), &mut receipt);
            if code == SYSCALL_ERR_BUSY && page.is_none() && retries > 0 {
                retries -= 1;
                checkpoint().map_err(RasterError::Checkpoint)?;
                continue;
            }
            if code != SYSCALL_OK {
                return Err(RasterError::Publish(PublishError::Transport(code)));
            }
            break;
        }
        handle = Some(receipt.handle);
        if receipt.epoch != offer.geometry.target.epoch
            || receipt.handle.target != request.handle.target
            || receipt.handle.revision != request.handle.revision
            || receipt.handle.serial == 0
        {
            return Err(RasterError::Publish(PublishError::Receipt));
        }
        request.handle = receipt.handle;
        metadata
            .prepare(scene, request.handle, &[])
            .map_err(|e| RasterError::Publish(PublishError::Content(e)))?;
        // The immutable wire used for page reuse is the one being sealed.
        // Never hash the page twice on a video frame.
        metadata.source_hash = if page.is_some() {
            fingerprint
        } else {
            osaiku_ui::wire_hash(wire)
        };
        request.operation = SEAL;
        let code = exchange(&request, bytes(metadata), &mut receipt);
        if code != SYSCALL_OK {
            return Err(RasterError::Publish(PublishError::Transport(code)));
        }
        if receipt.handle != request.handle || receipt.epoch != request.handle.target.epoch {
            return Err(RasterError::Publish(PublishError::Receipt));
        }
        Ok(Some(request.handle))
    })();
    if publication.is_err() {
        if let Some(h) = handle {
            request.operation = CANCEL;
            request.handle = h;
            let code = exchange(&request, &mut [], &mut Receipt::default());
            if code != SYSCALL_OK {
                return Err(RasterError::Publish(PublishError::Cleanup {
                    handle: h,
                    code,
                }));
            }
        }
    }
    if let Err(gpu::CHANNEL_BUSY | gpu::CLIENT_CONTENDED) = gpu::call(&mut Command {
        op: 7,
        ..Command::EMPTY
    }) {
        DISCARD_FRAME.store(true, Ordering::Release);
    }
    // DONE exported the native target and SEAL accepted that exact handle.
    // A fully clipped video command is omitted by the painter.
    #[cfg(target_os = "none")]
    if matches!(publication, Ok(Some(_))) {
        let count = layers
            .iter()
            .flatten()
            .filter(|v| {
                let clip = v.clip.intersect(viewport);
                clip.width != 0 && clip.height != 0
            })
            .count() as u32;
        #[cfg(target_arch = "x86_64")]
        if count != 0 {
            super::delivery::sealed();
        }
        if count > LOGGED_VIDEO_LAYERS.load(Ordering::Relaxed) {
            let line = if count == 2 {
                "sdk-gpu-video:v1;format=NV12;window_sealed=1;layers=2\n"
            } else {
                "sdk-gpu-video:v1;format=NV12;window_sealed=1\n"
            };
            if crate::log_write(line) == SYSCALL_OK {
                LOGGED_VIDEO_LAYERS.fetch_max(count, Ordering::Relaxed);
            }
        }
    }
    // A stats request is a synchronous round trip through the renderer.
    // Count each confirmed seal locally and sample the expensive counters.
    if publication.is_ok() && SEALED_FRAMES.fetch_add(1, Ordering::Relaxed) % 60 == 0 {
        let mut stats = Command {
            op: 10,
            ..Command::EMPTY
        };
        if gpu::call(&mut stats).is_ok() {
            log(0, stats.result[0], stats.result[1], stats.result[2]);
        }
    }
    match publication {
        // A busy SEAL reaches this point only after successful cancellation.
        Err(RasterError::Publish(PublishError::Transport(SYSCALL_ERR_BUSY))) if page.is_some() => {
            fallback(gpu::CHANNEL_BUSY)
        }
        other => other,
    }
}
