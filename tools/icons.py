#!/usr/bin/env python3
"""Draw the icons of an application at the sizes that its window shows.

    python tools/icons.py ICONS OUT.rs SIZE[,SIZE...] [PREFIX=SIZE[,SIZE...]]...

for example, with 20 px for every icon and 26 px for the ones in headings:

    python tools/icons.py icons src/icons.rs 20 tint-head-=26

Every `NAME.svg` or `NAME.png` in the folder becomes the
`osaiku_ui::image::ImageSet` NAME of the table `ICONS` in OUT.rs. Give the table
to the window with `WindowApplication::images` and show an icon with
`<ui-icon id="..." src="NAME">`. The window shows the largest size that fits into
the element, so draw exactly the sizes of your style sheet.

A NAME that starts with `tint-` is a mask: only its coverage counts, and the
window draws it in the element's CSS `color`. It then follows the palette and
the accent of the desktop, which is what a button needs. Other icons keep their
colours.

An SVG is rendered by resvg at every size; prefer it. A PNG is scaled with
Lanczos on premultiplied alpha. Each picture keeps its aspect ratio inside a
square of its size. `NAME@SIZE.svg`, a drawing for one size alone, replaces NAME
there. Pixels are straight ARGB, alpha in the top byte.

This is not the icon of the package: that one is the SVG in `package.toml`.

It needs Pillow (`pip install pillow`) and resvg, both on your own computer only:

    cargo install resvg --version 0.48.1 --locked
"""
import hashlib
import io
import pathlib
import shutil
import subprocess
import sys
import tempfile

from PIL import Image

RESVG_VERSION = "0.48.1"
PER_LINE = 8


def resvg():
    tool = shutil.which("resvg")
    if tool is None:
        sys.exit(f"resvg not found; cargo install resvg --version {RESVG_VERSION} --locked")
    version = subprocess.run([tool, "--version"], capture_output=True, text=True, check=True).stdout.strip()
    if version != RESVG_VERSION:
        sys.exit(f"resvg {version} found; the tables are generated with {RESVG_VERSION}")
    return tool


def svg_image(tool, source, size, work):
    """`source` with its longer side at `size`."""
    out = pathlib.Path(work) / "icon.png"
    # Fit the longer side: render by width, and by height if that is taller.
    for flag in ("--width", "--height"):
        subprocess.run([tool, flag, str(size), str(source), str(out)], check=True)
        image = Image.open(io.BytesIO(out.read_bytes())).convert("RGBA")
        if image.width <= size and image.height <= size:
            break
    return image


def png_images(path, sizes):
    source = Image.open(path).convert("RGBA")
    images = []
    for size in sizes:
        scale = size / max(source.width, source.height)
        target = (max(1, round(source.width * scale)), max(1, round(source.height * scale)))
        # Premultiplied, so transparent pixels do not darken the edges.
        images.append(source.convert("RGBa").resize(target, Image.LANCZOS).convert("RGBA"))
    return images


def render_sizes(path, sizes, variants, prepare_svg=None):
    """Select the drawing first. Each size can have its own file format."""
    if not variants and path.suffix == ".png":
        return png_images(path, sizes)
    tool = None
    images = []
    with tempfile.TemporaryDirectory() as work:
        for size in sizes:
            source = variants.get(size, path)
            if source.suffix == ".png":
                if prepare_svg:
                    sys.exit(f"{source.name}: a tinted cursor needs an SVG")
                images.extend(png_images(source, [size]))
            else:
                if tool is None:
                    tool = resvg()
                if prepare_svg:
                    source = prepare_svg(source, work)
                images.append(svg_image(tool, source, size, work))
    return images


def words(image, mask=False):
    # Pillow 12 renamed getdata; keep both working.
    pixels = image.get_flattened_data() if hasattr(image, "get_flattened_data") else image.getdata()
    if mask:
        # A mask keeps coverage alone, white where it covers.
        return [(a << 24) | 0xFFFFFF if a else 0 for _r, _g, _b, a in pixels]
    return [(a << 24) | (r << 16) | (g << 8) | b for r, g, b, a in pixels]


def table(name, values):
    lines = [f"static {name}: [u32; {len(values)}] = ["]
    for start in range(0, len(values), PER_LINE):
        lines.append("    " + " ".join(f"0x{v:08x}," for v in values[start:start + PER_LINE]))
    lines.append("];")
    return "\n".join(lines)


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def drawings(folder):
    """The icons of a folder, and by name the drawings for one size alone."""
    found = sorted(p for p in folder.iterdir() if p.suffix in (".svg", ".png")) if folder.is_dir() else []
    small = {}
    for path in found:
        if "@" in path.stem:
            name, size = path.stem.split("@")
            variants = small.setdefault(name, {})
            if int(size) in variants:
                sys.exit(f"two drawings for {name} at {size} pixels")
            variants[int(size)] = path
    return [p for p in found if "@" not in p.stem], small


def image_set(name, images):
    """The pixel tables of one icon and its entry in `ICONS`."""
    tables, entries = [], []
    for image in images:
        constant = f"{name.upper().replace('-', '_').replace('.', '_')}_{image.width}X{image.height}"
        tables.append(table(constant, words(image, name.startswith("tint-"))))
        entries.append(f"Image {{ width: {image.width}, height: {image.height}, pixels: &{constant} }}")
    return tables, f'ImageSet {{ name: "{name}", images: &[{", ".join(entries)}] }}'


def sizes_of(text):
    sizes = sorted({int(size) for size in text.split(",")})
    if not all(0 < size <= 1024 for size in sizes):
        sys.exit(f"sizes are 1 to 1024 pixels, not {text}")
    return sizes


def main():
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    folder, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    usual = sizes_of(sys.argv[3])
    rules = [(prefix, sizes_of(sizes)) for prefix, sizes in (rule.split("=") for rule in sys.argv[4:])]
    icons, small = drawings(folder)
    if not icons:
        sys.exit(f"no SVG or PNG in {folder}")
    names = [p.stem for p in icons]
    if len(set(names)) != len(names) or small.keys() - set(names):
        sys.exit("need one SVG or PNG per name, also beside a drawing for one size")
    order = " ".join([folder.as_posix(), out.as_posix(), *sys.argv[3:]])
    header = [f"//! Generated by `tools/icons.py {order}`; do not edit by hand."]
    sets, tables = [], []
    for path in icons:
        sizes = next((s for prefix, s in rules if path.stem.startswith(prefix)), usual)
        own = small.get(path.stem, {})
        if own.keys() - set(sizes):
            sys.exit(f"{path.stem}: a drawing for a size that is not used")
        header.append(f"//! {path.name}: {', '.join(map(str, sizes))} px, sha256 {sha256(path)}")
        for drawing in (own[size] for size in sorted(own)):
            header.append(f"//! {drawing.name}: sha256 {sha256(drawing)}")
        images = render_sizes(path, sizes, own)
        pixels, entry = image_set(path.stem, images)
        tables += pixels
        sets.append(entry)
    body = "\n".join(header) + "\nuse osaiku_ui::image::{Image, ImageSet};\n\n"
    body += f"pub static ICONS: [ImageSet; {len(sets)}] = [{', '.join(sets)}];\n\n"
    body += "\n\n".join(tables) + "\n"
    out.write_text(body, encoding="utf-8", newline="\n")
    if shutil.which("rustfmt"):
        subprocess.run(["rustfmt", "--edition", "2021", str(out)], check=True)
    print(f"wrote {out} ({len(sets)} icons)")


if __name__ == "__main__":
    main()
