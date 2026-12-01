# FYBY Farsi material sources

## Component geometry and interaction

The [geometry tokens](../src/styles/geometry.css) supply corner sizes for authored CSS and the Tailwind `rounded-*` utilities across the three themes. At the default text size, trim, tags and small controls use 2, 4 and 6 px. Controls and fields use 8 and 10 px. Cards, popovers and panels use 12, 14 and 16 px. Large surfaces use 24 px. The dialog and composer interpolate their radii with viewport size. A capsule, a circular status light and the shaped send key have separate silhouette tokens. A surface can use square corners or inherit its parent’s curve when its edges meet another surface.

Reasoning and source disclosures share the card radius. Their transparent nine-slice stitch uses the same curve as the wool below it. A 30 px source corner bends around a 26 px radius, so the rendered corner width is the panel radius multiplied by 30/26. The open disclosure has a separate horizontal divider below its summary. Plain dark uses a continuous hairline at the same corner radius.

Compact search fields, search results, template options and starter prompts use a half-pixel amber running stitch on hover. Focus within a row and keyboard selection in either picker expose the same seam. A focused text field uses a 1 px stitch around its entire search control. The inset seam preserves the control’s dimensions and allows pointer events to reach the input. Black carpet uses burnt orange thread and cream carpet uses dark amber. High contrast uses platform focus indicators. The shared 2 px focus width and offset and 44 px compact hit-target token also apply across the interface.

Cream heading text uses dark walnut ink. A layer of that dye above the thread photograph limits the brightest yarn while preserving the weave. This also keeps thin Persian strokes readable when the browser clips painted backgrounds to the letters.

## Type and color in compact controls

Use the compact type scale for badges, metadata, shortcut keys, picker rows and small form labels. `text-ui-9` through `text-ui-13-5` cover 9 through 13.5 px in half-pixel steps at the default 16 px root size. For example, `text-ui-10-5` resolves to 0.65625 rem. These utilities inherit line height, so a control can retain the leading its English or Persian label needs. The Small, Medium and Large preferences scale the document to 92%, 100% and 112%. Narrow-screen text inputs retain a 16 px minimum to avoid zoom on focus. Body copy and headings use the standard text utilities or their component’s responsive type. [Theme tokens](../src/styles/theme.css)

Code controls use the current surface’s ink, gold, and turquoise tokens. Syntax highlighting selects its own theme for the code. The photo viewer uses fixed dark `lightbox-*` colors for its matte and caption, including when it opens over cream carpet.

## Carpet and wordmark

The furnished reference is `Change_the_logo_inside_from_2K_20260930165703.jpg` (2752 × 1536). The burgundy calligraphic medallion, floral corners, gold finials, original ground and woven rails are sampled from that image. The polished frame master is a 2064 × 1436 transparent atlas. Its corner cuts are 610 px at the top, 652 px at the bottom and 564 px on each side. The 174-row repeat band between the upper and lower corners is transparent between its two narrow selvedges.

The background scales each complete corner uniformly. The welcome toolbar clears the outermost reach of both corner motifs. On desktop the writing area sits between them. On phones and portrait tablets the composer stretches between the narrow woven rails and sits above the lower roses. Short landscape screens arrange all four prompt buttons in one row. The floral hem meets the corners at the same scale. In a conversation the corner size is capped at 11.5% of each viewport dimension, leaving the black center open for text.

The black ground matches the dark dye of the supplied carpet. The visible wool comes from the public-domain photograph of a late-19th-century Gabbeh attributed to western Iran, The James F. Ballard Collection, object 22.100.66. Its warp, weft and symmetrically knotted pile are wool. [Museum record](https://www.metmuseum.org/art/collection/search/447524) · [Source photograph](https://images.metmuseum.org/CRDImages/is/original/53702.jpg)

Both finishes use the same 416 × 476 px crop, `gabbeh-wool.webp`. Its four strips come from x=708–831 and y=880–2943 of the 3024 × 4000 photograph. Narrow overlaps preserve the direction of the rows. The diffuse color map reduces broad changes in the photograph's exposure and raises the local contrast of the original knots. A separate map records surface slopes and thread direction from the original crop. Both maps sample the same source coordinates.

The natural weave repeats every 116 × 133 CSS pixels. Grazing light uses a lower, warmer light at 180 × 206 CSS pixels so the individual knots catch more light. Both finishes use a soft shadow curve and the supplied carpet's dark dye. The conversation, drawer, dialogs, and their photographic fallbacks share these materials. Floating toasts (`ToastViewport`) and the Notification Center (`NotificationCenter`) share `<WoolSurface />` and the four-sided stitched welt in both carpet themes, while `.transcript-scroll` applies a subtle 28 px top scroll-fade mask in both carpet themes. Reduced motion keeps the light still, and a lost or unavailable WebGL context shows the resting-light bake.

Run `python scripts/build-wool-material.py` with NumPy, SciPy and Pillow with WebP support to reproduce the lossless diffuse, relief, natural, and grazing tiles from the tracked source crop. The wrapped filters cross the tile boundaries in both directions.

The supplied 1170 × 317 px composer reference provides the braided seam and the floral border beneath it. The bends remain intact as the straight stitches repeat. A selective warm grade brings the yellow thread toward dusty coral and preserves the ivory glints. The transparent writing field shows the actual carpet. The separate Plush Kashan velvet key mirrors with the writing direction. Its crimson dye matches the velvet under the gold lettering in the main FYBY logo. The Farsi inscription uses live editable-field placeholder text, with Arabic Typesetting preferred on Windows. [Brand sources and color measurements](brand/README.md)

In the carpet finish, desktop navigation is laid directly on the page's wool. The phone drawer uses the same pile shader, selected illumination, scale, dye and fallback on its own opaque backdrop. The three optional metal finishes render an independent plate behind those same navigation actions.

The transparent 156 × 11 px thread strip comes from x=364–519 and y=107–117 of the second reference. Its horizontal and rotated vertical runs mark fields, history selections, transcript rules and control tracks. The same strand follows four bends in a nine-slice border for smaller controls and a circular path for button mounts. Keyboard focus uses a heavier stitch with a small outset. The composer and dialogs retain their original photographed corners. System high contrast uses native colors and solid focus outlines.

The WebView2 scrollbars use those same two thread images. A narrow, shaded repeat follows the track. The thumb shows the wider copper braid and thickens under the pointer and during a drag. In chat, the vertical scrollbar follows the reading direction, on the left in Persian and the right in English. The browser sizes and positions the thumb as content scrolls. In browsers that support only standard scrollbar colors, a copper thumb sits on a charcoal track. Windows High Contrast keeps the system scrollbar.

[Carpet component](../src/components/brand/CarpetBackground.tsx) · [Fiber shader](../src/components/materials/wool.frag) · [Wool bake](../scripts/build-wool-material.py) · [Stitch extraction](../scripts/prepare-composer-art.py) · [Local carpet images](../src/assets/carpet/)

## Plain dark palette

Plain dark (`plain-system.css`, `plain-welcome.css`, `plain-dialogs.css`) is an OLED pitch-black obsidian theme built on a neutral black elevation ladder, uniform four-sided white hairlines (zero one-sided accent bars), AAA-contrast neutral ink, and restrained carpet pigments reserved for primary actions, focus/selection, and live state.

| Role | Token | Value |
| --- | --- | --- |
| Canvas background | `--plain-canvas` | `#000000` |
| Chrome (sidebar & topbar) | `--plain-chrome` | `#050506` |
| Surface & cards | `--plain-surface` | `#09090b` |
| Floating popovers & dialogs | `--plain-float` | `#0a0a0c` |
| Primary & heading ink | `--plain-ink` / `--plain-ink-heading` | `#ffffff` |
| Secondary ink | `--plain-ink-secondary` | `#d4d4d8` |
| Muted ink | `--plain-ink-muted` | `#9a9aa4` |
| Uniform hairline borders | `--plain-line` / `--plain-line-strong` | `rgba(255, 255, 255, .11)` / `rgba(255, 255, 255, .22)` |
| Primary action (Kashan oxblood) | `--plain-crimson` | `#8e1928` |
| Focus, selection & warm accent (burnished copper-gold) | `--plain-gold` | `#e0a463` |
| Live status & active telemetry (petrol teal) | `--plain-teal` / `--plain-teal-bright` | `#1c6a75` / `#45b0bf` |

The welcome crest, sidebar, and assistant headers render the dedicated 640 × 640 px graphite-and-copper three-bar F mark (`src/assets/brand/fyby-plain-logo.png`) via `PlainGlyph`, paired with custom monochrome control glyphs. Outgoing messages, composer, toasts, and overlays use uniform four-sided hairline borders on dark obsidian cards with zero one-sided accent bars; assistant replies sit directly on `#000000`. Code blocks use a recessed `#040405` well with rug-pigment syntax tokens, and Windows High Contrast falls back to native system colors. [Plain system styles](../src/components/brand/plain-system.css) · [Plain welcome](../src/components/brand/plain-welcome.css) · [Plain dialogs](../src/components/brand/plain-dialogs.css) · [Brand artwork](brand/README.md)

## Metal

The three optional sidebar metal surfaces render as **static, zero-shimmer plates** (`TraySurface.tsx`) that adapt automatically between ultra-dark obsidian editions in **Black carpet** and airy light-metal editions in **Cream carpet**, with matching high-contrast ink tokens in both themes:

- **Copper & Silver FYBY Monogram Bakes (`scripts/build-metal-materials.py`)**: Interlocking half-drop 12-bar mirrored FYBY hourglass monograms rendered from 2× analytic Signed Distance Fields (`512 × 420` → Lanczos `256 × 210` lossless WebP, displayed at `42 × 34.5` CSS px for crisp micro-scale tiling without overwhelming overlaid sidebar typography):
  - **Black carpet**: `damascened-copper-bake.webp` (obsidian plate inlaid with dark smoked/burnished copper petals) and `silver-inlay-bake.webp` (forged midnight-iron plate with stealth tone-on-tone trapezoids edged in hairline silver).
  - **Cream carpet**: `damascened-copper-light-bake.webp` (champagne-ivory satin plate with delicate pale rose-copper petals) and `silver-inlay-light-bake.webp` (airy satin platinum-silver plate with milled tone-on-tone trapezoids).
- **Brushed Satin Chrome Plates (`scripts/prepare-chrome.py`)**: Calm, zero-shimmer hairline-brushed PVD obsidian (`black-chrome.webp`, `black-chrome-swatch.webp`) in **Black carpet** and satin pearl-silver chrome (`light-chrome.webp`, `light-chrome-swatch.webp`) in **Cream carpet**, each with a quiet vertical satin falloff and precision outer chamfer lip.

The following public-domain photographs from the Edward C. Moore Collection at The Metropolitan Museum of Art also ship locally for engraved dividers (`--trim-engraving-photo`) and dark metal ornament mounts (`--tray-patina`):

| Local image | Object | Crop and use |
| --- | --- | --- |
| `damascened-copper.webp` | 17th-century copper bowl damascened with silver, attributed to Iran, 91.1.558. [Museum record](https://www.metmuseum.org/art/collection/search/444558) | A 1616 × 370 px crop at (1230, 1078) of the 3929 × 2947 photograph supplies the engraved trim dividers. |
| `silver-inlay.webp` | 19th-century incised iron tray with silver inlay, attributed to Iran, 91.1.606. [Museum record](https://www.metmuseum.org/art/collection/search/444606) | A 1056 × 478 px crop at (72, 252) of the 1200 × 900 detail photograph. |
| `tinned-patina.webp` | 19th-century tinned copper dish, attributed to Iran, 91.1.608. [Museum record](https://www.metmuseum.org/art/collection/search/444608) | A 180 × 349 px crop at (368, 278) of the 990 × 958 reverse photograph preserves wear on the metal. It supplies the patina on mounted control faces and dark ornament frames. |

[Metal assets](../src/assets/materials/) · [Monogram generator](../scripts/build-metal-materials.py) · [Chrome generator](../scripts/prepare-chrome.py) · [Tray finish](../src/components/materials/TraySurface.tsx) · [Material CSS](../src/components/materials/materials.css)

## Material comparisons

Open **Settings → Materials** in either carpet theme (or use the **Sidebar Surface** quick-picker and **Open Material Studio** link directly inside **Settings → Appearance**). Each of the 14 choices has a labeled swatch whose metal tones and names adapt immediately to the active carpet theme (**Damascened copper / Silver-inlaid iron / Black chrome** in Black carpet; **Burnished copper / Brushed silver / Satin chrome** in Cream carpet). An inline **Black carpet / Cream carpet** switcher in the Material Studio toolbar lets you preview both editions live without leaving the studio.

**Compare A & B** shows both compositions. Select either letter, or choose **Apply sample** in its preview, to use it in the chat and edit its five finishes. **Copy** replaces the other sample and offers **Undo copy**. **Swap A & B** exchanges the stored settings and keeps the same letter selected. Both samples and the active letter survive an app restart. The ornament setting affects framed artwork, the trim changes the divider above the sidebar tools, and control relief changes the action keys. Changing the icon pack updates both previews.

[Material preferences](../src/lib/materials.ts) · [Illustration masters](icon-packs/README.md)
