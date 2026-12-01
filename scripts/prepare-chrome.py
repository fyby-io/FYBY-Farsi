"""Prepare ultra-dark, calm, zero-shimmer PVD black-chrome surfaces.

Generates matte-obsidian dark chrome plates with ultra-fine sub-pixel satin grain,
a subtle quiet vertical tonal crown, and a precision machined chamfer lip — with zero
diagonal light shimmers or bright hotspots so overlaid typography remains effortless.

Outputs in src/assets/materials/:
- black-chrome.webp         (288x768 portrait dark PVD obsidian sidebar surface)
- black-chrome-swatch.webp  (320x112 Material Studio dark horizontal swatch)
- light-chrome.webp         (288x768 portrait satin pearl-silver sidebar surface)
- light-chrome-swatch.webp  (320x112 Material Studio light horizontal swatch)

Run with Python, NumPy, SciPy, and Pillow with WebP support.
"""
from pathlib import Path

import numpy as np
from PIL import Image
from scipy.ndimage import gaussian_filter

OUT = Path(__file__).resolve().parents[1] / "src/assets/materials"


def to_srgb(linear: np.ndarray) -> np.ndarray:
    lin = np.maximum(0.0, linear)
    return np.where(lin <= 0.0031308, 12.92 * lin, 1.055 * np.power(lin, 1.0 / 2.4) - 0.055)


def render_black_chrome(w: int, h: int, corner_radius: float, seed: int) -> np.ndarray:
    """Ultra-dark PVD black chrome: quiet volcanic obsidian with precision bevel lip."""
    y, x = np.mgrid[:h, :w]
    u = (x + 0.5) / w
    v = (y + 0.5) / h
    xy = np.stack((u * 2.0 - 1.0, 1.0 - v * 2.0), -1)
    half = np.array([w, h], dtype=float) * 0.5
    p = xy * half
    r = min(corner_radius, half[0] * 0.22, half[1] * 0.22)

    def distance(pos):
        q = np.abs(pos) - half + r
        return r - np.linalg.norm(np.maximum(q, 0.0), axis=-1) - np.minimum(np.max(q, axis=-1), 0.0)

    d = distance(p)
    inward = np.stack((distance(p + [0.5, 0.0]) - d, distance(p + [0.0, 0.5]) - d), -1) * 2.0
    t_outer = np.clip(d / 3.8, 0.0, 1.0)
    rim = (1.0 - t_outer * t_outer * (3.0 - 2.0 * t_outer))[..., None]
    t_chamfer = np.clip((d - 0.6) / 2.2, 0.0, 1.0)
    chamfer = ((1.0 - t_chamfer) * np.clip(d / 0.8, 0.0, 1.0))[..., None]

    # Whisper-fine non-distracting PVD anodized horizontal hairline brushing
    rng = np.random.default_rng(seed)
    raw = rng.normal(0.0, 1.0, size=(h, w))
    micro_bead = gaussian_filter(raw, 0.45)
    hairline_brush = gaussian_filter(rng.normal(0.0, 1.0, size=(h, w)), sigma=(0.35, 16.0))
    micro = (0.55 * micro_bead + 0.45 * hairline_brush)[..., None]

    # Very dark, calm vertical satin falloff (piano-obsidian core, ZERO light bands or shimmer)
    # Top sits around sRGB ~10-11, body settles around sRGB ~6-7, bottom around sRGB ~4-5.
    vertical_crown = (1.0 - v)[..., None]
    horizontal_crown = (1.0 - 0.32 * (xy[..., 0] ** 2))[..., None]
    base_level = (0.0011 + 0.0017 * (vertical_crown ** 1.40) * horizontal_crown) * (1.0 + 0.055 * micro)

    # Subtle neutral-graphite PVD tint (achromatic volcanic obsidian)
    base_tint = np.array([0.96, 0.99, 1.04])
    face = base_level * base_tint

    # Razor-thin precision machined chamfer highlight along the outer top-left bevel ONLY
    lip_dir = np.clip((-inward[..., 0] * 0.55 + inward[..., 1] * 0.84), 0.0, 1.0)[..., None]
    lip_shadow = np.clip((inward[..., 0] * 0.55 - inward[..., 1] * 0.84), 0.0, 1.0)[..., None]
    lip_glint = chamfer * (0.010 + 0.042 * lip_dir) * np.array([0.92, 0.95, 1.00])

    radiance = face * (1.0 - 0.55 * rim * lip_shadow) + lip_glint
    srgb = np.clip(to_srgb(radiance), 0.0, 1.0)
    return srgb


def render_light_chrome(w: int, h: int, corner_radius: float, seed: int) -> np.ndarray:
    """Ultra-light satin pearl-silver chrome: calm airy metal with precision chamfer lip."""
    y, x = np.mgrid[:h, :w]
    u = (x + 0.5) / w
    v = (y + 0.5) / h
    xy = np.stack((u * 2.0 - 1.0, 1.0 - v * 2.0), -1)
    half = np.array([w, h], dtype=float) * 0.5
    p = xy * half
    r = min(corner_radius, half[0] * 0.22, half[1] * 0.22)

    def distance(pos):
        q = np.abs(pos) - half + r
        return r - np.linalg.norm(np.maximum(q, 0.0), axis=-1) - np.minimum(np.max(q, axis=-1), 0.0)

    d = distance(p)
    inward = np.stack((distance(p + [0.5, 0.0]) - d, distance(p + [0.0, 0.5]) - d), -1) * 2.0
    t_outer = np.clip(d / 3.8, 0.0, 1.0)
    rim = (1.0 - t_outer * t_outer * (3.0 - 2.0 * t_outer))[..., None]
    t_chamfer = np.clip((d - 0.6) / 2.2, 0.0, 1.0)
    chamfer = ((1.0 - t_chamfer) * np.clip(d / 0.8, 0.0, 1.0))[..., None]

    # Whisper-fine brushed satin silver micro-grain (ZERO diagonal shimmer streaks)
    rng = np.random.default_rng(seed)
    micro_bead = gaussian_filter(rng.normal(0.0, 1.0, size=(h, w)), 0.45)
    hairline_brush = gaussian_filter(rng.normal(0.0, 1.0, size=(h, w)), sigma=(0.35, 16.0))
    micro = (0.50 * micro_bead + 0.50 * hairline_brush)[..., None]

    # Airy vertical satin falloff: top ~sRGB 247, mid ~240, bottom ~231
    vertical_crown = (1.0 - v)[..., None]
    horizontal_crown = (1.0 - 0.14 * (xy[..., 0] ** 2))[..., None]
    base_level = (0.815 + 0.125 * (vertical_crown ** 1.15) * horizontal_crown) * (1.0 + 0.008 * micro)
    base_tint = np.array([0.985, 0.992, 1.006])
    face = base_level * base_tint

    # Crisp machined outer bevel: pure silver-white top-left, gentle pewter bottom-right
    lip_dir = np.clip((-inward[..., 0] * 0.55 + inward[..., 1] * 0.84), 0.0, 1.0)[..., None]
    lip_shadow = np.clip((inward[..., 0] * 0.55 - inward[..., 1] * 0.84), 0.0, 1.0)[..., None]

    radiance = face * (1.0 - 0.12 * rim * lip_shadow) + chamfer * (0.045 + 0.10 * lip_dir)
    return np.clip(to_srgb(np.clip(radiance, 0.0, 1.0)), 0.0, 1.0)


if __name__ == "__main__":
    portrait = render_black_chrome(288, 768, corner_radius=14.0, seed=101)
    Image.fromarray(np.rint(portrait * 255).astype("uint8")).save(
        OUT / "black-chrome.webp", lossless=True, method=6
    )

    swatch = render_black_chrome(320, 112, corner_radius=8.0, seed=202)
    Image.fromarray(np.rint(swatch * 255).astype("uint8")).save(
        OUT / "black-chrome-swatch.webp", lossless=True, method=6
    )

    portrait_l = render_light_chrome(288, 768, corner_radius=14.0, seed=303)
    Image.fromarray(np.rint(portrait_l * 255).astype("uint8")).save(
        OUT / "light-chrome.webp", lossless=True, method=6
    )

    swatch_l = render_light_chrome(320, 112, corner_radius=8.0, seed=404)
    Image.fromarray(np.rint(swatch_l * 255).astype("uint8")).save(
        OUT / "light-chrome-swatch.webp", lossless=True, method=6
    )
    print("Baked dark & light zero-shimmer chrome surfaces and swatches.")
