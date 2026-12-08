"""Convert raw RGBA frames dumped by a renderer into PNGs."""

import pathlib
import sys

from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parents[1]
SRC = ROOT / "target" / "webcheck"
W, H = 1080, 2400

count = 0
for raw in sorted(SRC.glob("*.rgba")):
    data = raw.read_bytes()
    if len(data) != W * H * 4:
        print(f"skip {raw.name}: {len(data)} bytes")
        continue
    img = Image.frombytes("RGBA", (W, H), data).convert("RGB")
    out = raw.with_suffix(".png")
    img.save(out)
    count += 1
    print(f"{out.name} {img.size}")

sys.exit(0 if count else 1)
