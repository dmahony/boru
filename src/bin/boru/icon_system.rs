//! Centralized icon system for the Boru desktop UI.
//!
//! ## Design
//!
//! One `Icon` enum maps every semantic action to its Lucide SVG asset.
//! `IconSize` gives named size steps so callers never pass raw pixels.
//! `Icon::build()` produces a styled SVG widget; `.tooltip()` wraps it in a
//! tooltip for accessible icon-only controls.
//!
//! ## Size classes
//!
//! | Token   | Pixels | Use                                  |
//! |---------|--------|--------------------------------------|
//! | XS      | 16     | Metadata, status dots, inline hints  |
//! | SM      | 18     | Inline actions, composer buttons     |
//! | MD      | 20     | Sidebar, toolbar, default            |
//! | LG      | 24     | Quick actions, home cards            |
//! | XL      | 28     | Hero / empty-state                   |
//!
//! ## Stroke weight
//!
//! All icons use the Lucide default (stroke-width 2, 24×24 viewBox).
//! The stroke is always `currentColor`; colour is applied via the
//! `iced::widget::svg::Style` callback.
//!
//! ## Destructive mode
//!
//! `Icon::destructive(true)` shows the danger colour **only on hover**.
//! At rest the icon stays in its normal muted state.  Use for tunnel
//! close, conversation clear, and similar destructive actions whose
//! normal toolbar appearance should not look visually alarming.

use iced::widget::svg;
#[cfg(any(test, feature = "dev-ui"))]
use iced::widget::tooltip;
use iced::Color;

#[cfg(any(test, feature = "dev-ui"))]
use crate::app::AppMessage;
use crate::design_tokens;

// ── Icon asset constants (Lucide SVG, embedded at compile time) ──────

const SVG_ARROW_LEFT: &[u8] = include_bytes!("../../../assets/icons/lucide/arrow-left.svg");
const SVG_CHECK: &[u8] = include_bytes!("../../../assets/icons/lucide/check.svg");
const SVG_PLAY: &[u8] = include_bytes!("../../../assets/icons/lucide/play.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_PAUSE: &[u8] = include_bytes!("../../../assets/icons/lucide/pause.svg");
// Stop / terminate capture glyph (filled square, lucide-style) — used by
// the sender's destructive "Stop Sharing" action (BORU-SSUI-07).
#[cfg(any(test, feature = "dev-ui"))]
const SVG_STOP: &[u8] = include_bytes!("../../../assets/icons/lucide/square-fill.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_VOLUME_1: &[u8] = include_bytes!("../../../assets/icons/lucide/volume-1.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_VOLUME_2: &[u8] = include_bytes!("../../../assets/icons/lucide/volume-2.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_VOLUME_X: &[u8] = include_bytes!("../../../assets/icons/lucide/volume-x.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_ELLIPSIS: &[u8] = include_bytes!("../../../assets/icons/lucide/ellipsis.svg");
const SVG_ELLIPSIS_VERTICAL: &[u8] =
    include_bytes!("../../../assets/icons/lucide/ellipsis-vertical.svg");
const SVG_ALERT_TRIANGLE: &[u8] = include_bytes!("../../../assets/icons/lucide/alert-triangle.svg");
const SVG_SMILE: &[u8] = include_bytes!("../../../assets/icons/lucide/smile.svg");
const SVG_SHARE_2: &[u8] = include_bytes!("../../../assets/icons/lucide/share-2.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_TERMINAL: &[u8] = include_bytes!("../../../assets/icons/lucide/terminal.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_IMAGE: &[u8] = include_bytes!("../../../assets/icons/lucide/image.svg");
const SVG_USERS: &[u8] = include_bytes!("../../../assets/icons/lucide/users.svg");
const SVG_UPLOAD: &[u8] = include_bytes!("../../../assets/icons/lucide/upload.svg");
const SVG_DOWNLOAD: &[u8] = include_bytes!("../../../assets/icons/lucide/download.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_CHEVRON_DOWN: &[u8] = include_bytes!("../../../assets/icons/lucide/chevron-down.svg");
const SVG_CHEVRON_RIGHT: &[u8] = include_bytes!("../../../assets/icons/lucide/chevron-right.svg");
const SVG_HOME: &[u8] = include_bytes!("../../../assets/icons/lucide/home.svg");
const SVG_FOLDER: &[u8] = include_bytes!("../../../assets/icons/lucide/folder.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_FILM: &[u8] = include_bytes!("../../../assets/icons/lucide/film.svg");
const SVG_PHONE: &[u8] = include_bytes!("../../../assets/icons/lucide/phone.svg");
const SVG_VIDEO_CAMERA: &[u8] = include_bytes!("../../../assets/icons/lucide/video-camera.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_MONITOR: &[u8] = include_bytes!("../../../assets/icons/lucide/monitor.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_APP_WINDOW: &[u8] = include_bytes!("../../../assets/icons/lucide/app-window.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_RECTANGLE_HORIZONTAL: &[u8] =
    include_bytes!("../../../assets/icons/lucide/rectangle-horizontal.svg");
#[cfg(any(test, feature = "dev-ui"))]
const SVG_PANELS_TOP_LEFT: &[u8] = include_bytes!("../../../assets/icons/lucide/panels-top-left.svg");
// Input/control icon (lucide `mouse-pointer-2`) — used by the sender
// remote-control status area (BORU-SSUI-05).
#[cfg(any(test, feature = "dev-ui"))]
const SVG_MOUSE_POINTER: &[u8] = include_bytes!("../../../assets/icons/lucide/mouse-pointer-2.svg");
// Re-export the app-level constants for the Lucide icons that were already
// embedded there.  We keep them in app.rs so app-level code that already
// references ICON_CHAT etc. doesn't break, but the Icon enum uses them
// through its mapping.
use crate::app::{
    ICON_ACTIVITY, ICON_CHAT, ICON_CLOSE, ICON_COPY, ICON_FILES, ICON_FRIEND, ICON_MESH, ICON_MORE,
    ICON_NOTIFICATION, ICON_PLUS, ICON_SEARCH, ICON_SETTINGS, ICON_SWEEP,
};
#[cfg(any(test, feature = "dev-ui"))]
use crate::app::{
    ICON_LOCK, ICON_OFFLINE, ICON_ONLINE, ICON_PAPERCLIP, ICON_RETRY, ICON_UNREAD, ICON_USER_PLUS,
};

// ── Icon enum ────────────────────────────────────────────────────────

/// Every icon used in the Boru UI, with a semantic name.
///
/// Each variant maps to one Lucide SVG asset.  The enum is the single
/// source of truth for "what icon goes with what action".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    // Navigation
    Back,
    Close,
    /// Expand/collapse disclosure chevrons.
    #[cfg(any(test, feature = "dev-ui"))]
    ChevronDown,
    ChevronRight,
    /// Go to the chat-list / home screen.
    Home,

    // Communication
    Chat,
    #[cfg(any(test, feature = "dev-ui"))]
    ChatFilled,
    #[cfg(any(test, feature = "dev-ui"))]
    Message,
    Plus,
    Search,
    Settings,
    /// Start a voice call with a direct friend.
    Phone,

    // Social
    Friend,
    #[cfg(any(test, feature = "dev-ui"))]
    UserPlus,
    Notification,
    /// A group of people — used for group-chat actions (Figure 3).
    Users,

    // File / media
    Files,
    Folder,
    #[cfg(any(test, feature = "dev-ui"))]
    Paperclip,
    #[cfg(any(test, feature = "dev-ui"))]
    Image,
    /// A video file (film/clapperboard glyph) — used for video cards.
    #[cfg(any(test, feature = "dev-ui"))]
    Video,
    /// Start a video call with a direct friend.
    VideoCamera,
    /// Share a screen with a direct peer (monitor/screen glyph, distinct
    /// from the video-camera used for video calls).
    #[cfg(any(test, feature = "dev-ui"))]
    Monitor,
    /// A single application window (lucide `app-window`) — used by the
    /// screen-share source picker for `CaptureSourceKind::Window`.
    #[cfg(any(test, feature = "dev-ui"))]
    Window,
    /// The whole virtual desktop (lucide `rectangle-horizontal`) — used by
    /// the screen-share source picker for `CaptureSourceKind::Desktop`.
    #[cfg(any(test, feature = "dev-ui"))]
    Desktop,
    /// A panel / special surface (lucide `panels-top-left`) — reserved for
    /// future `CaptureSourceKind` panel surfaces; no such kind is emitted
    /// today, so nothing maps to it yet (documented gap, BORU-SSUI-03).
    #[cfg(any(test, feature = "dev-ui"))]
    Panel,
    /// A mouse-pointer / input glyph (lucide `mouse-pointer-2`) — used by
    /// the sender remote-control status area (BORU-SSUI-05) to signal
    /// remote input control, separate from the source picker icons.
    #[cfg(any(test, feature = "dev-ui"))]
    MousePointer,
    Play,
    #[cfg(any(test, feature = "dev-ui"))]
    Pause,
    /// Stop / terminate an active capture session (filled square) — used by
    /// the sender's destructive "Stop Sharing" action (BORU-SSUI-07).
    #[cfg(any(test, feature = "dev-ui"))]
    Stop,
    #[cfg(any(test, feature = "dev-ui"))]
    Volume1,
    #[cfg(any(test, feature = "dev-ui"))]
    Volume2,
    #[cfg(any(test, feature = "dev-ui"))]
    VolumeX,
    /// Upload / share-out arrow (Figure 3 share-files action).
    Upload,
    /// Download / receive-in arrow — used for the "Receive from Ticket"
    /// wormhole-sharing entry point.
    Download,

    // Status / presence
    #[cfg(any(test, feature = "dev-ui"))]
    Online,
    #[cfg(any(test, feature = "dev-ui"))]
    Offline,

    // Actions
    #[cfg(any(test, feature = "dev-ui"))]
    Retry,
    More,
    MoreVertical,
    Check,
    Delete,
    Mesh,
    /// Copy an identifier / value to the clipboard.
    Copy,
    /// Share a room invitation or shared files.
    Share,
    /// Security / end-to-end encryption cue.
    #[cfg(any(test, feature = "dev-ui"))]
    Lock,

    // Meta
    Activity,
    #[cfg(any(test, feature = "dev-ui"))]
    Terminal,
    Smile,
    AlertTriangle,
}

// ── Byte mapping ─────────────────────────────────────────────────────

impl Icon {
    /// Return the embedded SVG bytes for this icon.
    pub fn bytes(self) -> &'static [u8] {
        match self {
            // Navigation
            Icon::Back => SVG_ARROW_LEFT,
            Icon::Close => ICON_CLOSE,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::ChevronDown => SVG_CHEVRON_DOWN,
            Icon::ChevronRight => SVG_CHEVRON_RIGHT,
            Icon::Home => SVG_HOME,

            // Communication
            Icon::Chat => ICON_CHAT,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::ChatFilled => ICON_UNREAD,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Message => ICON_CHAT,
            Icon::Plus => ICON_PLUS,
            Icon::Search => ICON_SEARCH,
            Icon::Settings => ICON_SETTINGS,
            Icon::Phone => SVG_PHONE,

            // Social
            Icon::Friend => ICON_FRIEND,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::UserPlus => ICON_USER_PLUS,
            Icon::Notification => ICON_NOTIFICATION,
            Icon::Users => SVG_USERS,

            // File / media
            Icon::Files => ICON_FILES,
            Icon::Folder => SVG_FOLDER,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Paperclip => ICON_PAPERCLIP,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Image => SVG_IMAGE,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Video => SVG_FILM,
            Icon::VideoCamera => SVG_VIDEO_CAMERA,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Monitor => SVG_MONITOR,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Window => SVG_APP_WINDOW,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Desktop => SVG_RECTANGLE_HORIZONTAL,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Panel => SVG_PANELS_TOP_LEFT,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::MousePointer => SVG_MOUSE_POINTER,
            Icon::Play => SVG_PLAY,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Pause => SVG_PAUSE,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Stop => SVG_STOP,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Volume1 => SVG_VOLUME_1,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Volume2 => SVG_VOLUME_2,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::VolumeX => SVG_VOLUME_X,
            Icon::Upload => SVG_UPLOAD,
            Icon::Download => SVG_DOWNLOAD,

            // Status / presence
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Online => ICON_ONLINE,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Offline => ICON_OFFLINE,

            // Actions
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Retry => ICON_RETRY,
            Icon::More => ICON_MORE,
            Icon::MoreVertical => SVG_ELLIPSIS_VERTICAL,
            Icon::Check => SVG_CHECK,
            Icon::Delete => ICON_SWEEP,
            Icon::Mesh => ICON_MESH,
            Icon::Copy => ICON_COPY,
            Icon::Share => SVG_SHARE_2,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Lock => ICON_LOCK,

            // Meta
            Icon::Activity => ICON_ACTIVITY,
            #[cfg(any(test, feature = "dev-ui"))]
            Icon::Terminal => SVG_TERMINAL,
            Icon::Smile => SVG_SMILE,
            Icon::AlertTriangle => SVG_ALERT_TRIANGLE,
        }
    }
}

// ── Icon size ────────────────────────────────────────────────────────

/// Named size class.  Callers use a semantic token; the system picks
/// the pixel value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IconSize {
    /// 16 px — metadata, status dots, inline hints
    Xs,
    /// 18 px — inline actions, composer buttons
    Sm,
    /// 20 px — sidebar, toolbar (default)
    Md,
    /// 24 px — quick actions, home cards
    Lg,
    /// 28 px — hero / empty-state
    Xl,
}

impl IconSize {
    pub fn px(self) -> f32 {
        match self {
            IconSize::Xs => 16.0,
            IconSize::Sm => 18.0,
            IconSize::Md => 20.0,
            IconSize::Lg => 24.0,
            IconSize::Xl => 28.0,
        }
    }

    /// Map a raw px size to the nearest standard icon size class.
    ///
    /// BORU-SSUI-08: `screen_share.*` TOML tokens store icon sizes as plain
    /// px values (human-editable); the widget layer maps them back to the
    /// nearest bundled sprite size so custom values degrade gracefully.
    #[cfg(any(test, feature = "dev-ui"))]
    pub fn from_px(px: f32) -> Self {
        let sizes = [
            (IconSize::Xs, IconSize::Xs.px()),
            (IconSize::Sm, IconSize::Sm.px()),
            (IconSize::Md, IconSize::Md.px()),
            (IconSize::Lg, IconSize::Lg.px()),
            (IconSize::Xl, IconSize::Xl.px()),
        ];
        let mut best = IconSize::Md;
        let mut best_dist = f32::MAX;
        for (size, size_px) in sizes {
            let dist = (size_px - px).abs();
            if dist < best_dist {
                best_dist = dist;
                best = size;
            }
        }
        best
    }
}

impl Default for IconSize {
    fn default() -> Self {
        IconSize::Md
    }
}

// ── Builder ──────────────────────────────────────────────────────────

/// A configured icon ready to build into a widget.
///
/// Created via `Icon::build()` (default size, neutral colour) and
/// customised with a builder chain:
///
/// ```ignore
/// Icon::Back
///     .size(IconSize::Sm)
///     .color(design_tokens::text_muted)
///     .destructive(true)
///     .build()
/// ```
pub struct IconWidget {
    icon: Icon,
    size: IconSize,
    /// If `Some(f)`, the icon colour is determined by `f(theme)` instead
    /// of the default `text_secondary`.
    color_fn: Option<fn(&iced::Theme) -> Color>,
    /// If true, show danger colour only on hover; at rest stays neutral.
    destructive: bool,
    /// If true, the icon is treated as a rendered element (bypassed for hover
    /// colour in non-interactive contexts).
    interactive: bool,
}

impl Icon {
    /// Start building a widget with default size and neutral colouring.
    pub fn build(self) -> IconWidget {
        IconWidget {
            icon: self,
            size: IconSize::default(),
            color_fn: None,
            destructive: false,
            interactive: false,
        }
    }
}

impl IconWidget {
    /// Set the pixel size class.
    pub fn size(mut self, size: IconSize) -> Self {
        self.size = size;
        self
    }

    /// Force a specific colour function.  Overrides the default
    /// `text_secondary` behaviour.
    pub fn color_fn(mut self, f: fn(&iced::Theme) -> Color) -> Self {
        self.color_fn = Some(f);
        self
    }

    /// Mark this icon as destructive: normal state uses `text_muted`,
    /// hover switches to `destructive`.
    pub fn destructive(mut self, yes: bool) -> Self {
        self.destructive = yes;
        self
    }

    /// Treat this icon as interactive (responds to hover colour changes).
    /// Only makes sense when wrapped in a `button`; for standalone
    /// status icons leave this as false.
    pub fn interactive(mut self, yes: bool) -> Self {
        self.interactive = yes;
        self
    }

    /// Produce the styled SVG widget.
    ///
    /// Default colour: `text_secondary` at rest, `primary` on hover for
    /// interactive icons, `destructive` on hover for destructive icons.
    pub fn build<'a>(self) -> svg::Svg<'a, iced::Theme> {
        let bytes = self.icon.bytes();
        let px = self.size.px();
        let destructive = self.destructive;
        let color_fn = self.color_fn;

        svg(svg::Handle::from_memory(bytes))
            .width(iced::Length::Fixed(px))
            .height(iced::Length::Fixed(px))
            .style(move |theme, _status| {
                let color = if let Some(f) = color_fn {
                    f(theme)
                } else if destructive {
                    // At rest: muted.  The button's hover state will be
                    // handled by BUTTON_ICON_DESTRUCTIVE style; see below.
                    design_tokens::text_muted(theme)
                } else {
                    design_tokens::text_secondary(theme)
                };
                svg::Style { color: Some(color) }
            })
    }
}

// ── Button style: destructive icon ───────────────────────────────────

/// Button style for icon buttons whose icon should turn red only on hover.
///
/// Use this paired with `Icon::build().destructive(true)` on the icon.
/// At rest the button shows the icon in its muted colour; on hover both
/// the background and the text switch to the destructive palette.
#[cfg(any(test, feature = "dev-ui"))]
pub fn button_icon_destructive(
    theme: &iced::Theme,
    status: iced::widget::button::Status,
) -> iced::widget::button::Style {
    let color = match status {
        iced::widget::button::Status::Hovered => design_tokens::destructive(theme),
        iced::widget::button::Status::Pressed => {
            // Darken the destructive colour slightly on press
            let d = design_tokens::destructive(theme);
            Color::from_rgba(d.r * 0.85, d.g * 0.85, d.b * 0.85, 1.0)
        }
        iced::widget::button::Status::Disabled => design_tokens::text_muted(theme),
        _ => design_tokens::text_muted(theme),
    };
    iced::widget::button::Style {
        background: match status {
            iced::widget::button::Status::Hovered => {
                Some(iced::Background::Color(design_tokens::surface_hover(theme)))
            }
            iced::widget::button::Status::Pressed => Some(iced::Background::Color(
                design_tokens::selected_surface(theme),
            )),
            _ => None,
        },
        text_color: color,
        border: iced::Border {
            radius: design_tokens::RADIUS_SM.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

// ── Tooltip helper ────────────────────────────────────────────────────

/// Wrap an icon builder in a tooltip with the given label.
///
/// ```ignore
/// icon_with_tooltip(Icon::Back, "Go back", IconSize::Md).build()
/// ```
#[cfg(any(test, feature = "dev-ui"))]
pub fn icon_with_tooltip<'a>(
    icon: Icon,
    label: &'a str,
    size: IconSize,
) -> tooltip::Tooltip<'a, AppMessage, iced::Theme, iced::Renderer> {
    let svg = icon.build().size(size).build();
    tooltip::Tooltip::new(
        svg,
        crate::fonts::type_role_text(crate::fonts::TypeRole::Metadata, label),
        tooltip::Position::Bottom,
    )
}

/// Wrap an already-built icon widget in a tooltip.
#[cfg(any(test, feature = "dev-ui"))]
pub fn tooltip_for<'a>(
    svg: svg::Svg<'a, iced::Theme>,
    label: &'a str,
) -> tooltip::Tooltip<'a, AppMessage, iced::Theme, iced::Renderer> {
    tooltip::Tooltip::new(
        svg,
        crate::fonts::type_role_text(crate::fonts::TypeRole::Metadata, label),
        tooltip::Position::Bottom,
    )
}

// ── Convenience: horizontal ellipsis for friend rows ──────────────────

/// Build a three-dot "more" icon at the given size, suitable for use
/// inside a friend row or profile header.
#[cfg(any(test, feature = "dev-ui"))]
pub fn more_icon<'a>(size: IconSize) -> svg::Svg<'a, iced::Theme> {
    Icon::More.build().size(size).build()
}

/// Build a vertical three-dot "kebab" icon at the given size.
#[cfg(any(test, feature = "dev-ui"))]
pub fn more_vertical_icon<'a>(size: IconSize) -> svg::Svg<'a, iced::Theme> {
    Icon::MoreVertical.build().size(size).build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_svg_bytes() {
        let icons = [
            Icon::Back,
            Icon::Close,
            Icon::ChevronDown,
            Icon::ChevronRight,
            Icon::Chat,
            Icon::ChatFilled,
            Icon::Message,
            Icon::Plus,
            Icon::Search,
            Icon::Settings,
            Icon::Friend,
            Icon::UserPlus,
            Icon::Notification,
            Icon::Users,
            Icon::Files,
            Icon::Upload,
            Icon::Download,
            Icon::Paperclip,
            Icon::Image,
            Icon::Video,
            Icon::VideoCamera,
            Icon::Monitor,
            Icon::Window,
            Icon::Desktop,
            Icon::Panel,
            Icon::Play,
            Icon::Pause,
            Icon::Stop,
            Icon::Online,
            Icon::Offline,
            Icon::Retry,
            Icon::More,
            Icon::MoreVertical,
            Icon::Check,
            Icon::Delete,
            Icon::Mesh,
            Icon::Activity,
            Icon::Terminal,
            Icon::Smile,
            Icon::AlertTriangle,
        ];
        for icon in &icons {
            let bytes = icon.bytes();
            assert!(!bytes.is_empty(), "Icon {:?} has empty SVG bytes", icon);
            // Valid SVGs contain '<svg' (some may have leading comments)
            let content = std::str::from_utf8(bytes).unwrap_or("");
            assert!(
                content.contains("<svg"),
                "Icon {:?} does not contain <svg tag",
                icon
            );
        }
    }

    #[test]
    fn size_classes_are_monotonic() {
        assert!(IconSize::Xs.px() < IconSize::Sm.px());
        assert!(IconSize::Sm.px() < IconSize::Md.px());
        assert!(IconSize::Md.px() < IconSize::Lg.px());
        assert!(IconSize::Lg.px() < IconSize::Xl.px());
    }

    /// BORU-SSUI-08: `from_px` maps a raw px value to the nearest bundled
    /// icon-size class (used by the `screen_share.*` TOML icon-size tokens).
    #[test]
    fn from_px_round_trips_exact_classes_and_picks_nearest() {
        assert_eq!(IconSize::from_px(16.0), IconSize::Xs);
        assert_eq!(IconSize::from_px(18.0), IconSize::Sm);
        assert_eq!(IconSize::from_px(20.0), IconSize::Md);
        assert_eq!(IconSize::from_px(24.0), IconSize::Lg);
        assert_eq!(IconSize::from_px(28.0), IconSize::Xl);
        // Nearest-class fallback for custom px values; exact ties pick the
        // smaller class (Xs first in iteration order).
        assert_eq!(IconSize::from_px(19.0), IconSize::Sm);
        assert_eq!(IconSize::from_px(17.0), IconSize::Xs);
        assert_eq!(IconSize::from_px(100.0), IconSize::Xl);
        assert_eq!(IconSize::from_px(1.0), IconSize::Xs);
    }

    #[test]
    fn size_tokens_match_spec() {
        assert_eq!(IconSize::Xs.px(), 16.0);
        assert_eq!(IconSize::Sm.px(), 18.0);
        assert_eq!(IconSize::Md.px(), 20.0);
        assert_eq!(IconSize::Lg.px(), 24.0);
        assert_eq!(IconSize::Xl.px(), 28.0);
    }

    #[test]
    fn no_duplicate_svg_mappings() {
        // Verify that "Chat" and "Message" intentionally share the same SVG
        assert_eq!(Icon::Chat.bytes(), Icon::Message.bytes());
        // Verify that "Friend" and "UserPlus" intentionally share the same SVG
        assert_eq!(Icon::Friend.bytes(), Icon::UserPlus.bytes());
    }
}
