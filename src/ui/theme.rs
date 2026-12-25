//! Windows 11 / WinUI 3 Fluent Design 2 color palette (`FluentTheme`).
//! Resolves `ThemeMode` (`System`, `Dark`, `Light`) against the OS window
//! appearance into translucent card, border, flyout, accent, and status color
//! tokens layered over native Windows 11 Mica.

use gpui::{rgba, Rgba, WindowAppearance};

pub use crate::engine::settings::ThemeMode;

/// Official Windows 11 / WinUI 3 Fluent 2 color tokens with translucent Mica layering.
#[derive(Debug, Clone, Copy)]
pub struct FluentTheme {
    pub is_dark: bool,
    pub layer_surface: Rgba,
    pub card_bg: Rgba,
    pub card_bg_hover: Rgba,
    pub card_border: Rgba,
    pub control_bg: Rgba,
    pub control_bg_hover: Rgba,
    pub control_border: Rgba,
    pub subtle_hover: Rgba,
    pub subtle_selected: Rgba,
    pub divider: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    pub accent: Rgba,
    pub accent_hover: Rgba,
    pub text_on_accent: Rgba,
    pub toggle_off_border: Rgba,
    pub toggle_off_thumb: Rgba,
    pub track_bg: Rgba,
    pub success: Rgba,
    pub critical: Rgba,
    pub critical_text: Rgba,
    pub critical_bg: Rgba,
    pub flyout_bg: Rgba,
    pub flyout_border: Rgba,
    /// WinUI 3 ToolTip surface: opaque stand-in for the in-app acrylic brush.
    pub tooltip_bg: Rgba,
    /// WinUI 3 `SurfaceStrokeColorFlyout` used by the ToolTip border.
    pub tooltip_border: Rgba,
    pub tooltip_text: Rgba,
    /// WinUI 3 `ControlStrongFillColorDefault`: the ScrollBar thumb, which
    /// keeps this color when hovered and dragged.
    pub scrollbar_thumb: Rgba,
    /// Stand-in for the acrylic `ScrollBarTrackFill`, shown while the
    /// scrollbar is expanded.
    pub scrollbar_track: Rgba,
}

impl FluentTheme {
    pub fn resolve(mode: ThemeMode, appearance: WindowAppearance) -> Self {
        let use_dark = match mode {
            ThemeMode::System => matches!(
                appearance,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
        };

        if use_dark {
            Self::dark()
        } else {
            Self::light()
        }
    }

    pub fn dark() -> Self {
        Self {
            is_dark: true,
            layer_surface: rgba(0x272727CC),
            card_bg: rgba(0xFFFFFF0D),
            card_bg_hover: rgba(0xFFFFFF14),
            card_border: rgba(0x00000019),
            control_bg: rgba(0xFFFFFF0F),
            control_bg_hover: rgba(0xFFFFFF17),
            control_border: rgba(0xFFFFFF12),
            subtle_hover: rgba(0xFFFFFF0F),
            subtle_selected: rgba(0xFFFFFF12),
            divider: rgba(0xFFFFFF15),
            text_primary: rgba(0xFFFFFFFF),
            text_secondary: rgba(0xFFFFFFC5),
            text_tertiary: rgba(0xFFFFFF8B),
            accent: rgba(0x60CDFFFF),
            accent_hover: rgba(0x60CDFFE6),
            text_on_accent: rgba(0x000000FF),
            toggle_off_border: rgba(0xFFFFFF8B),
            toggle_off_thumb: rgba(0xFFFFFFC5),
            track_bg: rgba(0xFFFFFF20),
            success: rgba(0x6CCB5FFF),
            critical: rgba(0xC42B1CFF),
            critical_text: rgba(0xFF99A4FF),
            critical_bg: rgba(0x442726CC),
            flyout_bg: rgba(0x28282870),
            flyout_border: rgba(0xFFFFFF14),
            tooltip_bg: rgba(0x2C2C2CFF),
            tooltip_border: rgba(0x33000000),
            tooltip_text: rgba(0xFFFFFFFF),
            scrollbar_thumb: rgba(0xFFFFFF8B),
            scrollbar_track: rgba(0xFFFFFF14),
        }
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,
            layer_surface: rgba(0xF9F9F9D9),
            card_bg: rgba(0xFFFFFFB8),
            card_bg_hover: rgba(0xFFFFFFE8),
            card_border: rgba(0x0000001A),
            control_bg: rgba(0xFFFFFFB3),
            control_bg_hover: rgba(0xF9F9F9D9),
            control_border: rgba(0x00000028),
            subtle_hover: rgba(0x0000000A),
            subtle_selected: rgba(0x0000000D),
            divider: rgba(0x00000016),
            text_primary: rgba(0x000000E4),
            text_secondary: rgba(0x0000009E),
            text_tertiary: rgba(0x00000072),
            accent: rgba(0x005FB8FF),
            accent_hover: rgba(0x005FB8E6),
            text_on_accent: rgba(0xFFFFFFFF),
            toggle_off_border: rgba(0x00000072),
            toggle_off_thumb: rgba(0x0000009E),
            track_bg: rgba(0x00000018),
            success: rgba(0x0F7B0FFF),
            critical: rgba(0xC42B1CFF),
            critical_text: rgba(0xC42B1CFF),
            critical_bg: rgba(0xFDE7E9FF),
            flyout_bg: rgba(0xF9F9F996),
            flyout_border: rgba(0x00000020),
            tooltip_bg: rgba(0xF3F3F3FF),
            tooltip_border: rgba(0x0F000000),
            tooltip_text: rgba(0x000000E4),
            scrollbar_thumb: rgba(0x00000072),
            scrollbar_track: rgba(0x0000000D),
        }
    }
}
