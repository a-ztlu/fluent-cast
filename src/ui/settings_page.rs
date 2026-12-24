//! WinUI 3 Settings page view for Fluent Cast.
//! Uses `RenderOnce` components from `components.rs`, native non-activating
//! DWM-blurred `WindowKind::PopUp` dropdown menus, and typed `DropdownAction`
//! values (no per-item boxed closures) for Audio, Replay Length, Video &
//! Appearance, Language, Output Folder, and customizable Hotkeys.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    canvas, div, ease_out_quint, point, prelude::*, px, size, Animation, AnimationExt as _,
    AnyElement, Bounds, Context, ElementId, FontWeight, PathPromptOptions, Pixels, Point,
    SharedString, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWCP_ROUND, DWMWA_TRANSITIONS_FORCEDISABLED,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GetWindowLongPtrW, SetWindowLongPtrW, GWLP_HWNDPARENT,
    GWLP_WNDPROC, GWL_EXSTYLE, MA_NOACTIVATE, WM_MOUSEACTIVATE, WNDPROC, WS_EX_NOACTIVATE,
};

use crate::engine::hotkeys::HotkeySlot;
use crate::engine::settings::{Language, ThemeMode};
use crate::engine::EngineSnapshot;

use super::components::{
    AudioMeterRow, ComboButton, InfoBar, SectionHeading, SettingsCard, ToggleSwitch,
    TruncatingText,
};
use super::i18n::Strings;
use super::icons::{
    fluent_icon, ICON_CHEVRON_DOWN, ICON_CHEVRON_UP, ICON_DARK_THEME, ICON_DESKTOP,
    ICON_DEVELOPER_BOARD, ICON_FOLDER, ICON_GLOBE, ICON_INFO, ICON_KEYBOARD, ICON_MIC,
    ICON_OPTIONS, ICON_SAVE, ICON_SPEAKER, ICON_TOP_SPEED,
};
use super::theme::FluentTheme;
use super::{
    open_folder_in_explorer, ui_font, FluentCastApp, HotkeyConflictNotice, OpenDropdown,
    REPLAY_STOPS,
};

static POPUP_PREV_WNDPROC: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn popup_noactivate_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Keep the owner window active so Windows 11 Mica stays vivid behind the popup.
    if msg == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    let prev_raw = POPUP_PREV_WNDPROC.load(Ordering::Acquire);
    if prev_raw != 0 {
        let prev: WNDPROC = std::mem::transmute(prev_raw);
        CallWindowProcW(prev, hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn configure_dropdown_popup(window: &Window, owner_hwnd: isize, is_dark: bool) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get() as HWND;
    let proc_ptr = popup_noactivate_wndproc as *const () as isize;
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style | WS_EX_NOACTIVATE as isize);

        let prev = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, proc_ptr);
        if prev != 0 && prev != proc_ptr {
            POPUP_PREV_WNDPROC.store(prev, Ordering::Release);
        }

        if owner_hwnd != 0 {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner_hwnd);
        }

        let disable_transitions: i32 = 1;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED as u32,
            (&disable_transitions as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );

        let corner_pref: i32 = DWMWCP_ROUND;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&corner_pref as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );

        let dark_val: i32 = if is_dark { 1 } else { 0 };
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&dark_val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

struct DropdownPopupView {
    parent: WeakEntity<FluentCastApp>,
    id: &'static str,
    items: Vec<(String, bool, DropdownAction)>,
    theme: FluentTheme,
    language: Language,
}

impl Render for DropdownPopupView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let id = self.id;
        let parent = self.parent.clone();

        div()
            .size_full()
            .p_1()
            .rounded(px(8.0))
            .bg(t.flyout_bg)
            .border_1()
            .border_color(t.flyout_border)
            .flex()
            .flex_col()
            .gap_0p5()
            .font(ui_font(self.language))
            .children(self.items.iter().enumerate().map(|(idx, (opt_label, selected, action))| {
                let opt_label = opt_label.clone();
                let selected = *selected;
                let action = *action;
                let parent_for_click = parent.clone();
                let item_id = SharedString::from(format!("{id}-opt-{idx}"));
                div()
                    .id(item_id.clone())
                    .cursor_pointer()
                    .h(px(32.0))
                    .px_2()
                    .rounded_md()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2p5()
                    .bg(if selected {
                        t.subtle_selected
                    } else {
                        gpui::rgba(0x00000000)
                    })
                    .hover(|s| s.bg(t.subtle_hover))
                    // WinUI 3 left vertical accent indicator pill
                    .child(
                        div()
                            .w(px(3.0))
                            .h(px(16.0))
                            .rounded_full()
                            .bg(if selected {
                                t.accent
                            } else {
                                gpui::rgba(0x00000000)
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_weight(if selected {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(t.text_primary)
                            .child(TruncatingText::new(
                                (ElementId::from(item_id), "label"),
                                opt_label,
                                t,
                                self.language,
                            )),
                    )
                    .on_click(move |_, popup_window, cx| {
                        let _ = parent_for_click.update(cx, |this, cx| {
                            this.apply_dropdown_action(action);
                            this.close_dropdown(cx);
                            cx.notify();
                        });
                        popup_window.remove_window();
                    })
            }))
            .with_animation(
                SharedString::from(format!("dd-popup-enter-{id}")),
                Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                |el, d| el.opacity(0.2 + 0.8 * d),
            )
    }
}

fn estimate_popup_width(items: &[(String, bool, DropdownAction)]) -> f32 {
    let max_text_w = items
        .iter()
        .map(|(label, _, _)| {
            label
                .chars()
                .map(|c| if c.is_ascii() { 7.2 } else { 13.5 })
                .sum::<f32>()
        })
        .fold(0.0_f32, f32::max);
    (max_text_w + 36.0).clamp(152.0, 260.0)
}

fn compute_dropdown_popup_bounds(
    main_bounds: Bounds<Pixels>,
    button_bounds: Bounds<Pixels>,
    display_bounds: Option<Bounds<Pixels>>,
    items: &[(String, bool, DropdownAction)],
    prefer_above: bool,
) -> Bounds<Pixels> {
    let popup_w = estimate_popup_width(items);
    let count = items.len();
    let popup_h = (count as f32) * 32.0 + (count.saturating_sub(1) as f32) * 2.0 + 10.0;

    let main_x = f32::from(main_bounds.origin.x);
    let main_y = f32::from(main_bounds.origin.y);
    let btn_right = main_x + f32::from(button_bounds.right());
    let btn_top = main_y + f32::from(button_bounds.top());
    let btn_bottom = main_y + f32::from(button_bounds.bottom());

    let mut x = btn_right - popup_w;
    let mut y = if prefer_above {
        btn_top - 4.0 - popup_h
    } else {
        btn_bottom + 4.0
    };

    if let Some(disp) = display_bounds {
        let margin = 8.0;
        let min_x = f32::from(disp.left()) + margin;
        let max_x = (f32::from(disp.right()) - margin - popup_w).max(min_x);
        let min_y = f32::from(disp.top()) + margin;
        let max_y = (f32::from(disp.bottom()) - margin - popup_h).max(min_y);

        if prefer_above {
            if y < min_y {
                y = btn_bottom + 4.0;
            }
        } else if y + popup_h > f32::from(disp.bottom()) - margin {
            y = btn_top - 4.0 - popup_h;
        }
        x = x.clamp(min_x, max_x);
        y = y.clamp(min_y, max_y);
    }

    Bounds::new(point(px(x), px(y)), size(px(popup_w), px(popup_h)))
}

#[derive(Debug, Clone, Copy)]
pub(super) enum DropdownAction {
    Fps(u32),
    Bitrate(u32),
    Monitor(usize),
    Theme(ThemeMode),
    Language(Language),
    Noop,
}

pub(super) fn display_dropdown_items(
    snap: &EngineSnapshot,
    s: &Strings,
) -> Vec<(String, bool, DropdownAction)> {
    if snap.monitors.is_empty() {
        vec![(s.primary_display.to_string(), true, DropdownAction::Noop)]
    } else {
        snap.monitors
            .iter()
            .enumerate()
            .map(|(idx, m)| {
                (
                    format!("{} ({}×{})", m.name, m.width, m.height),
                    idx == snap.monitor_index,
                    DropdownAction::Monitor(idx),
                )
            })
            .collect()
    }
}

impl FluentCastApp {
    fn apply_dropdown_action(&mut self, action: DropdownAction) {
        match action {
            DropdownAction::Fps(fps) => self.engine.set_fps(fps),
            DropdownAction::Bitrate(mbps) => self.engine.set_bitrate(mbps),
            DropdownAction::Monitor(idx) => self.engine.set_monitor_index(idx),
            DropdownAction::Theme(mode) => self.engine.set_theme_mode(mode),
            DropdownAction::Language(lang) => self.engine.set_language(lang),
            DropdownAction::Noop => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn open_or_toggle_dropdown(
        &mut self,
        kind: OpenDropdown,
        id: &'static str,
        items: Vec<(String, bool, DropdownAction)>,
        click_pos: Point<Pixels>,
        prefer_above: bool,
        theme: FluentTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((dismissed, at)) = self.last_dismissed {
            if dismissed == kind && at.elapsed() < Duration::from_millis(200) {
                self.last_dismissed = None;
                return;
            }
        }
        if self.open_dropdown == Some(kind) {
            self.close_dropdown(cx);
            cx.notify();
            return;
        }

        self.close_dropdown(cx);

        let button_bounds = self.dropdown_anchors.borrow()[kind.index()].unwrap_or_else(|| {
            Bounds::new(
                point(click_pos.x - px(72.0), click_pos.y - px(14.0)),
                size(px(72.0), px(28.0)),
            )
        });
        let display = window.display(cx);
        let popup_bounds = compute_dropdown_popup_bounds(
            window.bounds(),
            button_bounds,
            display.as_ref().map(|d| d.bounds()),
            &items,
            prefer_above,
        );
        let display_id = display.map(|d| d.id());
        let owner_hwnd = self.hwnd_raw;
        let seq = self.dropdown_seq;
        self.open_dropdown = Some(kind);

        let language = self.engine.language();
        let parent = cx.entity().downgrade();
        let open_rx = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(popup_bounds)),
                kind: WindowKind::PopUp,
                titlebar: None,
                focus: false,
                show: true,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                display_id,
                window_background: WindowBackgroundAppearance::Blurred,
                ..Default::default()
            },
            move |popup_window, cx| {
                configure_dropdown_popup(popup_window, owner_hwnd, theme.is_dark);
                cx.new(|_| DropdownPopupView {
                    parent,
                    id,
                    items,
                    theme,
                    language,
                })
            },
        );

        self._dropdown_open_task = Some(cx.spawn(async move |this, cx| {
            let result = open_rx.await;
            let _ = this.update(cx, |app, cx| {
                app._dropdown_open_task = None;
                match result {
                    Ok(handle) => {
                        if app.dropdown_seq == seq && app.open_dropdown == Some(kind) {
                            app.dropdown_window = Some(handle.into());
                        } else {
                            let _ = handle.update(cx, |_, win, _| win.remove_window());
                        }
                    }
                    Err(_) => {
                        if app.dropdown_seq == seq {
                            app.open_dropdown = None;
                        }
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn render_dropdown(
        &self,
        id: &'static str,
        kind: OpenDropdown,
        current_label: impl Into<SharedString>,
        items: Vec<(String, bool, DropdownAction)>,
        t: FluentTheme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_open = self.open_dropdown == Some(kind);
        let label = current_label.into();
        let entity_for_toggle = cx.entity().downgrade();
        let anchors = self.dropdown_anchors.clone();

        div()
            .relative()
            .child(
                div().absolute().inset_0().child(
                    canvas(
                        move |bounds, _, _| {
                            anchors.borrow_mut()[kind.index()] = Some(bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .size_full(),
                ),
            )
            .child(
                ComboButton::new(id, label, is_open, t, self.engine.language()).on_click(
                    move |event, window, cx| {
                        let _ = entity_for_toggle.update(cx, |this, cx| {
                            this.open_or_toggle_dropdown(
                                kind,
                                id,
                                items.clone(),
                                event.position(),
                                false,
                                t,
                                window,
                                cx,
                            );
                        });
                    },
                ),
            )
    }

    /// Page 2: Settings Page matching Mockup 2 + production WinUI 3 SettingsCard reference.
    pub(super) fn render_settings_page(
        &self,
        snap: &EngineSnapshot,
        t: FluentTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = Strings::for_language(snap.language);
        let sys_on = snap.audio_source.includes_system();
        let mic_on = snap.audio_source.includes_mic();
        let monitor_label = snap
            .monitors
            .get(snap.monitor_index)
            .map(|m| format!("{} ({}×{})", m.name, m.width, m.height))
            .unwrap_or_else(|| s.primary_display.into());
        let output_dir_open = Arc::clone(&snap.output_dir);
        let about_open_dir = Arc::clone(&snap.output_dir);
        let output_dir_display = snap.output_dir.to_string_lossy().to_string();
        let folder_prompt = s.select_output_folder_prompt;

        let sys_entity = cx.entity().downgrade();
        let mic_entity = cx.entity().downgrade();

        div()
            .id("settings-scroll")
            .flex_1()
            .w_full()
            .overflow_y_scroll()
            .on_scroll(cx.listener(|this, _, _, cx| {
                if this.open_dropdown.is_some() {
                    this.close_dropdown(cx);
                    cx.notify();
                }
            }))
            .px_4()
            .pt_1()
            .pb_5()
            .flex()
            .flex_col()
            .gap_4()
            // Page header
            .child(
                div()
                    .text_size(px(24.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text_primary)
                    .child(s.settings),
            )
            // Section 1: Audio
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(SectionHeading::new(s.section_audio, t))
                    .child(SettingsCard::new(
                        ICON_SPEAKER,
                        s.system_audio,
                        s.system_audio_desc,
                        t,
                        ToggleSwitch::new("toggle-sys-audio", sys_on, self.sys_toggle_anim, s, t)
                            .on_click(move |_, _, cx| {
                                let _ = sys_entity.update(cx, |this, cx| {
                                    this.engine.toggle_system_audio();
                                    cx.notify();
                                });
                            }),
                    ))
                    .child(SettingsCard::new(
                        ICON_MIC,
                        s.microphone,
                        s.microphone_desc,
                        t,
                        ToggleSwitch::new("toggle-mic-audio", mic_on, self.mic_toggle_anim, s, t)
                            .on_click(move |_, _, cx| {
                                let _ = mic_entity.update(cx, |this, cx| {
                                    this.engine.toggle_mic_audio();
                                    cx.notify();
                                });
                            }),
                    ))
                    // Audio Test SettingsExpander card
                    .child(
                        div()
                            .rounded_md()
                            .bg(t.card_bg)
                            .border_1()
                            .border_color(t.card_border)
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("expander-audio-test")
                                    .cursor_pointer()
                                    .px_4()
                                    .py_3()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .hover(|s| s.bg(t.card_bg_hover))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_3p5()
                                            .child(fluent_icon(ICON_SPEAKER, 20.0, t.accent))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(t.text_primary)
                                                            .child(s.audio_test),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(t.text_secondary)
                                                            .child(s.audio_test_desc),
                                                    ),
                                            ),
                                    )
                                    .child(fluent_icon(
                                        if self.audio_test_expanded {
                                            ICON_CHEVRON_UP
                                        } else {
                                            ICON_CHEVRON_DOWN
                                        },
                                        15.0,
                                        t.text_secondary,
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.audio_test_expanded = !this.audio_test_expanded;
                                        if this.audio_test_expanded {
                                            this.audio_test_anim_seq =
                                                this.audio_test_anim_seq.wrapping_add(1);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .when(self.audio_test_expanded, |el| {
                                el.child(div().w_full().h(px(1.0)).bg(t.divider)).child({
                                    let meters = div()
                                        .px_4()
                                        .py_3()
                                        .flex()
                                        .flex_col()
                                        .gap_3()
                                        .child(AudioMeterRow::new(
                                            s.system_audio,
                                            self.display_sys_level,
                                            sys_on,
                                            t,
                                        ))
                                        .child(AudioMeterRow::new(
                                            s.microphone,
                                            self.display_mic_level,
                                            mic_on,
                                            t,
                                        ));
                                    if self.audio_test_anim_seq > 0 {
                                        meters
                                            .with_animation(
                                                SharedString::from(format!(
                                                    "audio-test-{}",
                                                    self.audio_test_anim_seq
                                                )),
                                                Animation::new(Duration::from_millis(280))
                                                    .with_easing(ease_out_quint()),
                                                |el, d| el.opacity(d).mt(px((1.0 - d) * -8.0)),
                                            )
                                            .into_any_element()
                                    } else {
                                        meters.into_any_element()
                                    }
                                })
                            }),
                    ),
            )
            // Section 2: Replay Length (5-stop discrete timeline matching Mockup 2)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(SectionHeading::new(s.section_replay_length, t))
                    .child(
                        div()
                            .px_4()
                            .py_4()
                            .rounded_md()
                            .bg(t.card_bg)
                            .border_1()
                            .border_color(t.card_border)
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                // Track line + circular nodes
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .w_full()
                                    .px_2()
                                    .children(REPLAY_STOPS.iter().enumerate().map(
                                        |(idx, &secs)| {
                                            let selected = snap.replay_duration_secs == secs;
                                            let is_last = idx + 1 == REPLAY_STOPS.len();

                                            div()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .when(!is_last, |el| el.flex_1())
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "replay-stop-{secs}"
                                                        )))
                                                        .cursor_pointer()
                                                        .size(px(18.0))
                                                        .rounded_full()
                                                        .when(selected, |el| {
                                                            el.bg(t.text_on_accent)
                                                                .border(px(6.0))
                                                                .border_color(t.accent)
                                                        })
                                                        .when(!selected, |el| {
                                                            el.bg(t.layer_surface)
                                                                .border_1()
                                                                .border_color(t.toggle_off_border)
                                                                .hover(|s| s.border_color(t.accent))
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.engine
                                                                    .set_replay_duration(secs);
                                                                cx.notify();
                                                            },
                                                        )),
                                                )
                                                .when(!is_last, |el| {
                                                    el.child(
                                                        div()
                                                            .flex_1()
                                                            .h(px(2.0))
                                                            .bg(t.track_bg),
                                                    )
                                                })
                                        },
                                    )),
                            )
                            .child(
                                // Stop labels row aligned under nodes
                                div()
                                    .flex()
                                    .flex_row()
                                    .justify_between()
                                    .w_full()
                                    .children(REPLAY_STOPS.into_iter().map(|secs| {
                                        let selected = snap.replay_duration_secs == secs;
                                        div()
                                            .id(SharedString::from(format!(
                                                "replay-label-{secs}"
                                            )))
                                            .cursor_pointer()
                                            .w(px(34.0))
                                            .flex()
                                            .justify_center()
                                            .text_xs()
                                            .font_weight(if selected {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if selected {
                                                t.accent
                                            } else {
                                                t.text_tertiary
                                            })
                                            .child(format!("{secs}s"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.engine.set_replay_duration(secs);
                                                cx.notify();
                                            }))
                                    })),
                            ),
                    ),
            )
            // Section 3: Video (production WinUI 3 SettingsCards)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(SectionHeading::new(s.section_video, t))
                    .child(SettingsCard::new(
                        ICON_TOP_SPEED,
                        s.frame_rate,
                        s.frame_rate_desc,
                        t,
                        self.render_dropdown(
                            "dd-fps",
                            OpenDropdown::Fps,
                            format!("{} FPS", snap.fps),
                            [30u32, 60]
                                .into_iter()
                                .map(|fps| (format!("{fps} FPS"), snap.fps == fps, DropdownAction::Fps(fps)))
                                .collect(),
                            t,
                            cx,
                        ),
                    ))
                    .child(SettingsCard::new(
                        ICON_OPTIONS,
                        s.video_bitrate,
                        s.video_bitrate_desc,
                        t,
                        self.render_dropdown(
                            "dd-bitrate",
                            OpenDropdown::Bitrate,
                            format!("{} Mbps", snap.bitrate_mbps),
                            [8u32, 15, 25]
                                .into_iter()
                                .map(|mbps| {
                                    (
                                        format!("{mbps} Mbps"),
                                        snap.bitrate_mbps == mbps,
                                        DropdownAction::Bitrate(mbps),
                                    )
                                })
                                .collect(),
                            t,
                            cx,
                        ),
                    ))
                    .child(SettingsCard::new(
                        ICON_DESKTOP,
                        s.display,
                        monitor_label,
                        t,
                        {
                            let short_monitor = snap
                                .monitors
                                .get(snap.monitor_index)
                                .map(|m| m.name.clone())
                                .unwrap_or_else(|| s.primary_short.into());
                            let display_items = display_dropdown_items(snap, s);
                            self.render_dropdown(
                                "dd-display",
                                OpenDropdown::Display,
                                short_monitor,
                                display_items,
                                t,
                                cx,
                            )
                        },
                    )
                    .truncating_description(snap.language))
                    .child(SettingsCard::new(
                        ICON_DEVELOPER_BOARD,
                        s.hardware_encoder,
                        s.hardware_encoder_desc,
                        t,
                        div()
                            .max_w(px(140.0))
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .bg(t.control_bg)
                            .border_1()
                            .border_color(t.card_border)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.accent)
                            .child(TruncatingText::new(
                                "encoder-badge",
                                s.encoder_label(snap.detected_encoder),
                                t,
                                snap.language,
                            )),
                    ))
                    .child(SettingsCard::new(
                        ICON_FOLDER,
                        s.output_folder,
                        output_dir_display,
                        t,
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id("settings-change-folder")
                                    .cursor_pointer()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded_sm()
                                    .bg(t.control_bg)
                                    .border_1()
                                    .border_color(t.control_border)
                                    .hover(|s| s.bg(t.control_bg_hover))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text_primary)
                                    .child(s.change)
                                    .on_click(cx.listener(move |_this, _, _, cx| {
                                        let rx = cx.prompt_for_paths(PathPromptOptions {
                                            files: false,
                                            directories: true,
                                            multiple: false,
                                            prompt: Some(folder_prompt.into()),
                                        });
                                        cx.spawn(async move |this, cx| {
                                            if let Ok(Ok(Some(paths))) = rx.await {
                                                if let Some(dir) = paths.into_iter().next() {
                                                    let _ = this.update(cx, |app, cx| {
                                                        app.engine.set_output_dir(dir);
                                                        cx.notify();
                                                    });
                                                }
                                            }
                                        })
                                        .detach();
                                    })),
                            )
                            .child(
                                div()
                                    .id("settings-open-folder")
                                    .cursor_pointer()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded_sm()
                                    .bg(t.control_bg)
                                    .border_1()
                                    .border_color(t.control_border)
                                    .hover(|s| s.bg(t.control_bg_hover))
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.text_primary)
                                    .child(s.open)
                                    .on_click(move |_, _, _| {
                                        open_folder_in_explorer(&output_dir_open);
                                    }),
                            ),
                    )
                    .truncating_description(snap.language))
            )
            // Section 4: Appearance (production WinUI 3 SettingsCards)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(SectionHeading::new(s.section_appearance, t))
                    .child(SettingsCard::new(
                        ICON_DARK_THEME,
                        s.theme,
                        s.theme_desc,
                        t,
                        self.render_dropdown(
                            "dd-theme",
                            OpenDropdown::Theme,
                            s.theme_label(snap.theme_mode),
                            [ThemeMode::System, ThemeMode::Dark, ThemeMode::Light]
                                .into_iter()
                                .map(|mode| {
                                    (
                                        s.theme_label(mode).to_string(),
                                        snap.theme_mode == mode,
                                        DropdownAction::Theme(mode),
                                    )
                                })
                                .collect(),
                            t,
                            cx,
                        ),
                    ))
                    .child(SettingsCard::new(
                        ICON_GLOBE,
                        s.language,
                        s.language_desc,
                        t,
                        self.render_dropdown(
                            "dd-language",
                            OpenDropdown::Language,
                            snap.language.native_name(),
                            Language::ALL
                                .into_iter()
                                .map(|lang| {
                                    (
                                        lang.native_name().to_string(),
                                        snap.language == lang,
                                        DropdownAction::Language(lang),
                                    )
                                })
                                .collect(),
                            t,
                            cx,
                        ),
                    ))
                    .child(SettingsCard::new(
                        ICON_SAVE,
                        s.save_banner,
                        s.save_banner_desc,
                        t,
                        ToggleSwitch::new(
                            "toggle-save-banner",
                            snap.show_save_banner,
                            self.banner_toggle_anim,
                            s,
                            t,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.engine.toggle_show_save_banner();
                            if !this.engine.show_save_banner() {
                                this.close_banner(cx);
                            }
                            cx.notify();
                        })),
                    )),
            )
            // Section 5: Hotkeys (customizable global key bindings)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .pb_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.text_primary)
                                    .child(s.section_hotkeys),
                            )
                            .child(
                                div()
                                    .id("btn-reset-hotkeys")
                                    .cursor_pointer()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .hover(|s| s.bg(t.subtle_hover))
                                    .text_xs()
                                    .text_color(t.accent)
                                    .child(s.reset_defaults)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_listening_hotkey();
                                        this.hotkey_conflict = None;
                                        this.hotkey_banner_dismissed = false;
                                        let cfg = this.engine.reset_hotkeys();
                                        this.hotkeys.update_config(cfg);
                                        cx.notify();
                                    })),
                            ),
                    )
                    // WinUI 3 Critical InfoBar for in-app duplicates, external-app collisions, or invalid keys
                    .when_some(
                        match self.hotkey_conflict {
                            Some(HotkeyConflictNotice::InApp {
                                binding,
                                conflict_slot,
                            }) => Some((
                                s.hotkey_conflict_title,
                                s.hotkey_in_app_conflict(binding, conflict_slot),
                                true,
                            )),
                            Some(HotkeyConflictNotice::ExternalApp(binding)) => Some((
                                s.hotkey_conflict_title,
                                s.hotkey_in_use_by_other_app(&[binding]),
                                true,
                            )),
                            Some(HotkeyConflictNotice::NeedModifier) => Some((
                                s.hotkey_invalid_title,
                                s.hotkey_need_modifier.to_string(),
                                true,
                            )),
                            None if !self.hotkey_failed_slots.is_empty()
                                && !self.hotkey_banner_dismissed
                                && !snap.suppress_hotkey_conflict_banner =>
                            {
                                let failed_bindings: Vec<_> = self
                                    .hotkey_failed_slots
                                    .iter()
                                    .map(|&slot| snap.hotkeys.get(slot))
                                    .collect();
                                Some((
                                    s.hotkey_conflict_title,
                                    s.hotkey_in_use_by_other_app(&failed_bindings),
                                    false,
                                ))
                            }
                            None => None,
                        },
                        |el, (title, msg, is_live_conflict)| {
                            let close_entity = cx.entity().downgrade();
                            el.child(
                                div().mb_1().child(
                                    InfoBar::critical(title, msg, t).on_close(
                                        "settings-hotkey-infobar-close",
                                        move |_, _, cx| {
                                            let _ = close_entity.update(cx, |this, cx| {
                                                if is_live_conflict {
                                                    this.hotkey_conflict = None;
                                                } else {
                                                    this.hotkey_banner_dismissed = true;
                                                }
                                                cx.notify();
                                            });
                                        },
                                    ),
                                ),
                            )
                        },
                    )
                    .children([
                        (
                            HotkeySlot::OpenApp,
                            s.hotkey_open_app,
                            s.hotkey_open_app_desc,
                            "hotkey-open-app",
                        ),
                        (
                            HotkeySlot::ToggleReplay,
                            s.hotkey_replay,
                            s.hotkey_replay_desc,
                            "hotkey-toggle-replay",
                        ),
                        (
                            HotkeySlot::ToggleRecording,
                            s.hotkey_record,
                            s.hotkey_record_desc,
                            "hotkey-toggle-recording",
                        ),
                        (
                            HotkeySlot::SaveReplay,
                            s.hotkey_save,
                            s.hotkey_save_desc,
                            "hotkey-save-replay",
                        ),
                    ]
                    .into_iter()
                    .map(|(slot, title, desc, id)| {
                        let is_listening = self.listening_hotkey == Some(slot);
                        let is_os_conflict = self.hotkey_failed_slots.contains(&slot);
                        let is_in_app_conflict = matches!(
                            self.hotkey_conflict,
                            Some(HotkeyConflictNotice::InApp { conflict_slot, .. })
                                if conflict_slot == slot
                        );
                        let has_conflict = is_os_conflict || is_in_app_conflict;
                        let card_desc = if is_os_conflict {
                            s.hotkey_slot_in_use_desc
                        } else {
                            desc
                        };
                        let key_label = if is_listening {
                            s.press_keys.to_string()
                        } else {
                            snap.hotkeys.get(slot).display_label()
                        };
                        SettingsCard::new(
                            ICON_KEYBOARD,
                            title,
                            card_desc,
                            t,
                            div()
                                .id(id)
                                .cursor_pointer()
                                .min_w(px(86.0))
                                .px_2p5()
                                .py_1p5()
                                .rounded_sm()
                                .border_1()
                                .bg(if is_listening {
                                    t.accent
                                } else if has_conflict {
                                    t.critical_bg
                                } else {
                                    t.control_bg
                                })
                                .border_color(if is_listening {
                                    t.accent
                                } else if has_conflict {
                                    t.critical
                                } else {
                                    t.control_border
                                })
                                .hover(|s| {
                                    if is_listening {
                                        s.bg(t.accent_hover)
                                    } else if has_conflict {
                                        s.bg(t.critical_bg)
                                    } else {
                                        s.bg(t.control_bg_hover)
                                    }
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if is_listening {
                                    t.text_on_accent
                                } else if has_conflict {
                                    t.critical_text
                                } else {
                                    t.text_primary
                                })
                                .child(key_label)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.start_listening_hotkey(slot, window, cx);
                                })),
                        )
                    })),
            )
            // Section 6: About Fluent Cast
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(SectionHeading::new(s.about_title, t))
                    .child(
                        div()
                            .p_3()
                            .rounded_md()
                            .bg(t.card_bg)
                            .border_1()
                            .border_color(t.card_border)
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .text_xs()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_2()
                                            .child(fluent_icon(ICON_INFO, 16.0, t.accent))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(t.text_primary)
                                                    .child(format!(
                                                        "Fluent Cast v{}",
                                                        env!("CARGO_PKG_VERSION")
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_color(t.accent)
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(s.encoder_label(snap.detected_encoder)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(t.text_secondary)
                                    .child(s.info_hotkeys_summary(
                                        &snap.hotkeys.open_app.display_label(),
                                        &snap.hotkeys.toggle_replay.display_label(),
                                        &snap.hotkeys.toggle_recording.display_label(),
                                        &snap.hotkeys.save_replay.display_label(),
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .pt_1p5()
                                    .border_t_1()
                                    .border_color(t.divider)
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_color(t.text_tertiary)
                                            .child(TruncatingText::new(
                                                "about-output-dir",
                                                snap.output_dir.to_string_lossy().to_string(),
                                                t,
                                                snap.language,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .id("about-open-folder")
                                            .cursor_pointer()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(t.control_bg)
                                            .border_1()
                                            .border_color(t.control_border)
                                            .hover(|s| s.bg(t.control_bg_hover))
                                            .text_color(t.text_primary)
                                            .child(s.open)
                                            .on_click(move |_, _, _| {
                                                open_folder_in_explorer(&about_open_dir);
                                            }),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropdown_popup_bounds_align_flip_and_clamp() {
        let main = Bounds::new(point(px(100.0), px(100.0)), size(px(368.0), px(560.0)));
        let btn = Bounds::new(point(px(260.0), px(200.0)), size(px(90.0), px(28.0)));
        let disp = Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0)));
        let items = vec![
            ("30 FPS".to_string(), false, DropdownAction::Fps(30)),
            ("60 FPS".to_string(), true, DropdownAction::Fps(60)),
        ];

        // Right-aligned below the button: right edge = 100 + 350 = 450, width = 152 -> x = 298, y = 332.
        let b = compute_dropdown_popup_bounds(main, btn, Some(disp), &items, false);
        assert!((f32::from(b.origin.x) - 298.0).abs() < 0.01);
        assert!((f32::from(b.origin.y) - 332.0).abs() < 0.01);
        assert!((f32::from(b.size.width) - 152.0).abs() < 0.01);
        assert!((f32::from(b.size.height) - 76.0).abs() < 0.01);

        // CJK labels widen the popup beyond minimum 152px while clamping at 260px.
        let cjk_items = vec![(
            "简体中文显示器设置选项非常长非常长的标题".to_string(),
            true,
            DropdownAction::Noop,
        )];
        let cjk_b = compute_dropdown_popup_bounds(main, btn, Some(disp), &cjk_items, false);
        assert!((f32::from(cjk_b.size.width) - 260.0).abs() < 0.01);

        // Flips above button when overflowing bottom of display.
        let low_btn = Bounds::new(point(px(260.0), px(920.0)), size(px(90.0), px(28.0)));
        let flipped = compute_dropdown_popup_bounds(main, low_btn, Some(disp), &items, false);
        // btn_top = 1020 -> flipped y = 1020 - 4 - 76 = 940.
        assert!((f32::from(flipped.origin.y) - 940.0).abs() < 0.01);

        // Preferring above (footer monitor switcher) opens above button and flips below near top edge.
        let above = compute_dropdown_popup_bounds(main, btn, Some(disp), &items, true);
        // btn_top = 300 -> above y = 300 - 4 - 76 = 220.
        assert!((f32::from(above.origin.y) - 220.0).abs() < 0.01);
        let top_main = Bounds::new(point(px(100.0), px(0.0)), size(px(368.0), px(470.0)));
        let top_btn = Bounds::new(point(px(260.0), px(10.0)), size(px(40.0), px(28.0)));
        let flipped_down =
            compute_dropdown_popup_bounds(top_main, top_btn, Some(disp), &items, true);
        // btn_bottom = 38 -> flipped y = 38 + 4 = 42.
        assert!((f32::from(flipped_down.origin.y) - 42.0).abs() < 0.01);

        // Clamps horizontally inside display margins when button is near left edge.
        let left_main = Bounds::new(point(px(0.0), px(100.0)), size(px(368.0), px(560.0)));
        let left_btn = Bounds::new(point(px(10.0), px(100.0)), size(px(40.0), px(28.0)));
        let clamped = compute_dropdown_popup_bounds(left_main, left_btn, Some(disp), &items, false);
        assert!((f32::from(clamped.origin.x) - 8.0).abs() < 0.01);
    }
}
