//! What a window looks like.
use osaiku_ui::{image::PICTURE_ALPHA, paint::Scene, raster, surface::MAX_TRANSFER};
use std::{fs, path::Path, vec, vec::Vec};

/// The pixels of a window, without its title bar.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// `0xAARRGGBB`, row by row, with the colours multiplied by alpha. See
    /// [`Picture::at`] for the pixels of pictures.
    pub pixels: Vec<u32>,
}
impl Picture {
    pub(crate) fn of(scene: &Scene<'_>, width: u32, height: u32) -> Self {
        let stride = width as usize * 4;
        let rows = MAX_TRANSFER / stride;
        let mut bytes = vec![0; stride * height as usize];
        // The system draws a window in bands of this size too.
        for (band, part) in bytes.chunks_mut(rows * stride).enumerate() {
            raster::rows(scene, (band * rows) as u32, part).expect("a band of the window");
        }
        // An image named `picture-` is marked in the surface, see `PICTURE_ALPHA`.
        // Nobody sees that on a screen.
        let pixel = |b: &[u8]| {
            let marked = b[3] == PICTURE_ALPHA;
            let seen = |c: u8| {
                if marked && c == PICTURE_ALPHA {
                    0xff
                } else {
                    c
                }
            };
            u32::from_le_bytes([seen(b[0]), seen(b[1]), seen(b[2]), seen(b[3])])
        };
        Self {
            width,
            height,
            pixels: bytes.chunks_exact(4).map(pixel).collect(),
        }
    }
    /// The colour at a place, `0xRRGGBB`. In an image named `picture-` a part of
    /// 254 comes out as 255: the system stores both in the same way.
    pub fn at(&self, x: i32, y: i32) -> u32 {
        assert!(x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height);
        self.pixels[y as usize * self.width as usize + x as usize] & 0xff_ffff
    }
    /// Write it as a PNG file, for instance below `target`.
    pub fn save(&self, path: impl AsRef<Path>) {
        let bytes: Vec<u8> = self.pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
        let mut scratch = vec![0; 6 + self.width as usize * 3];
        let stride = self.width as usize * 4;
        let mut file = Vec::new();
        osaiku_image::encode_png::Screenshot::new(
            self.width,
            self.height,
            stride,
            &bytes,
            &mut scratch,
        )
        .expect("a window of an ordinary size")
        .write(|part| {
            file.extend_from_slice(part);
            Ok::<_, ()>(())
        })
        .expect("written to memory");
        let path = path.as_ref();
        fs::write(path, file).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
}
