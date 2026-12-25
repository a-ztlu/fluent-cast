//! Embedded SVG icon registry (`EmbeddedAssets`) implementing GPUI's
//! `AssetSource`. Bundles 31 embedded SVG icons (official MIT-licensed
//! Microsoft Fluent UI System Icons, crisp titlebar glyphs, the GitHub mark,
//! and full-color hero and brand artwork) directly into the executable and
//! provides the `fluent_icon`, `color_svg_icon` and `glow_svg_icon` rendering
//! helpers.

use std::borrow::Cow;
use std::sync::{Arc, OnceLock};

use anyhow::Result;
use gpui::{
    div, img, prelude::FluentBuilder, px, svg, AnyElement, AssetSource, IntoElement, ObjectFit,
    ParentElement, RenderImage, Rgba, SharedString, Styled, StyledImage,
};

use super::smoothstep;

pub const ICON_VIDEO: &str = "icons/video.svg";
pub const ICON_RECORD: &str = "icons/record.svg";
pub const ICON_RECORD_STOP: &str = "icons/record_stop.svg";
pub const ICON_HISTORY: &str = "icons/history.svg";
pub const ICON_SAVE: &str = "icons/save.svg";
pub const ICON_TIMER: &str = "icons/timer.svg";
pub const ICON_SPEAKER: &str = "icons/speaker.svg";
pub const ICON_MIC: &str = "icons/mic.svg";
pub const ICON_TOP_SPEED: &str = "icons/top_speed.svg";
pub const ICON_OPTIONS: &str = "icons/options.svg";
pub const ICON_DESKTOP: &str = "icons/desktop.svg";
pub const ICON_DEVELOPER_BOARD: &str = "icons/developer_board.svg";
pub const ICON_VIDEO_CLIP: &str = "icons/video_clip.svg";
pub const ICON_FOLDER: &str = "icons/folder.svg";
pub const ICON_DARK_THEME: &str = "icons/dark_theme.svg";
pub const ICON_SETTINGS: &str = "icons/settings.svg";
pub const ICON_INFO: &str = "icons/info.svg";
pub const ICON_GLOBE: &str = "icons/globe.svg";
pub const ICON_GITHUB: &str = "icons/github.svg";
pub const ICON_KEYBOARD: &str = "icons/keyboard.svg";
pub const ICON_CHEVRON_DOWN: &str = "icons/chevron_down.svg";
pub const ICON_CHEVRON_UP: &str = "icons/chevron_up.svg";
pub const ICON_CHEVRON_LEFT: &str = "icons/chevron_left.svg";
pub const ICON_CHEVRON_RIGHT: &str = "icons/chevron_right.svg";
pub const ICON_RECORD_GLOW: &str = "icons/record_glow.svg";
pub const ICON_REPLAY_GLOW: &str = "icons/app_icon.svg";
/// The Record tile artwork without its halo: a crisp ring plus the centre dot.
pub const ICON_RECORD_NOGLOW: &str = "icons/record_noglow.svg";
/// The Instant Replay tile artwork without its glow filters.
pub const ICON_REPLAY_NOGLOW: &str = "icons/replay_noglow.svg";
pub const ICON_WIN_MIN: &str = "icons/win_min.svg";
pub const ICON_WIN_CLOSE: &str = "icons/win_close.svg";
/// Full-color brand icon (`assets/logo_icon.svg`) shown in Settings → About.
pub const ICON_BRAND_LOGO: &str = "brand/logo_icon.svg";
/// The same icon cropped to a square around its artwork, for small slots such as
/// the titlebar, where the halo margins of the full canvas would shrink it.
/// Derived from `ICON_BRAND_LOGO` when first requested; there is no file behind it.
pub const ICON_BRAND_LOGO_SMALL: &str = "brand/logo_icon_small.svg";

/// Root element of `assets/logo_icon.svg`, and the one swapped in for
/// `ICON_BRAND_LOGO_SMALL`: a 960-unit square centred on the artwork.
const BRAND_LOGO_ROOT: &str = concat!(
    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1024\" height=\"1024\" ",
    "viewBox=\"0 0 1024 1024\" role=\"img\" aria-labelledby=\"title desc\">"
);
const BRAND_LOGO_SMALL_ROOT: &str =
    "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"32 24 960 960\">";

const ALL_ICONS: &[(&str, &[u8])] = &[
    (ICON_VIDEO, include_bytes!("../../assets/icons/video.svg")),
    (ICON_RECORD, include_bytes!("../../assets/icons/record.svg")),
    (
        ICON_RECORD_STOP,
        include_bytes!("../../assets/icons/record_stop.svg"),
    ),
    (
        ICON_HISTORY,
        include_bytes!("../../assets/icons/history.svg"),
    ),
    (ICON_SAVE, include_bytes!("../../assets/icons/save.svg")),
    (ICON_TIMER, include_bytes!("../../assets/icons/timer.svg")),
    (
        ICON_SPEAKER,
        include_bytes!("../../assets/icons/speaker.svg"),
    ),
    (ICON_MIC, include_bytes!("../../assets/icons/mic.svg")),
    (
        ICON_TOP_SPEED,
        include_bytes!("../../assets/icons/top_speed.svg"),
    ),
    (
        ICON_OPTIONS,
        include_bytes!("../../assets/icons/options.svg"),
    ),
    (
        ICON_DESKTOP,
        include_bytes!("../../assets/icons/desktop.svg"),
    ),
    (
        ICON_DEVELOPER_BOARD,
        include_bytes!("../../assets/icons/developer_board.svg"),
    ),
    (
        ICON_VIDEO_CLIP,
        include_bytes!("../../assets/icons/video_clip.svg"),
    ),
    (ICON_FOLDER, include_bytes!("../../assets/icons/folder.svg")),
    (
        ICON_DARK_THEME,
        include_bytes!("../../assets/icons/dark_theme.svg"),
    ),
    (
        ICON_SETTINGS,
        include_bytes!("../../assets/icons/settings.svg"),
    ),
    (ICON_INFO, include_bytes!("../../assets/icons/info.svg")),
    (ICON_GLOBE, include_bytes!("../../assets/icons/globe.svg")),
    (ICON_GITHUB, include_bytes!("../../assets/icons/github.svg")),
    (
        ICON_KEYBOARD,
        include_bytes!("../../assets/icons/keyboard.svg"),
    ),
    (
        ICON_CHEVRON_DOWN,
        include_bytes!("../../assets/icons/chevron_down.svg"),
    ),
    (
        ICON_CHEVRON_UP,
        include_bytes!("../../assets/icons/chevron_up.svg"),
    ),
    (
        ICON_CHEVRON_LEFT,
        include_bytes!("../../assets/icons/chevron_left.svg"),
    ),
    (
        ICON_CHEVRON_RIGHT,
        include_bytes!("../../assets/icons/chevron_right.svg"),
    ),
    (
        ICON_RECORD_GLOW,
        include_bytes!("../../assets/icons/record_glow.svg"),
    ),
    (
        ICON_REPLAY_GLOW,
        include_bytes!("../../assets/icons/app_icon.svg"),
    ),
    (
        ICON_RECORD_NOGLOW,
        include_bytes!("../../assets/icons/record_noglow.svg"),
    ),
    (
        ICON_REPLAY_NOGLOW,
        include_bytes!("../../assets/icons/replay_noglow.svg"),
    ),
    (
        ICON_WIN_MIN,
        include_bytes!("../../assets/icons/win_min.svg"),
    ),
    (
        ICON_WIN_CLOSE,
        include_bytes!("../../assets/icons/win_close.svg"),
    ),
    (
        ICON_BRAND_LOGO,
        include_bytes!("../../assets/logo_icon.svg"),
    ),
];

/// Embeds all Fluent UI System Icon SVGs directly inside `fluent-cast.exe`.
pub struct EmbeddedAssets;

impl AssetSource for EmbeddedAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(embedded_icon_bytes(path).map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        if path.is_empty() || path == "icons" || path == "icons/" {
            Ok(ALL_ICONS
                .iter()
                .map(|(icon_path, _)| SharedString::from(*icon_path))
                .collect())
        } else {
            Ok(Vec::new())
        }
    }
}

/// Returns the raw embedded SVG bytes for `path`, if registered.
pub fn embedded_icon_bytes(path: &str) -> Option<&'static [u8]> {
    if path == ICON_BRAND_LOGO_SMALL {
        return Some(brand_logo_small_bytes());
    }
    ALL_ICONS
        .iter()
        .find(|(icon_path, _)| *icon_path == path)
        .map(|(_, bytes)| *bytes)
}

/// `ICON_BRAND_LOGO` with only its root `<svg>` element replaced, so the canvas
/// is the artwork instead of the full 1024 square. The artwork markup is shared
/// verbatim with the full icon.
fn brand_logo_small_bytes() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| {
        let full = embedded_icon_bytes(ICON_BRAND_LOGO)
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .unwrap_or_default();
        match full.strip_prefix(BRAND_LOGO_ROOT) {
            Some(body) => format!("{BRAND_LOGO_SMALL_ROOT}{body}"),
            // Not the markup this crop was written for: show the full icon rather than nothing.
            None => full,
        }
        .into_bytes()
    })
}

/// Renders a crisp, theme-tinted Fluent UI SVG icon at `size_px`.
pub fn fluent_icon(path: &'static str, size_px: f32, color: Rgba) -> impl IntoElement {
    svg().path(path).size(px(size_px)).text_color(color)
}

/// Renders an embedded multi-color SVG (preserving gradients and glows) at `size_px`.
/// Uses a pre-rasterized 1:1 device-pixel `RenderImage` when available to avoid bilinear aliasing.
pub fn color_svg_icon(
    cached: Option<Arc<RenderImage>>,
    fallback_path: &'static str,
    size_px: f32,
) -> impl IntoElement {
    let el = match cached {
        Some(image) => img(image),
        None => img(fallback_path),
    };
    el.flex_shrink_0()
        .size(px(size_px))
        .object_fit(ObjectFit::Contain)
}

/// Renders a tile icon that lights up: the flat artwork stays painted and the
/// glowing artwork fades in over it as `glow_t` goes from 0 to 1 (eased), so
/// the solid shapes never turn translucent mid-fade. At either end only the
/// artwork for that state is painted.
pub fn glow_svg_icon(
    flat: Option<Arc<RenderImage>>,
    flat_path: &'static str,
    glow: Option<Arc<RenderImage>>,
    glow_path: &'static str,
    glow_t: f32,
    size_px: f32,
) -> AnyElement {
    let glow_t = smoothstep(glow_t);
    div()
        .relative()
        .flex_shrink_0()
        .size(px(size_px))
        .when(glow_t < 0.999, |el| {
            el.child(color_svg_icon(flat, flat_path, size_px))
        })
        .when(glow_t > 0.001, |el| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(glow_t)
                    .child(color_svg_icon(glow, glow_path, size_px)),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{size, DevicePixels, SvgRenderer, SvgSize};

    #[test]
    fn all_embedded_svg_icons_load_valid_xml() {
        let assets = EmbeddedAssets;
        assert_eq!(ALL_ICONS.len(), 31);
        for (path, _) in ALL_ICONS {
            let bytes = assets
                .load(path)
                .expect("asset load ok")
                .unwrap_or_else(|| panic!("missing icon asset: {path}"));
            let text = std::str::from_utf8(&bytes).expect("icon utf-8");
            assert!(text.contains("<svg"), "missing <svg in {path}");
            assert!(text.contains("</svg>"), "missing </svg> in {path}");
        }
        assert_eq!(assets.list("icons").expect("list ok").len(), 31);
    }

    #[test]
    fn full_color_artwork_parses_and_rasterizes() {
        // The artwork that goes through `color_svg_image` relies on gradients,
        // filters, and masks, so make sure GPUI's renderer accepts each file.
        let renderer = SvgRenderer::new(Arc::new(EmbeddedAssets));
        for path in [
            ICON_BRAND_LOGO,
            ICON_BRAND_LOGO_SMALL,
            ICON_RECORD_GLOW,
            ICON_REPLAY_GLOW,
            ICON_RECORD_NOGLOW,
            ICON_REPLAY_NOGLOW,
        ] {
            let bytes =
                embedded_icon_bytes(path).unwrap_or_else(|| panic!("missing icon asset: {path}"));
            let parsed = renderer.parse_svg(bytes).expect("artwork parses");
            let image = renderer
                .render_parsed(
                    &parsed,
                    SvgSize::ExactSize(size(DevicePixels(64), DevicePixels(64))),
                )
                .expect("artwork rasterizes");
            assert_eq!(image.size(0), size(DevicePixels(64), DevicePixels(64)));
        }
    }

    #[test]
    fn small_brand_logo_is_the_full_icon_cropped_to_its_artwork() {
        let full = std::str::from_utf8(embedded_icon_bytes(ICON_BRAND_LOGO).unwrap()).unwrap();
        let body = full
            .strip_prefix(BRAND_LOGO_ROOT)
            .expect("assets/logo_icon.svg starts with the root element the crop replaces");
        let small =
            std::str::from_utf8(embedded_icon_bytes(ICON_BRAND_LOGO_SMALL).unwrap()).unwrap();
        // Only the root element differs; the artwork markup is shared verbatim.
        assert_eq!(small, format!("{BRAND_LOGO_SMALL_ROOT}{body}"));
        assert!(EmbeddedAssets
            .load(ICON_BRAND_LOGO_SMALL)
            .unwrap()
            .is_some());
    }
}
