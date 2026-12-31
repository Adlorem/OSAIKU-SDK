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
    size: (u32, u32),
    pixels: Vec<u32>,
}
impl PictureSource for Pictures {
    fn picture(&self, name: &str) -> Option<FrameImage<'_>> {
        let item = self.changing.iter().find(|p| p.name == name)?;
        Some(FrameImage {
            width: item.size.0 as u16,
            height: item.size.1 as u16,
            pixels: &item.pixels,
        })
    }
}
impl Pictures {
    /// A name that starts with `picture-` is for an opaque picture such as a
    /// photo: it stays as it is where it has the colour of the window's
    /// background. Clear pixels become black there, so any picture with a clear
    /// part needs another name. Every other function takes the place in `names`.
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
    /// Show other pixels from now on: straight ARGB, row by row. The old ones come
    /// back, as memory for the next ones.
    pub fn show(&mut self, index: usize, size: (u32, u32), pixels: Vec<u32>) -> Vec<u32> {
        assert_eq!(pixels.len(), size.0 as usize * size.1 as usize);
        assert!(size.0.max(size.1) <= u32::from(u16::MAX));
        let changing = &mut self.changing[index];
        changing.size = size;
        core::mem::replace(&mut changing.pixels, pixels)
    }
    pub fn size(&self, index: usize) -> (u32, u32) {
        self.changing[index].size
    }
    /// Cut the picture down to a place that has become smaller. One that is too
    /// large for its place is not shown at all, only a square in its stead.
    pub fn crop(&mut self, index: usize, room: (u32, u32)) {
        let (width, height) = self.size(index);
        self.fit(index, (width.min(room.0), height.min(room.1)), 0);
    }
    /// Give the picture the size of its place until the program has drawn one for it:
    /// cut the old one, or go on with this colour to the right and below. A picture
    /// that shows nothing yet stays like that.
    pub fn fit(&mut self, index: usize, size: (u32, u32), color: u32) {
        let old = &self.changing[index];
        if size == old.size || old.pixels.is_empty() {
            return;
        }
        let (width, from) = (size.0 as usize, old.size.0 as usize);
        let mut next = vec![color; width * size.1 as usize];
        let both = width.min(from);
        if both != 0 {
            let rows = next.chunks_exact_mut(width);
            for (to, from) in rows.zip(old.pixels.chunks_exact(from)) {
                to[..both].copy_from_slice(&from[..both]);
            }
        }
        self.show(index, size, next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_follows_its_place() {
        let mut p = Pictures::new(&["picture-a", "b"]);
        p.fit(0, (4, 4), 9);
        assert_eq!(p.size(0), (0, 0));
        assert!(p.show(0, (2, 2), vec![1, 2, 3, 4]).is_empty());
        p.fit(0, (3, 3), 9);
        let shown = |p: &Pictures| p.picture("picture-a").unwrap().pixels.to_vec();
        assert_eq!(shown(&p), [1, 2, 9, 3, 4, 9, 9, 9, 9]);
        p.crop(0, (1, 9));
        assert_eq!((p.size(0), shown(&p)), ((1, 3), vec![1, 3, 9]));
        p.crop(0, (0, 0));
        assert_eq!((p.size(0), shown(&p)), ((0, 0), vec![]));
        assert_eq!(p.size(1), (0, 0));
        assert!(p.picture("c").is_none());
    }
}
