# FYBY Farsi icon packs

Open **Settings → Icon packs** to change the controls and illustrations. A fresh installation uses Plush Kashan. A saved selection continues to load its original pack.

| Theme | Materials and motifs |
| --- | --- |
| [08 Plush Kashan](08-plush-kashan/) | Crimson velvet sampled from the wordmark, raised coral flowers and gold-stitched edges |
| [07 Carpet Toranj](07-carpet-toranj/) | The reference carpet’s burgundy field, teal floral bands, roses and antique-gold thread |
| [03 Shadow Khatam](03-shadow-khatam/) | Ebony and walnut marquetry, ivory triangles and dark rosewood |
| [04 Carbon and Cinnabar](04-carbon-and-cinnabar/) | Cinnabar and cream woodcuts on plum-black paper |
| [06 Midnight Brocade](06-midnight-brocade/) | Blackberry velvet, rose silk and embroidered cypress leaves |

## Controls and illustrations

Each pack supplies 49 controls and 14 illustrations. Image Studio uses a miniature landscape on an easel. Knowledge Base uses two stacked manuscripts. Both have compact renditions for toolbars and larger artwork for dialogs. The two chevrons are named for their visible direction. Pins and favorites each have selected and unselected images.

Plush Kashan supplies transparent 96 px WebP controls and 256 px WebP illustrations, with a 640 px FYBY brand illustration. The runtime reads the exported WebPs directly from the pack. [Plush Kashan assets](08-plush-kashan/README.md)

The four earlier design studies supply SVG controls and 640 px PNG illustrations. Their runtime illustrations are 192 px WebP cutouts, with a 640 px FYBY brand illustration. Masters with transparency retain their alpha. A border-connected matte removes the dark ground from the opaque masters while retaining enclosed inlay. Run `node scripts/build-icon-artwork.mjs` from the repository root to rebuild those cutouts from the PNGs.

The 19 line-based controls share hand-drawn silhouettes with Plain dark. Run `python scripts/build-control-icons.py` to render them as inlaid SVGs for the four design studies and embroidered WebPs for Plush Kashan. [Silhouettes](../../src/lib/controlGlyphs.ts) · [Generator and prerequisites](../../scripts/build-control-icons.py)

## Windows launcher

The Windows and macOS launchers, installer resources, touch icon and default favicon use the Plush Kashan F. Each pack’s `app-mark` resolves to its own 96 px WebP control and 640 px WebP illustration. The browser favicon and touch icon follow the active pack or Plain dark. [Production launcher files](../../src-tauri/icons/) · [Brand masters](../brand/README.md)

## Design studies

The seven-study comparison board records the original choices. Shadow Khatam, Carbon and Cinnabar, Midnight Brocade and Carpet Toranj keep their original study numbers. The collection preview covers those four sets. [Seven studies](studies/FYBY-Farsi-Theme-Studies.jpg) · [Four-pack collection](collection-preview.jpg) · [Illustration prompts](art-direction.md)
