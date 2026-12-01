# FYBY Farsi brand artwork

| Artwork | Source and use |
| --- | --- |
| [Welcome lockup](main-lockup.png) | Original gold Persian FYBY lettering, crimson velvet and two embroidered floral limbs. The 962 × 975 px master comes from the supplied 2752 × 1536 carpet at (923, 286)–(1885, 1261). The carpet welcome scene uses this complete lockup in both languages. |
| [Original floral F](floral-symbol.png) | The three detached leaves come from the separate 1024 × 1024 floral symbol at (172, 96)–(933, 910). This 761 × 814 px master supplied the geometry for the six illustrated FYBY marks. |
| [Plain dark mark](../../src/assets/brand/fyby-plain-logo.png) | A 640 px transparent master with satin graphite faces and copper bevels. The Plain dark welcome crest, sidebar, assistant and browser tab use this rendition. |

Each icon pack has a 640 px transparent FYBY master in its own material.

| Pack | FYBY mark |
| --- | --- |
| [Shadow Khatam](../icon-packs/03-shadow-khatam/artwork/app-mark.png) | Brass-edged walnut and ebony with ivory star inlays |
| [Carbon and Cinnabar](../icon-packs/04-carbon-and-cinnabar/artwork/app-mark.png) | Parchment and red woodcuts of clouds, mountains and a leaf |
| [Midnight Brocade](../icon-packs/06-midnight-brocade/artwork/app-mark.png) | Silver-mauve satin leaves and pink braid on plum velvet |
| [Carpet Toranj](../icon-packs/07-carpet-toranj/artwork/app-mark.png) | Petrol and madder carpet medallions with antique-gold binding |
| [Plush Kashan](../icon-packs/08-plush-kashan/masters/app-mark.png) | Raised coral blossoms and gold cord on crimson velvet |

Run `python scripts/build-symbol-optics.py` from the repository root with Pillow, NumPy and SciPy to rebuild the compact optical sizes (32, 56, 96 and 160 px), 640 px WebP illustrations and pack launcher exports. Compact marks use separate display-density bands. Below 100 px, Carpet Toranj uses a simplified petrol field and retains the original woven centre rose. The exporter resamples in premultiplied linear light and reserves a clear gap between the three leaves at small sizes.

Plush Kashan supplies the Windows and macOS app icons, installer icons, touch icon and default favicon. The browser tab and touch icon follow the selected pack or Plain dark after settings load. Run `python scripts/build-installer-artwork.py` to rebuild the 656 × 1256 px NSIS sidebar and 600 × 228 px header. [Native resources](../../src-tauri/icons/) · [Browser favicon](../../public/favicon.ico)

## Color and lettering

Eleven clean samples of the velvet behind the Persian inscription gave a median of `#3B0407`. The 5th and 95th percentiles were `#2E0204` and `#590510`. The Plush Kashan action artwork uses those shadows, midtones and highlights. The grade preserves the paper plane’s champagne thread. [Control collection](../icon-packs/08-plush-kashan/collection.jpg)

The repeating gold comes from a 20 × 20 px crop of an actual letter at (1225, 743)–(1245, 763). Its edges were made periodic so it can follow headings of any length. The median of the resulting thread tile is approximately `#B8864E`. The app clips it to live Persian and English text and keeps the text selectable and accessible. [Gold thread](../../src/assets/brand/gold-thread.webp) · [Heading styles](../../src/components/brand/headings.css)

## Reproducing the masters

The source files are the user-supplied `image-1.jpg` (carpet, SHA-256 `34828fcff3897fbfb9cd0dd3fb1e146e8090432799a57e2d73e19874b9e1537a`) and `image-2.png` (floral F, SHA-256 `8bdef010a7b1b841837d113ab0f92a155c55918a2f4d68038b121e8ed2de02a8`). Run the following commands from this directory with Python, Pillow, NumPy and SciPy. Supply local input and output paths.

```sh
python extract_logos.py --main-input image-1.jpg --symbol-input image-2.png --out exported-logos
python match_velvet.py --photo image-1.jpg --pack path/to/original-08-plush-kashan --out exported-actions
```

The [logo extractor](extract_logos.py) traces the photograph’s outer sewn edge, preserves all three symbol pieces and exports the Windows icon sizes. The [velvet matching script](match_velvet.py) takes the Plush Kashan pack at revision `f08e47e` as its grading input. The original carpet artwork and extracted floral F remain available as design references.
