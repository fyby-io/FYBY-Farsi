"""Bake the FYBY Gabbeh relief and its two neutral-pointer WebGL fallbacks.

Run with Python, NumPy, SciPy and Pillow (with WebP support). The only input
is the tracked Gabbeh photograph. The BRDF below matches wool.frag.
"""
from pathlib import Path

import numpy as np
from PIL import Image
from scipy.ndimage import gaussian_filter


ASSETS = Path(__file__).resolve().parents[1] / "src/assets/carpet"


def normalize(vector):
    return vector / np.linalg.norm(vector, axis=-1, keepdims=True)


def blur(field, sigma):
    return gaussian_filter(field, sigma, mode="wrap")


def save_tile(name, field):
    pixels = np.uint8(np.rint(np.clip(field, 0, 1) * 255))
    Image.fromarray(pixels).save(ASSETS / name, lossless=True, method=6)
    return pixels.astype(float) / 255


def derive_relief(photo):
    luminance = photo @ np.array([.2126, .7152, .0722])
    # Remove broad photographic exposure before estimating local slopes.
    warp = blur(np.log1p(luminance * 255), .85)
    height = warp - blur(warp, 6.5)
    dx = (np.roll(height, -1, 1) - np.roll(height, 1, 1)) / 2
    dy = (np.roll(height, -1, 0) - np.roll(height, 1, 0)) / 2
    slope_unit = np.percentile(np.hypot(dx, dy), 97)

    # Local structure tensor: its minor eigenvector follows the thread.
    xx, yy, xy = (blur(v, 3.8) for v in [dx * dx, dy * dy, dx * dy])
    angle = .5 * np.arctan2(2 * xy, xx - yy) + np.pi / 2
    coherence = np.hypot(xx - yy, 2 * xy) / (xx + yy + 1e-8)
    tangent_y = np.sin(angle) * np.where(np.cos(angle) >= 0, 1, -1) * coherence
    return np.dstack([-dx / slope_unit, -dy / slope_unit, tangent_y]) * .5 + .5


def derive_albedo(photo):
    # Balance the broad exposure across the four source strips while keeping
    # the original knot positions, local dye variations, and channel ratios.
    luminance = photo @ np.array([.2126, .7152, .0722])
    density = np.log1p(255 * luminance)
    broad = blur(density, 8)
    leveled = density + .35 * (density - broad) - .78 * (broad - broad.mean())
    gain = np.expm1(leveled) / np.maximum(1e-8, np.expm1(density))
    return photo * gain[:, :, None]


def bake(photo, chart, name, direction, lamp, fill, key, shine, black_level, exposure):
    slope = (chart[:, :, :2] * 2 - 1) * .93
    ny = chart[:, :, 2] * 2 - 1
    nx = np.sqrt(np.maximum(0, 1 - ny * ny))
    normal = normalize(np.dstack([slope, np.ones_like(nx)]))
    tangent = normalize(np.dstack([nx, ny, -(nx * slope[:, :, 0] + ny * slope[:, :, 1])]))
    light = normalize(np.array(direction))
    half_vector = normalize(light + np.array([0, 0, 1]))
    facing = np.maximum(0, normal @ light)
    sheen = np.maximum(0, 1 - (tangent @ half_vector) ** 2) ** 6
    fade = np.clip((facing - .02) / .68, 0, 1)
    lit_fiber = sheen * fade * fade * (3 - 2 * fade)
    linear = np.where(photo <= .04045, photo / 12.92, ((photo + .055) / 1.055) ** 2.4)
    radiance = linear * (np.array(fill) + key * facing[:, :, None] * lamp)
    radiance += shine * lit_fiber[:, :, None] * lamp
    # A soft toe keeps separation between the dark sides of neighbouring knots.
    shadow = radiance - black_level
    radiance = exposure * .5 * (shadow + np.sqrt(shadow * shadow + .0012 ** 2))
    radiance = np.maximum(0, radiance + [.00050, -.00003, -.00010])
    srgb = np.where(radiance <= .0031308, 12.92 * radiance, 1.055 * radiance ** (1 / 2.4) - .055)
    save_tile(name, srgb)


def bake_undyed(albedo, relief):
    # Match UNDYED_WOOL in wool.frag, retaining the same knot density and normals.
    density = albedo @ [.2126, .7152, .0722]
    yarn = .5 + .5 * np.clip(2 * np.log(np.maximum(density, .005) / .0863), -1, 1)
    low, high = np.array([.813, .753, .640]), np.array([.994, .971, .910])
    undyed = low + (high - low) * yarn[:, :, None]
    bake(undyed, relief, "gabbeh-ivory-natural.webp", [.52, -.40, .75], [1., .998, .99],
         [.90] * 3, .15, .001, black_level=0, exposure=1)
    bake(undyed, relief, "gabbeh-ivory-grazing.webp", [-.84, -.34, .39], [1., .96, .90],
         [.83] * 3, .32, .001, black_level=0, exposure=1)


if __name__ == "__main__":
    source = np.array(Image.open(ASSETS / "gabbeh-wool.webp").convert("RGB")) / 255
    # Bake from the quantized textures the GPU actually samples.
    albedo = save_tile("gabbeh-albedo.webp", derive_albedo(source))
    relief = save_tile("gabbeh-relief.webp", derive_relief(source))
    bake_undyed(albedo, relief)
    bake(albedo, relief, "gabbeh-natural.webp", [.52, -.40, .75], [1., .998, .99],
         [.28, .29, .31], .97, .0013, black_level=.00715, exposure=.77)
    bake(albedo, relief, "gabbeh-grazing.webp", [-.84, -.34, .39], [1., .96, .90],
         [.50, .52, .55], 1.39, .0034, black_level=.0041, exposure=.78)
