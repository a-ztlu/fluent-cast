//! Custom 36px native Windows 11 Mica titlebar with the brand icon, optional
//! Settings back button, draggable header region, and Minimize/Close caption
//! controls (no Maximize). Titlebar text and icons smoothly dim when the window
//! loses focus.

use gpui::{
    div, prelude::*, px, svg, Context, FontWeight, WindowControlArea,
};

use super::icons::{
    color_svg_icon, fluent_icon, ICON_BRAND_LOGO_SMALL, ICON_CHEVRON_LEFT, ICON_WIN_CLOSE,
    ICON_WIN_MIN,
};
use super::theme::FluentTheme;
use super::{lerp_rgba, smoothstep, FluentCastApp, Page};

/// Slot of the brand icon left of the title. The artwork fills about 86% of it;
/// the rest is the icon's own margin around the glass panes.
const TITLEBAR_LOGO_SIZE: f32 = 22.0;
/// Left edge the artwork of the logo lines up with: the 16px gutter of the page content.
const TITLEBAR_LOGO_LEFT: f32 = 16.0;
/// Share of the slot that is empty left of the artwork (67 of the 960 units of
/// the cropped canvas, see `icons.rs`).
const TITLEBAR_LOGO_SIDE_MARGIN: f32 = 67.0 / 960.0;
/// The title is raised 1px, and its capitals are centred a further 0.6px above
/// their line box. The logo is raised by the same amount so it lines up with
/// the capitals rather than with the row.
const TITLEBAR_LOGO_RAISE: f32 = 1.6;

impl FluentCastApp {
    /// Seamless 36px Windows 11 Mica titlebar with Minimize & Close only (no Maximize).
    pub(super) fn render_titlebar(
        &self,
        t: FluentTheme,
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let on_settings = self.page == Page::Settings;
        let caption_fg = lerp_rgba(
            t.text_tertiary,
            t.text_primary,
            smoothstep(self.window_active_anim),
        );

        div()
            .w_full()
            .h(px(36.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    // Optional WinUI 3 Back button when on Settings page
                    .when(on_settings, |el| {
                        el.child(
                            div()
                                .id("btn-back")
                                .cursor_pointer()
                                .w(px(40.0))
                                .h_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(t.subtle_hover))
                                .child(fluent_icon(ICON_CHEVRON_LEFT, 15.0, caption_fg))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.navigate_to_main(window, cx);
                                })),
                        )
                    })
                    // Draggable title region
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .when(!on_settings, |el| {
                                el.pl(px(
                                    TITLEBAR_LOGO_LEFT
                                        - TITLEBAR_LOGO_SIZE * TITLEBAR_LOGO_SIDE_MARGIN,
                                ))
                            })
                            .when(on_settings, |el| el.pl_1())
                            .flex()
                            .flex_row()
                            .items_center()
                            // The logo carries its own margin, so the gap to the
                            // title is a little tighter than the old 8px.
                            .gap_1p5()
                            .window_control_area(WindowControlArea::Drag)
                            .when(!on_settings, |el| {
                                el.child(
                                    div()
                                        .relative()
                                        .top(px(-TITLEBAR_LOGO_RAISE))
                                        .size(px(TITLEBAR_LOGO_SIZE))
                                        .child(color_svg_icon(
                                            self.color_svg_image(
                                                ICON_BRAND_LOGO_SMALL,
                                                TITLEBAR_LOGO_SIZE,
                                                scale_factor,
                                                cx,
                                            ),
                                            ICON_BRAND_LOGO_SMALL,
                                            TITLEBAR_LOGO_SIZE,
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .relative()
                                    .top(px(-1.0))
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(caption_fg)
                                    .child("Fluent Cast"),
                            ),
                    ),
            )
            // Right native caption buttons: Minimize and Close ONLY
            .child(
                div()
                    .h_full()
                    .flex()
                    .flex_row()
                    .child(
                        div()
                            .id("win-min")
                            .w(px(46.0))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .window_control_area(WindowControlArea::Min)
                            .hover(|s| s.bg(t.subtle_hover))
                            .child(fluent_icon(ICON_WIN_MIN, 10.0, caption_fg)),
                    )
                    .child(
                        div()
                            .id("win-close")
                            .group("win-close-btn")
                            .w(px(46.0))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .window_control_area(WindowControlArea::Close)
                            .hover(|s| s.bg(t.critical))
                            .child(
                                svg()
                                    .path(ICON_WIN_CLOSE)
                                    .size(px(10.0))
                                    .text_color(caption_fg)
                                    .group_hover("win-close-btn", |s| {
                                        s.text_color(gpui::rgba(0xFFFFFFFF))
                                    }),
                            ),
                    ),
            )
    }
}
