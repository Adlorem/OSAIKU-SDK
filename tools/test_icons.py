"""Run with python tools/test_icons.py. Uses the same Pillow dependency as icons.py."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import icons


class Icons(unittest.TestCase):
    def test_select_a_variant_before_choosing_the_renderer(self):
        png, svg = Path("a.png"), Path("a@20.svg")
        with patch.object(icons, "resvg", return_value="renderer") as tool, \
                patch.object(icons, "svg_image", return_value="vector") as vector, \
                patch.object(icons, "png_images", return_value=["bitmap"]) as bitmap:
            self.assertEqual(icons.render_sizes(png, [16, 20], {20: svg}), ["bitmap", "vector"])
            self.assertEqual(vector.call_args.args[:3], ("renderer", svg, 20))
            bitmap.assert_called_once_with(png, [16])
            tool.assert_called_once()
            tool.reset_mock()
            self.assertEqual(icons.render_sizes(svg, [16], {16: png}), ["bitmap"])
            tool.assert_not_called()

    def test_two_drawings_for_one_size_are_ambiguous(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for name in ("a.png", "a@20.png", "a@20.svg"):
                (root / name).touch()
            with self.assertRaises(SystemExit):
                icons.drawings(root)


if __name__ == "__main__":
    unittest.main()
