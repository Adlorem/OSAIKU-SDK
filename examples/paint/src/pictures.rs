//! Pictures that change while the window is open, beside the ones it was built
//! with. In the view they are `<ui-icon src="NAME">` like any icon.
use alloc::{boxed::Box, vec, vec::Vec};
use osaiku_ui::image::{Image, ImageSet};

pub struct Pictures {
    /// Fixed ones first, then the changing ones.
    sets: Vec<ImageSet>,
    changing: Vec<Changing>,
}
#[derive(Default)]
struct Changing {
    size: (u16, u16),
    /// Straight ARGB, row by row.
    pixels: Vec<u32>,
    /// What the set in `sets` borrows, together with `pixels`.
    image: Option<Box<Image>>,
}
impl Pictures {
    /// A name that starts with `picture-` is for an opaque picture such as a
    /// photo: it stays as it is where it has the colour of the window's
    /// background. Clear pixels become black there, so any picture with a clear
    /// part needs another name.
    pub fn new(fixed: &[ImageSet], changing: &[&'static str]) -> Self {
        let mut sets = fixed.to_vec();
        sets.extend(changing.iter().map(|name| ImageSet { name, images: &[] }));
        Self {
            sets,
            changing: changing.iter().map(|_| Changing::default()).collect(),
        }
    }
    /// Show other pixels from now on. The old ones come back, for the next time.
    pub fn show(&mut self, index: usize, size: (u16, u16), pixels: Vec<u32>) -> Vec<u32> {
        assert_eq!(pixels.len(), usize::from(size.0) * usize::from(size.1));
        self.hide(index);
        let first = self.sets.len() - self.changing.len();
        let changing = &mut self.changing[index];
        changing.size = size;
        let old = core::mem::replace(&mut changing.pixels, pixels);
        // SAFETY: nobody gets this `Image` but through `sets`, whose caller drops
        // it before the pixels can change. A `Vec` that nobody touches does not
        // move its elements.
        let pixels = unsafe { lasting(&changing.pixels) };
        let image = changing.image.insert(Box::new(Image {
            width: size.0,
            height: size.1,
            pixels,
        }));
        // SAFETY: as above, for the box.
        self.sets[first + index].images = unsafe { lasting(core::slice::from_ref(&**image)) };
        old
    }
    /// Show nothing there.
    pub fn hide(&mut self, index: usize) {
        let first = self.sets.len() - self.changing.len();
        self.sets[first + index].images = &[];
        self.changing[index].image = None;
    }
    pub fn size(&self, index: usize) -> (u16, u16) {
        self.changing[index].size
    }
    /// Cut the picture down to a place that has become smaller. One that is too
    /// large for its place is not shown at all, only a square in its stead.
    pub fn crop(&mut self, index: usize, room: (u16, u16)) {
        let (width, height) = self.size(index);
        let (w, h) = (width.min(room.0), height.min(room.1));
        if (w, h) == (width, height) {
            return;
        }
        self.hide(index);
        let mut cut = vec![0; usize::from(w) * usize::from(h)];
        if w != 0 && h != 0 {
            let old = &self.changing[index].pixels;
            for (to, from) in cut
                .chunks_exact_mut(w.into())
                .zip(old.chunks_exact(width.into()))
            {
                to.copy_from_slice(&from[..w.into()]);
            }
            self.show(index, (w, h), cut);
        }
        self.changing[index].size = (w, h);
    }
    /// For [`images`](osaiku_runtime::hosted::WindowApplication::images).
    ///
    /// # Safety
    /// Nobody may use the result after the next `&mut` call. The runtime does
    /// not: it reads it while it draws a frame, and calls the application again
    /// only after that.
    pub unsafe fn sets(&self) -> &'static [ImageSet] {
        unsafe { lasting(&self.sets) }
    }
}
/// # Safety
/// Nobody may use the result after `data` has changed or gone.
unsafe fn lasting<T>(data: &[T]) -> &'static [T] {
    unsafe { core::slice::from_raw_parts(data.as_ptr(), data.len()) }
}
