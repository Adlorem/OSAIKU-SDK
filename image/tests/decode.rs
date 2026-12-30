//! Decoders against Pillow's decoding of the same files
//! (tools/image/make-fixtures.py), and the streaming fit.
use osaiku_image::{
    scale::{Buffers, Fit, Scaler, Target},
    Decoder, Error, Format, Rows, Source,
};
use std::{path::Path, sync::Mutex};

// About 0.9 MiB: static, as an OSAIKU process keeps it, not on a test stack.
static DECODER: Mutex<Decoder> = Mutex::new(Decoder::EMPTY);
static SCALE: Mutex<Buffers> = Mutex::new(Buffers::EMPTY);

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

/// A file served `chunk` bytes per read, as a storage stream would.
struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
    chunk: usize,
}
impl Source for Bytes<'_> {
    fn read(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        let n = out.len().min(self.chunk).min(self.data.len() - self.at);
        out[..n].copy_from_slice(&self.data[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

#[derive(Default)]
struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<u32>,
    seen: Vec<bool>,
}
impl Rows for Picture {
    fn begin(&mut self, width: u32, height: u32) -> Result<(), Error> {
        (self.width, self.height) = (width, height);
        self.pixels = vec![0; (width * height) as usize];
        self.seen = vec![false; height as usize];
        Ok(())
    }
    fn row(&mut self, y: u32, pixels: &[u32]) -> Result<(), Error> {
        assert!(!self.seen[y as usize], "row {y} twice");
        self.seen[y as usize] = true;
        let at = (y * self.width) as usize;
        self.pixels[at..at + self.width as usize].copy_from_slice(pixels);
        Ok(())
    }
}
impl Target for Picture {
    fn row(&mut self, y: u32, pixels: &[u32]) -> Result<(), Error> {
        Rows::row(self, y, pixels)
    }
}

fn decode(data: &[u8], chunk: usize) -> Result<(Format, Picture), Error> {
    let mut picture = Picture::default();
    let mut source = Bytes { data, at: 0, chunk };
    let format = DECODER
        .lock()
        .unwrap()
        .decode(&mut source, &mut picture, 0)?;
    assert!(picture.seen.iter().all(|seen| *seen), "a row is missing");
    Ok((format, picture))
}

/// Mean and largest per-channel difference from the reference pixels.
fn difference(name: &str, picture: &Picture) -> (f64, u8) {
    let stem = name.rsplit_once('.').unwrap().0;
    let expected = fixture(&format!("{stem}.rgb"));
    assert_eq!((picture.width, picture.height), (67, 45), "{name}");
    assert_eq!(expected.len(), picture.pixels.len() * 3);
    let (mut sum, mut max) = (0u64, 0u8);
    for (pixel, rgb) in picture.pixels.iter().zip(expected.chunks_exact(3)) {
        for (shift, &want) in [16, 8, 0].iter().zip(rgb) {
            let got = (pixel >> shift) as u8;
            let d = got.abs_diff(want);
            sum += u64::from(d);
            max = max.max(d);
        }
    }
    (sum as f64 / expected.len() as f64, max)
}

#[test]
fn screenshot_png_keeps_colors_and_skips_stride_padding() {
    use osaiku_image::encode_png::Screenshot;
    let data = [
        0x33, 0x22, 0x11, 0xff, 0xbb, 0xaa, 0x99, 0xfa, 9, 9, 9, 9, 0, 0xff, 0, 0xaa, 0xff, 0,
        0xff, 0xee, 7, 7, 7, 7,
    ];
    let mut row = [0xcc; 12];
    assert!(Screenshot::new(2, 2, 4, &data, &mut row).is_err());
    let mut png = Screenshot::new(2, 2, 12, &data, &mut row).unwrap();
    let mut output = Vec::new();
    png.write(|part| {
        output.extend_from_slice(part);
        Ok::<_, ()>(())
    })
    .unwrap();
    assert_eq!(output.len() as u64, png.file_len());
    let (format, picture) = decode(&output, 3).unwrap();
    assert_eq!((format, picture.width, picture.height), (Format::Png, 2, 2));
    assert_eq!(picture.pixels, [0x112233, 0x99aabb, 0x00ff00, 0xff00ff]);
}

#[test]
fn lossless_formats_decode_exactly() {
    for (name, format) in [
        ("png-rgb.png", Format::Png),
        ("png-rgba.png", Format::Png),
        ("png-gray.png", Format::Png),
        ("png-gray16.png", Format::Png),
        ("png-mono.png", Format::Png),
        ("png-palette4.png", Format::Png),
        ("png-palette.png", Format::Png),
        ("png-stored.png", Format::Png),
        ("bmp-24.bmp", Format::Bmp),
        ("bmp-32.bmp", Format::Bmp),
        ("bmp-8.bmp", Format::Bmp),
        ("bmp-topdown.bmp", Format::Bmp),
    ] {
        let (got, picture) = decode(&fixture(name), 4096).unwrap();
        assert_eq!(got, format, "{name}");
        assert_eq!(difference(name, &picture), (0.0, 0), "{name}");
    }
}

#[test]
fn jpeg_matches_libjpeg_within_rounding_and_upsampling() {
    // Full-resolution chroma differs only by IDCT rounding; subsampled chroma
    // is repeated here where libjpeg interpolates it, which on the smooth
    // colour of a photograph stays within a few levels.
    for (name, mean, max) in [
        ("jpeg-444.jpg", 0.3, 3),
        ("jpeg-gray.jpg", 0.3, 3),
        ("jpeg-flip.jpg", 0.3, 3),
        ("jpeg-422.jpg", 1.5, 6),
        ("jpeg-420.jpg", 2.0, 8),
    ] {
        let (format, picture) = decode(&fixture(name), 4096).unwrap();
        assert_eq!(format, Format::Jpeg);
        let (got_mean, got_max) = difference(name, &picture);
        assert!(
            got_mean <= mean && got_max <= max,
            "{name}: mean {got_mean:.3} max {got_max}"
        );
    }
}

#[test]
fn restart_markers_do_not_change_the_image() {
    let plain = decode(&fixture("jpeg-420.jpg"), 4096).unwrap().1;
    let restarts = decode(&fixture("jpeg-restart.jpg"), 4096).unwrap().1;
    assert_eq!(restarts.pixels, plain.pixels);
}

#[test]
fn the_read_size_never_changes_the_pixels() {
    for name in ["jpeg-restart.jpg", "png-rgba.png", "bmp-8.bmp"] {
        let data = fixture(name);
        let whole = decode(&data, data.len()).unwrap().1.pixels;
        for chunk in [1, 7, 513] {
            assert_eq!(
                decode(&data, chunk).unwrap().1.pixels,
                whole,
                "{name} {chunk}"
            );
        }
    }
}

#[test]
fn whole_image_features_and_damage_are_refused() {
    for name in [
        "refuse-progressive.jpg",
        "refuse-rotated.jpg",
        "refuse-interlaced.png",
    ] {
        assert_eq!(
            decode(&fixture(name), 4096).err(),
            Some(Error::Unsupported),
            "{name}"
        );
    }
    let png = fixture("png-rgb.png");
    assert_eq!(decode(&png[..png.len() / 2], 4096).err(), Some(Error::Read));
    let mut damaged = png.clone();
    damaged[50] ^= 0x55;
    assert!(matches!(
        decode(&damaged, 4096).err(),
        Some(Error::Corrupt | Error::Format)
    ));
    assert_eq!(decode(b"GIF89a....", 4096).err(), Some(Error::Format));
    let jpeg = fixture("jpeg-444.jpg");
    assert_eq!(
        decode(&jpeg[..jpeg.len() / 3], 4096).err(),
        Some(Error::Read)
    );
}

/// Feed `rows` (in the given order) through a scaler into a `width` x `height` target.
fn fit(source: (u32, u32, &[u32]), order: &[u32], target: (u32, u32), fit: Fit) -> Picture {
    let (w, h, pixels) = source;
    let mut picture = Picture::default();
    picture.begin(target.0, target.1).unwrap();
    let mut buffers = SCALE.lock().unwrap();
    let mut scaler = Scaler::new(
        &mut buffers,
        &mut picture,
        target.0,
        target.1,
        fit,
        0x00ab_cdef,
    )
    .unwrap();
    scaler.begin(w, h).unwrap();
    for &y in order {
        let at = (y * w) as usize;
        scaler.row(y, &pixels[at..at + w as usize]).unwrap();
    }
    scaler.finish().unwrap();
    drop(buffers);
    assert!(
        picture.seen.iter().all(|seen| *seen),
        "a target row is missing"
    );
    picture
}

#[test]
fn shrinking_averages_boxes_and_enlarging_repeats_pixels() {
    // 4x2 grey levels shrink to 2x1 averages of 2x2 boxes, opaque.
    let grey = |v: u32| v << 16 | v << 8 | v;
    let opaque = |v: u32| 0xff00_0000 | grey(v);
    let source = [10, 30, 100, 200, 50, 70, 0, 100].map(grey);
    let down = fit((4, 2, &source), &[0, 1], (2, 1), Fit::Stretch);
    assert_eq!(down.pixels, [opaque(40), opaque(100)]);
    // Bottom-up order gives the same average.
    assert_eq!(
        fit((4, 2, &source), &[1, 0], (2, 1), Fit::Stretch).pixels,
        down.pixels
    );
    let up = fit((2, 1, &[grey(1), grey(2)]), &[0], (4, 2), Fit::Stretch);
    assert_eq!(up.pixels, [1, 1, 2, 2, 1, 1, 2, 2].map(opaque));
}

#[test]
fn fits_place_and_crop_the_image() {
    const BG: u32 = 0x00ab_cdef;
    // A 4x2 image of distinct pixels; they come out opaque.
    let source: Vec<u32> = (1..=8).collect();
    let image: Vec<u32> = source.iter().map(|v| 0xff00_0000 | v).collect();
    // Contain in 4x4: full width, two rows centred between background rows.
    let contain = fit((4, 2, &source), &[0, 1], (4, 4), Fit::Contain);
    assert_eq!(&contain.pixels[..4], [BG; 4]);
    assert_eq!(&contain.pixels[4..12], &image[..]);
    assert_eq!(&contain.pixels[12..], [BG; 4]);
    // Cover in 2x2: the centre 2x2 of the image, no background.
    let cover = fit((4, 2, &source), &[0, 1], (2, 2), Fit::Cover);
    assert_eq!(cover.pixels, [image[1], image[2], image[5], image[6]]);
    // Center in 6x3: unscaled, offset by one column, a row of background below.
    let center = fit((4, 2, &source), &[1, 0], (6, 3), Fit::Center);
    let [a, b, c, d, e, f, g, h] = image[..] else {
        unreachable!()
    };
    assert_eq!(
        center.pixels,
        [BG, a, b, c, d, BG, BG, e, f, g, h, BG, BG, BG, BG, BG, BG, BG]
    );
}

#[test]
fn a_thumbnail_fits_as_the_screen_it_stands_for() {
    const BG: u32 = 0x00ab_cdef;
    // A 2x2 image centred unscaled on an 8x4 screen covers its middle; a
    // 4x2 thumbnail of that screen shows it as one averaged pixel.
    let grey = |v: u32| v << 16 | v << 8 | v;
    let source = [0, 40, 80, 120].map(grey);
    let mut picture = Picture::default();
    picture.begin(4, 2).unwrap();
    let mut buffers = SCALE.lock().unwrap();
    let mut scaler = Scaler::new(&mut buffers, &mut picture, 4, 2, Fit::Center, BG)
        .unwrap()
        .representing(8, 4)
        .unwrap();
    scaler.begin(2, 2).unwrap();
    for y in 0..2 {
        scaler
            .row(y, &source[y as usize * 2..y as usize * 2 + 2])
            .unwrap();
    }
    scaler.finish().unwrap();
    drop(buffers);
    // Screen rows 1..3 of 4 start in target row 0 of 2.
    let mut expected = [BG; 8];
    expected[1] = 0xff00_0000 | grey(60);
    assert_eq!(picture.pixels, expected);
}

#[test]
fn the_built_in_photographs_decode_as_jpeg_alone() {
    static JPEG: Mutex<osaiku_image::JpegDecoder> = Mutex::new(osaiku_image::JpegDecoder::EMPTY);
    for name in ["jezioro.jpg", "fale.jpg", "drzewo.jpg", "szesciokaty.jpg"] {
        let data = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../ui/wallpapers")
                .join(name),
        )
        .unwrap();
        let mut picture = Picture::default();
        JPEG.lock()
            .unwrap()
            .decode(&mut osaiku_image::Bytes::new(&data), &mut picture)
            .unwrap();
        assert_eq!((picture.width, picture.height), (2132, 1200), "{name}");
    }
    let mut picture = Picture::default();
    assert_eq!(
        JPEG.lock().unwrap().decode(
            &mut osaiku_image::Bytes::new(&fixture("bmp-24.bmp")),
            &mut picture
        ),
        Err(Error::Format)
    );
}
