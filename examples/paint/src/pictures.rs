//! Pictures that change while the window is open, beside the ones it was built
//! with. In the view they are `<ui-icon src="NAME">` like any icon.
use alloc::{vec, vec::Vec};
use osaiku_ui::image::{FrameImage, PictureSource};

pub struct Pictures {
    changing: Vec<Changing>,
}
#[derive(Default)]
struct Changing {
    name: &'static str,
    size: (u16, u16),
    pixels: Vec<u32>,
}
impl PictureSource for Pictures {
    fn picture(&self, name: &str) -> Option<FrameImage<'_>> {
        let item = self.changing.iter().find(|p| p.name == name)?;
        Some(FrameImage {
            width: item.size.0,
            height: item.size.1,
            pixels: &item.pixels,
        })
    }
}
impl Pictures {
    /// A name that starts with `picture-` is for an opaque picture such as a
    /// photo: it stays as it is where it has the colour of the window's
    /// background. Clear pixels become black there, so any picture with a clear
    /// part needs another name.
    pub fn new(names: &[&'static str]) -> Self {
        Self {
            changing: names
                .iter()
                .map(|&name| Changing {
                    name,
                    ..Changing::default()
                })
                .collect(),
        }
    }
    /// Show other pixels from now on. The old ones come back, for the next time.
    pub fn show(&mut self, index: usize, size: (u16, u16), pixels: Vec<u32>) -> Vec<u32> {
        assert_eq!(pixels.len(), usize::from(size.0) * usize::from(size.1));
        let changing = &mut self.changing[index];
        changing.size = size;
        core::mem::replace(&mut changing.pixels, pixels)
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
        let mut cut = vec![0; usize::from(w) * usize::from(h)];
        if w != 0 && h != 0 {
            let old = &self.changing[index].pixels;
            for (to, from) in cut
                .chunks_exact_mut(w.into())
                .zip(old.chunks_exact(width.into()))
            {
                to.copy_from_slice(&from[..w.into()]);
            }
        }
        self.show(index, (w, h), cut);
    }
}
