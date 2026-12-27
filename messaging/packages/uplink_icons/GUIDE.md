# Uplink's icons

Uplink draws its Flutter icons from three collections.

- `lucide.g.dart`, `lucide_more.dart`: every icon the app uses, named as Lucide names them and drawn from Phosphor's
  duotone set ([PHOSPHOR_LICENSE](PHOSPHOR_LICENSE); the names are Lucide's, [LUCIDE_LICENSE](LUCIDE_LICENSE)).
- `ghost_icons.dart`: Uplink's own marks.
- `pixel_icons.g.dart`: each icon in square pixels, from Pixelarticons where it has one ([PIXELARTICONS_LICENSE](PIXELARTICONS_LICENSE)), for
  looks that ask for it (`--app-icons: pixel`).
- `app_icon.dart`: `AppIcon` draws the Phosphor foreground path alone in Glacier's colours. The generator retains
  the duotone source paths for compatibility. Custom 24-unit artwork can still opt into a tint.

Uplink regenerates the sets with its `tool/icons/phosphor.mjs` and `tool/icons/pixel_icons.py`. Uplink's own code is licensed
under the MIT License (`LICENSE`); the icon sets keep their own licenses.
