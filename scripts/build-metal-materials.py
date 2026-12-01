"""Generate ultra-dark, precision-milled FYBY monogram metal tiles for Copper and Silver-inlaid Iron.

Both tiles faithfully recreate the interlocking half-drop 12-bar mirrored FYBY hourglass
monogram lattice (256x210 native pitch, rendered at 2x = 512x420 analytic SDFs and Lanczos
downsampled to 256x210 lossless WebP for 4x supersampling at 64x52.5 CSS px).

Design goals:
- Ultra-dark obsidian/forged-iron base plates matching PVD black chrome poise.
- Zero shimmer, zero moving glare, zero distracting waves.
- Fine, jewel-like scale that stays dignified and calm behind overlaid sidebar typography.

Outputs in src/assets/materials/:
- damascened-copper-bake.webp        (256x210 dark obsidian + burnished copper tile)
- silver-inlay-bake.webp             (256x210 dark forged iron + hairline silver tile)
- damascened-copper-light-bake.webp  (256x210 ivory-champagne + light rose-copper tile)
- silver-inlay-light-bake.webp       (256x210 satin platinum + milled silver tile)

Run with Python, NumPy, SciPy, and Pillow with WebP support.
"""
from pathlib import Path

import numpy as np
from PIL import Image
from scipy.ndimage import gaussian_filter

ASSETS = Path(__file__).resolve().parents[1] / "src/assets/materials"


def to_srgb(linear: np.ndarray) -> np.ndarray:
    lin = np.maximum(0.0, linear)
    return np.where(lin <= 0.0031308, 12.92 * lin, 1.055 * (lin ** (1.0 / 2.4)) - 0.055)


def smoothstep(edge0: float, edge1: float, x: np.ndarray) -> np.ndarray:
    t = np.clip((x - edge0) / (edge1 - edge0), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def sd_convex_quad(
    px: np.ndarray,
    py: np.ndarray,
    x_inner: float,
    x_outer_top: float,
    x_outer_bot: float,
    y_top: float,
    y_bot: float,
) -> np.ndarray:
    """Exact signed distance (negative inside) to clockwise convex 4-gon in y-down coords."""
    verts = [
        (x_inner, y_top),
        (x_outer_top, y_top),
        (x_outer_bot, y_bot),
        (x_inner, y_bot),
    ]
    min_d2 = np.full_like(px, 1e9)
    max_s = np.full_like(px, -1e9)
    for i in range(4):
        ax, ay = verts[i]
        bx, by = verts[(i + 1) % 4]
        ex, ey = bx - ax, by - ay
        el2 = ex * ex + ey * ey
        el = np.sqrt(el2)
        wx, wy = px - ax, py - ay
        t = np.clip((wx * ex + wy * ey) / el2, 0.0, 1.0)
        dx, dy = wx - ex * t, wy - ey * t
        min_d2 = np.minimum(min_d2, dx * dx + dy * dy)
        nx, ny = ey / el, -ex / el
        max_s = np.maximum(max_s, wx * nx + wy * ny)
    return np.where(max_s < 0.0, -np.sqrt(min_d2), np.sqrt(min_d2))


def sd_rounded_trapezoid_bar(
    px: np.ndarray,
    py: np.ndarray,
    x_inner: float,
    x_outer_top: float,
    x_outer_bot: float,
    y_top: float,
    y_bot: float,
    r: float,
) -> np.ndarray:
    """Exact rounded-corner trapezoid bar (vertical inner edge, tapered outer edge)."""
    half_h = 0.5 * (y_bot - y_top)
    r = min(r, half_h * 0.92)
    ex = x_outer_bot - x_outer_top
    ey = y_bot - y_top
    el = np.hypot(ex, ey)
    cos_slope = ey / el
    slope = ex / ey
    x_in_s = x_inner + r
    y_t_s = y_top + r
    y_b_s = y_bot - r
    x_ot_base = x_outer_top - r / cos_slope
    x_ot_s = max(x_in_s + 0.25, x_ot_base + slope * (y_t_s - y_top))
    x_ob_s = max(x_in_s + 0.25, x_ot_base + slope * (y_b_s - y_top))
    return sd_convex_quad(px, py, x_in_s, x_ot_s, x_ob_s, y_t_s, y_b_s) - r


def eval_periodic_lattice(w: int, h: int, motif_fn):
    """Evaluate an interlocking half-drop brick lattice over a seamless periodic (w x h) tile."""
    ys, xs = np.mgrid[:h, :w]
    u = (xs + 0.5) / w
    v = (ys + 0.5) / h
    sites = [(0.25, 0.25), (0.75, 0.75)]
    best_d = np.full((h, w), 1e9, dtype=float)
    best_tier = np.zeros((h, w), dtype=float)
    best_ly = np.zeros((h, w), dtype=float)
    best_spine = np.full((h, w), 1e9, dtype=float)

    for sx, sy in sites:
        du = ((u - sx + 0.5) % 1.0) - 0.5
        dv = ((v - sy + 0.5) % 1.0) - 0.5
        px = du * w
        py = dv * h
        d, tier, ly, spine_d = motif_fn(px, py)
        closer = d < best_d
        best_d = np.where(closer, d, best_d)
        best_tier = np.where(closer, tier, best_tier)
        best_ly = np.where(closer, ly, best_ly)
        best_spine = np.minimum(best_spine, spine_d)

    return best_d, best_tier, best_ly, best_spine


def fine_grain(h: int, w: int, seed: int) -> np.ndarray:
    """Wrap-seamless ultra-fine matte metallic micro-grain."""
    rng = np.random.default_rng(seed)
    return gaussian_filter(rng.normal(0.0, 1.0, size=(h, w)), 0.55, mode="wrap")


def build_copper_monogram() -> None:
    """Ultra-dark obsidian plate inlaid with 3D-sculpted dark burnished-copper FYBY monograms.

    Exact 256x210 interlocking half-drop pitch (rendered 2x at 512x420 -> Lanczos 256x210):
    upper inverted wings sit in deeply smoked bronze-copper while lower chalices catch a
    restrained overhead burnished-copper gleam — moody, jewel-like, and calm behind UI text.
    """
    W, H = 512, 420
    S = 2.0  # 2x supersample of the 256x210 tile

    def copper_motif(px: np.ndarray, py: np.ndarray):
        ax = np.abs(px)
        ay = np.abs(py)
        spine_gap = 2.7 * S
        bar_h = 12.2 * S
        half_h = bar_h * 0.5
        row_step = 18.0 * S
        waist_c = 18.5 * S

        # 3 symmetrical bar tiers per half (measured directly from reference geometry):
        # outer bars sweep gracefully inward toward the waist with generous sculptural rounding.
        specs = [
            # (idx_from_outer, y_center_abs, x_outer_crown, x_outer_waist, radius)
            (0.0, waist_c + 2.0 * row_step, 49.0 * S, 42.5 * S, 4.3 * S),
            (1.0, waist_c + 1.0 * row_step, 37.0 * S, 30.0 * S, 4.9 * S),
            (2.0, waist_c + 0.0 * row_step, 19.6 * S, 16.0 * S, 5.4 * S),
        ]

        d_min = np.full_like(px, 1e9)
        tier_id = np.zeros_like(px)
        local_y = np.zeros_like(px)

        for idx, yc, x_crown, x_waist, rad in specs:
            # In |py| space, y_top = yc - half_h (closer to waist), y_bot = yc + half_h (closer to crown)
            yt = yc - half_h
            yb = yc + half_h
            d = sd_rounded_trapezoid_bar(ax, ay, spine_gap, x_waist, x_crown, yt, yb, rad)
            closer = d < d_min
            d_min = np.where(closer, d, d_min)
            # True top-to-bottom tier: 0,1,2 = upper wing; 3,4,5 = lower chalice
            signed_tier = np.where(py < 0.0, idx, 5.0 - idx)
            tier_id = np.where(closer, signed_tier, tier_id)
            local_y = np.where(closer, (py - np.where(py < 0.0, -yc, yc)) / half_h, local_y)

        # Subtle vertical recessed spine channel linking top & bottom wings (signature Image 1 detail)
        spine_half_w = 1.6 * S
        spine_half_h = (waist_c + 2.0 * row_step + half_h * 0.65)
        qx = np.maximum(ax - spine_half_w, 0.0)
        qy = np.maximum(ay - spine_half_h, 0.0)
        spine_d = np.hypot(qx, qy)
        return d_min, tier_id, local_y, spine_d

    d, tier, ly, spine_d = eval_periodic_lattice(W, H, copper_motif)

    # Sculpted 3D pillowed metallic bevel height field inside each petal
    depth = np.maximum(0.0, -d)
    bevel_w = 5.6 * S
    h_petal = smoothstep(0.0, bevel_w, depth) ** 0.58
    height = h_petal * (1.0 - 0.10 * np.clip(ly * ly, 0.0, 1.0))

    h_smooth = gaussian_filter(height, 1.15, mode="wrap")
    gx = (np.roll(h_smooth, -1, axis=1) - np.roll(h_smooth, 1, axis=1)) * 0.5
    gy = (np.roll(h_smooth, -1, axis=0) - np.roll(h_smooth, 1, axis=0)) * 0.5
    nx, ny, nz = -gx * 3.8, -gy * 3.8, np.ones_like(gx)
    inv_len = 1.0 / np.sqrt(nx * nx + ny * ny + nz * nz)
    nx, ny, nz = nx * inv_len, ny * inv_len, nz * inv_len

    # Dignified fixed overhead studio key light (zero moving shimmer)
    lx_dir, ly_dir, lz_dir = -0.14, -0.80, 0.58
    l_norm = np.sqrt(lx_dir**2 + ly_dir**2 + lz_dir**2)
    lx_dir, ly_dir, lz_dir = lx_dir / l_norm, ly_dir / l_norm, lz_dir / l_norm

    ndotl = np.maximum(0.0, nx * lx_dir + ny * ly_dir + nz * lz_dir)
    hx, hy, hz = lx_dir, ly_dir, lz_dir + 1.0
    h_norm = np.sqrt(hx * hx + hy * hy + hz * hz)
    ndoth = np.maximum(0.0, (nx * hx + ny * hy + nz * hz) / h_norm)

    # Ultra-dark obsidian-charcoal plate ground (~sRGB 4-5/255) for effortless text readability
    grain = fine_grain(H, W, seed=17)
    ground = np.empty((H, W, 3), dtype=float)
    ground[:, :, 0] = 0.0014 + 0.00014 * grain
    ground[:, :, 1] = 0.0012 + 0.00012 * grain
    ground[:, :, 2] = 0.0013 + 0.00013 * grain

    # Subtle embossed indentation shadow collar + recessed center spine + drop shadow beneath petals
    ao = 1.0 - 0.72 * np.exp(-np.maximum(0.0, d) / (5.0 * S))
    spine_groove = 1.0 - 0.58 * np.exp(-spine_d / (2.0 * S))
    d_shifted = np.roll(d, int(2.6 * S), axis=0)
    cast_shadow = 1.0 - 0.62 * (1.0 - smoothstep(-1.0 * S, 4.8 * S, d_shifted))
    ground *= (ao * spine_groove * cast_shadow)[:, :, None]

    # Signature 2-tone graduated dark copper (faithful to uploaded Image 1, deeply restrained):
    # Tiers 0,1,2 (upper wing): deeply smoked oxidized espresso-copper
    # Tiers 3,4,5 (lower chalice): quiet burnished copper catching muted overhead light
    tier_gain = np.select(
        [tier < 0.5, tier < 1.5, tier < 2.5, tier < 3.5, tier < 4.5],
        [0.14, 0.20, 0.28, 0.36, 0.54],
        default=0.82,
    )
    copper_base = np.array([0.032, 0.0090, 0.0030])
    copper_spec_col = np.array([0.115, 0.046, 0.017])

    bevel_edge = smoothstep(0.0, 1.8 * S, depth) * (1.0 - smoothstep(1.8 * S, 5.4 * S, depth))
    top_rim = bevel_edge * np.clip(-ny * 0.92 + 0.22, 0.0, 1.0)

    diffuse_term = (0.22 + 0.78 * ndotl) * tier_gain
    spec_term = (ndoth ** 28.0) * (0.22 + 0.78 * tier_gain)
    rim_term = top_rim * (0.14 + 0.40 * tier_gain)

    petal_lin = (
        copper_base[None, None, :] * diffuse_term[:, :, None]
        + copper_spec_col[None, None, :] * (spec_term * 0.44 + rim_term * 0.38)[:, :, None]
    )
    under_shade = 1.0 - 0.58 * bevel_edge * np.clip(ny, 0.0, 1.0)
    petal_lin *= under_shade[:, :, None]

    mask = 1.0 - smoothstep(-0.7, 0.7, d)
    lin = ground * (1.0 - mask[:, :, None]) + petal_lin * mask[:, :, None]

    lin = lin / (1.0 + 0.25 * lin)
    srgb = np.clip(to_srgb(lin), 0.0, 1.0)

    img = Image.fromarray(np.uint8(np.rint(srgb * 255.0))).resize((W // 2, H // 2), Image.Resampling.LANCZOS)
    img.save(ASSETS / "damascened-copper-bake.webp", lossless=True, method=6)
    arr = np.asarray(img, dtype=float)
    print("Saved damascened-copper-bake.webp", img.size, "mean RGB:", arr.mean(axis=(0, 1)).round(1), "p99:", np.percentile(arr, 99, axis=(0, 1)).round(1))

    # --- Light Carpet Edition: Ultra-light champagne-ivory plate + delicate burnished rose-copper ---
    ground_l = np.empty((H, W, 3), dtype=float)
    ground_l[:, :, 0] = 0.922 + 0.008 * grain
    ground_l[:, :, 1] = 0.874 + 0.008 * grain
    ground_l[:, :, 2] = 0.808 + 0.007 * grain

    ao_l = 1.0 - 0.11 * np.exp(-np.maximum(0.0, d) / (4.6 * S))
    spine_l = 1.0 - 0.065 * np.exp(-spine_d / (2.0 * S))
    cast_l = 1.0 - 0.085 * (1.0 - smoothstep(-1.0 * S, 4.4 * S, d_shifted))
    ground_l *= (ao_l * spine_l * cast_l)[:, :, None]

    # Delicate 2-tone light copper graduation (upper wings airy champagne-copper, lower bars warm rose-copper)
    tier_depth = np.select(
        [tier < 0.5, tier < 1.5, tier < 2.5, tier < 3.5, tier < 4.5],
        [0.24, 0.34, 0.44, 0.56, 0.74],
        default=0.96,
    )
    champagne_base = np.array([0.895, 0.828, 0.748])
    rose_copper_tone = np.array([0.650, 0.430, 0.295])
    petal_tint = champagne_base[None, None, :] * (1.0 - 0.52 * tier_depth[:, :, None]) + rose_copper_tone[None, None, :] * (0.52 * tier_depth[:, :, None])

    # Crisp soft overhead bevel catchlight + gentle warm underside contour
    light_shade = 0.88 + 0.14 * ndotl
    spec_l = (ndoth ** 24.0) * 0.14 + top_rim * 0.12
    under_l = 1.0 - 0.20 * bevel_edge * np.clip(ny, 0.0, 1.0)
    petal_l = (petal_tint * light_shade[:, :, None] + np.array([0.99, 0.96, 0.92])[None, None, :] * spec_l[:, :, None]) * under_l[:, :, None]

    lin_l = np.clip(ground_l * (1.0 - mask[:, :, None]) + petal_l * mask[:, :, None], 0.0, 1.0)
    srgb_l = np.clip(to_srgb(lin_l), 0.0, 1.0)
    img_l = Image.fromarray(np.uint8(np.rint(srgb_l * 255.0))).resize((W // 2, H // 2), Image.Resampling.LANCZOS)
    img_l.save(ASSETS / "damascened-copper-light-bake.webp", lossless=True, method=6)
    arr_l = np.asarray(img_l, dtype=float)
    print("Saved damascened-copper-light-bake.webp", img_l.size, "mean RGB:", arr_l.mean(axis=(0, 1)).round(1), "p01:", np.percentile(arr_l, 1, axis=(0, 1)).round(1))


def build_silver_monogram() -> None:
    """Ultra-dark forged stealth iron inlaid with razor-fine silver-bevel FYBY monograms.

    Exact 256x210 interlocking half-drop pitch (rendered 2x at 512x420 -> Lanczos 256x210),
    faithfully recreating uploaded Image 2: sharp geometric trapezoidal bars in tone-on-tone
    obsidian iron edged with hairline cool sterling-silver chamfers.
    """
    W, H = 512, 420
    S = 2.0

    def silver_motif(px: np.ndarray, py: np.ndarray):
        ax = np.abs(px)
        ay = np.abs(py)
        spine_gap = 2.5 * S
        bar_h = 12.2 * S
        half_h = bar_h * 0.5
        row_step = 18.0 * S
        waist_c = 17.8 * S
        corner_r = 2.0 * S

        # Continuous razor-clean diagonal outer silhouette (exact measured ratio from Image 2)
        y_min = waist_c - half_h
        y_max = waist_c + 2.0 * row_step + half_h
        x_waist = 16.8 * S
        x_wide = 49.5 * S

        def outer_x(abs_y: float) -> float:
            t = (abs_y - y_min) / (y_max - y_min)
            return x_waist + (x_wide - x_waist) * t

        d_min = np.full_like(px, 1e9)
        tier_id = np.zeros_like(px)
        local_y = np.zeros_like(px)

        row_centers = [
            (0.0, waist_c + 2.0 * row_step),
            (1.0, waist_c + 1.0 * row_step),
            (2.0, waist_c + 0.0 * row_step),
        ]

        for idx, yc in row_centers:
            yt = yc - half_h
            yb = yc + half_h
            d = sd_rounded_trapezoid_bar(ax, ay, spine_gap, outer_x(yt), outer_x(yb), yt, yb, corner_r)
            closer = d < d_min
            d_min = np.where(closer, d, d_min)
            signed_tier = np.where(py < 0.0, idx, 5.0 - idx)
            tier_id = np.where(closer, signed_tier, tier_id)
            local_y = np.where(closer, (ay - yc) / half_h, local_y)

        return d_min, tier_id, local_y, np.full_like(px, 1e9)

    d, _tier, _ly, _spine = eval_periodic_lattice(W, H, silver_motif)

    # Sharp precision-milled chamfered plateau (flat ultra-dark crown + tight 2.5*S bevel)
    depth = np.maximum(0.0, -d)
    chamfer_w = 2.5 * S
    height = smoothstep(0.0, chamfer_w, depth) ** 0.72

    h_smooth = gaussian_filter(height, 0.70, mode="wrap")
    gx = (np.roll(h_smooth, -1, axis=1) - np.roll(h_smooth, 1, axis=1)) * 0.5
    gy = (np.roll(h_smooth, -1, axis=0) - np.roll(h_smooth, 1, axis=0)) * 0.5
    nx, ny, nz = -gx * 4.6, -gy * 4.6, np.ones_like(gx)
    inv_len = 1.0 / np.sqrt(nx * nx + ny * ny + nz * nz)
    nx, ny, nz = nx * inv_len, ny * inv_len, nz * inv_len

    # Crisp overhead-left studio key light (exact silver bevel highlight angle from Image 2)
    lx_dir, ly_dir, lz_dir = -0.34, -0.78, 0.52
    l_norm = np.sqrt(lx_dir**2 + ly_dir**2 + lz_dir**2)
    lx_dir, ly_dir, lz_dir = lx_dir / l_norm, ly_dir / l_norm, lz_dir / l_norm

    ndotl = np.maximum(0.0, nx * lx_dir + ny * ly_dir + nz * lz_dir)
    hx, hy, hz = lx_dir, ly_dir, lz_dir + 1.0
    h_norm = np.sqrt(hx * hx + hy * hy + hz * hz)
    ndoth = np.maximum(0.0, (nx * hx + ny * hy + nz * hz) / h_norm)

    # Ultra-dark midnight forged-iron plate ground (~sRGB 4-5/255, zero waves, zero shimmer)
    grain = fine_grain(H, W, seed=42)
    ground = np.empty((H, W, 3), dtype=float)
    ground[:, :, 0] = 0.0012 + 0.00012 * grain
    ground[:, :, 1] = 0.0013 + 0.00013 * grain
    ground[:, :, 2] = 0.0017 + 0.00016 * grain

    # Tight dark recessed trench & subtle bottom-right drop shadow around every milled bar
    ao = 1.0 - 0.80 * np.exp(-np.maximum(0.0, d) / (3.0 * S))
    d_drop = np.roll(np.roll(d, int(2.2 * S), axis=0), int(1.0 * S), axis=1)
    cast_shadow = 1.0 - 0.68 * (1.0 - smoothstep(-0.8 * S, 3.0 * S, d_drop))
    ground *= (ao * cast_shadow)[:, :, None]

    # Stealth tone-on-tone satin blackened iron bar face + restrained sterling-silver bevel highlight
    iron_face = np.array([0.0018, 0.0021, 0.0027])
    silver_rim = np.array([0.064, 0.070, 0.082])

    chamfer_band = smoothstep(0.0, 1.2 * S, depth) * (1.0 - smoothstep(1.2 * S, 2.9 * S, depth))
    edge_light = np.clip(-ny * 0.86 - nx * 0.42 + 0.10, 0.0, 1.0)
    edge_shadow = np.clip(ny * 0.85 + nx * 0.35, 0.0, 1.0)

    face_lin = iron_face[None, None, :] * (0.68 + 0.52 * ndotl)[:, :, None]
    rim_lin = silver_rim[None, None, :] * (
        chamfer_band * edge_light * 0.78 + (ndoth ** 36.0) * chamfer_band * 0.56
    )[:, :, None]
    bar_lin = (face_lin + rim_lin) * (1.0 - 0.65 * chamfer_band * edge_shadow)[:, :, None]

    mask = 1.0 - smoothstep(-0.7, 0.7, d)
    lin = ground * (1.0 - mask[:, :, None]) + bar_lin * mask[:, :, None]

    lin = lin / (1.0 + 0.25 * lin)
    srgb = np.clip(to_srgb(lin), 0.0, 1.0)

    img = Image.fromarray(np.uint8(np.rint(srgb * 255.0))).resize((W // 2, H // 2), Image.Resampling.LANCZOS)
    img.save(ASSETS / "silver-inlay-bake.webp", lossless=True, method=6)
    arr = np.asarray(img, dtype=float)
    print("Saved silver-inlay-bake.webp", img.size, "mean RGB:", arr.mean(axis=(0, 1)).round(1), "p99:", np.percentile(arr, 99, axis=(0, 1)).round(1))

    # --- Light Carpet Edition: Ultra-light satin platinum-silver + tone-on-tone milled trapezoids ---
    ground_l = np.empty((H, W, 3), dtype=float)
    ground_l[:, :, 0] = 0.906 + 0.007 * grain
    ground_l[:, :, 1] = 0.920 + 0.007 * grain
    ground_l[:, :, 2] = 0.942 + 0.008 * grain

    ao_l = 1.0 - 0.13 * np.exp(-np.maximum(0.0, d) / (2.8 * S))
    cast_l = 1.0 - 0.10 * (1.0 - smoothstep(-0.8 * S, 2.8 * S, d_drop))
    ground_l *= (ao_l * cast_l)[:, :, None]

    # Stealth tone-on-tone satin silver plateau + pure bright specular top-left bevel & cool shadow bottom-right
    silver_face_l = np.array([0.880, 0.898, 0.924])
    face_l = silver_face_l[None, None, :] * (0.94 + 0.08 * ndotl)[:, :, None]
    bright_rim = np.array([1.00, 1.00, 1.00])[None, None, :] * (
        chamfer_band * edge_light * 0.24 + (ndoth ** 32.0) * chamfer_band * 0.18
    )[:, :, None]
    bar_l = (face_l + bright_rim) * (1.0 - 0.26 * chamfer_band * edge_shadow)[:, :, None]

    lin_l = np.clip(ground_l * (1.0 - mask[:, :, None]) + bar_l * mask[:, :, None], 0.0, 1.0)
    srgb_l = np.clip(to_srgb(lin_l), 0.0, 1.0)
    img_l = Image.fromarray(np.uint8(np.rint(srgb_l * 255.0))).resize((W // 2, H // 2), Image.Resampling.LANCZOS)
    img_l.save(ASSETS / "silver-inlay-light-bake.webp", lossless=True, method=6)
    arr_l = np.asarray(img_l, dtype=float)
    print("Saved silver-inlay-light-bake.webp", img_l.size, "mean RGB:", arr_l.mean(axis=(0, 1)).round(1), "p01:", np.percentile(arr_l, 1, axis=(0, 1)).round(1))


if __name__ == "__main__":
    build_copper_monogram()
    build_silver_monogram()
