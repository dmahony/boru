# Boru desktop packaging and runtime requirements

## Artifact scope

The Tauri bundle configuration explicitly enables Windows x86_64 NSIS and MSI installers, and Linux x86_64 DEB and AppImage artifacts. macOS is not a release target. Tauri packages the four checked-in Boru icon sizes. The React production bundle includes the Lucide icon code used by the UI; it does not fetch icons at runtime. UI text uses the selected operating system's system-font stack (Inter when available); this checkout has no bundled Inter font or Twemoji asset set. Emoji are ordinary Unicode text rendered by the platform font fallback. No GPU driver, GStreamer, or other media codec runtime is currently part of the Tauri React desktop runtime; this UI has no native video playback feature. Do not infer Iced media feature support from this package.

## Platform prerequisites

- **Windows 10/11 x86_64:** WebView2 Evergreen Runtime is required. NSIS/MSI are configured to use the WebView2 download bootstrapper when missing, so installation may require network access. Offline clean-machine installation is not guaranteed; arrange WebView2 before installing in an offline environment. Windows versions no longer serviced by Microsoft are unsupported. Windows ARM64 is not currently packaged or validated.
- **Linux x86_64:** Debian/Ubuntu packages declare WebKitGTK 4.1, GTK 3, Ayatana AppIndicator, and librsvg runtime dependencies; install through a package manager that resolves dependencies. AppImage is not self-contained with respect to the host WebKitGTK/WebKit2GTK ABI and GTK stack. Supported Linux distributions are those providing compatible WebKitGTK 4.1 and GTK 3 runtime libraries. Older distributions with only WebKitGTK 4.0, other architectures, and distributions without compatible dependencies are unsupported. GPU acceleration is provided by the host WebKitGTK/graphics stack; no GPU driver is bundled.
- **macOS:** not targeted, built, or packaged.

The Linux dependency names are Debian-family package names and do not define equivalent package names on other distributions. The application does not use WebKitGTK on Windows, where WebView2 is the Tauri webview.

## Data preservation

Installers only deploy/remove application files. Boru identity and profile data are stored in the application's per-user data directory, outside the installation directory; normal upgrade/uninstall must not delete that directory. Any future explicit “remove user data” option must be opt-in and separately tested. No installer or uninstaller data-retention claim is considered validated until the clean-VM sentinel test below passes for each installer format.

## Offline assets and notices

Icons and frontend JavaScript/CSS are packaged locally. This app currently has no separately bundled font, Twemoji, GPU, or codec asset tree. Third-party Rust and JavaScript dependencies retain their upstream license files in their source distributions/lockfiles; a release must attach a generated third-party license inventory before publication. Do not describe the current packages as containing a comprehensive third-party license bundle until that inventory is generated and reviewed. The WebView2 bootstrapper is intentionally a network dependency unless WebView2 is preinstalled.

## Required release validation (not yet performed)

For each Windows NSIS/MSI and Linux DEB/AppImage release, use a fresh supported OS image without Rust, Node, or other development tools. Record OS image/version, artifact SHA-256, installer exit status, first launch/window visibility, local icon/font/emoji behavior with network disabled, runtime-dependency behavior, and uninstaller result. Before install, create a unique sentinel in Boru's user-data directory; after uninstall and reinstall, verify the sentinel and identity/profile remain unchanged. Also verify DEB dependency resolution and AppImage launch on a clean WebKitGTK 4.1 image. A WebView2-free Windows image should verify bootstrapper behavior with and without network. Do not count a build, schema parse, cross-compile, or developer-machine launch as clean-VM evidence.
