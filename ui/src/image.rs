//! Pre-rasterized images for `ui-icon src`. A build tool turns each source
//! (SVG or PNG) into straight ARGB pixels at a fixed set of sizes, so no image
//! decoder or vector rasterizer runs in an application or in the host.

/// One size of an image: straight ARGB rows, alpha in the top byte.
#[derive(Clone, Copy, Debug)]
pub struct FrameImage<'a> {
    pub width: u16,
    pub height: u16,
    pub pixels: &'a [u32],
}

/// A built-in image. A painter may keep this one beyond the current frame.
pub type Image = FrameImage<'static>;

/// Pictures owned by a window. A returned image borrows its pixels from
/// the source until the scene is done with them. Use a zero size for an
/// empty picture and `None` for a name the window does not know.
///
/// ```compile_fail
/// use osaiku_ui::image::PictureSource;
/// fn keep(source: &dyn PictureSource) -> &'static [u32] {
///     source.picture("picture-canvas").unwrap().pixels
/// }
/// ```
pub trait PictureSource: Sync {
    fn picture(&self, name: &str) -> Option<FrameImage<'_>>;
}

impl FrameImage<'_> {
    /// The pixel at (x, y) inside the image; transparent outside it.
    pub fn pixel(&self, x: u32, y: u32) -> u32 {
        if x >= u32::from(self.width) || y >= u32::from(self.height) {
            return 0;
        }
        self.pixels
            .get(y as usize * usize::from(self.width) + x as usize)
            .copied()
            .unwrap_or(0)
    }
}

/// One named image at every size its build produced, ascending.
#[derive(Clone, Copy, Debug)]
pub struct ImageSet {
    pub name: &'static str,
    pub images: &'static [Image],
}

impl ImageSet {
    /// The largest size that fits inside `width` x `height`; `None` when even
    /// the smallest does not. Images are never scaled at runtime.
    pub fn fit(&self, width: u32, height: u32) -> Option<&'static Image> {
        self.images
            .iter()
            .rev()
            .find(|image| u32::from(image.width) <= width && u32::from(image.height) <= height)
    }
}

/// The images of an application followed by those the SDK ships with a control,
/// such as `password::ICONS`:
///
/// `static IMAGES: [ImageSet; ICONS.len() + password::ICONS.len()] = image::join(&ICONS, &password::ICONS);`
pub const fn join<const N: usize>(own: &[ImageSet], more: &[ImageSet]) -> [ImageSet; N] {
    assert!(N != 0 && N == own.len() + more.len());
    let mut all = [ImageSet {
        name: "",
        images: &[],
    }; N];
    let mut i = 0;
    while i < N {
        all[i] = if i < own.len() {
            own[i]
        } else {
            more[i - own.len()]
        };
        i += 1;
    }
    all
}

/// The default `Painter::image`: one `fill_alpha` per run of equal pixels in a
/// row, or in several rows alike, inside `at` and `clip`; transparent pixels are
/// skipped.
pub fn runs<P: crate::paint::Painter + ?Sized>(
    painter: &mut P,
    at: crate::layout::Rect,
    image: &FrameImage<'_>,
    clip: crate::layout::Rect,
) {
    fill_runs(painter, at, image, None, clip);
}

/// Prefix of an image set drawn as a mask: only its alpha counts, painted in
/// the element's `color`, so one build follows every theme and accent.
pub const TINT_PREFIX: &str = "tint-";

/// Prefix of an image set that is a picture, such as a photo or a scene that
/// another card has drawn. Its pixels replace what is behind them.
pub const PICTURE_PREFIX: &str = "picture-";

/// Alpha of a picture in a window's surface. A compositor lets the desktop show
/// through pixels that have the colour of the window's background, and a dark
/// picture has many of those. This value says that it is a picture. To anybody
/// who does not know that, it is opaque but for one part in 255.
/// The raster writes it. A window drawn by the GPU keeps it only where the
/// application's own pixels already have it, see [`marked`].
pub const PICTURE_ALPHA: u8 = 254;

/// A picture's pixel with the alpha that says so. A surface holds premultiplied
/// colours and the system refuses a whole frame for one channel above its
/// pixel's alpha, so the channels at 255 come down by one.
pub const fn marked(pixel: u32) -> u32 {
    const { assert!(PICTURE_ALPHA == 254) };
    let full = ((pixel & 0x007f_7f7f) + 0x0001_0101) & pixel & 0x0080_8080;
    ((pixel & 0x00ff_ffff) - (full >> 7)) | ((PICTURE_ALPHA as u32) << 24)
}

/// `runs` for a mask (a set named `tint-...`): each pixel's alpha, scaled by
/// `alpha`, in `color` (RGB).
pub fn tinted_runs<P: crate::paint::Painter + ?Sized>(
    painter: &mut P,
    at: crate::layout::Rect,
    image: &FrameImage<'_>,
    color: u32,
    alpha: u8,
    clip: crate::layout::Rect,
) {
    fill_runs(painter, at, image, Some((color & 0x00ff_ffff, alpha)), clip);
}

fn fill_runs<P: crate::paint::Painter + ?Sized>(
    painter: &mut P,
    at: crate::layout::Rect,
    image: &FrameImage<'_>,
    tint: Option<(u32, u8)>,
    clip: crate::layout::Rect,
) {
    // A mask compares alpha alone: colour differences inside it do not split runs.
    let key = |pixel: u32| if tint.is_some() { pixel >> 24 } else { pixel };
    let area = at.intersect(clip);
    let mut y = area.y;
    while y < area.bottom() {
        let row = (y - at.y) as u32;
        // Rows that look the same become one taller rectangle. A GPU painter
        // sends each of them as a command of its own.
        let alike = |other: i32| {
            (area.x..area.right()).all(|x| {
                let column = (x - at.x) as u32;
                key(image.pixel(column, row)) == key(image.pixel(column, (other - at.y) as u32))
            })
        };
        let mut below = y + 1;
        while below < area.bottom() && alike(below) {
            below += 1;
        }
        let mut x = area.x;
        while x < area.right() {
            let pixel = image.pixel((x - at.x) as u32, row);
            let mut end = x + 1;
            while end < area.right() && key(image.pixel((end - at.x) as u32, row)) == key(pixel) {
                end += 1;
            }
            let (color, alpha) = match tint {
                Some((color, scale)) => (color, ((pixel >> 24) * u32::from(scale) / 255) as u8),
                None => (pixel & 0x00ff_ffff, (pixel >> 24) as u8),
            };
            if alpha != 0 {
                painter.fill_alpha(
                    crate::layout::Rect {
                        x,
                        y,
                        width: (end - x) as u32,
                        height: (below - y) as u32,
                    },
                    color,
                    alpha,
                    clip,
                );
            }
            x = end;
        }
        y = below;
    }
}
