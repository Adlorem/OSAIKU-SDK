#!/usr/bin/env python3
"""Write the `osaiku_image` test fixtures and their reference pixels.

    python tools/image-fixtures.py image/tests/fixtures

Each NAME.ext is a small image (odd sizes, so MCUs and rows do not divide
evenly) and NAME.rgb is Pillow's decoding of it as raw 8-bit RGB, composed
over black where the image has alpha. The decoders are compared against these:
exactly for lossless formats, within a tolerance for JPEG. Files named
refuse-*.ext must be refused. Pillow is a host tool here, as in tools/icons.py.
"""
import io
import pathlib
import struct
import sys
import zlib

from PIL import Image, ImageOps

W, H = 67, 45


def pattern():
    """Gradients plus hard edges and a few saturated blocks."""
    image = Image.new("RGB", (W, H))
    pixels = image.load()
    for y in range(H):
        for x in range(W):
            r = x * 255 // (W - 1)
            g = y * 255 // (H - 1)
            b = ((x // 6 + y // 6) % 2) * 200 + 30
            if 20 <= x < 30 and 10 <= y < 20:
                r, g, b = 255, 32, 16
            pixels[x, y] = (r, g, b)
    return image


def smooth():
    """Gradients only, as in a photograph. Subsampled chroma is repeated by the
    decoder where libjpeg interpolates it; on smooth colour the two agree."""
    image = Image.new("RGB", (W, H))
    pixels = image.load()
    for y in range(H):
        for x in range(W):
            pixels[x, y] = (x * 255 // (W - 1), y * 255 // (H - 1),
                            255 - (x + y) * 255 // (W + H - 2))
    return image


def with_alpha(image):
    alpha = Image.new("L", image.size)
    a = alpha.load()
    for y in range(H):
        for x in range(W):
            a[x, y] = (x * 4 + y * 3) % 256
    rgba = image.copy()
    rgba.putalpha(alpha)
    return rgba


def reference(image):
    if image.mode in ("RGBA", "LA") or (image.mode == "P" and "transparency" in image.info):
        rgba = image.convert("RGBA")
        black = Image.new("RGBA", rgba.size, (0, 0, 0, 255))
        return Image.alpha_composite(black, rgba).convert("RGB").tobytes()
    return image.convert("RGB").tobytes()


def save(directory, name, image, fmt, expected=None, **options):
    data = io.BytesIO()
    image.save(data, fmt, **options)
    raw = data.getvalue()
    ext = {"JPEG": "jpg", "PNG": "png", "BMP": "bmp"}[fmt]
    (directory / f"{name}.{ext}").write_bytes(raw)
    if not name.startswith("refuse-"):
        decoded = Image.open(io.BytesIO(raw))
        if expected is not None:
            pixels = expected.convert("RGB").tobytes()
        elif fmt == "BMP":
            # BMP alpha is not shown: the decoder reads colour only.
            pixels = decoded.convert("RGB").tobytes()
        else:
            # As shown: an EXIF orientation applied.
            pixels = reference(ImageOps.exif_transpose(decoded))
        (directory / f"{name}.rgb").write_bytes(pixels)
    return raw


def exif_orientation(value):
    exif = Image.Exif()
    exif[0x0112] = value
    return exif.tobytes()


def interlaced(png):
    """The same file with the IHDR interlace byte set and its CRC fixed."""
    ihdr = bytearray(png[8:8 + 25])
    ihdr[8 + 12] = 1
    ihdr[21:25] = struct.pack(">I", zlib.crc32(bytes(ihdr[4:21])))
    return png[:8] + bytes(ihdr) + png[33:]


def main():
    directory = pathlib.Path(sys.argv[1])
    directory.mkdir(parents=True, exist_ok=True)
    base = pattern()
    save(directory, "jpeg-444", base, "JPEG", quality=95, subsampling=0)
    save(directory, "jpeg-420", smooth(), "JPEG", quality=90, subsampling=2)
    save(directory, "jpeg-422", smooth(), "JPEG", quality=90, subsampling=1)
    save(directory, "jpeg-gray", base.convert("L"), "JPEG", quality=90)
    save(directory, "jpeg-restart", smooth(), "JPEG", quality=90, subsampling=2,
         restart_marker_blocks=3)
    save(directory, "jpeg-flip", base, "JPEG", quality=95, subsampling=0, exif=exif_orientation(3))
    save(directory, "refuse-progressive", base, "JPEG", quality=90, progressive=True)
    save(directory, "refuse-rotated", base, "JPEG", quality=90, exif=exif_orientation(6))
    save(directory, "png-rgb", base, "PNG")
    save(directory, "png-rgba", with_alpha(base), "PNG")
    save(directory, "png-gray", base.convert("L"), "PNG")
    gray = base.convert("L")
    # Full 16-bit range: the decoder keeps each sample's high byte.
    wide = gray.convert("I").point(lambda v: v * 257).convert("I;16")
    save(directory, "png-gray16", wide, "PNG", expected=gray)
    save(directory, "png-mono", base.convert("1"), "PNG")
    palette = base.quantize(colors=16)
    save(directory, "png-palette4", palette, "PNG", bits=4)
    save(directory, "png-palette", palette, "PNG", transparency=3)
    stored = save(directory, "png-stored", base, "PNG", compress_level=0)
    (directory / "refuse-interlaced.png").write_bytes(interlaced(stored))
    save(directory, "bmp-24", base, "BMP")
    save(directory, "bmp-32", with_alpha(base).convert("RGBA"), "BMP")
    save(directory, "bmp-8", base.quantize(colors=200), "BMP")
    top_down = bytearray((directory / "bmp-24.bmp").read_bytes())
    # Negative height: the same rows stored top-down.
    width, height = struct.unpack_from("<ii", top_down, 18)
    offset = struct.unpack_from("<I", top_down, 10)[0]
    stride = (width * 3 + 3) // 4 * 4
    rows = [top_down[offset + i * stride: offset + (i + 1) * stride] for i in range(height)]
    struct.pack_into("<i", top_down, 22, -height)
    top_down[offset:] = b"".join(reversed(rows))
    (directory / "bmp-topdown.bmp").write_bytes(bytes(top_down))
    (directory / "bmp-topdown.rgb").write_bytes((directory / "bmp-24.rgb").read_bytes())
    print(f"wrote fixtures to {directory}")


if __name__ == "__main__":
    main()
