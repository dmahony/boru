# Third-party notices for bundled desktop assets

This inventory covers non-platform assets deliberately bundled by the Boru desktop frontend. Generated Rust and production JavaScript package/version/license inventories are provided in `RUST-WORKSPACE-DEPENDENCIES.json` and `JAVASCRIPT-PRODUCTION-DEPENDENCIES.json`; they identify dependency licenses but do not reproduce every dependency's full license text.

| Asset | Version/source | License | Included notice |
|---|---|---|---|
| Boru application | This repository | MIT OR Apache-2.0 | `Boru-MIT.txt`, `Boru-APACHE.txt` (packaged resources) |
| Inter font files (Regular, Medium, SemiBold, Bold; WOFF2) | Inter v4.1, https://github.com/rsms/inter/releases/tag/v4.1 | SIL Open Font License 1.1 | `Inter-OFL-1.1.txt` (packaged resource) |
| Lucide icon code | `lucide-react` 0.468.0 | ISC | `Lucide-ISC.txt` (packaged resource) |
| Twemoji SVG graphics | `jdecked/twemoji` v15.1.0, commit `7407fa31c51be5ab45626b8ab5554d50cc8073f6` | CC-BY 4.0 | `frontendDist/twemoji/LICENSE-GRAPHICS`; `frontendDist/twemoji/ATTRIBUTION.md` |
| Twemoji code | `jdecked/twemoji` v15.1.0, commit `7407fa31c51be5ab45626b8ab5554d50cc8073f6` | MIT | `frontendDist/twemoji/LICENSE` |
| Boru application icons | Tauri icon resources | Project-owned | No third-party notice required. |

The Boru frontend uses Twemoji artwork, not the upstream JavaScript code. The SVG set and its notices are copied into the production frontend distribution. No GPU driver or codec runtime is bundled.
