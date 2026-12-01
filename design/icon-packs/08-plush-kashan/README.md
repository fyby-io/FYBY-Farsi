# Plush Kashan

FYBY Farsi uses these isolated ornaments on the carpet, sidebar and composer. Their crimson velvet matches the photographed field beneath the FYBY lettering. A fresh installation selects `08-plush-kashan`. The chooser and persisted preferences use the same identifier.

Velvet shadows, midtones and highlights were matched to the carpet, preserving the original embroidery and champagne paper-plane folds. The FYBY mark carries raised coral blossoms and gold cord on three crimson velvet leaves, following the geometry of the supplied floral F. [Original collection](collection.jpg) · [Brand sources](../../brand/README.md)

| Folder | Contents | Application use |
| --- | --- | --- |
| [ui](ui/) | 52 transparent 96 × 96 WebP icons | Compact controls and platform marks |
| [artwork](artwork/) | 17 transparent WebP illustrations (256 px, with a 640 px FYBY mark) | Welcome, dialog and platform artwork |
| [masters](masters/) | 33 transparent PNGs (384 px, with a 640 px FYBY mark) | Control and platform masters |
| [launcher](launcher/) | PNGs at 32, 128, 256 and 512 px, plus the multi-resolution Windows ICO | Plush Kashan launcher icons |

The UI directory includes separate left and right chevrons, both favorite and pin states, and the compact Send control. The composer also has a larger physical paper-plane key. Image Studio and Knowledge Base use velvet-and-gold illustrations at both sizes. The 19 line-based controls use vector silhouettes rendered with velvet fields and raised gold cord. [RTL send key](send-key-rtl.webp) · [Control generator](../../../scripts/build-control-icons.py)

The runtime imports the finished action WebPs from this directory and selects an optical size for the Kashan F. The Windows ICO contains 16, 24, 32, 48, 64, 128 and 256 px entries. [Icon registry](../../../src/lib/iconPacks.ts) · [Canonical Windows icons](../../../src-tauri/icons/) · [Tauri configuration](../../../src-tauri/tauri.conf.json)

### Platform marks

All three marks use crimson velvet, raised gold cord and coral silk embroidery. The Windows panes have open gutters. The Mac leaf, apple bite and GitHub Octocat cutout retain transparency on light and dark backgrounds.

| Mark | PNG master | WebP artwork | Compact WebP |
| --- | --- | --- | --- |
| Windows | [384 px](masters/windows.png) | [256 px](artwork/windows.webp) | [96 px](ui/windows.webp) |
| Mac | [384 px](masters/mac.png) | [256 px](artwork/mac.webp) | [96 px](ui/mac.webp) |
| GitHub | [384 px](masters/github.png) | [256 px](artwork/github.webp) | [96 px](ui/github.webp) |
