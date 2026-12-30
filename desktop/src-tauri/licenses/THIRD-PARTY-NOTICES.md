# Third-party notices for bundled desktop assets

This inventory covers non-platform assets deliberately bundled by the Boru desktop frontend. It is not a complete inventory of every transitive Rust/JavaScript dependency; release publication still requires a generated and reviewed dependency-wide notice bundle.

| Asset | Version/source | License | Included notice |
|---|---|---|---|
| Inter font files (Regular, Medium, SemiBold, Bold; WOFF2) | Inter v4.1, https://github.com/rsms/inter/releases/tag/v4.1 | SIL Open Font License 1.1 | `desktop/licenses/Inter-OFL-1.1.txt`; packaged copy `desktop/src-tauri/licenses/Inter-OFL-1.1.txt` |
| Lucide icon code | `lucide-react` 0.468.0 (package metadata reports ISC) | ISC | No separate license text copied into the bundle in this change; dependency-wide release notice generation/review remains required. |
| Boru application icons | `desktop/src-tauri/icons/` | Project-owned | No third-party notice required. |

Emoji are Unicode characters rendered using the host platform's font stack; Twemoji assets are not bundled. No GPU driver or codec runtime is bundled.
