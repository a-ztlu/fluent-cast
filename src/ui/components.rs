//! Reusable WinUI 3 / Fluent Design 2 GPUI components implemented with
//! `#[derive(IntoElement)]` and `RenderOnce`. Keeps per-frame element trees
//! clean and avoids passing entity contexts into stateless visual controls.

use gpui::{
    div, prelude::*, px, relative, AnyElement, App, ClickEvent, Div, ElementId, FontWeight,
    IntoElement, SharedString, Stateful, Window,
};

use super::i18n::Strings;
use super::icons::{fluent_icon, ICON_CHEVRON_DOWN, ICON_CHEVRON_UP, ICON_WIN_CLOSE};
use super::theme::FluentTheme;
use super::{lerp_rgba, smoothstep};

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub struct SectionHeading {
    title: &'static str,
    theme: FluentTheme,
}

impl SectionHeading {
    pub fn new(title: &'static str, theme: FluentTheme) -> Self {
        Self { title, theme }
    }
}

impl RenderOnce for SectionHeading {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        div()
            .pb_1()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.theme.text_primary)
            .child(self.title)
    }
}

/// Production WinUI 3 `SettingsCard` with bare 20px Fluent outline icon.
#[derive(IntoElement)]
pub struct SettingsCard {
    icon_path: &'static str,
    title: &'static str,
    description: SharedString,
    theme: FluentTheme,
    control: AnyElement,
}

impl SettingsCard {
    pub fn new(
        icon_path: &'static str,
        title: &'static str,
        description: impl Into<SharedString>,
        theme: FluentTheme,
        control: impl IntoElement,
    ) -> Self {
        Self {
            icon_path,
            title,
            description: description.into(),
            theme,
            control: control.into_any_element(),
        }
    }
}

impl RenderOnce for SettingsCard {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .py_3()
            .rounded_md()
            .bg(t.card_bg)
            .border_1()
            .border_color(t.card_border)
            .hover(|s| s.bg(t.card_bg_hover))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(fluent_icon(self.icon_path, 20.0, t.accent))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text_primary)
                                    .child(self.title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.text_secondary)
                                    .truncate()
                                    .child(self.description),
                            ),
                    ),
            )
            .child(self.control)
    }
}

#[derive(IntoElement)]
pub struct ToggleSwitch {
    id: ElementId,
    on: bool,
    anim: f32,
    strings: &'static Strings,
    theme: FluentTheme,
    on_click: Option<ClickHandler>,
}

impl ToggleSwitch {
    pub fn new(
        id: impl Into<ElementId>,
        on: bool,
        anim: f32,
        strings: &'static Strings,
        theme: FluentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            on,
            anim,
            strings,
            theme,
            on_click: None,
        }
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for ToggleSwitch {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let eased = smoothstep(self.anim);
        let track_bg = lerp_rgba(gpui::rgba(0x00000000), t.accent, eased);
        let track_border = lerp_rgba(t.toggle_off_border, t.accent, eased);
        let thumb_bg = lerp_rgba(t.toggle_off_thumb, t.text_on_accent, eased);

        div()
            .id(self.id)
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text_secondary)
                    .child(if self.on {
                        self.strings.on
                    } else {
                        self.strings.off
                    }),
            )
            .child(
                div()
                    .w(px(40.0))
                    .h(px(20.0))
                    .px(px(3.0))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_start()
                    .bg(track_bg)
                    .border_1()
                    .border_color(track_border)
                    .child(
                        div()
                            .ml(px(eased * 20.0))
                            .size(px(12.0))
                            .rounded_full()
                            .bg(thumb_bg),
                    ),
            )
            .when_some(self.on_click, |el, handler| {
                el.on_click(move |event, window, cx| handler(event, window, cx))
            })
    }
}

#[derive(IntoElement)]
pub struct ComboButton {
    id: ElementId,
    label: SharedString,
    is_open: bool,
    theme: FluentTheme,
    on_click: Option<ClickHandler>,
}

impl ComboButton {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        is_open: bool,
        theme: FluentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            is_open,
            theme,
            on_click: None,
        }
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for ComboButton {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        div()
            .id(self.id)
            .cursor_pointer()
            .px_3()
            .py_1p5()
            .rounded_sm()
            .bg(if self.is_open {
                t.control_bg_hover
            } else {
                t.control_bg
            })
            .border_1()
            .border_color(if self.is_open {
                t.accent
            } else {
                t.control_border
            })
            .hover(|s| s.bg(t.control_bg_hover))
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.text_primary)
            .child(self.label)
            .child(fluent_icon(
                if self.is_open {
                    ICON_CHEVRON_UP
                } else {
                    ICON_CHEVRON_DOWN
                },
                12.0,
                t.text_secondary,
            ))
            .when_some(self.on_click, |el, handler| {
                el.on_click(move |event, window, cx| handler(event, window, cx))
            })
    }
}

#[derive(IntoElement)]
pub struct AudioMeterRow {
    label: &'static str,
    smoothed_fill: f32,
    enabled: bool,
    theme: FluentTheme,
}

impl AudioMeterRow {
    pub fn new(label: &'static str, smoothed_fill: f32, enabled: bool, theme: FluentTheme) -> Self {
        Self {
            label,
            smoothed_fill,
            enabled,
            theme,
        }
    }
}

impl RenderOnce for AudioMeterRow {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let fill = self.smoothed_fill.clamp(0.0, 1.0);

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_3()
            .child(
                div()
                    .w(px(76.0))
                    .text_xs()
                    .text_color(if self.enabled {
                        t.text_secondary
                    } else {
                        t.text_tertiary
                    })
                    .child(self.label),
            )
            .child(
                div()
                    .flex_1()
                    .h(px(4.0))
                    .rounded_full()
                    .bg(t.track_bg)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(fill))
                            .rounded_full()
                            .bg(if self.enabled {
                                t.accent
                            } else {
                                t.text_tertiary
                            }),
                    ),
            )
    }
}

/// WinUI 3 / Fluent Design 2 Critical `InfoBar` with circular error icon,
/// bold title, wrapping message, optional outlined action buttons, and close button.
/// A single action sits right of the text; two or more stack on their own row
/// below the message so neither the text nor the buttons get cramped.
#[derive(IntoElement)]
pub struct InfoBar {
    title: &'static str,
    message: SharedString,
    theme: FluentTheme,
    actions: Vec<(ElementId, &'static str, ClickHandler)>,
    on_close: Option<(ElementId, ClickHandler)>,
}

impl InfoBar {
    pub fn critical(
        title: &'static str,
        message: impl Into<SharedString>,
        theme: FluentTheme,
    ) -> Self {
        Self {
            title,
            message: message.into(),
            theme,
            actions: Vec::new(),
            on_close: None,
        }
    }

    /// Appends an outlined action button; call repeatedly to add more.
    pub fn action(
        mut self,
        id: impl Into<ElementId>,
        label: &'static str,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.actions.push((id.into(), label, Box::new(handler)));
        self
    }

    pub fn on_close(
        mut self,
        id: impl Into<ElementId>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_close = Some((id.into(), Box::new(handler)));
        self
    }
}

impl RenderOnce for InfoBar {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let bg = if t.is_dark {
            gpui::rgba(0x442726E8)
        } else {
            t.critical_bg
        };
        let border = if t.is_dark {
            gpui::rgba(0xFFFFFF14)
        } else {
            gpui::rgba(0x00000014)
        };
        let badge_glyph = if t.is_dark {
            gpui::rgba(0x2B1414FF)
        } else {
            gpui::rgba(0xFFFFFFFF)
        };
        let btn_bg = if t.is_dark {
            gpui::rgba(0xFFFFFF0D)
        } else {
            gpui::rgba(0xFFFFFFB3)
        };
        let btn_bg_hover = if t.is_dark {
            gpui::rgba(0xFFFFFF18)
        } else {
            gpui::rgba(0xFFFFFFE6)
        };
        let btn_border = if t.is_dark {
            gpui::rgba(0xFFFFFF1F)
        } else {
            gpui::rgba(0x00000020)
        };
        let msg_color = if t.is_dark {
            gpui::rgba(0xFFFFFFE6)
        } else {
            t.text_primary
        };

        let action_button =
            |id: ElementId, label: &'static str, handler: ClickHandler| -> Stateful<Div> {
                div()
                    .id(id)
                    .cursor_pointer()
                    .flex_shrink_0()
                    .h(px(28.0))
                    .px_2p5()
                    .rounded_sm()
                    .bg(btn_bg)
                    .border_1()
                    .border_color(btn_border)
                    .hover(move |s| s.bg(btn_bg_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text_primary)
                    .whitespace_nowrap()
                    .child(label)
                    .on_click(move |event, window, cx| handler(event, window, cx))
            };

        // A lone action sits right of the text; 2+ stack below the message so
        // neither the wrapping text nor the buttons get cramped in a narrow window.
        let mut actions = self.actions.into_iter();
        let inline_action = if actions.len() == 1 { actions.next() } else { None };
        let stacked_actions: Vec<_> = actions.collect();

        div()
            .w_full()
            .px_3()
            .py_2p5()
            .rounded_md()
            .bg(bg)
            .border_1()
            .border_color(border)
            .flex()
            .flex_row()
            .items_center()
            .gap_2p5()
            // Circular critical error badge matching WinUI 3 InfoBar
            .child(
                div()
                    .flex_shrink_0()
                    .size(px(18.0))
                    .rounded_full()
                    .bg(t.critical_text)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(fluent_icon(ICON_WIN_CLOSE, 8.0, badge_glyph)),
            )
            // Bold title + wrapping message
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text_primary)
                            .child(self.title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(msg_color)
                            .child(self.message),
                    )
                    // 2+ actions sit on their own row aligned with the message text
                    .when(!stacked_actions.is_empty(), |el| {
                        el.child(
                            stacked_actions.into_iter().fold(
                                div().flex().flex_row().gap_2().mt_1p5(),
                                |row, (id, label, handler)| {
                                    row.child(action_button(id, label, handler))
                                },
                            ),
                        )
                    }),
            )
            // A single action stays right-aligned next to the text
            .when_some(inline_action, |el, (id, label, handler)| {
                el.child(action_button(id, label, handler))
            })
            // Dismiss close button
            .when_some(self.on_close, |el, (id, handler)| {
                el.child(
                    div()
                        .id(id)
                        .cursor_pointer()
                        .flex_shrink_0()
                        .size(px(26.0))
                        .rounded_sm()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(t.subtle_hover))
                        .child(fluent_icon(ICON_WIN_CLOSE, 10.0, t.text_primary))
                        .on_click(move |event, window, cx| handler(event, window, cx)),
                )
            })
    }
}
