# Boru visual system

This document defines the visual direction for the native Iced desktop GUI. `src/bin/boru/theme.rs` is the source of truth for the active semantic palette and geometry; `design_tokens.rs`, `fonts.rs`, `icon_system.rs`, and `ui_components.rs` expose shared accessors and primitives to screens.

## Direction

Boru should feel clean, simple, professional, and dependable for everyday messaging and file sharing. Keep technical connection information available without letting it overwhelm normal chat workflows. Retain Boru's green identity and support both light and dark themes. Prefer clear hierarchy and restrained surfaces over decorative chrome.

## Palette roles

Use semantic `ColorTokens` fields rather than screen-specific color literals:

- `canvas`: main workspace background
- `sidebar`: navigation and conversation-list background
- `surface` / `surface_elevated`: panels and floating surfaces
- `surface_selected`, `surface_hover`, `surface_pressed`: interaction feedback
- `surface_secondary` / `input_bg`: secondary controls and text-entry surfaces
- `border_muted` / `border_strong`: separation and emphasis
- `text_primary` / `text_secondary` / `text_muted`: readable text hierarchy
- `primary`, `primary_hover`, `primary_pressed`, `primary_soft`: brand actions and their states
- `success`, `warning`, `danger`, `focus`: semantic status and keyboard focus

Palette snapshots (hex RGB):

| Role | Light | Dark |
|---|---|---|
| Canvas | `#F6F8F5` | `#121915` |
| Sidebar | `#F0F4EF` | `#171F1A` |
| Surface | `#FCFDFB` | `#1B251F` |
| Elevated surface | `#FEFFFC` | `#202C24` |
| Selected | `#E3ECE4` | `#25382C` |
| Hover | `#EBF1EC` | `#202B24` |
| Pressed | `#DDE7DF` | `#26362B` |
| Border | `#DCE6DD` | `#2B3A30` |
| Primary text | `#1A2620` | `#E6EEE7` |
| Secondary text | `#4F6155` | `#B0BEB3` |
| Brand primary | `#167348` | `#236A44` |

Keep semantic roles distinct: success is not interchangeable with primary action; error and warning must not rely on color alone. Check contrast for text and controls in both modes when changing palette values. Preserve user-configured theme overrides.

## Composition and interaction

- Keep primary destinations pinned and visually distinct from their scoped item lists; switch the sidebar list with the active destination instead of showing every section at once.
- Put conversation and file-sharing tasks first; make people, groups, discovery, requests, transfers, and settings easy to find.
- Use progressive disclosure for technical/network details.
- Use spacing, alignment, and typography before adding containers; avoid nested cards and redundant separators.
- Keep component states consistent across screens: default, hover, pressed, focused, disabled, loading, error, and success where applicable.
- Preserve keyboard focus indicators and ensure important controls have text labels or tooltips.
- Adapt secondary panels to available window width without clipping the conversation or hiding core actions.
- Keep localized copy, data, persistence, networking, and consent behavior independent from visual styling.

## Implementation

- Add shared or semantic values to `theme.rs`; resolve palette use through `BoruTheme`/`design_tokens`.
- Prefer existing `ui_components` and `icon_system` primitives over custom per-screen styles.
- Avoid introducing new dependencies or runtime font/network fetches for visual changes.
- Test both theme palettes, primary interactive-state contrast, relevant screen rendering/tests, and the GUI build.
- Source inspection and successful builds do not establish rendered visual acceptance; capture and inspect native GUI output separately.
