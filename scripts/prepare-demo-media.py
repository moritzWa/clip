#!/usr/bin/env python3
"""Crop reviewed desktop captures of the current native UI. Requires Pillow.

The VM display is 1024x768. Crops retain the app's native glass,
while excluding the VM menu bar, Dock and notifications. No UI is composited.
"""
import argparse
import pathlib
from PIL import Image

root = pathlib.Path(__file__).resolve().parent.parent
output = root / "docs/media"
output.mkdir(parents=True, exist_ok=True)
parser = argparse.ArgumentParser()
parser.add_argument("captures", type=pathlib.Path, help="Directory containing reviewed ocr.png, code.png, batch.png and zoom.png captures")
args = parser.parse_args()
captures = {
    "ocr.png": ("clipglass-ocr-search.png", (29, 56, 995, 688)),
    "zoom.png": ("clipglass-image-zoom.png", (50, 63, 974, 682)),
    "code.png": ("clipglass-code.png", (29, 56, 995, 688)),
    "batch.png": ("clipglass-batch.png", (29, 56, 995, 688)),
}
for source, (name, bounds) in captures.items():
    with Image.open(args.captures / source) as image:
        assert image.size == (1024, 768), image.size
        image.crop(bounds).save(output / name)
print(f"Prepared {len(captures)} synthetic VM screenshots in {output}")
