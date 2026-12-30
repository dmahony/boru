# Third-party notices for bundled desktop assets

This inventory covers non-platform assets deliberately bundled by the Boru desktop frontend. The app bundle also contains generated Rust and production JavaScript package/version/license inventories in `desktop/src-tauri/licenses/`; these identify dependency licenses but do not reproduce every dependency's full license text.

| Asset | Version/source | License | Included notice |
|---|---|---|---|
| Boru application | This repository | MIT OR Apache-2.0 | `desktop/src-tauri/licenses/Boru-MIT.txt`, `desktop/src-tauri/licenses/Boru-APACHE.txt` |
| Inter font files (Regular, Medium, SemiBold, Bold; WOFF2) | Inter v4.1, https://github.com/rsms/inter/releases/tag/v4.1 | SIL Open Font License 1.1 | `desktop/licenses/Inter-OFL-1.1.txt`; packaged copy `desktop/src-tauri/licenses/Inter-OFL-1.1.txt` |
| Lucide icon code | `lucide-react` 0.468.0 | ISC | `desktop/src-tauri/licenses/Lucide-ISC.txt` |
| Twemoji SVG graphics | `jdecked/twemoji` v15.1.0, commit `7407fa31c51be5ab45626b8ab5554d50cc8073f6` | CC-BY 4.0 | `desktop/public/twemoji/LICENSE-GRAPHICS`; `desktop/public/twemoji/ATTRIBUTION.md` |
| Twemoji code | `jdecked/twemoji` v15.1.0, commit `7407fa31c51be5ab45626b8ab5554d50cc8073f6` | MIT | `desktop/public/twemoji/LICENSE` |
| Boru application icons | `desktop/src-tauri/icons/` | Project-owned | No third-party notice required. |

The Boru frontend uses Twemoji artwork, not the upstream JavaScript code. The SVG set and its notices are copied into the production frontend distribution. No GPU driver or codec runtime is bundled.
