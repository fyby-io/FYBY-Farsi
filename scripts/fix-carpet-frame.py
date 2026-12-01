"""Restore missing dark floral background fill and eroded dark bead outlines in frame.webp.

Fixes two alpha-mask cutout defects visible on Cream Carpet (light theme) while preserving
exact Black Carpet fidelity:
1. Lower floral corner ornaments (BL & BR, y >= 1150): fills enclosed interior transparent
   cavities and pinholes with grain-matched dark carpet velvet composited cleanly beneath the
   original antialiased petal and stem edges.
2. Side-rail beaded swag chains (all four corners: TL, TR, BL, BR): restores the eroded
   alpha silhouette around each golden bead using the exact radial falloff measured on the
   intact beads (full opacity to 2.25 px from bead core, smooth antialiasing to 4.10 px)
   and warms any WebP-quantized cool/zeroed rim pixels to the measured dark embroidered
   outline tone.

Usage:
    python scripts/fix-carpet-frame.py                # patches src/assets/carpet/frame.webp in place
    python scripts/fix-carpet-frame.py --out out.webp # writes preview without modifying source
"""
from __future__ import annotations

import argparse
from pathlib import Path

import numpy as np
from PIL import Image
from scipy.ndimage import binary_dilation, distance_transform_edt, gaussian_filter, label

FRAME_PATH = Path(__file__).resolve().parents[1] / "src/assets/carpet/frame.webp"


def restore_lower_floral_holes(arr: np.ndarray) -> tuple[np.ndarray, int]:
    """Fill all enclosed transparent holes inside the lower floral corner ornaments (BL & BR)."""
    out = arr.copy()
    h, w = out.shape[:2]
    alpha = out[:, :, 3]

    # Identify all transparent connected components not connected to the central canvas
    lbl, n = label(alpha < 128)
    center_lbl = int(lbl[h // 2, w // 2])

    hole_mask = np.zeros((h, w), dtype=bool)
    filled_count = 0
    for cid in range(1, n + 1):
        if cid == center_lbl:
            continue
        comp = lbl == cid
        ys, _xs = np.where(comp)
        # Only fill enclosed cavities inside the lower floral ornaments (y >= 1150).
        # The 8 intentional open air pockets inside the side-rail beaded swag loops sit at y < 1050.
        if ys.min() >= 1150:
            hole_mask |= comp
            filled_count += 1

    if not hole_mask.any():
        return out, 0

    # Include the 2 px antialiased fringe hugging each enclosed hole so there is zero seam ring
    fringe_zone = binary_dilation(hole_mask, iterations=2) & (alpha < 255)
    fill_zone = hole_mask | fringe_zone

    # Natural dark carpet velvet matching the adjacent intact dark interior above the arch
    rng = np.random.default_rng(77)
    wool_grain = gaussian_filter(rng.normal(0.0, 1.0, size=(h, w)), sigma=1.15)
    velvet = np.empty((h, w, 3), dtype=float)
    velvet[:, :, 0] = np.clip(16.5 + 3.2 * wool_grain, 8.0, 28.0)
    velvet[:, :, 1] = np.clip(11.0 + 1.8 * wool_grain, 5.0, 18.0)
    velvet[:, :, 2] = np.clip(8.2 + 1.4 * wool_grain, 3.0, 15.0)

    a_f = (alpha[fill_zone].astype(float) / 255.0)[:, None]
    orig_rgb = out[fill_zone, :3].astype(float)
    # Composite existing antialiased flower/stem pixels cleanly over the restored dark velvet
    blended = orig_rgb * a_f + velvet[fill_zone] * (1.0 - a_f)
    out[fill_zone, :3] = np.uint8(np.clip(np.rint(blended), 0, 255))
    out[fill_zone, 3] = 255
    return out, filled_count


def restore_beaded_chain_edges(arr: np.ndarray) -> tuple[np.ndarray, int]:
    """Restore full dark embroidered outlines around eroded beads on all 4 side-rail swag chains."""
    out = arr.copy()
    h, w = out.shape[:2]

    # Exact bounding boxes covering the side-rail beaded swag loops on all 4 corners:
    # (x0, y0, x1, y1) — excludes side rail border (x < 135 / x > w - 135) while covering
    # the entire outer and inner beaded loops and their join into each finial.
    swag_boxes = [
        (134, 345, 315, 605),          # TL
        (w - 315, 345, w - 134, 605),  # TR
        (134, h - 605, 315, h - 345),  # BL
        (w - 315, h - 605, w - 134, h - 345),  # BR
    ]

    # Measured exact intact bead rim color and alpha ramp (from intact TL outer chain)
    rim_rgb = np.array([21.0, 10.5, 5.5])
    r_full = 2.25
    r_zero = 4.10
    total_pixels_repaired = 0

    for x0, y0, x1, y1 in swag_boxes:
        patch = out[y0:y1, x0:x1]
        rgb = patch[:, :, :3].astype(float)
        alpha = patch[:, :, 3].astype(float)

        # Detect warm golden bead cores (present in raw RGB even where alpha was eroded),
        # keeping only individual bead-sized components (<= 55 px) so nearby floral scrolls
        # and finials are never falsely dilated.
        raw_core = (
            (rgb[:, :, 0] > 72.0)
            & (rgb[:, :, 0] > rgb[:, :, 2] + 8.0)
            & (alpha > 35.0)
        )
        c_lbl, c_n = label(raw_core)
        bead_core = np.zeros_like(raw_core)
        for cid in range(1, c_n + 1):
            comp = c_lbl == cid
            if 3 <= int(comp.sum()) <= 55:
                bead_core |= comp
        if not bead_core.any():
            continue

        dist = distance_transform_edt(~bead_core)
        # Smooth linear ramp matching the intact chain's measured alpha curve
        t = np.clip((dist - r_full) / (r_zero - r_full), 0.0, 1.0)
        target_alpha = np.rint(255.0 * (1.0 - t))

        # Only expand/strengthen alpha where existing alpha fell below the intact envelope
        needs_fix = target_alpha > alpha
        if not needs_fix.any():
            continue

        new_alpha = np.maximum(alpha, target_alpha)

        # Preserve intact warm bead/rim RGB; replace transparent/WebP-quantized rim pixels
        # (including any neutral gray padding stored under A < 40) with the warm dark rim tone.
        orig_weight = np.clip((alpha - 24.0) / 160.0, 0.0, 1.0)
        is_warm_dark_rim = (
            (alpha >= 24.0)
            & (rgb[:, :, 0] >= 12.0)
            & (rgb[:, :, 0] <= 55.0)
            & (rgb[:, :, 0] >= rgb[:, :, 2] + 3.0)
        )
        is_warm_bead_core = (alpha >= 60.0) & (rgb[:, :, 0] > 55.0) & (rgb[:, :, 0] > rgb[:, :, 2] + 8.0)
        trust_orig = np.where(
            is_warm_bead_core,
            1.0,
            np.where(is_warm_dark_rim, np.maximum(orig_weight, 0.65), orig_weight * 0.2),
        )

        repaired_rgb = rgb * trust_orig[:, :, None] + rim_rgb[None, None, :] * (1.0 - trust_orig[:, :, None])
        patch_out_rgb = np.where(needs_fix[:, :, None], repaired_rgb, rgb)

        patch[:, :, :3] = np.uint8(np.clip(np.rint(patch_out_rgb), 0, 255))
        patch[:, :, 3] = np.uint8(np.clip(np.rint(new_alpha), 0, 255))
        total_pixels_repaired += int(needs_fix.sum())

    return out, total_pixels_repaired


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=FRAME_PATH, help="Output WebP/PNG path")
    args = parser.parse_args()

    im = Image.open(FRAME_PATH).convert("RGBA")
    arr = np.asarray(im)

    arr, holes_filled = restore_lower_floral_holes(arr)
    arr, bead_px_fixed = restore_beaded_chain_edges(arr)

    out_im = Image.fromarray(arr, mode="RGBA")
    if args.out.suffix.lower() == ".webp":
        # Preserve lossless alpha edges while keeping photographic RGB compact (~400 KB)
        out_im.save(args.out, quality=94, alpha_quality=100, method=6)
    else:
        out_im.save(args.out)

    print(f"Saved {args.out} ({out_im.size}): filled {holes_filled} lower floral holes, repaired {bead_px_fixed} bead-edge pixels.")


if __name__ == "__main__":
    main()
