"""Export each FYBY mark for web controls and native launchers. Run with Pillow, NumPy and SciPy."""
from pathlib import Path

import numpy as np
from PIL import Image
from scipy.ndimage import gaussian_filter


ROOT = Path(__file__).resolve().parents[1]
PACKS = ROOT / "design/icon-packs"
BRAND = ROOT / "src/assets/brand"
NATIVE = ROOT / "src-tauri/icons"
LUMA = np.array([.2126, .7152, .0722])


def linearize(rgb):
    return np.where(rgb <= .04045, rgb / 12.92, ((rgb + .055) / 1.055) ** 2.4)


def encode(rgb):
    return np.where(rgb <= .0031308, 12.92 * rgb, 1.055 * rgb ** (1 / 2.4) - .055)


def resize_plane(plane, size, method=Image.Resampling.LANCZOS):
    image = Image.fromarray(plane.astype(np.float32))
    return np.asarray(image.resize(size, method), dtype=float)


def optical_size(rgb, alpha, width):
    size = (width, round(width * alpha.shape[0] / alpha.shape[1]))
    # Lift existing highlights just enough for inlays, print cuts and threads
    # to remain distinct after resampling. The transparent gaps stay clear.
    strength = min(1, (32 / width) ** .7)
    select = np.clip((rgb @ LUMA - .04) / .3, 0, 1)
    lift = 1 + .24 * strength * select * (1 - rgb.max(axis=2))
    premultiplied = rgb * (alpha * lift)[:, :, None]
    coverage = resize_plane(alpha, size, Image.Resampling.BOX)
    sampled_alpha = resize_plane(alpha, size)
    color = np.stack([resize_plane(channel, size) for channel in premultiplied.transpose(2, 0, 1)], axis=2)
    color = np.clip(color / np.maximum(sampled_alpha[:, :, None], .001), 0, 1)

    # Lanczos can introduce faint alpha lobes outside the silhouette.
    # Limit its edge treatment to pixels actually touched by the master.
    a = np.where(coverage == 0, 0, np.clip(sampled_alpha, 0, 1))
    a = np.where(coverage == 1, 1, a)
    y = color @ LUMA
    local = gaussian_filter(y * a, .78) / np.maximum(gaussian_filter(a, .78), .001)
    gain = 1 + .36 * strength * a * np.clip((y - local) / (y + .012), -.6, .65)
    rgb_out = encode(np.clip(color * gain[:, :, None], 0, 1))
    result = np.rint(np.dstack([rgb_out, a]) * 255).astype(np.uint8)
    result[result[:, :, 3] == 0, :3] = 0
    return Image.fromarray(result)


def small_master(master, size):
    """Reserve at least one clear pixel between the leaves on small launchers."""
    if size > 32:
        return master
    alpha = np.asarray(master.getchannel("A"))
    rows = np.flatnonzero((alpha > 127).any(axis=1))
    leaves = np.split(rows, np.where(np.diff(rows) > 1)[0] + 1)
    if len(leaves) != 3:
        raise ValueError("Expected three detached FYBY leaves")
    gap = round(1.3 * master.height / size)
    extent = rows[-1] + 1 - rows[0]
    scale = (extent - 2 * gap) / sum(len(leaf) for leaf in leaves)
    staged = Image.new("RGBA", master.size)
    y = int(rows[0])
    for leaf in leaves:
        strip = master.crop((0, int(leaf[0]), master.width, int(leaf[-1]) + 1))
        strip = strip.resize((strip.width, round(strip.height * scale)), Image.Resampling.LANCZOS)
        staged.alpha_composite(strip, (0, y))
        y += strip.height + gap
    return staged


def render(master, size):
    rgba = np.asarray(small_master(master, size), dtype=float) / 255
    return optical_size(linearize(rgba[:, :, :3]), rgba[:, :, 3], size)


def save_ico(path, frames, sizes):
    images = [frames[size] for size in sizes]
    images[-1].save(path, sizes=[(s, s) for s in sizes], append_images=images[:-1])


def build_pack(pack):
    default = pack.name == "08-plush-kashan"
    master = Image.open(pack / ("masters" if default else "artwork") / "app-mark.png").convert("RGBA")
    # The fine Toranj floral guard resolves into noise at toolbar scale.
    # Its compact study keeps the woven rosette, with wider petrol and madder fields.
    compact_path = pack / "optical/app-mark.png"
    compact = Image.open(compact_path).convert("RGBA") if compact_path.exists() else master
    optical = BRAND / pack.name
    optical.mkdir(exist_ok=True)
    artwork = pack / "artwork" if default else ROOT / "src/assets/artwork" / pack.name
    for width in (32, 56, 160):
        render(compact if width <= 96 else master, width).save(optical / f"{width}.webp", lossless=True, method=6)
    render(compact, 96).save(pack / "ui/app-mark.webp", lossless=True, method=6)
    master.save(artwork / "app-mark.webp", quality=92, method=6, alpha_quality=100)

    # Portable pack exports and the installed default share the same optical frame.
    frames = {size: render(compact if size <= 96 else master, size) for size in (16, 24, 32, 48, 64, 128, 256, 512)}
    launcher = pack / "launcher"
    native_pngs = {"32x32.png": 32, "128x128.png": 128, "128x128@2x.png": 256, "icon.png": 512}
    for destination in (launcher, NATIVE) if default else (launcher,):
        for name, size in native_pngs.items():
            frames[size].save(destination / name, compress_level=9)
        save_ico(destination / "icon.ico", frames, (16, 24, 32, 48, 64, 128, 256))
    if default:
        save_ico(ROOT / "public/favicon.ico", frames, (16, 24, 32, 48))
        master.resize((1024, 1024), Image.Resampling.LANCZOS).save(NATIVE / "icon.icns", append_images=list(frames.values()))


if __name__ == "__main__":
    for pack_dir in sorted(PACKS.glob("[0-9][0-9]-*")):
        build_pack(pack_dir)
    plain = Image.open(BRAND / "fyby-plain-logo.png").convert("RGBA")
    (BRAND / "plain").mkdir(exist_ok=True)
    for width in (32, 56, 96, 160):
        render(plain, width).save(BRAND / "plain" / f"{width}.webp", lossless=True, method=6)
