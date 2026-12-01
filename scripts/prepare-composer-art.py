"""Isolate the chain-stitched welt from the supplied 1170 × 317 composer reference."""
import argparse
from pathlib import Path
import numpy as np
from PIL import Image

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("reference", type=Path)
ref = Image.open(parser.parse_args().reference).convert("RGB")
if ref.size != (1170, 317):
    raise ValueError("Use the approved full-size composer reference")
out = Path(__file__).resolve().parents[1] / "src/assets/carpet"

# Bring honey-colored thread toward dusty coral. Protect the ivory glints and
# the red flowers. The thread's photographed luminance and fine relief remain.
rgb = np.array(ref, dtype=float)
r, g, b = rgb.transpose(2,0,1)
weight = ((r-b-13)/64).clip(0,1) * ((g-b)/40).clip(0,1) * ((255-b)/110).clip(0,1)
rgb[:,:,0] += 7 * weight
rgb[:,:,1] -= 11 * weight
rgb[:,:,2] += 6 * weight
ref = Image.fromarray(np.rint(rgb.clip(0,255)).astype("uint8"))


def rounded_distance(size, center, half_size, radius):
    y, x = np.mgrid[:size[1], :size[0]]
    q = np.abs(np.stack((x, y), -1) - center) - half_size + radius
    return np.linalg.norm(q.clip(0), axis=-1) + q.max(axis=-1).clip(max=0) - radius


# Keep photographed thread and its natural shadow around the full silhouette.
seam = ref.crop((24, 105, 1096, 224)).convert("RGBA")
dist = rounded_distance(seam.size, (535.5, 58.5), (528.5, 52), 31)
alpha = (9 - abs(dist)).clip(0, 1) * 255
seam.putalpha(Image.fromarray(alpha.astype("uint8")))
# Keep the four source bends and long runs of original stitches in the atlas.
atlas = Image.new("RGBA", (246,119))
for left, start, end in [(0,0,48),(48,446,596),(198,seam.width-48,seam.width)]:
    atlas.paste(seam.crop((start,0,end,seam.height)), (left,0))
atlas.save(out/"composer-stitch.webp", lossless=True, method=6)
ref.crop((364,108,520,117)).save(out/"thread-run.webp", quality=97)

# Lift one run off the black ground so its openings show the material below.
# Retain the photographed copper and glints, including their partial coverage.
run = np.asarray(ref.crop((364, 107, 520, 118)), dtype=float)
coverage = ((run[:, :, 0] - 17) / 80).clip(0, 1)
color = 8 + (run - 8) / np.maximum(coverage[:, :, None], 1 / 255)
thread = np.dstack((color.clip(0, 255), coverage * 255)).round().astype("uint8")
horizontal = Image.fromarray(thread)
horizontal.save(out/"stitch-horizontal.webp", lossless=True, method=6)
horizontal.transpose(Image.Transpose.ROTATE_270).save(out/"stitch-vertical.webp", lossless=True, method=6)

# Carry that same strand around four small bends for switches, keys and focus.
# The middle of the nine-slice is clear. CSS tiles the straight runs separately
# from the corners, so a long field and a small key retain the same stitch size.
y, x = np.mgrid[:120, :120]
qx = x - x.clip(26, 93)
qy = y - y.clip(26, 93)
radius = 19
distance = np.hypot(qx, qy) - radius
along = np.where(qx != 0, y, x)
corners = (qx != 0) & (qy != 0)
along[corners] = np.arctan2(qy[corners], qx[corners]) * radius
u = np.rint(along).astype(int) % horizontal.width
v = np.rint(distance + (horizontal.height - 1) / 2).astype(int)
frame = thread[v.clip(0, horizontal.height - 1), u].copy()
frame[(v < 0) | (v >= horizontal.height)] = 0
Image.fromarray(frame).save(out/"stitch-frame.webp", lossless=True, method=6)
angle = np.arctan2(y - 59.5, x - 59.5)
u = np.rint(angle * 55).astype(int) % horizontal.width
v = np.rint(np.hypot(y - 59.5, x - 59.5) - 55 + 5).astype(int)
ring = thread[v.clip(0, horizontal.height - 1), u].copy()
ring[(v < 0) | (v >= horizontal.height)] = 0
Image.fromarray(ring).save(out/"stitch-ring.webp", lossless=True, method=6)

# Map one strand continuously around a 42 × 22 CSS-pixel switch. A whole
# number of repeats meets at the top-left tangent. Render at 4× for high DPI.
y, x = np.mgrid[:88, :168] + 0.5
left, right, center_y, radius = 44, 124, 44, 40
straight = right - left
dx = x - np.clip(x, left, right)
dy = y - center_y
angle = np.arctan2(dy, dx)
along = np.where(dy < 0, x - left, straight + np.pi * radius + right - x)
along = np.where(x > right, straight + radius * (angle + np.pi / 2), along)
along = np.where(x < left, 2 * straight + np.pi * radius
                 + radius * ((angle - np.pi / 2) % (2 * np.pi)), along)
perimeter = 2 * straight + 2 * np.pi * radius
u = np.rint(along * round(perimeter / horizontal.width) * horizontal.width / perimeter).astype(int)
v = np.rint((np.hypot(dx, dy) - radius) * 1.35 + (horizontal.height - 1) / 2).astype(int)
capsule = thread[v.clip(0, horizontal.height - 1), u % horizontal.width].copy()
capsule[(v < 0) | (v >= horizontal.height)] = 0
Image.fromarray(capsule).save(out/"switch-welt.webp", lossless=True, method=6)

# One complete sequence between the scrolling stems of the lower floral guard.
ref.crop((173,281,954,317)).save(out/"floral-guard.webp", quality=96, method=6)
