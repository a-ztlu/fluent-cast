//! Custom 36px native Windows 11 Mica titlebar with optional Settings back button,
//! draggable header region, and Minimize/Close caption controls (no Maximize).
//! Titlebar text and icons smoothly dim when the window loses focus.

use gpui::{
    div, prelude::*, px, svg, Context, FontWeight, WindowControlArea,
};

use super::icons::{fluent_icon, ICON_CHEVRON_LEFT, ICON_VIDEO, ICON_WIN_CLOSE, ICON_WIN_MIN};
use super::theme::FluentTheme;
use super::{lerp_rgba, smoothstep, FluentCastApp, Page};

impl FluentCastApp {
    /// Seamless 36px Windows 11 Mica titlebar with Minimize & Close only (no Maximize).
    pub(super) fn render_titlebar(
        &self,
        t: FluentTheme,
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
                            .when(!on_settings, |el| el.pl_3p5())
                            .when(on_settings, |el| el.pl_1())
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .window_control_area(WindowControlArea::Drag)
                            .when(!on_settings, |el| {
                                el.child(
                                    div()
                                        .size(px(18.0))
                                        .rounded_sm()
                                        .bg(t.accent)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(fluent_icon(ICON_VIDEO, 11.0, t.text_on_accent)),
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
