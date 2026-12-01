#!/usr/bin/env python3
"""
Generate ultra-crisp 4x HiDPI master bitmaps for the FYBY Windows NSIS installer:
  - src-tauri/icons/nsis-sidebar.bmp  (656 x 1256, exact 4x of 164 x 314)
  - src-tauri/icons/nsis-header.bmp   (600 x 228,  exact 4x of 150 x 57)

Paired with src-tauri/nsis/hooks.nsh (Win32 GDI+ HighQualityBicubic / GDI HALFTONE
runtime downsampling to the exact DPI-scaled control client rectangle), these
masters stay silky-smooth and artifact-free at 100%, 125%, 150%, 175%, 200%, and 4K.
"""

from __future__ import annotations

import math
from pathlib import Path
from PIL import Image, ImageChops, ImageDraw, ImageEnhance, ImageFilter, ImageFont

ROOT = Path(__file__).resolve().parent.parent
BRAND_MEDALLION = ROOT / "design" / "icon-packs" / "08-plush-kashan" / "masters" / "app-mark.png"
CARPET_TEXTURE = ROOT / "src" / "assets" / "carpet" / "gabbeh-natural.webp"
OUT_DIR = ROOT / "src-tauri" / "icons"

SIDEBAR_SIZE = (656, 1256)  # 4x of 164 x 314
HEADER_SIZE = (600, 228)    # 4x of 150 x 57


def load_font(size: int, bold: bool = True) -> ImageFont.FreeTypeFont:
    candidates = (
        [
            r"C:\Windows\Fonts\seguisb.ttf",
            r"C:\Windows\Fonts\segoeuib.ttf",
            r"C:\Windows\Fonts\georgiab.ttf",
            r"C:\Windows\Fonts\arialbd.ttf",
        ]
        if bold
        else [
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\georgia.ttf",
            r"C:\Windows\Fonts\arial.ttf",
        ]
    )
    for path in candidates:
        p = Path(path)
        if p.exists():
            return ImageFont.truetype(str(p), size=size)
    return ImageFont.load_default()


def make_velvet_backdrop(size: tuple[int, int], glow_center: tuple[float, float], glow_radius: tuple[float, float]) -> Image.Image:
    """Create a rich dark burgundy-obsidian velvet background with subtle carpet weave."""
    w, h = size
    cx, cy = glow_center
    rx, ry = glow_radius

    # Compute smooth radial velvet gradient at 1/2 res and upscale bicubically (fast & zero banding)
    gw, gh = max(2, w // 2), max(2, h // 2)
    grad = Image.new("RGB", (gw, gh))
    px = grad.load()
    gcx, gcy = cx / 2.0, cy / 2.0
    grx, gry = max(1.0, rx / 2.0), max(1.0, ry / 2.0)

    # Outer obsidian (#0B0708) -> inner crimson velvet (#320B13)
    outer = (11.0, 7.0, 8.0)
    inner = (54.0, 12.0, 22.0)

    for y in range(gh):
        dy = (y - gcy) / gry
        dy2 = dy * dy
        for x in range(gw):
            dx = (x - gcx) / grx
            d = math.sqrt(dx * dx + dy2)
            t = max(0.0, 1.0 - d)
            t = t * t * (3.0 - 2.0 * t)  # smoothstep
            r = int(outer[0] + (inner[0] - outer[0]) * t)
            g = int(outer[1] + (inner[1] - outer[1]) * t)
            b = int(outer[2] + (inner[2] - outer[2]) * t)
            px[x, y] = (r, g, b)

    base = grad.resize((w, h), Image.Resampling.BICUBIC)

    # Subtle woven wool texture from FYBY's carpet asset (very delicate so downsampling never aliases)
    if CARPET_TEXTURE.exists():
        tex = Image.open(CARPET_TEXTURE).convert("RGB")
        # Tile smoothly across the canvas
        tiled = Image.new("RGB", (w, h))
        tw, th = tex.size
        for ty in range(0, h, th):
            for tx in range(0, w, tw):
                tiled.paste(tex, (tx, ty))
        # Soften slightly and tint deeply dark crimson-charcoal
        tiled = tiled.filter(ImageFilter.GaussianBlur(radius=1.2))
        tiled = ImageEnhance.Brightness(tiled).enhance(0.24)
        base = Image.blend(base, tiled, alpha=0.14)

    return base


def draw_tapered_gold_rule(canvas: Image.Image, x1: int, x2: int, y: int, thickness: int = 3, peak_alpha: int = 210) -> None:
    """Draw an anti-aliased horizontal antique-gold divider fading smoothly at both ends."""
    w = x2 - x1
    if w <= 2:
        return
    overlay = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    px = overlay.load()
    gold = (224, 184, 108)
    half_t = thickness / 2.0
    for x in range(x1, x2):
        u = (x - x1) / float(w - 1)
        # Smooth sine-squared horizontal taper
        horiz = math.sin(math.pi * u) ** 1.5
        for dy in range(-thickness, thickness + 1):
            yy = y + dy
            if 0 <= yy < canvas.size[1]:
                vert = max(0.0, 1.0 - abs(dy) / max(1.0, half_t + 0.75))
                a = int(peak_alpha * horiz * vert)
                if a > 0:
                    px[x, yy] = (gold[0], gold[1], gold[2], a)
    canvas.paste(overlay, (0, 0), overlay)


def draw_soft_shadow(canvas: Image.Image, medallion: Image.Image, pos: tuple[int, int], blur_radius: int, opacity: float) -> None:
    alpha = medallion.getchannel("A")
    shadow_alpha = alpha.point(lambda v: int(v * opacity))
    shadow = Image.new("RGBA", medallion.size, (0, 0, 0, 0))
    shadow.putalpha(shadow_alpha)
    pad = blur_radius * 3
    padded = Image.new("RGBA", (medallion.width + pad * 2, medallion.height + pad * 2), (0, 0, 0, 0))
    padded.paste(shadow, (pad, pad))
    padded = padded.filter(ImageFilter.GaussianBlur(radius=blur_radius))
    canvas.paste(padded, (pos[0] - pad, pos[1] - pad + blur_radius // 3), padded)


def draw_tracked_text(
    canvas: Image.Image,
    text: str,
    center_x: int,
    y: int,
    font: ImageFont.FreeTypeFont,
    fill: tuple[int, int, int, int],
    tracking: int,
) -> None:
    overlay = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    glyph_widths = [draw.textlength(ch, font=font) for ch in text]
    total_w = sum(glyph_widths) + tracking * max(0, len(text) - 1)
    cursor_x = center_x - total_w / 2.0

    # Soft dark drop-shadow behind letters for effortless legibility
    shadow_fill = (6, 3, 4, 190)
    sx = cursor_x
    for ch, gw in zip(text, glyph_widths):
        draw.text((sx, y + 3), ch, font=font, fill=shadow_fill)
        sx += gw + tracking

    x = cursor_x
    for ch, gw in zip(text, glyph_widths):
        draw.text((x, y), ch, font=font, fill=fill)
        x += gw + tracking

    canvas.paste(overlay, (0, 0), overlay)


def build_sidebar(medallion_src: Image.Image) -> Image.Image:
    w, h = SIDEBAR_SIZE
    bg = make_velvet_backdrop(
        size=(w, h),
        glow_center=(w * 0.5, h * 0.39),
        glow_radius=(w * 0.78, h * 0.44),
    ).convert("RGBA")

    # Delicate inner antique-gold frame border (looks crisp and intentional inside the wizard pane)
    frame = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    fdraw = ImageDraw.Draw(frame)
    inset = 22
    fdraw.rectangle(
        [inset, inset, w - 1 - inset, h - 1 - inset],
        outline=(212, 174, 102, 58),
        width=2,
    )
    fdraw.rectangle(
        [inset + 8, inset + 8, w - 1 - inset - 8, h - 1 - inset - 8],
        outline=(212, 174, 102, 26),
        width=1,
    )
    bg = Image.alpha_composite(bg, frame)

    # High-resolution Lanczos downsampled medallion + gentle unsharp mask for woven thread crispness
    target_w = 516
    scale = target_w / medallion_src.width
    target_h = int(round(medallion_src.height * scale))
    med = medallion_src.resize((target_w, target_h), Image.Resampling.LANCZOS)
    med = med.filter(ImageFilter.UnsharpMask(radius=1.2, percent=65, threshold=2))

    mx = (w - target_w) // 2
    my = int(h * 0.175)
    draw_soft_shadow(bg, med, (mx, my), blur_radius=24, opacity=0.68)
    bg.paste(med, (mx, my), med)

    # Tapered antique-gold rule below medallion
    rule_y = my + target_h + 74
    draw_tapered_gold_rule(bg, x1=110, x2=w - 110, y=rule_y, thickness=4, peak_alpha=225)

    # Crisp vector-rendered wordmark at 4x
    title_font = load_font(size=60, bold=True)
    draw_tracked_text(
        bg,
        text="FYBY",
        center_x=w // 2,
        y=rule_y + 52,
        font=title_font,
        fill=(245, 232, 204, 255),
        tracking=24,
    )

    # Subtle bottom-right edge shadow so the dark sidebar separates gracefully from white wizard body
    edge = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    edraw = ImageDraw.Draw(edge)
    edraw.line([(w - 2, 0), (w - 2, h)], fill=(212, 174, 102, 52), width=2)
    edraw.line([(0, 0), (0, h)], fill=(212, 174, 102, 40), width=2)
    bg = Image.alpha_composite(bg, edge)

    return bg.convert("RGB")


def build_header(medallion_src: Image.Image) -> Image.Image:
    w, h = HEADER_SIZE
    bg = make_velvet_backdrop(
        size=(w, h),
        glow_center=(w * 0.5, h * 0.5),
        glow_radius=(w * 0.45, h * 0.85),
    ).convert("RGBA")

    # Crisp emblem sized generously for the 150x57 header slot (at 4x: 600x228)
    target_h = 192
    scale = target_h / medallion_src.height
    target_w = int(round(medallion_src.width * scale))
    med = medallion_src.resize((target_w, target_h), Image.Resampling.LANCZOS)
    med = med.filter(ImageFilter.UnsharpMask(radius=1.0, percent=70, threshold=2))

    mx = (w - target_w) // 2
    my = (h - target_h) // 2
    draw_soft_shadow(bg, med, (mx, my), blur_radius=12, opacity=0.6)
    bg.paste(med, (mx, my), med)

    # Flanking tapered antique-gold hairlines on left & right
    draw_tapered_gold_rule(bg, x1=36, x2=mx - 28, y=h // 2, thickness=3, peak_alpha=200)
    draw_tapered_gold_rule(bg, x1=mx + target_w + 28, x2=w - 36, y=h // 2, thickness=3, peak_alpha=200)

    # Subtle gold framing border around the dark header card
    frame = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    fdraw = ImageDraw.Draw(frame)
    fdraw.rectangle([2, 2, w - 3, h - 3], outline=(212, 174, 102, 65), width=2)
    bg = Image.alpha_composite(bg, frame)

    return bg.convert("RGB")


def main() -> None:
    if not BRAND_MEDALLION.exists():
        raise FileNotFoundError(f"Missing brand medallion: {BRAND_MEDALLION}")

    medallion = Image.open(BRAND_MEDALLION).convert("RGBA")
    # Trim any transparent outer padding symmetrically so visual centering is exact
    bbox = medallion.getbbox()
    if bbox:
        medallion = medallion.crop(bbox)

    sidebar = build_sidebar(medallion)
    header = build_header(medallion)

    sidebar_path = OUT_DIR / "nsis-sidebar.bmp"
    header_path = OUT_DIR / "nsis-header.bmp"

    sidebar.save(sidebar_path, format="BMP")
    header.save(header_path, format="BMP")

    print(f"Wrote {sidebar_path} ({sidebar.size[0]}x{sidebar.size[1]}, {sidebar_path.stat().st_size:,} bytes)")
    print(f"Wrote {header_path} ({header.size[0]}x{header.size[1]}, {header_path.stat().st_size:,} bytes)")


if __name__ == "__main__":
    main()
