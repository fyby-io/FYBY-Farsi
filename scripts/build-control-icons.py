"""Build the themed controls from the same silhouettes used by PlainGlyph.

Run from any directory with Python (Pillow, PyMuPDF, NumPy and SciPy) and
Node 22.6+ with TypeScript stripping. Generated files live alongside the
original controls in each design pack.
"""
import json
from io import BytesIO
from pathlib import Path
import subprocess
from xml.sax.saxutils import quoteattr

import numpy as np
from PIL import Image
import pymupdf
from scipy.ndimage import distance_transform_edt, gaussian_filter


ROOT = Path(__file__).resolve().parents[1]
PACKS = ROOT / 'design/icon-packs'

# Keep the narrow inlays readable at 16 CSS pixels. Only the inside of the
# stroke carries the motif; its light rim and dark casing stay uninterrupted.
MATERIALS = {
    '03-shadow-khatam': {
        'casing': '#241510', 'rim': '#E4CCA7',
        'join': 'bevel', 'cap': 'round',
        'pattern': '''<pattern id="material" patternUnits="userSpaceOnUse" width="4.5" height="3.9">
      <rect width="4.5" height="3.9" fill="#925638"/>
      <path d="M0 0h2.25L1.13 1.95ZM2.25 0H4.5L3.38 1.95Z" fill="#613923"/>
      <path d="m1.13 1.95 1.12 1.95H0Z" fill="#D3B285"/>
    </pattern>''',
    },
    '04-carbon-and-cinnabar': {
        'casing': '#331C1D', 'rim': '#F3DCB3',
        'join': 'bevel', 'cap': 'square',
        'pattern': '''<pattern id="material" patternUnits="userSpaceOnUse" width="5.1" height="5.1">
      <rect width="5.1" height="5.1" fill="#BD4531"/>
      <path d="m-.5 4.2 3-2.1m1.1-.9 1.7-1.1" stroke="#EDC09B" stroke-width=".52"/>
    </pattern>''',
    },
    '06-midnight-brocade': {
        'casing': '#271521', 'rim': '#E4BDCA',
        'join': 'round', 'cap': 'round',
        'pattern': '''<pattern id="material" patternUnits="userSpaceOnUse" width="3.9" height="3.9">
      <rect width="3.9" height="3.9" fill="#925C78"/>
      <path d="m.3 2.2 1.5-1m.6 2.3 1.2-.8" stroke="#D4A6BB" stroke-width=".58" stroke-linecap="round"/>
    </pattern>''',
    },
    '07-carpet-toranj': {
        'casing': '#321916', 'rim': '#E6BA78',
        'join': 'round', 'cap': 'round',
        'pattern': '''<pattern id="material" patternUnits="userSpaceOnUse" width="6.5" height="5.5">
      <rect width="6.5" height="5.5" fill="#27686B"/>
      <path d="M-.4 5Q1.4 4.8 3.1 2.6T7 .3M2.6 3.1Q1.4 3.1 1 2.1" stroke="#D9A876" stroke-width=".45" fill="none"/>
      <path d="m3.5 2 .7-1 .85.55-.7 1Z" fill="#AF635B"/>
    </pattern>''',
    },
}


def stroke(path, color, width):
    if not path:
        return ''
    return f'    <path d={quoteattr(path)} fill="none" stroke="{color}" stroke-width="{width}"/>'


def fill(path, color, edge='none', width=0):
    if not path:
        return ''
    return f'    <path d={quoteattr(path)} fill="{color}" fill-rule="evenodd" stroke="{edge}" stroke-width="{width}"/>'


def svg_document(content, join='round', cap='round', definitions=''):
    lines = '\n'.join(filter(None, content))
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">\n'
            f'{definitions}  <g stroke-linejoin="{join}" stroke-linecap="{cap}">\n{lines}\n  </g>\n</svg>\n')


def vector_control(name, glyph, material):
    outline, detail, solid = (glyph.get(part) for part in ('outline', 'detail', 'solid'))
    casing, rim = material['casing'], material['rim']
    return svg_document([
        fill(solid, casing, casing, 2.15), stroke(outline, casing, 4),
        fill(solid, 'url(#material)', rim, .8), stroke(outline, rim, 2.45),
        stroke(outline, 'url(#material)', 1.28),
        stroke(detail, casing, 2.65), stroke(detail, rim, 1.48),
    ], material['join'], material['cap'],
        f'  <title>{name.replace("-", " ").capitalize()}</title>\n  <defs>\n    {material["pattern"]}\n  </defs>\n')


def raster_mask(glyph, size):
    # One union mask makes the sewn face continuous at joints and crossings.
    svg = svg_document([
        fill(glyph.get('solid'), 'white'),
        stroke(glyph.get('outline'), 'white', 1.95),
        stroke(glyph.get('detail'), 'white', 1.05),
    ])
    with pymupdf.open(stream=svg.encode(), filetype='svg') as artwork:
        scale = size / artwork[0].rect.width
        pix = artwork[0].get_pixmap(matrix=pymupdf.Matrix(scale, scale), alpha=True)
        return np.frombuffer(pix.samples, np.uint8).reshape(size, size, 4)[:, :, 3] > 127


def blend(base, overlay, weight):
    weight = np.clip(weight, 0, 1)[..., None]
    return base * (1 - weight) + overlay * weight


def kashan_rosettes(x, y):
    # Small scalloped rosettes embroidered into the wider fields. The repeat
    # is staggered like the floral sprigs on the original velvet pieces.
    u = ((x + np.floor(y / 72) * 30) % 74 - 37) / 16
    v = (y % 72 - 36) / 16
    angle = np.arctan2(v, u)
    radius = np.hypot(u, v)
    petals = .48 + .14 * np.cos(5 * angle)
    return np.maximum(1 - np.abs(radius - petals) * 9, 1 - radius * 4.2)


def embroidered_control(glyph):
    # Generate at the same scale as the Kashan masters, then downsample the
    # lit braid and fine pile into a transparent 96 px control.
    size = 384
    mask = raster_mask(glyph, size)
    inside = distance_transform_edt(mask)
    outside = distance_transform_edt(~mask)
    distance = gaussian_filter(inside - outside, .8)
    y, x = np.indices(mask.shape)
    gy, gx = np.gradient(distance)
    grazing = np.clip(.65 * gx + .75 * gy, -1, 1)
    # Broken diagonal highlights suggest twisted strands even on a curved rim.
    braid_phase = 2 * np.pi * ((x * .74 + y * .5) / 6.8 + distance / 13)
    braid = np.sin(braid_phase) * .5 + .5
    relief = .4 * np.exp(-((distance - 2.2) / 5.4) ** 2)
    silk = np.clip(.41 + relief + .18 * grazing + .32 * braid, 0, 1)
    gold = blend(np.array([122, 64, 28]), np.array([255, 213, 145]), silk)
    grain = np.sin(x * 2.3 + y * .31) * np.sin(y * 1.7 - x * .33)
    pile = np.clip(.45 + .25 * grain + .12 * grazing, 0, 1)
    velvet = blend(np.array([63, 5, 12]), np.array([144, 42, 47]), pile)
    velvet = blend(velvet, gold, .75 * kashan_rosettes(x, y))
    # The broad face is velvet. Narrow lines remain mostly gold cord, like
    # the original pack's plus, panel frame, and outlined search lens.
    face = blend(gold, velvet, (distance - 12.3) / 4)
    edge = blend(np.array([64, 16, 18]), face, (distance + 2.2) / 3)
    alpha = np.clip(distance + 13, 0, 1) * 255
    rgba = np.dstack((edge, alpha)).round().astype(np.uint8)
    return Image.fromarray(rgba).resize((96, 96), Image.Resampling.LANCZOS)


def native_field_arrows(plain_chevron):
    # Native steppers have a single paintable surface for both directions.
    # Each column contains one pack's existing chevron turned up and down.
    # The datalist indicator uses just the lower half of its column.
    def raster(svg):
        with pymupdf.open(stream=svg, filetype='svg') as artwork:
            pix = artwork[0].get_pixmap(matrix=pymupdf.Matrix(4, 4), alpha=True)
            return Image.open(BytesIO(pix.tobytes('png'))).convert('RGBA')

    arrows = [raster((PACKS / pack / 'ui/chevron-right.svg').read_bytes()) for pack in MATERIALS]
    with Image.open(PACKS / '08-plush-kashan/ui/chevron-right.webp') as kashan:
        arrows.append(kashan.convert('RGBA'))
    arrows.append(raster(svg_document([stroke(plain_chevron['outline'], '#d4d4d8', 2.2)]).encode()))
    sheet = Image.new('RGBA', (64 * len(arrows), 80))
    for column, arrow in enumerate(arrows):
        for row, rotation in enumerate((Image.Transpose.ROTATE_90, Image.Transpose.ROTATE_270)):
            mark = arrow.transpose(rotation)
            mark = mark.crop(mark.getbbox())
            mark.thumbnail((52, 32), Image.Resampling.LANCZOS)
            sheet.paste(mark, (64 * column + (64 - mark.width) // 2, 40 * row + (40 - mark.height) // 2))
    sheet.save(ROOT / 'src/assets/artwork/native-field-arrows.webp', lossless=True, method=6)


def main():
    script = ("import {additionalGlyphs, plainGlyphs} from './src/lib/controlGlyphs.ts';"
              "console.log(JSON.stringify([additionalGlyphs, plainGlyphs['chevron-right']]))")
    glyphs, plain_chevron = json.loads(subprocess.check_output([
        'node', '--experimental-strip-types', '--input-type=module', '-e', script,
    ], cwd=ROOT, text=True))
    for name, glyph in glyphs.items():
        for pack, material in MATERIALS.items():
            path = PACKS / pack / 'ui' / f'{name}.svg'
            path.write_text(vector_control(name, glyph, material), encoding='utf-8', newline='\n')
        target = PACKS / '08-plush-kashan' / 'ui' / f'{name}.webp'
        embroidered_control(glyph).save(target, lossless=True, method=6)
    native_field_arrows(plain_chevron)


if __name__ == '__main__':
    main()
