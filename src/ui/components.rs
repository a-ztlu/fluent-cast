//! Reusable WinUI 3 / Fluent Design 2 GPUI components implemented with
//! `#[derive(IntoElement)]` and `RenderOnce`. Keeps per-frame element trees
//! clean and avoids passing entity contexts into stateless visual controls.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, div, prelude::*, px, relative, AnyElement, App, ClickEvent, Context, Div, ElementId,
    FontWeight, IntoElement, Pixels, Render, SharedString, Stateful, TextRun, Window,
};

use crate::engine::settings::Language;

use super::i18n::Strings;
use super::icons::{
    fluent_icon, ICON_CHEVRON_DOWN, ICON_CHEVRON_RIGHT, ICON_CHEVRON_UP, ICON_WIN_CLOSE,
};
use super::theme::FluentTheme;
use super::{lerp_rgba, smoothstep, ui_font};

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// WinUI 3 `ToolTipMaxWidth`: widest a tooltip gets before its text wraps.
const TOOLTIP_MAX_WIDTH: f32 = 320.0;
/// WinUI 3 `ToolTipBorderPadding` is `9,6,9,8`, plus the 1px border.
const TOOLTIP_PAD_X: f32 = 9.0;
const TOOLTIP_PAD_TOP: f32 = 6.0;
const TOOLTIP_PAD_BOTTOM: f32 = 8.0;
/// Widest a `ComboButton` may grow. Past this its label ellipsizes so the
/// card header and description keep their share of the 372px-wide window.
const COMBO_BUTTON_MAX_WIDTH: f32 = 160.0;
/// WinUI 3 `SettingsCardActionIconMaxSize` and the extra left margin of
/// `SettingsCardActionIconMargin` (`14`) beyond the card's 12px gap, for the
/// chevron of a clickable card.
const ACTION_ICON_SIZE: f32 = 13.0;
const ACTION_ICON_EXTRA_MARGIN: f32 = 2.0;

/// A tooltip is clamped inside its own window by GPUI, so in a narrow window
/// (the dropdown popups) it has to stay narrower than WinUI's 320px cap.
fn tooltip_max_width(viewport_width: f32) -> f32 {
    TOOLTIP_MAX_WIDTH.min((viewport_width - 16.0).max(0.0))
}

/// Outer width of a tooltip whose text is `text_width` px on one line: hug the
/// text, but let it wrap rather than grow past `max_width`.
fn tooltip_width(text_width: f32, max_width: f32) -> f32 {
    let frame = 2.0 * (TOOLTIP_PAD_X + 1.0);
    (text_width + frame).min(max_width.max(frame))
}

/// GPUI's rule for ellipsized text: the line is only cut when it does not fit.
fn overflows(text_width: f32, available_width: f32) -> bool {
    text_width > available_width
}

/// Widest a line of `text` gets when shaped with `runs` and not wrapped.
fn widest_line(text: SharedString, font_size: Pixels, runs: &[TextRun], window: &Window) -> f32 {
    window
        .text_system()
        .shape_text(text, font_size, runs, None, None)
        .map(|lines| lines.iter().map(|line| f32::from(line.width())).fold(0.0, f32::max))
        .unwrap_or(0.0)
}

/// Width of `text` as a single line under the style GPUI is about to draw it
/// with, which is the same width GPUI compares against when truncating.
fn styled_line_width(text: SharedString, window: &Window) -> f32 {
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let runs = [style.to_run(text.len())];
    widest_line(text, font_size, &runs, window)
}

/// WinUI 3 ToolTip: 12px primary text on an opaque stand-in for the in-app
/// acrylic surface, 1px flyout stroke, 4px radius, wrapping at 320px.
struct FluentTooltip {
    text: SharedString,
    theme: FluentTheme,
    language: Language,
}

impl Render for FluentTooltip {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // A tooltip is laid out as its own root, so it inherits neither the
        // app font nor a wrap width: measure the line and size the box to it.
        let runs = [TextRun {
            len: self.text.len(),
            font: ui_font(self.language),
            ..TextRun::default()
        }];
        let text_width = widest_line(self.text.clone(), px(12.0), &runs, window);
        let max_width = tooltip_max_width(f32::from(window.viewport_size().width));
        div()
            .w(px(tooltip_width(text_width, max_width)))
            .font(ui_font(self.language))
            .text_xs()
            .text_color(self.theme.tooltip_text)
            .pt(px(TOOLTIP_PAD_TOP))
            .pb(px(TOOLTIP_PAD_BOTTOM))
            .px(px(TOOLTIP_PAD_X))
            .rounded(px(4.0))
            .bg(self.theme.tooltip_bg)
            .border_1()
            .border_color(self.theme.tooltip_border)
            .shadow_lg()
            .child(self.text.clone())
    }
}

/// Zero-size stand-in so a label that fits never shows a tooltip.
struct NoTooltip;

impl Render for NoTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Single-line text that ellipsizes when it does not fit and reveals the full
/// value in a Fluent tooltip only when something was actually cut off.
/// Inherits the surrounding text style (font, size, weight, color).
#[derive(IntoElement)]
pub struct TruncatingText {
    id: ElementId,
    text: SharedString,
    theme: FluentTheme,
    language: Language,
}

impl TruncatingText {
    pub fn new(
        id: impl Into<ElementId>,
        text: impl Into<SharedString>,
        theme: FluentTheme,
        language: Language,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            theme,
            language,
        }
    }
}

impl RenderOnce for TruncatingText {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        // Filled during prepaint with whether the laid-out line was cut off.
        let is_truncated = Rc::new(Cell::new(false));
        let probe = Rc::clone(&is_truncated);
        let probe_text = self.text.clone();
        let (text, theme, language) = (self.text, self.theme, self.language);
        div()
            .id(self.id)
            .relative()
            .min_w_0()
            .truncate()
            .child(text.clone())
            .child(div().absolute().inset_0().child(canvas(
                move |bounds, window, _| {
                    let width = styled_line_width(probe_text, window);
                    probe.set(overflows(width, f32::from(bounds.size.width)));
                },
                |_, _, _, _| {},
            )))
            .tooltip(move |_, cx| {
                // The builder runs after the hover delay, so the probe already
                // holds the value from the last painted frame.
                if is_truncated.get() {
                    cx.new(|_| FluentTooltip {
                        text: text.clone(),
                        theme,
                        language,
                    })
                    .into()
                } else {
                    cx.new(|_| NoTooltip).into()
                }
            })
    }
}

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
/// Like WinUI, the header and description wrap and the icon, text block, and
/// trailing control stay vertically centered as the card grows.
#[derive(IntoElement)]
pub struct SettingsCard {
    icon_path: &'static str,
    title: &'static str,
    description: SharedString,
    theme: FluentTheme,
    /// Trailing control; `None` when the card has none (WinUI 3 collapses an
    /// empty `Content`).
    control: Option<AnyElement>,
    /// Set (with the UI language) when the description is a single-line value
    /// such as a path or monitor name and should ellipsize instead of wrap.
    truncating_description: Option<Language>,
    /// WinUI 3 `IsClickEnabled`: the element id taking the click and its handler.
    on_click: Option<(ElementId, ClickHandler)>,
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
            control: Some(control.into_any_element()),
            truncating_description: None,
            on_click: None,
        }
    }

    /// Card with a header and description only, like a WinUI 3 `SettingsCard`
    /// whose `Content` is empty.
    pub fn informational(
        icon_path: &'static str,
        title: &'static str,
        description: impl Into<SharedString>,
        theme: FluentTheme,
    ) -> Self {
        Self {
            control: None,
            ..Self::new(icon_path, title, description, theme, div())
        }
    }

    /// Keeps the description on one line with an ellipsis and shows the full
    /// value in a tooltip when it is cut off.
    pub fn truncating_description(mut self, language: Language) -> Self {
        self.truncating_description = Some(language);
        self
    }

    /// Makes the whole card clickable like a WinUI 3 `SettingsCard` with
    /// `IsClickEnabled` set, which shows an action chevron on the right.
    pub fn on_click(
        mut self,
        id: impl Into<ElementId>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some((id.into(), Box::new(handler)));
        self
    }
}

impl RenderOnce for SettingsCard {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let description: AnyElement = match self.truncating_description {
            Some(language) => TruncatingText::new(
                (ElementId::from(self.title), "description"),
                self.description,
                t,
                language,
            )
            .into_any_element(),
            None => self.description.into_any_element(),
        };
        let card = div()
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
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .child(fluent_icon(self.icon_path, 20.0, t.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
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
                                    .child(description),
                            ),
                    ),
            )
            .children(self.control);
        match self.on_click {
            Some((id, handler)) => card
                // WinUI 3 action icon: after the content column, in the primary text color.
                .child(
                    div()
                        .flex_shrink_0()
                        .ml(px(ACTION_ICON_EXTRA_MARGIN))
                        .child(fluent_icon(
                            ICON_CHEVRON_RIGHT,
                            ACTION_ICON_SIZE,
                            t.text_primary,
                        )),
                )
                .id(id)
                .cursor_pointer()
                .on_click(move |event, window, cx| handler(event, window, cx))
                .into_any_element(),
            None => card.into_any_element(),
        }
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
    language: Language,
    on_click: Option<ClickHandler>,
}

impl ComboButton {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        is_open: bool,
        theme: FluentTheme,
        language: Language,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            is_open,
            theme,
            language,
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
        let label_id = (self.id.clone(), "label");
        div()
            .id(self.id)
            .cursor_pointer()
            .max_w(px(COMBO_BUTTON_MAX_WIDTH))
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
            .child(TruncatingText::new(label_id, self.label, t, self.language))
            .child(div().flex_shrink_0().child(fluent_icon(
                if self.is_open {
                    ICON_CHEVRON_UP
                } else {
                    ICON_CHEVRON_DOWN
                },
                12.0,
                t.text_secondary,
            )))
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
/// Actions keep their place whatever the text does: they sit between the text
/// and the close button, a single one in that row, two or more stacked in it.
#[derive(IntoElement)]
pub struct InfoBar {
    title: &'static str,
    message: SharedString,
    theme: FluentTheme,
    actions: Vec<(ElementId, &'static str, ClickHandler)>,
    on_close: Option<(ElementId, ClickHandler)>,
}

/// Where an `InfoBar` puts its action buttons relative to the text.
#[derive(Debug, PartialEq)]
enum InfoBarActionLayout {
    /// None, or one that sits in the row beside the text.
    Inline,
    /// Several, stacked in a column between the text and the close button. Side
    /// by side they would leave the message too little width in the 372px window.
    Stacked,
}

fn info_bar_action_layout(action_count: usize) -> InfoBarActionLayout {
    if action_count <= 1 {
        InfoBarActionLayout::Inline
    } else {
        InfoBarActionLayout::Stacked
    }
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

        let close_button =
            |id: ElementId, handler: ClickHandler| -> Stateful<Div> {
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
                    .on_click(move |event, window, cx| handler(event, window, cx))
            };

        // The text wraps on its own and never moves the buttons: they always sit
        // between it and the close button. One (or none) simply joins that row;
        // several stack there, because side by side they would starve the text.
        let mut actions = self.actions.into_iter();
        let (inline_action, stacked_actions): (Option<_>, Vec<_>) =
            match info_bar_action_layout(actions.len()) {
                InfoBarActionLayout::Inline => (actions.next(), Vec::new()),
                InfoBarActionLayout::Stacked => (None, actions.collect()),
            };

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
                    ),
            )
            // Several actions stack in a column between the text and the close button
            .when(!stacked_actions.is_empty(), |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .items_stretch()
                        .gap_1p5()
                        .children(
                            stacked_actions
                                .into_iter()
                                .map(|(id, label, handler)| action_button(id, label, handler)),
                        ),
                )
            })
            // A single action joins the row as it is
            .when_some(inline_action, |el, (id, label, handler)| {
                el.child(action_button(id, label, handler))
            })
            // Dismiss close button
            .when_some(self.on_close, |el, (id, handler)| {
                el.child(close_button(id, handler))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_hugs_short_text_and_wraps_long_text() {
        // 100px of text inside the 20px padding + border frame.
        assert!((tooltip_width(100.0, 320.0) - 120.0).abs() < 0.01);
        // Long text stops at the cap and wraps inside it instead.
        assert!((tooltip_width(600.0, 320.0) - 320.0).abs() < 0.01);
        // Exactly at the cap still fits on one line.
        assert!((tooltip_width(300.0, 320.0) - 320.0).abs() < 0.01);
    }

    #[test]
    fn tooltip_stays_inside_its_window_and_frame() {
        // A narrow window (the dropdown popups) tightens WinUI's 320px cap.
        assert!((tooltip_max_width(240.0) - 224.0).abs() < 0.01);
        assert!((tooltip_width(600.0, tooltip_max_width(240.0)) - 224.0).abs() < 0.01);
        assert!((tooltip_max_width(1920.0) - 320.0).abs() < 0.01);
        assert!((tooltip_max_width(8.0) - 0.0).abs() < 0.01);
        // Never narrower than its own frame, even in a tiny window.
        assert!((tooltip_width(100.0, 0.0) - 20.0).abs() < 0.01);
    }

    #[test]
    fn text_is_cut_only_when_it_does_not_fit() {
        assert!(!overflows(80.0, 80.0));
        assert!(!overflows(79.5, 80.0));
        assert!(overflows(80.5, 80.0));
    }

    #[test]
    fn infobar_stacks_only_when_several_actions_would_crowd_the_text() {
        assert_eq!(info_bar_action_layout(0), InfoBarActionLayout::Inline);
        assert_eq!(info_bar_action_layout(1), InfoBarActionLayout::Inline);
        assert_eq!(info_bar_action_layout(2), InfoBarActionLayout::Stacked);
        assert_eq!(info_bar_action_layout(3), InfoBarActionLayout::Stacked);
    }
}
