//! Application-side rasterization and atomic pixel/layout publication.
use crate::{abi::*, surface::*};
use core::{
    cell::UnsafeCell,
    sync::atomic::{AtomicBool, Ordering},
};
use osaiku_ui::{
    layout::{Layout, Workspace},
    paint::Scene,
    Document, Error,
};

struct Scratch {
    document: Document,
    layout: Layout,
    layout_workspace: Workspace,
    metadata: Publication,
    #[cfg_attr(target_os = "none", allow(dead_code))]
    band: [u8; MAX_TRANSFER],
    dirty: DirtyTracker,
    gpu_commands: [crate::gpu_painter::Command; crate::gpu_painter::COMMAND_CAPACITY],
    gpu_letters: [u8; crate::gpu_painter::LETTER_ROOM],
    #[cfg(target_os = "none")]
    shared: super::shared::Pool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RasterError {
    /// No new surface. Keep the accepted frame and request a fresh offer later.
    Deferred,
    View(Error),
    Publish(PublishError),
    Checkpoint(isize),
}

/// Declare as a static. The scratch exceeds the default 16 KiB stack.
/// Guarded access spans decoding, layout and publication, including yields.
/// References never escape; recursive/concurrent use refuses without waiting.
pub struct HostedRaster {
    busy: AtomicBool,
    scratch: UnsafeCell<Scratch>,
}
// All access is serialized by busy; no scratch references escape publish_with.
unsafe impl Sync for HostedRaster {}

impl HostedRaster {
    /// Decorate the same recipe that will be sealed and published. Reuse the
    /// guarded raster scratch rather than placing a Document on a native stack.
    pub fn prepare_tooltips(
        &self,
        wire: &mut [u8],
        len: usize,
        width: u32,
        height: u32,
        state: &mut osaiku_ui::tooltip::State,
    ) -> Result<usize, Error> {
        if self.busy.swap(true, Ordering::Acquire) {
            return Err(Error::Stale);
        }
        struct Guard<'a>(&'a AtomicBool);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _guard = Guard(&self.busy);
        // SAFETY: the guard uniquely owns scratch until encoding finishes.
        let scratch = unsafe { &mut *self.scratch.get() };
        Document::decode_into(wire.get(..len).ok_or(Error::Buffer)?, &mut scratch.document)?;
        Layout::compute_in(
            &scratch.document,
            width,
            height,
            &mut scratch.layout_workspace,
            &mut scratch.layout,
        )?;
        state.apply(&mut scratch.document, &scratch.layout);
        scratch.document.encode(wire)
    }
    pub const fn new() -> Self {
        Self {
            busy: AtomicBool::new(false),
            scratch: UnsafeCell::new(Scratch {
                document: Document::EMPTY,
                layout: Layout::EMPTY,
                layout_workspace: Workspace::EMPTY,
                metadata: Publication::EMPTY,
                band: [0; MAX_TRANSFER],
                dirty: DirtyTracker::new(),
                gpu_commands: [crate::gpu_painter::Command::EMPTY;
                    crate::gpu_painter::COMMAND_CAPACITY],
                gpu_letters: [0; crate::gpu_painter::LETTER_ROOM],
                #[cfg(target_os = "none")]
                shared: super::shared::Pool::new(),
            }),
        }
    }

    /// Decode the frozen recipe and seal pixels/semantics for a trusted offer.
    /// The caller authenticates its host and obtains the offer from its session.
    /// Track transfer-sized pixel bands against the last successful seal. Yield after
    /// BEGIN, each 256 KiB scanned/uploaded/copied, and every Busy.
    /// Native timer preemption additionally bounds CPU time between syscalls.
    /// At most eight Busy retries across the entire publication; other errors
    /// stop immediately. A known candidate gets one cancellation attempt.
    /// Cleanup/Receipt errors require caller recovery, never blind resubmission.
    /// SEAL alone does not complete the host transaction or authorize input.
    pub fn publish_with(
        &self,
        offer: FrameOffer,
        wire: &[u8],
        exchange: impl FnMut(&Request, &mut [u8], &mut Receipt) -> isize,
        checkpoint: impl FnMut() -> Result<(), isize>,
    ) -> Result<Handle, RasterError> {
        self.publish_with_images(offer, wire, &[], exchange, checkpoint)
    }

    /// [`Self::publish_with`], drawing the application's own images.
    pub fn publish_with_images(
        &self,
        offer: FrameOffer,
        wire: &[u8],
        images: &'static [osaiku_ui::image::ImageSet],
        exchange: impl FnMut(&Request, &mut [u8], &mut Receipt) -> isize,
        checkpoint: impl FnMut() -> Result<(), isize>,
    ) -> Result<Handle, RasterError> {
        self.publish_with_damage(
            offer, wire, images, None, None, None, None, false, true, exchange, checkpoint,
        )
    }

    pub(super) fn publish_with_damage(
        &self,
        offer: FrameOffer,
        wire: &[u8],
        images: &'static [osaiku_ui::image::ImageSet],
        letters: Option<(u32, &dyn osaiku_ui::text_area::Letters)>,
        private: Option<(u32, &str)>,
        pictures: Option<&dyn osaiku_ui::image::PictureSource>,
        _damage: Option<Rect>,
        prefer_shared: bool,
        defer_video: bool,
        mut exchange: impl FnMut(&Request, &mut [u8], &mut Receipt) -> isize,
        mut checkpoint: impl FnMut() -> Result<(), isize>,
    ) -> Result<Handle, RasterError> {
        offer
            .validate()
            .map_err(|e| RasterError::Publish(PublishError::Content(e)))?;
        if self.busy.swap(true, Ordering::Acquire) {
            return Err(RasterError::Publish(PublishError::Transport(
                SYSCALL_ERR_BUSY,
            )));
        }
        struct Guard<'a>(&'a AtomicBool);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _guard = Guard(&self.busy);
        // SAFETY: exclusive guarded access, including during caller checkpoints.
        let scratch = unsafe { &mut *self.scratch.get() };
        Document::decode_into(wire, &mut scratch.document).map_err(RasterError::View)?;
        let extent = offer
            .geometry
            .content_extent()
            .map_err(|e| RasterError::Publish(PublishError::Content(e)))?;
        // The host's palette and the desktop's accent.
        let (theme, accent) = osaiku_ui::theme::Theme::decode(offer.geometry.theme)
            .ok_or(RasterError::View(Error::Value))?;
        let scene = Scene::prepare_in(
            &scratch.document,
            extent.width,
            extent.height,
            &mut scratch.layout,
            &mut scratch.layout_workspace,
        )
        .map_err(RasterError::View)?
        .with_theme(theme)
        .with_accent(accent)
        .with_images(images)
        .with_pictures(pictures);
        let scene = match letters {
            Some((element, letters)) => scene.with_letters(element, letters),
            None => scene,
        };
        let scene = match private {
            Some((element, text)) => scene.with_private_text(element, text),
            None => scene,
        };
        let published = super::gpu::publish(
            &scene,
            offer,
            wire,
            prefer_shared,
            defer_video,
            &mut scratch.metadata,
            &mut scratch.gpu_commands,
            &mut scratch.gpu_letters,
            &mut exchange,
            &mut checkpoint,
        );
        if private.is_some() {
            // The commands name each character. No later frame needs them.
            scratch
                .gpu_commands
                .fill(crate::gpu_painter::Command::EMPTY);
        }
        if let Some(handle) = published? {
            scratch.dirty.base = None;
            return Ok(handle);
        }
        // Materialize the exceptional software frame before the CPU painter reads its pixels.
        // The application's image hint does not cover a picture composited
        // after the hint was computed. Compare all rows on this transition.
        let (scene, _damage) = match crate::gpu_painter::software_video() {
            Ok(Some(images)) => (scene.with_images(images), None),
            Ok(None) => (scene, _damage),
            Err(SYSCALL_ERR_BUSY) => return Err(RasterError::Deferred),
            Err(code) => return Err(RasterError::Checkpoint(code)),
        };
        #[cfg(target_os = "none")]
        return super::shared::publish(
            &mut scratch.shared,
            &scene,
            offer,
            wire,
            _damage,
            &mut scratch.metadata,
            &mut scratch.dirty,
            &mut exchange,
            &mut checkpoint,
        );
        #[cfg(not(target_os = "none"))]
        {
            // Take before modifying fingerprints: every unsuccessful path loses the
            // base. Geometry includes epoch/incarnation, resize, palette and chrome.
            let previous = scratch.dirty.base.take().filter(|b| {
                b.frame.geometry == offer.geometry && b.handle.revision < offer.request.revision
            });
            let mut producer = SurfacePublisher::tracked(
                &scene,
                offer,
                previous.map(|p| p.handle),
                &mut scratch.dirty,
                &mut scratch.metadata,
                &mut scratch.band,
            )
            .map_err(RasterError::Publish)?;
            producer
                .bind_source_hash(osaiku_ui::wire_hash(wire))
                .map_err(RasterError::Publish)?;
            let mut retries = 8;
            let mut uploaded_since_checkpoint = 0;
            let error = loop {
                match producer.step_with(&mut exchange) {
                    Ok(PublishStep::Sealed { handle }) => {
                        drop(producer);
                        scratch.dirty.base = Some(FrameSnapshot {
                            handle,
                            frame: offer,
                        });
                        return Ok(handle);
                    }
                    Ok(
                        PublishStep::Uploaded { length, .. } | PublishStep::Copied { length, .. },
                    ) => {
                        uploaded_since_checkpoint += length;
                        if uploaded_since_checkpoint < 256 * 1024 {
                            continue;
                        }
                    }
                    Ok(PublishStep::Begun { .. }) => {}
                    Err(PublishError::Transport(SYSCALL_ERR_BUSY)) if retries != 0 => retries -= 1,
                    Err(PublishError::Transport(SYSCALL_ERR_STALE_ENDPOINT))
                        if producer.fallback_full() =>
                    {
                        continue
                    }
                    Err(error) => break RasterError::Publish(error),
                }
                uploaded_since_checkpoint = 0;
                if let Err(code) = checkpoint() {
                    break RasterError::Checkpoint(code);
                }
            };
            if producer.handle().is_some() {
                producer
                    .cancel_with(exchange)
                    .map_err(RasterError::Publish)?;
            }
            Err(error)
        }
    }
}

impl Default for HostedRaster {
    fn default() -> Self {
        Self::new()
    }
}
