//! Portrait Main page view for Fluent Cast.
//! Renders the Record and Instant Replay hero tiles (with full-color SVG icons
//! that light up while hovered or running, and top-left clockwise blue progress
//! strip), contextual Save Replay bar, framed collapsible Recent Clips card
//! (direct `.mp4` playback and Explorer reveal), and full-width status footer
//! with quick audio toggles.

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    canvas, div, ease_out_quint, img, prelude::*, pulsating_between, px, Animation,
    AnimationExt as _, AnyElement, Context, FontWeight, MouseButton, ObjectFit, SharedString,
};

use crate::engine::{format_bytes, format_duration, ClipKind, EngineSnapshot, StatusEvent};

use super::components::InfoBar;
use super::i18n::Strings;
use super::icons::{
    fluent_icon, glow_svg_icon, ICON_CHEVRON_DOWN, ICON_CHEVRON_RIGHT, ICON_CHEVRON_UP,
    ICON_DESKTOP, ICON_FOLDER, ICON_MIC, ICON_RECORD_GLOW, ICON_RECORD_NOGLOW, ICON_RECORD_STOP,
    ICON_REPLAY_GLOW, ICON_REPLAY_NOGLOW, ICON_SAVE, ICON_SETTINGS, ICON_SPEAKER, ICON_VIDEO_CLIP,
};
use super::settings_page::display_dropdown_items;
use super::theme::FluentTheme;
use super::{
    open_file_default_app, open_folder_in_explorer, paint_ring, replay_strip_fraction,
    reveal_in_explorer, rounded_rect_progress_points, smoothstep, visible_recent_clip_slots,
    FluentCastApp, OpenDropdown, Page,
};

fn render_idle_tile_subtitle(
    hotkey_label: String,
    desc_label: String,
    hover_anim: f32,
    t: FluentTheme,
) -> AnyElement {
    let hover_t = smoothstep(hover_anim);
    let hotkey_opacity = 1.0 - hover_t;
    div()
        .relative()
        .w_full()
        .h(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .when(hotkey_opacity > 0.005, |el| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(hotkey_opacity)
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(t.control_bg)
                            .border_1()
                            .border_color(t.control_border)
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text_secondary)
                            .whitespace_nowrap()
                            .child(hotkey_label),
                    ),
            )
        })
        .when(hover_t > 0.005, |el| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(hover_t)
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.text_secondary)
                            .whitespace_nowrap()
                            .child(desc_label),
                    ),
            )
        })
        .into_any_element()
}

impl FluentCastApp {
    /// Page 1: Portrait Main Page styled after the WinUI 3 reference.
    pub(super) fn render_main_page(
        &self,
        snap: &EngineSnapshot,
        viewport_height: f32,
        scale_factor: f32,
        t: FluentTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = Strings::for_language(snap.language);
        let heading_weight = if s.is_zh {
            FontWeight::MEDIUM
        } else {
            FontWeight::SEMIBOLD
        };
        let is_rec = snap.is_recording;
        let armed = snap.is_replay_armed;
        let mic_on = snap.audio_source.includes_mic();
        let sys_on = snap.audio_source.includes_system();
        // Everything that shows how much replay is buffered (the strip, the
        // tile counter, the status footer and the Save Replay bar) reads this
        // one value, so it counts from the instant Instant Replay is armed
        // rather than waiting for the first GOP to close.
        let replay_secs = self.replay_fill.secs();
        let fill_ratio = replay_strip_fraction(replay_secs, snap.replay_duration_secs);
        let record_glow = self.color_svg_image(ICON_RECORD_GLOW, 62.0, scale_factor, cx);
        let record_flat = self.color_svg_image(ICON_RECORD_NOGLOW, 62.0, scale_factor, cx);
        let replay_glow = self.color_svg_image(ICON_REPLAY_GLOW, 56.0, scale_factor, cx);
        let replay_flat = self.color_svg_image(ICON_REPLAY_NOGLOW, 56.0, scale_factor, cx);

        let status_text = if is_rec && armed {
            s.status_rec_and_replay(
                &format_duration(snap.recording_elapsed_secs),
                replay_secs,
                snap.replay_duration_secs,
            )
        } else if is_rec {
            s.status_recording(&format_duration(snap.recording_elapsed_secs))
        } else if armed {
            s.status_replay_armed(replay_secs, snap.replay_duration_secs)
        } else if matches!(
            snap.status,
            StatusEvent::Ready | StatusEvent::ReadyWithEncoder(_)
        ) {
            s.ready.to_string()
        } else {
            s.format_status(&snap.status)
        };

        let status_dot = if is_rec {
            t.critical
        } else if armed {
            t.success
        } else {
            t.text_tertiary
        };

        let show_hotkey_infobar = self.shows_main_hotkey_infobar();
        let infobar_settings_entity = cx.entity().downgrade();
        let infobar_dont_remind_entity = cx.entity().downgrade();
        let infobar_close_entity = cx.entity().downgrade();

        div()
            .flex_1()
            .w_full()
            .flex()
            .flex_col()
            // Top padded content column (optional hotkey InfoBar, hero tiles, contextual save bar, recent clips)
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .px_4()
                    .pt_3()
                    .pb_3()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3()
                            // WinUI 3 Critical InfoBar when an OS hotkey registration fails
                            .when(show_hotkey_infobar, |el| {
                                let failed_bindings: Vec<_> = self
                                    .hotkey_failed_slots
                                    .iter()
                                    .map(|&slot| snap.hotkeys.get(slot))
                                    .collect();
                                let msg = s.hotkey_in_use_by_other_app(&failed_bindings);
                                el.child(
                                    div()
                                        .child(
                                            InfoBar::critical(s.hotkey_conflict_title, msg, t)
                                                .action(
                                                    "main-hotkey-infobar-settings",
                                                    s.settings,
                                                    move |_, window, cx| {
                                                        let _ = infobar_settings_entity.update(
                                                            cx,
                                                            |this, cx| {
                                                                this.close_dropdown(cx);
                                                                this.page = Page::Settings;
                                                                this.page_anim_seq = this
                                                                    .page_anim_seq
                                                                    .wrapping_add(1);
                                                                this.sync_window_size(window);
                                                                cx.notify();
                                                            },
                                                        );
                                                    },
                                                )
                                                // Persists across restarts; 'Reset defaults' in Settings re-enables it
                                                .action(
                                                    "main-hotkey-infobar-dont-remind",
                                                    s.hotkey_dont_remind_me,
                                                    move |_, window, cx| {
                                                        let _ = infobar_dont_remind_entity.update(
                                                            cx,
                                                            |this, cx| {
                                                                this.engine
                                                                    .set_suppress_hotkey_conflict_banner(
                                                                        true,
                                                                    );
                                                                this.sync_window_size(window);
                                                                cx.notify();
                                                            },
                                                        );
                                                    },
                                                )
                                                .on_close(
                                                    "main-hotkey-infobar-close",
                                                    move |_, window, cx| {
                                                        let _ = infobar_close_entity.update(
                                                            cx,
                                                            |this, cx| {
                                                                this.hotkey_banner_dismissed = true;
                                                                this.sync_window_size(window);
                                                                cx.notify();
                                                            },
                                                        );
                                                    },
                                                ),
                                        )
                                        .with_animation(
                                            SharedString::from(format!(
                                                "main-hotkey-infobar-{}",
                                                self.hotkey_infobar_anim_seq
                                            )),
                                            Animation::new(Duration::from_millis(240))
                                                .with_easing(ease_out_quint()),
                                            |el, d| el.opacity(d).mt(px((1.0 - d) * -8.0)),
                                        ),
                                )
                            })
                            // Two large hero mode tiles
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .gap_3()
                                    // Left tile: Record
                                    .child(
                                        div()
                                            .id("tile-record")
                                            .cursor_pointer()
                                            .relative()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .h(px(158.0))
                                            .px_2p5()
                                            .py_3()
                                            .rounded(px(10.0))
                                            .bg(if is_rec { t.critical_bg } else { t.card_bg })
                                            .border_1()
                                            .border_color(if is_rec {
                                                t.critical
                                            } else {
                                                t.card_border
                                            })
                                            .hover(|s| {
                                                s.bg(if is_rec {
                                                    t.critical_bg
                                                } else {
                                                    t.card_bg_hover
                                                })
                                            })
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .justify_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .size(px(56.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(if is_rec {
                                                        fluent_icon(
                                                            ICON_RECORD_STOP,
                                                            38.0,
                                                            t.critical_text,
                                                        )
                                                        .into_any_element()
                                                    } else {
                                                        glow_svg_icon(
                                                            record_flat,
                                                            ICON_RECORD_NOGLOW,
                                                            record_glow,
                                                            ICON_RECORD_GLOW,
                                                            self.record_glow_anim,
                                                            62.0,
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_col()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(heading_weight)
                                                            .text_color(t.text_primary)
                                                            .whitespace_nowrap()
                                                            .child(if is_rec {
                                                                s.stop
                                                            } else {
                                                                s.record
                                                            }),
                                                    )
                                                    .child(if is_rec {
                                                        div()
                                                            .h(px(20.0))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .text_xs()
                                                            .text_color(t.critical_text)
                                                            .whitespace_nowrap()
                                                            .child(format_duration(
                                                                snap.recording_elapsed_secs,
                                                            ))
                                                            .into_any_element()
                                                    } else {
                                                        render_idle_tile_subtitle(
                                                            snap.hotkeys
                                                                .toggle_recording
                                                                .display_label(),
                                                            s.record_tile_desc.to_string(),
                                                            self.record_hover_anim,
                                                            t,
                                                        )
                                                    }),
                                            )
                                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                                if this.record_tile_hovered != *hovered {
                                                    this.record_tile_hovered = *hovered;
                                                    cx.notify();
                                                }
                                            }))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.engine.toggle_recording();
                                                cx.notify();
                                            })),
                                    )
                                    // Right tile: Instant Replay (with flush blue-only progress strip)
                                    .child(
                                        div()
                                            .id("tile-replay")
                                            .cursor_pointer()
                                            .relative()
                                            .overflow_hidden()
                                            .flex_1()
                                            .min_w_0()
                                            .h(px(158.0))
                                            .px_2p5()
                                            .py_3()
                                            .rounded(px(10.0))
                                            .bg(t.card_bg)
                                            .border_1()
                                            .border_color(t.card_border)
                                            .hover(|s| s.bg(t.card_bg_hover))
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .justify_center()
                                            .gap_2()
                                            // Inner rounded-rect buffer progress strip flush against the border
                                            .when(armed, |el| {
                                                let ring_color = t.accent;
                                                let progress = fill_ratio;
                                                el.child(
                                                    div().absolute().inset_0().child(
                                                        canvas(
                                                            |_, _, _| (),
                                                            move |bounds, _, window, _| {
                                                                let inset = 1.5_f32;
                                                                let x = f32::from(bounds.origin.x);
                                                                let y = f32::from(bounds.origin.y);
                                                                let w =
                                                                    f32::from(bounds.size.width);
                                                                let h =
                                                                    f32::from(bounds.size.height);
                                                                let left = x + inset;
                                                                let top = y + inset;
                                                                let right = x + w - inset;
                                                                let bottom = y + h - inset;
                                                                if right <= left + 4.0
                                                                    || bottom <= top + 4.0
                                                                {
                                                                    return;
                                                                }
                                                                let radius = 7.5_f32;
                                                                let prog_pts =
                                                                    rounded_rect_progress_points(
                                                                        left, top, right, bottom,
                                                                        radius, progress,
                                                                    );
                                                                paint_ring(
                                                                    &prog_pts, 3.0, ring_color,
                                                                    window,
                                                                );
                                                            },
                                                        )
                                                        .size_full(),
                                                    ),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .size(px(56.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(glow_svg_icon(
                                                        replay_flat,
                                                        ICON_REPLAY_NOGLOW,
                                                        replay_glow,
                                                        ICON_REPLAY_GLOW,
                                                        self.replay_glow_anim,
                                                        56.0,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_col()
                                                    .items_center()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_weight(heading_weight)
                                                            .text_color(t.text_primary)
                                                            .whitespace_nowrap()
                                                            .child(s.instant_replay),
                                                    )
                                                    .child(if armed {
                                                        div()
                                                            .h(px(20.0))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(t.accent)
                                                            .whitespace_nowrap()
                                                            .child(format!(
                                                                "{:.0}s / {}s",
                                                                replay_secs,
                                                                snap.replay_duration_secs
                                                            ))
                                                            .into_any_element()
                                                    } else {
                                                        render_idle_tile_subtitle(
                                                            snap.hotkeys
                                                                .toggle_replay
                                                                .display_label(),
                                                            s.replay_tile_desc(
                                                                snap.replay_duration_secs,
                                                            ),
                                                            self.replay_hover_anim,
                                                            t,
                                                        )
                                                    }),
                                            )
                                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                                if this.replay_tile_hovered != *hovered {
                                                    this.replay_tile_hovered = *hovered;
                                                    cx.notify();
                                                }
                                            }))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.engine.toggle_replay();
                                                this.sync_window_size(window);
                                                cx.notify();
                                            })),
                                    ),
                            )
                            // Contextual Save Replay accent button when armed
                            .when(armed, |el| {
                                el.child(
                                    div()
                                        .id("main-save-replay")
                                        .cursor_pointer()
                                        .w_full()
                                        .h(px(36.0))
                                        .rounded_md()
                                        .bg(t.accent)
                                        .hover(|s| s.bg(t.accent_hover))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_center()
                                        .gap_2()
                                        .text_sm()
                                        .font_weight(heading_weight)
                                        .text_color(t.text_on_accent)
                                        .child(fluent_icon(ICON_SAVE, 15.0, t.text_on_accent))
                                        .child(
                                            div().relative().top(px(-1.0)).child(s.save_replay_bar(
                                                replay_secs,
                                                &snap.hotkeys.save_replay.display_label(),
                                            )),
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.engine.save_replay();
                                            cx.notify();
                                        }))
                                        .with_animation(
                                            SharedString::from(format!(
                                                "save-bar-{}",
                                                self.save_bar_anim_seq
                                            )),
                                            Animation::new(Duration::from_millis(280))
                                                .with_easing(ease_out_quint()),
                                            |el, d| el.opacity(d).mt(px((1.0 - d) * -8.0)),
                                        ),
                                )
                            })
                            // Framed collapsible Recent Clips card
                            .child({
                                let header_open_dir = Arc::clone(&snap.output_dir);
                                div()
                                    .w_full()
                                    .overflow_hidden()
                                    .p_3()
                                    .rounded(px(10.0))
                                    .bg(t.card_bg)
                                    .border_1()
                                    .border_color(t.card_border)
                                    .flex()
                                    .flex_col()
                                    .gap_2p5()
                                    .child(
                                        div()
                                            .id("btn-toggle-recent")
                                            .cursor_pointer()
                                            .h(px(26.0))
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_between()
                                            .rounded_sm()
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(fluent_icon(
                                                        ICON_FOLDER,
                                                        16.0,
                                                        t.text_primary,
                                                    ))
                                                    .child(
                                                        div()
                                                            .relative()
                                                            .top(px(-1.0))
                                                            .text_sm()
                                                            .font_weight(heading_weight)
                                                            .text_color(t.text_primary)
                                                            .whitespace_nowrap()
                                                            .child(s.recent_clips),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .relative()
                                                            .top(px(
                                                                if snap.recent_clips_expanded {
                                                                    -0.5
                                                                } else {
                                                                    0.5
                                                                },
                                                            ))
                                                            .child(fluent_icon(
                                                                if snap.recent_clips_expanded {
                                                                    ICON_CHEVRON_DOWN
                                                                } else {
                                                                    ICON_CHEVRON_UP
                                                                },
                                                                13.0,
                                                                t.text_tertiary,
                                                            )),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("recent-open-folder")
                                                    .cursor_pointer()
                                                    .px_2p5()
                                                    .h(px(24.0))
                                                    .rounded_md()
                                                    .bg(t.control_bg)
                                                    .border_1()
                                                    .border_color(t.control_border)
                                                    .hover(|s| s.bg(t.control_bg_hover))
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .gap_1()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(t.text_primary)
                                                    .whitespace_nowrap()
                                                    .child(
                                                        div()
                                                            .relative()
                                                            .top(px(-1.0))
                                                            .child(s.open_folder),
                                                    )
                                                    .child(fluent_icon(
                                                        ICON_CHEVRON_RIGHT,
                                                        11.0,
                                                        t.text_secondary,
                                                    ))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| cx.stop_propagation(),
                                                    )
                                                    .on_click(move |_, _, cx| {
                                                        cx.stop_propagation();
                                                        open_folder_in_explorer(&header_open_dir);
                                                    }),
                                            )
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.set_recent_clips_expanded(!this.engine.recent_clips_expanded());
                                                this.sync_window_size(window);
                                                cx.notify();
                                            })),
                                    )
                                    .when(snap.recent_clips_expanded, |el| {
                                        if snap.recent_clips.is_empty() {
                                            let open_dir_1 = Arc::clone(&snap.output_dir);
                                            let open_dir_2 = Arc::clone(&snap.output_dir);
                                            el.child({
                                                let empty_row = div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_row()
                                                    .gap_2p5()
                                                    .child(
                                                        div()
                                                            .id("empty-clip-slot-1")
                                                            .cursor_pointer()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .h(px(134.0))
                                                            .rounded_lg()
                                                            .bg(t.card_bg)
                                                            .border_1()
                                                            .border_color(t.card_border)
                                                            .hover(|s| s.bg(t.card_bg_hover))
                                                            .flex()
                                                            .flex_col()
                                                            .items_center()
                                                            .justify_center()
                                                            .gap_1p5()
                                                            .child(fluent_icon(
                                                                ICON_VIDEO_CLIP,
                                                                24.0,
                                                                t.text_tertiary,
                                                            ))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(t.text_tertiary)
                                                                    .child(s.no_clips_yet),
                                                            )
                                                            .on_click(move |_, _, _| {
                                                                open_folder_in_explorer(
                                                                    &open_dir_1,
                                                                );
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("empty-clip-slot-2")
                                                            .cursor_pointer()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .h(px(134.0))
                                                            .rounded_lg()
                                                            .bg(t.card_bg)
                                                            .border_1()
                                                            .border_color(t.card_border)
                                                            .hover(|s| s.bg(t.card_bg_hover))
                                                            .flex()
                                                            .flex_col()
                                                            .items_center()
                                                            .justify_center()
                                                            .gap_1p5()
                                                            .child(fluent_icon(
                                                                ICON_FOLDER,
                                                                22.0,
                                                                t.text_tertiary,
                                                            ))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(t.text_tertiary)
                                                                    .child(s.open_folder),
                                                            )
                                                            .on_click(move |_, _, _| {
                                                                open_folder_in_explorer(
                                                                    &open_dir_2,
                                                                );
                                                            }),
                                                    );
                                                if self.recent_anim_seq > 0 {
                                                    empty_row
                                                        .with_animation(
                                                            SharedString::from(format!(
                                                                "recent-empty-{}",
                                                                self.recent_anim_seq
                                                            )),
                                                            Animation::new(Duration::from_millis(
                                                                280,
                                                            ))
                                                            .with_easing(ease_out_quint()),
                                                            |el, d| {
                                                                el.opacity(d)
                                                                    .mt(px((1.0 - d) * -8.0))
                                                            },
                                                        )
                                                        .into_any_element()
                                                } else {
                                                    empty_row.into_any_element()
                                                }
                                            })
                                        } else {
                                            let max_visible = visible_recent_clip_slots(
                                                viewport_height,
                                                armed,
                                                show_hotkey_infobar,
                                            );
                                            let visible_clips: Vec<_> =
                                                snap.recent_clips.iter().take(max_visible).collect();
                                            let mut rows = Vec::new();
                                            for (row_idx, chunk) in
                                                visible_clips.chunks(2).enumerate()
                                            {
                                                let mut row = div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_row()
                                                    .gap_2p5();
                                                for (col_idx, clip) in chunk.iter().enumerate() {
                                                    let i = row_idx * 2 + col_idx;
                                                    let is_replay = clip.kind == ClipKind::Replay;
                                                    let badge_fg = if is_replay {
                                                        t.accent
                                                    } else {
                                                        t.critical_text
                                                    };
                                                    let path_to_open = clip.path.clone();
                                                    let path_to_reveal = clip.path.clone();
                                                    let thumb = clip.thumbnail.clone();
                                                    let has_thumb = thumb.is_some();
                                                    let overlay_bg = if has_thumb {
                                                        gpui::rgba(0x141414CC)
                                                    } else {
                                                        t.layer_surface
                                                    };
                                                    let overlay_hover = if has_thumb {
                                                        gpui::rgba(0x282828E6)
                                                    } else {
                                                        t.control_bg_hover
                                                    };
                                                    let folder_fg = if has_thumb {
                                                        gpui::rgba(0xFFFFFFE6)
                                                    } else {
                                                        t.text_secondary
                                                    };

                                                    row = row.child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "recent-clip-{i}"
                                                            )))
                                                            .cursor_pointer()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .overflow_hidden()
                                                            .h(px(134.0))
                                                            .rounded_lg()
                                                            .p_1p5()
                                                            .bg(t.card_bg)
                                                            .border_1()
                                                            .border_color(t.card_border)
                                                            .hover(|s| s.bg(t.card_bg_hover))
                                                            .flex()
                                                            .flex_col()
                                                            .gap_1()
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .w_full()
                                                                    .rounded_md()
                                                                    .overflow_hidden()
                                                                    .bg(t.control_bg)
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .relative()
                                                                    .child(match thumb {
                                                                        Some(thumb_path) => {
                                                                            img(thumb_path)
                                                                                .size_full()
                                                                                .object_fit(
                                                                                    ObjectFit::Cover,
                                                                                )
                                                                                .into_any_element()
                                                                        }
                                                                        None => fluent_icon(
                                                                            ICON_VIDEO_CLIP,
                                                                            26.0,
                                                                            badge_fg,
                                                                        )
                                                                        .into_any_element(),
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .absolute()
                                                                            .top_1p5()
                                                                            .left_1p5()
                                                                            .px_1p5()
                                                                            .py_0p5()
                                                                            .rounded_sm()
                                                                            .bg(overlay_bg)
                                                                            .text_size(px(9.0))
                                                                            .font_weight(
                                                                                FontWeight::BOLD,
                                                                            )
                                                                            .text_color(badge_fg)
                                                                            .child(
                                                                                s.clip_kind_label(
                                                                                    clip.kind,
                                                                                ),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .id(SharedString::from(
                                                                                format!(
                                                                                    "reveal-clip-{i}"
                                                                                ),
                                                                            ))
                                                                            .cursor_pointer()
                                                                            .absolute()
                                                                            .top_1p5()
                                                                            .right_1p5()
                                                                            .size(px(22.0))
                                                                            .rounded_sm()
                                                                            .bg(overlay_bg)
                                                                            .hover(|s| {
                                                                                s.bg(overlay_hover)
                                                                            })
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_center()
                                                                            .child(fluent_icon(
                                                                                ICON_FOLDER,
                                                                                12.0,
                                                                                folder_fg,
                                                                            ))
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                |_, _, cx| {
                                                                                    cx.stop_propagation();
                                                                                },
                                                                            )
                                                                            .on_click(cx.listener(
                                                                                move |this, _, _, cx| {
                                                                                    cx.stop_propagation();
                                                                                    if path_to_reveal
                                                                                        .is_file()
                                                                                    {
                                                                                        reveal_in_explorer(
                                                                                            &path_to_reveal,
                                                                                        );
                                                                                    } else {
                                                                                        this.engine
                                                                                            .set_status(
                                                                                                StatusEvent::ClipMissingRefreshed,
                                                                                            );
                                                                                        this.engine
                                                                                            .refresh_recent_clips();
                                                                                        cx.notify();
                                                                                    }
                                                                                },
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .absolute()
                                                                            .bottom_1p5()
                                                                            .right_1p5()
                                                                            .px_1p5()
                                                                            .py_0p5()
                                                                            .rounded_sm()
                                                                            .bg(gpui::rgba(
                                                                                0x141414CC,
                                                                            ))
                                                                            .text_size(px(10.0))
                                                                            .font_weight(
                                                                                FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(gpui::rgba(
                                                                                0xFFFFFFF0,
                                                                            ))
                                                                            .child(format_bytes(
                                                                                clip.size_bytes,
                                                                            )),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .min_w_0()
                                                                    .overflow_hidden()
                                                                    .px_0p5()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .gap_0p5()
                                                                    .child(
                                                                        div()
                                                                            .text_xs()
                                                                            .font_weight(
                                                                                FontWeight::MEDIUM,
                                                                            )
                                                                            .text_color(
                                                                                t.text_primary,
                                                                            )
                                                                            .truncate()
                                                                            .child(
                                                                                clip.filename
                                                                                    .clone(),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(11.0))
                                                                            .text_color(
                                                                                t.text_tertiary,
                                                                            )
                                                                            .truncate()
                                                                            .child(
                                                                                clip.saved_at
                                                                                    .clone(),
                                                                            ),
                                                                    ),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    if path_to_open.is_file() {
                                                                        open_file_default_app(
                                                                            &path_to_open,
                                                                        );
                                                                    } else {
                                                                        this.engine.set_status(
                                                                            StatusEvent::ClipMissingRefreshed,
                                                                        );
                                                                        this.engine
                                                                            .refresh_recent_clips();
                                                                        cx.notify();
                                                                    }
                                                                },
                                                            )),
                                                    );
                                                }
                                                if chunk.len() == 1 {
                                                    row = row.child(div().flex_1().min_w_0());
                                                }
                                                rows.push(row);
                                            }
                                            el.child({
                                                let grid = div()
                                                    .w_full()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_2p5()
                                                    .children(rows);
                                                if self.recent_anim_seq > 0 {
                                                    grid.with_animation(
                                                        SharedString::from(format!(
                                                            "recent-clips-{}",
                                                            self.recent_anim_seq
                                                        )),
                                                        Animation::new(Duration::from_millis(280))
                                                            .with_easing(ease_out_quint()),
                                                        |el, d| {
                                                            el.opacity(d).mt(px((1.0 - d) * -8.0))
                                                        },
                                                    )
                                                    .into_any_element()
                                                } else {
                                                    grid.into_any_element()
                                                }
                                            })
                                        }
                                    })
                            }),
                    ),
            )
            // Full-width bottom status footer
            .child(
                div()
                    .w_full()
                    .h(px(42.0))
                    .px_4()
                    .border_t_1()
                    .border_color(t.divider)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .overflow_hidden()
                            .child(if is_rec {
                                div()
                                    .size(px(7.0))
                                    .rounded_full()
                                    .bg(status_dot)
                                    .with_animation(
                                        "rec-dot-pulse",
                                        Animation::new(Duration::from_millis(1200))
                                            .repeat()
                                            .with_easing(pulsating_between(0.35, 1.0)),
                                        |el, d| el.opacity(d),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .size(px(7.0))
                                    .rounded_full()
                                    .bg(status_dot)
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .relative()
                                    .top(px(-1.0))
                                    .text_xs()
                                    .text_color(t.text_secondary)
                                    .truncate()
                                    .child(status_text),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_1()
                            .child({
                                let is_monitor_open =
                                    self.open_dropdown == Some(OpenDropdown::MainDisplay);
                                let monitor_num = snap
                                    .monitors
                                    .get(snap.monitor_index)
                                    .map(|m| m.index)
                                    .unwrap_or(1);
                                let display_items = display_dropdown_items(snap, s);
                                let monitor_anchors = self.dropdown_anchors.clone();
                                let monitor_entity = cx.entity().downgrade();

                                div()
                                    .relative()
                                    .child(
                                        div().absolute().inset_0().child(
                                            canvas(
                                                move |bounds, _, _| {
                                                    monitor_anchors.borrow_mut()
                                                        [OpenDropdown::MainDisplay.index()] =
                                                        Some(bounds);
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .size_full(),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .id("btn-footer-monitor")
                                            .cursor_pointer()
                                            .h(px(28.0))
                                            .px_1p5()
                                            .rounded_md()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .justify_center()
                                            .gap_1()
                                            .when(is_monitor_open, |el| el.bg(t.subtle_selected))
                                            .hover(|s| s.bg(t.subtle_hover))
                                            .child(fluent_icon(
                                                ICON_DESKTOP,
                                                15.0,
                                                if is_monitor_open {
                                                    t.accent
                                                } else {
                                                    t.text_primary
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .relative()
                                                    .top(px(-0.5))
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if is_monitor_open {
                                                        t.accent
                                                    } else {
                                                        t.text_secondary
                                                    })
                                                    .child(format!("{monitor_num}")),
                                            )
                                            .on_click(move |event, window, cx| {
                                                let _ = monitor_entity.update(cx, |this, cx| {
                                                    this.open_or_toggle_dropdown(
                                                        OpenDropdown::MainDisplay,
                                                        "dd-main-display",
                                                        display_items.clone(),
                                                        event.position(),
                                                        true,
                                                        t,
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            }),
                                    )
                            })
                            .child(
                                div()
                                    .id("btn-footer-mic")
                                    .cursor_pointer()
                                    .size(px(28.0))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .opacity(if mic_on { 1.0 } else { 0.45 })
                                    .hover(|s| s.bg(t.subtle_hover))
                                    .child(fluent_icon(
                                        ICON_MIC,
                                        15.0,
                                        if mic_on {
                                            t.text_primary
                                        } else {
                                            t.text_tertiary
                                        },
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.engine.toggle_mic_audio();
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("btn-footer-sys")
                                    .cursor_pointer()
                                    .size(px(28.0))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .opacity(if sys_on { 1.0 } else { 0.45 })
                                    .hover(|s| s.bg(t.subtle_hover))
                                    .child(fluent_icon(
                                        ICON_SPEAKER,
                                        15.0,
                                        if sys_on {
                                            t.text_primary
                                        } else {
                                            t.text_tertiary
                                        },
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.engine.toggle_system_audio();
                                        cx.notify();
                                    })),
                            )
                            .child(div().w(px(1.0)).h(px(14.0)).mx_1().bg(t.divider))
                            .child(
                                div()
                                    .id("btn-open-settings")
                                    .cursor_pointer()
                                    .size(px(28.0))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(t.subtle_hover))
                                    .child(fluent_icon(ICON_SETTINGS, 15.0, t.text_primary))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_dropdown(cx);
                                        this.page = Page::Settings;
                                        this.page_anim_seq = this.page_anim_seq.wrapping_add(1);
                                        this.sync_window_size(window);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}
