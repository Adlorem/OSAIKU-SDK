//! Bounded application Painter commands. Native dispatch owns EGL on one worker.
//! No pixels are read back; static glyph/image bytes remain valid through dispatch.
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use osaiku_ui::{
    font::ui_text_run,
    layout::Rect,
    paint::{Painter, RoundedShape},
    text_area::LetterPicture,
};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Command {
    pub op: u32,
    pub color: u32,
    pub rect: [i32; 4],
    pub clip: [i32; 4],
    pub shape: [i32; 4],
    pub params: [u32; 8],
    pub data: *const u8,
    pub len: usize,
    pub result: [u64; 4],
}
impl Command {
    pub const EMPTY: Self = Self {
        op: 0,
        color: 0,
        rect: [0; 4],
        clip: [0; 4],
        shape: [0; 4],
        params: [0; 8],
        data: core::ptr::null(),
        len: 0,
        result: [0; 4],
    };
}
pub type Dispatch = unsafe extern "C" fn(*mut Command) -> i32;
static DISPATCH: AtomicUsize = AtomicUsize::new(0);
static APPLICATION: AtomicU32 = AtomicU32::new(0);
static VOLATILE_IMAGES: AtomicBool = AtomicBool::new(false);
/// Opt this process into drawing mutable/private images without texture caching.
/// Call before the first frame; static application assets retain the fast default.
pub fn volatile_images() {
    VOLATILE_IMAGES.store(true, Ordering::Release);
}
/// Diagnostic label only; the kernel supplies the authenticated owner and seals.
pub fn label(application: u32) {
    APPLICATION.store(application, Ordering::Release);
}
pub fn application() -> u32 {
    APPLICATION.load(Ordering::Acquire)
}
/// Installed once by the linked, process-private graphics runtime before events.
pub fn install(dispatch: Dispatch) {
    DISPATCH.store(dispatch as usize, Ordering::Release);
}
pub fn available() -> bool {
    DISPATCH.load(Ordering::Acquire) != 0
}
pub fn call(command: &mut Command) -> Result<(), u32> {
    let p = DISPATCH.load(Ordering::Acquire);
    if p == 0 {
        return Err(19);
    }
    let f: Dispatch = unsafe { core::mem::transmute(p) };
    match unsafe { f(command) } {
        0 => Ok(()),
        e => Err(e as u32),
    }
}
/// The picture of another GPU that this process keeps, see
/// [`crate::gpu_frames::Frames::keep`]. It covers what was drawn there before.
pub fn picture(number: u64, rect: [i32; 4]) -> Command {
    Command {
        op: osaiku_gpu_protocol::render::PICTURE,
        rect,
        clip: rect,
        params: [255, number as u32, (number >> 32) as u32, 0, 0, 0, 0, 0],
        ..Command::EMPTY
    }
}
/// A layer of this window, where the desktop shows the newest picture of another
/// GPU by itself, see [`crate::gpu_frames::Frames::layer`]. What was drawn there
/// before is gone, and later commands appear above the picture.
pub fn layer(rect: [i32; 4]) -> Command {
    Command {
        params: [255, 0, 0, 1, 0, 0, 0, 0],
        ..picture(0, rect)
    }
}
fn rect(r: Rect) -> [i32; 4] {
    [r.x, r.y, r.width as i32, r.height as i32]
}
pub const COMMAND_CAPACITY: usize = 32;
/// Frame lifecycle has the same ordered channel as drawing, but occupies a
/// complete batch. No renderer-private result or pointer is a request field.
pub fn encode_control(
    scope: osaiku_gpu_protocol::render::Scope,
    width: u32,
    height: u32,
    operation: u32,
    out: &mut [u8],
) -> Result<usize, osaiku_gpu_protocol::render::Error> {
    use osaiku_gpu_protocol::render::{self, Draw, Error, NO_ASSET};
    if !matches!(operation, 1 | 2 | 7 | 8 | 10) {
        return Err(Error::Operation);
    }
    let draw = Draw {
        operation,
        color: 0,
        rect: if operation == 1 {
            [0, 0, width as i32, height as i32]
        } else {
            [0; 4]
        },
        clip: [0; 4],
        shape: [0; 4],
        params: [0; 8],
        asset: NO_ASSET,
        offset: 0,
        length: 0,
    };
    render::encode(scope, width, height, &[draw], out)
}
/// Encode one drawing batch after its assets have been registered as immutable
/// buffers. `seal` translates a process-local source to a kernel-bound handle;
/// it must retain that seal until the receiver finishes the batch and release
/// any newly retained seals if encoding fails. Native
/// pointers and result words never enter the wire representation.
pub fn encode_batch(
    scope: osaiku_gpu_protocol::render::Scope,
    width: u32,
    height: u32,
    commands: &[Command],
    out: &mut [u8],
    seal: impl FnMut(
        &Command,
    ) -> Result<
        (osaiku_gpu_protocol::buffer::Handle, u64),
        osaiku_gpu_protocol::render::Error,
    >,
) -> Result<usize, osaiku_gpu_protocol::render::Error> {
    let mut draws = EMPTY_DRAWS;
    encode_batch_with_scratch(scope, width, height, commands, out, &mut draws, seal)
}
pub const EMPTY_DRAWS: [osaiku_gpu_protocol::render::Draw; osaiku_gpu_protocol::render::MAX_DRAWS] =
    [osaiku_gpu_protocol::render::Draw {
        operation: 0,
        color: 0,
        rect: [0; 4],
        clip: [0; 4],
        shape: [0; 4],
        params: [0; 8],
        asset: osaiku_gpu_protocol::render::NO_ASSET,
        offset: 0,
        length: 0,
    }; osaiku_gpu_protocol::render::MAX_DRAWS];
/// Native clients provide process-owned storage instead of nesting another
/// full batch on the 16 KiB application stack. Output remains atomic on failure.
pub fn encode_batch_with_scratch(
    scope: osaiku_gpu_protocol::render::Scope,
    width: u32,
    height: u32,
    commands: &[Command],
    out: &mut [u8],
    draws: &mut [osaiku_gpu_protocol::render::Draw; osaiku_gpu_protocol::render::MAX_DRAWS],
    mut seal: impl FnMut(
        &Command,
    ) -> Result<
        (osaiku_gpu_protocol::buffer::Handle, u64),
        osaiku_gpu_protocol::render::Error,
    >,
) -> Result<usize, osaiku_gpu_protocol::render::Error> {
    use osaiku_gpu_protocol::render::{self, Draw, Error, NO_ASSET};
    if commands.is_empty()
        || commands.len() > render::MAX_DRAWS
        || out.len() < render::HEADER_BYTES + commands.len() * render::DRAW_BYTES
    {
        return Err(Error::Length);
    }
    for (c, draw) in commands.iter().zip(draws.iter_mut()) {
        if (!(3..=6).contains(&c.op) && !matches!(c.op, 11 | render::PICTURE)) || c.result != [0; 4]
        {
            return Err(Error::Operation);
        }
        let (asset, offset) = if matches!(c.op, 4 | 6) {
            if c.data.is_null() || c.len == 0 {
                return Err(Error::Asset);
            }
            seal(c)?
        } else {
            if !c.data.is_null() || c.len != 0 {
                return Err(Error::Asset);
            }
            (NO_ASSET, 0)
        };
        *draw = Draw {
            operation: c.op,
            color: c.color,
            rect: c.rect,
            clip: c.clip,
            shape: c.shape,
            params: c.params,
            asset,
            offset,
            length: c.len as u64,
        };
    }
    render::encode(scope, width, height, &draws[..commands.len()], out)
}
/// One app-owned video layer underneath the premultiplied page. The source
/// pointer identifies only a process-local SDK image and is never serialized.
#[derive(Clone, Copy)]
pub struct VideoLayer {
    pub picture: u32,
    pub bounds: Rect,
    pub clip: Rect,
    pub page: usize,
    pub page_revision: u64,
}
pub const VIDEO_LAYER_CAPACITY: usize = osaiku_gpu_protocol::video::STREAMS;
pub type VideoLayers = [Option<VideoLayer>; VIDEO_LAYER_CAPACITY];
pub type VideoProvider = fn() -> Option<VideoLayer>;
pub type VideoLayersProvider = fn() -> VideoLayers;
/// Return SYSCALL_ERR_BUSY when a background repaint is pending. The host
/// retains the accepted surface and retries with the current scene and images.
pub type SoftwareVideo = fn() -> Result<Option<&'static [osaiku_ui::image::ImageSet]>, isize>;
static SOFTWARE_VIDEO: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static VIDEO_PROVIDER: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static VIDEO_LAYERS_PROVIDER: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(0);
pub fn install_video_provider(provider: VideoProvider, software: SoftwareVideo) {
    VIDEO_LAYERS_PROVIDER.store(0, Ordering::Release);
    SOFTWARE_VIDEO.store(software as usize, Ordering::Release);
    VIDEO_PROVIDER.store(provider as usize, Ordering::Release);
}
/// The layers belong to one page revision and are ordered back to front.
pub fn install_video_layers_provider(provider: VideoLayersProvider, software: SoftwareVideo) {
    SOFTWARE_VIDEO.store(software as usize, Ordering::Release);
    VIDEO_LAYERS_PROVIDER.store(provider as usize, Ordering::Release);
}
pub(crate) fn video_layers() -> VideoLayers {
    let addr = VIDEO_LAYERS_PROVIDER.load(Ordering::Acquire);
    if addr != 0 {
        let query: VideoLayersProvider = unsafe { core::mem::transmute(addr) };
        return query();
    }
    let mut layers = [None; VIDEO_LAYER_CAPACITY];
    let single = VIDEO_PROVIDER.load(Ordering::Acquire);
    if single != 0 {
        let query: VideoProvider = unsafe { core::mem::transmute(single) };
        layers[0] = query();
    }
    layers
}
pub(crate) fn software_video() -> Result<Option<&'static [osaiku_ui::image::ImageSet]>, isize> {
    let addr = SOFTWARE_VIDEO.load(Ordering::Acquire);
    if addr == 0 {
        return Ok(None);
    }
    let fallback: SoftwareVideo = unsafe { core::mem::transmute(addr) };
    fallback()
}
pub struct GpuPainter<'a, F: FnMut(&mut Command) -> Result<(), u32>> {
    submit: F,
    video_page: usize,
    viewport: Rect,
    error: Option<u32>,
    commands: &'a mut [Command; COMMAND_CAPACITY],
    count: usize,
    /// The coverage of an application's own letters until their commands have gone.
    letters: &'a mut [u8],
    lettered: usize,
}
/// Room for the letters of a full batch at the usual sizes.
pub const LETTER_ROOM: usize = 4096;
impl<'a, F: FnMut(&mut Command) -> Result<(), u32>> GpuPainter<'a, F> {
    /// Borrow process-owned scratch. Keeping this array in the painter creates
    /// multiple 4352-byte stack copies during construction, retry and finish.
    pub fn new(viewport: Rect, commands: &'a mut [Command; COMMAND_CAPACITY], submit: F) -> Self {
        Self {
            submit,
            video_page: 0,
            viewport,
            error: None,
            commands,
            count: 0,
            letters: &mut [],
            lettered: 0,
        }
    }
    /// Draw the letters that an application brings (`text_area::Letters`) as
    /// letters. Without this room every letter becomes many small rectangles.
    pub fn with_letters(mut self, room: &'a mut [u8]) -> Self {
        self.letters = room;
        self
    }
    pub(crate) fn page_with_video(&mut self, pixels: usize) {
        self.video_page = pixels;
    }
    pub(crate) fn video(&mut self, layer: VideoLayer, reuse: bool) {
        self.emit(
            Command {
                op: 11,
                rect: rect(layer.bounds),
                params: [255, layer.picture, u32::from(reuse), 0, 0, 0, 0, 0],
                ..Command::EMPTY
            },
            layer.clip,
        );
    }
    pub fn finish(mut self) -> Result<(), u32> {
        self.flush();
        self.error.map_or(Ok(()), Err)
    }
    fn flush(&mut self) {
        if self.count == 0 || self.error.is_some() {
            return;
        }
        let mut c = Command {
            op: 9,
            data: self.commands.as_ptr().cast(),
            len: self.count * core::mem::size_of::<Command>(),
            ..Command::EMPTY
        };
        if let Err(e) = (self.submit)(&mut c) {
            self.error = Some(e);
        }
        self.count = 0;
        self.lettered = 0;
    }
    fn emit(&mut self, mut c: Command, clip: Rect) {
        let clip = clip.intersect(self.viewport);
        if self.error.is_some() || clip.width == 0 || clip.height == 0 {
            return;
        }
        c.clip = rect(clip);
        if self.count == COMMAND_CAPACITY {
            self.flush();
        }
        if self.error.is_none() {
            self.commands[self.count] = c;
            self.count += 1;
        }
    }
}
/// Whatever has no command of its own, in rectangles.
struct Rectangles<'a, P>(&'a mut P);
impl<P: Painter> Painter for Rectangles<'_, P> {
    fn fill_alpha(&mut self, rect: Rect, color: u32, alpha: u8, clip: Rect) {
        self.0.fill_alpha(rect, color, alpha, clip);
    }
    fn text(&mut self, _: Rect, _: &str, _: u16, _: u32, _: Rect) {}
    fn line(&mut self, _: (i32, i32), _: (i32, i32), _: u32, _: Rect) {}
}
impl<F: FnMut(&mut Command) -> Result<(), u32>> Painter for GpuPainter<'_, F> {
    fn visible(&self, bounds: Rect) -> bool {
        let r = bounds.intersect(self.viewport);
        r.width != 0 && r.height != 0
    }
    fn fill_alpha(&mut self, r: Rect, color: u32, alpha: u8, clip: Rect) {
        if alpha != 0 {
            self.emit(
                Command {
                    op: 3,
                    color,
                    rect: rect(r),
                    params: [alpha.into(), 0, 0, 0, 0, 0, 0, 0],
                    ..Command::EMPTY
                },
                clip,
            );
        }
    }
    fn text(&mut self, r: Rect, text: &str, size: u16, color: u32, clip: Rect) {
        for (pen, _, glyph) in ui_text_run(text, size) {
            let ink = Rect {
                x: r.x + pen + glyph.left(),
                y: r.y + glyph.top() as i32,
                width: glyph.width(),
                height: glyph.height(),
            };
            if r.x + pen >= clip.right() {
                break;
            }
            if ink.width == 0 || ink.height == 0 || !self.visible(ink) {
                continue;
            }
            let bytes = glyph.packed_coverage();
            self.emit(
                Command {
                    op: 4,
                    color,
                    rect: rect(ink),
                    data: bytes.as_ptr(),
                    len: bytes.len(),
                    params: [255, size.into(), 1, 0, 0, 0, 0, 0],
                    ..Command::EMPTY
                },
                clip,
            );
        }
    }
    fn letter(&mut self, at: (i32, i32), picture: &LetterPicture<'_>, color: u32, clip: Rect) {
        let ink = Rect {
            x: at.0 + picture.left,
            y: at.1 + picture.top,
            width: picture.width,
            height: picture.height,
        };
        let seen = ink.intersect(clip);
        if seen.width == 0 || seen.height == 0 || !self.visible(seen) {
            return;
        }
        let len = LetterPicture::bytes(ink.width, ink.height);
        let Some(coverage) = picture.coverage.get(..len) else {
            return;
        };
        if ink.width.max(ink.height) > LetterPicture::MAX_SIDE || len > self.letters.len() {
            // Its size is for a card that takes no such letter: as rectangles.
            return Rectangles(self).letter(at, picture, color, clip);
        }
        if self.count == COMMAND_CAPACITY || self.letters.len() - self.lettered < len {
            self.flush();
        }
        let room = &mut self.letters[self.lettered..self.lettered + len];
        room.copy_from_slice(coverage);
        let data = room.as_ptr();
        self.lettered += len;
        self.emit(
            Command {
                op: 4,
                color,
                rect: rect(ink),
                data,
                len,
                // One pixel of coverage to one of the window; the size is a mark only.
                params: [255, ink.height, 1, 0, 0, 0, 0, 0],
                ..Command::EMPTY
            },
            clip,
        );
    }
    fn line(&mut self, from: (i32, i32), to: (i32, i32), color: u32, clip: Rect) {
        // Geometry, not CPU rasterization: emit Bresenham's exact pixel quads.
        let (mut x, mut y) = from;
        let dx = (to.0 - x).abs();
        let dy = -(to.1 - y).abs();
        if dx.max(-dy) > 8192 {
            self.error = Some(22);
            return;
        }
        let sx = if x < to.0 { 1 } else { -1 };
        let sy = if y < to.1 { 1 } else { -1 };
        let mut error = dx + dy;
        for _ in 0..=dx.max(-dy) {
            self.fill(
                Rect {
                    x,
                    y,
                    width: 1,
                    height: 1,
                },
                color,
                clip,
            );
            if (x, y) == to {
                break;
            }
            let e = 2 * error;
            if e >= dy {
                error += dy;
                x += sx;
            }
            if e <= dx {
                error += dx;
                y += sy;
            }
        }
    }
    fn fill_shape(&mut self, area: Rect, shape: RoundedShape, color: u32, clip: Rect) {
        let (r, radius, widths, alpha) = shape.gpu_parts();
        let w = widths.unwrap_or([0; 4]);
        self.emit(
            Command {
                op: 5,
                color,
                rect: rect(area),
                shape: rect(r),
                params: [
                    alpha.into(),
                    radius.into(),
                    u32::from(widths.is_some()),
                    w[0].into(),
                    w[1].into(),
                    w[2].into(),
                    w[3].into(),
                    0,
                ],
                ..Command::EMPTY
            },
            clip,
        );
    }
    fn image(&mut self, at: Rect, image: &'static osaiku_ui::image::Image, clip: Rect) {
        self.strips(at, image, clip, false);
    }
    fn picture(&mut self, at: Rect, image: &'static osaiku_ui::image::Image, clip: Rect) {
        self.strips(at, image, clip, true);
    }
    fn frame_image(
        &mut self,
        at: Rect,
        image: &osaiku_ui::image::FrameImage<'_>,
        clip: Rect,
        opaque: bool,
    ) {
        self.strips(at, image, clip, opaque);
        // Strips carry raw addresses. Submit the last batch while the
        // caller still lends us its pixels.
        self.flush();
    }
}
/// Whether every pixel has the mark of a picture. A strip without it costs no
/// more than its first pixels.
fn all_marked(pixels: &[u32]) -> bool {
    const MARK: u32 = osaiku_ui::image::PICTURE_ALPHA as u32;
    pixels
        .chunks(256)
        .all(|part| part.iter().fold(true, |all, p| all & (p >> 24 == MARK)))
}
impl<F: FnMut(&mut Command) -> Result<(), u32>> GpuPainter<'_, F> {
    fn strips(
        &mut self,
        at: Rect,
        image: &osaiku_ui::image::FrameImage<'_>,
        clip: Rect,
        picture: bool,
    ) {
        if VOLATILE_IMAGES.load(Ordering::Acquire) {
            osaiku_ui::image::runs(self, at, image, clip);
            return;
        }
        let width = usize::from(image.width);
        let height = usize::from(image.height);
        if width == 0 || height == 0 {
            return;
        }
        if at.width != u32::from(image.width)
            || at.height != u32::from(image.height)
            || image.pixels.len() != width * height
        {
            self.error = Some(22);
            return;
        }
        // Keep stable row boundaries across paints. Each strip has its own sealed
        // content identity, so a moving image does not invalidate the whole page.
        // Split before wire validation, including for pages larger than 4 MiB.
        const STRIP_BYTES: usize = 128 * 1024;
        let rows = (STRIP_BYTES / (width * 4)).max(1);
        for (index, pixels) in image.pixels.chunks(rows * width).enumerate() {
            let band = Rect {
                y: at.y.saturating_add((index * rows) as i32),
                height: (pixels.len() / width) as u32,
                ..at
            };
            let visible = band.intersect(clip);
            // Blending with the opaque window behind it would make a marked
            // pixel opaque too, and the desktop would show through it again.
            let exact = image.pixels.as_ptr() as usize == self.video_page
                || (picture && all_marked(pixels));
            self.emit(
                Command {
                    op: 6,
                    rect: rect(band),
                    data: pixels.as_ptr().cast(),
                    len: core::mem::size_of_val(pixels),
                    params: [255, band.width, band.height, u32::from(exact), 0, 0, 0, 0],
                    ..Command::EMPTY
                },
                visible,
            );
        }
    }
}

/// Distinct operation: legacy pixel messages keep their original meaning.
pub const BEGIN_GPU: u32 = 25;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GpuOffer {
    pub frame: crate::surface::FrameOffer,
    pub data: u64,
    pub fence: u64,
    pub stride: u64,
    pub format: u64,
}

/// Concurrent access to the process-local painter, before any command was submitted.
pub const CLIENT_CONTENDED: u32 = 11; // EAGAIN
pub const CHANNEL_BUSY: u32 = 16; // EBUSY
/// The system could not start a renderer now. A later frame may ask again.
pub const NO_RENDERER: u32 = 19; // ENODEV
