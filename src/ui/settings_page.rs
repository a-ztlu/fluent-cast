//! WinUI 3 Settings page view for ReplayCast.
//! Uses `RenderOnce` components from `components.rs` and typed `DropdownAction`
//! values (no per-item boxed closures) for Audio, Replay Length, Video &
//! Appearance, Language, Output Folder, and customizable Hotkeys.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    anchored, deferred, div, ease_out_quint, prelude::*, px, Animation, AnimationExt as _,
    AnyElement, Context, Corner, FontWeight, PathPromptOptions, SharedString,
};

use crate::engine::hotkeys::HotkeySlot;
use crate::engine::settings::{Language, ThemeMode};
use crate::engine::EngineSnapshot;

use super::components::{AudioMeterRow, ComboButton, SectionHeading, SettingsCard, ToggleSwitch};
use super::i18n::Strings;
use super::icons::{
    fluent_icon, ICON_CHEVRON_DOWN, ICON_CHEVRON_UP, ICON_DARK_THEME, ICON_DESKTOP,
    ICON_DEVELOPER_BOARD, ICON_FOLDER, ICON_GLOBE, ICON_KEYBOARD, ICON_MIC, ICON_OPTIONS,
    ICON_SPEAKER, ICON_TOP_SPEED,
};
use super::theme::FluentTheme;
use super::{open_folder_in_explorer, OpenDropdown, ReplayApp, REPLAY_STOPS};

#[derive(Debug, Clone, Copy)]
pub(super) enum DropdownAction {
    Fps(u32),
    Bitrate(u32),
    Monitor(usize),
    Theme(ThemeMode),
    Language(Language),
    Noop,
}

impl ReplayApp {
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

        div()
            .relative()
            .child(
                ComboButton::new(id, label, is_open, t).on_click(move |_, _, cx| {
                    let _ = entity_for_toggle.update(cx, |this, cx| {
                        this.toggle_dropdown(kind);
                        cx.notify();
                    });
                }),
            )
            .when(is_open, |el| {
                let entity_for_out = cx.entity().downgrade();
                el.child(
                    div().absolute().top_full().right_0().pt_1().child(
                        deferred(
                            anchored()
                                .anchor(Corner::TopRight)
                                .snap_to_window_with_margin(px(8.0))
                                .child(
                                    div()
                                        .occlude()
                                        .min_w(px(152.0))
                                        .p_1()
                                        .rounded_lg()
                                        .bg(t.flyout_bg)
                                        .border_1()
                                        .border_color(t.flyout_border)
                                        .shadow_lg()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .on_mouse_down_out(move |_, _, cx| {
                                            let _ = entity_for_out.update(cx, |this, cx| {
                                                if this.open_dropdown == Some(kind) {
                                                    this.open_dropdown = None;
                                                    this.last_dismissed =
                                                        Some((kind, Instant::now()));
                                                    cx.notify();
                                                }
                                            });
                                        })
                                        .children(items.into_iter().enumerate().map(
                                            |(idx, (opt_label, selected, action))| {
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "{id}-opt-{idx}"
                                                    )))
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
                                                            .text_size(px(13.0))
                                                            .font_weight(if selected {
                                                                FontWeight::MEDIUM
                                                            } else {
                                                                FontWeight::NORMAL
                                                            })
                                                            .text_color(t.text_primary)
                                                            .whitespace_nowrap()
                                                            .child(opt_label),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.apply_dropdown_action(action);
                                                            this.open_dropdown = None;
                                                            cx.notify();
                                                        },
                                                    ))
                                            },
                                        ))
                                        .with_animation(
                                            SharedString::from(format!(
                                                "dd-open-{}",
                                                self.dropdown_anim_seq
                                            )),
                                            Animation::new(Duration::from_millis(240))
                                                .with_easing(ease_out_quint()),
                                            |el, d| {
                                                el.opacity(0.15 + 0.85 * d)
                                                    .mt(px((1.0 - d) * -8.0))
                                            },
                                        ),
                                ),
                        )
                        .with_priority(1),
                    ),
                )
            })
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
        let output_dir_display = snap.output_dir.to_string_lossy().to_string();
        let folder_prompt = s.select_output_folder_prompt;

        let sys_entity = cx.entity().downgrade();
        let mic_entity = cx.entity().downgrade();

        div()
            .id("settings-scroll")
            .flex_1()
            .w_full()
            .overflow_y_scroll()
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
                                                            .text_size(px(13.0))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(t.text_primary)
                                                            .child(s.audio_test),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.0))
                                                            .text_color(t.text_tertiary)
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
            // Section 3: Video & Appearance (production WinUI 3 SettingsCards)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(SectionHeading::new(s.section_video_appearance, t))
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
                            let display_items = if snap.monitors.is_empty() {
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
                            };
                            self.render_dropdown(
                                "dd-display",
                                OpenDropdown::Display,
                                short_monitor,
                                display_items,
                                t,
                                cx,
                            )
                        },
                    ))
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
                        ICON_DEVELOPER_BOARD,
                        s.hardware_encoder,
                        s.hardware_encoder_desc,
                        t,
                        div()
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .bg(t.control_bg)
                            .border_1()
                            .border_color(t.card_border)
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.accent)
                            .child(snap.encoder_label),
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
                    )),
            )
            // Section 4: Hotkeys (customizable global key bindings)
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
                                        let cfg = this.engine.reset_hotkeys();
                                        this.hotkeys.update_config(cfg);
                                        cx.notify();
                                    })),
                            ),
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
                        let key_label = if is_listening {
                            s.press_keys.to_string()
                        } else {
                            snap.hotkeys.get(slot).display_label()
                        };
                        SettingsCard::new(
                            ICON_KEYBOARD,
                            title,
                            desc,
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
                                } else {
                                    t.control_bg
                                })
                                .border_color(if is_listening {
                                    t.accent
                                } else {
                                    t.control_border
                                })
                                .hover(|s| {
                                    if is_listening {
                                        s.bg(t.accent_hover)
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
            .into_any_element()
    }
}
