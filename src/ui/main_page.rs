//! Portrait Main page view for Fluent Cast.
//! Renders the Record and Instant Replay hero tiles (with full-color glowing
//! SVG icons and top-left clockwise blue progress strip), contextual Save
//! Replay bar, framed collapsible Recent Clips card (direct `.mp4` playback
//! and Explorer reveal), optional About/Info panel, and full-width status
//! footer with quick audio toggles.

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    canvas, div, ease_out_quint, img, prelude::*, pulsating_between, px, Animation,
    AnimationExt as _, AnyElement, Context, FontWeight, MouseButton, ObjectFit, SharedString,
};

use crate::engine::{format_bytes, format_duration, ClipKind, EngineSnapshot};

use super::i18n::Strings;
use super::icons::{
    color_svg_icon, fluent_icon, ICON_CHEVRON_DOWN, ICON_CHEVRON_RIGHT, ICON_CHEVRON_UP,
    ICON_FOLDER, ICON_INFO, ICON_MIC, ICON_RECORD_GLOW, ICON_RECORD_STOP, ICON_REPLAY_GLOW,
    ICON_SAVE, ICON_SETTINGS, ICON_SPEAKER, ICON_VIDEO_CLIP,
};
use super::theme::FluentTheme;
use super::{
    open_file_default_app, open_folder_in_explorer, paint_ring, reveal_in_explorer,
    rounded_rect_progress_points, smoothstep, visible_recent_clip_slots, FluentCastApp, Page,
    CREATE_NO_WINDOW,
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
        let fill_ratio = self.display_replay_fill;
        let record_glow = self.color_svg_image(ICON_RECORD_GLOW, 62.0, scale_factor, cx);
        let replay_glow = self.color_svg_image(ICON_REPLAY_GLOW, 56.0, scale_factor, cx);

        let status_text = if is_rec && armed {
            s.status_rec_and_replay(
                &format_duration(snap.recording_elapsed_secs),
                snap.replay_buffered_secs,
                snap.replay_duration_secs,
            )
        } else if is_rec {
            s.status_recording(&format_duration(snap.recording_elapsed_secs))
        } else if armed {
            s.status_replay_armed(snap.replay_buffered_secs, snap.replay_duration_secs)
        } else if snap.status_message.starts_with("Ready")
            || snap.status_message.starts_with("就绪")
        {
            s.ready.to_string()
        } else {
            snap.status_message.to_string()
        };

        let status_dot = if is_rec {
            t.critical
        } else if armed {
            t.success
        } else {
            t.text_tertiary
        };

        div()
            .flex_1()
            .w_full()
            .flex()
            .flex_col()
            // Top padded content column (hero tiles, contextual save bar, recent clips, optional info)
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
                                                        color_svg_icon(
                                                            record_glow,
                                                            ICON_RECORD_GLOW,
                                                            62.0,
                                                        )
                                                        .into_any_element()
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
                                                    .child(color_svg_icon(
                                                        replay_glow,
                                                        ICON_REPLAY_GLOW,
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
                                                                snap.replay_buffered_secs,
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
                                                snap.replay_buffered_secs,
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
                                                                if self.recent_clips_expanded {
                                                                    -0.5
                                                                } else {
                                                                    0.5
                                                                },
                                                            ))
                                                            .child(fluent_icon(
                                                                if self.recent_clips_expanded {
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
                                                this.recent_clips_expanded =
                                                    !this.recent_clips_expanded;
                                                if this.recent_clips_expanded {
                                                    this.recent_anim_seq =
                                                        this.recent_anim_seq.wrapping_add(1);
                                                }
                                                this.sync_window_size(window);
                                                cx.notify();
                                            })),
                                    )
                                    .when(self.recent_clips_expanded, |el| {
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
                                                self.show_info_panel,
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
                                                                                        let s = Strings::for_language(
                                                                                            this.engine
                                                                                                .language(),
                                                                                        );
                                                                                        this.engine
                                                                                            .set_status_message(
                                                                                                s.clip_missing_refreshed,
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
                                                                        let s = Strings::for_language(
                                                                            this.engine.language(),
                                                                        );
                                                                        this.engine
                                                                            .set_status_message(
                                                                                s.clip_missing_refreshed,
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
                    )
                    // Optional Info panel directly above the footer divider
                    .when(self.show_info_panel, |el| {
                        let open_dir = Arc::clone(&snap.output_dir);
                        el.child(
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
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(t.text_primary)
                                                .child(s.about_title),
                                        )
                                        .child(
                                            div()
                                                .text_color(t.accent)
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(snap.encoder_label),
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
                                        .pt_1()
                                        .border_t_1()
                                        .border_color(t.divider)
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_color(t.text_tertiary)
                                                .truncate()
                                                .child(
                                                    snap.output_dir.to_string_lossy().to_string(),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("info-open-folder")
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
                                                    let _ = Command::new("explorer.exe")
                                                        .creation_flags(CREATE_NO_WINDOW)
                                                        .arg(&*open_dir)
                                                        .spawn();
                                                }),
                                        ),
                                )
                                .with_animation(
                                    SharedString::from(format!(
                                        "info-open-{}",
                                        self.info_anim_seq
                                    )),
                                    Animation::new(Duration::from_millis(280))
                                        .with_easing(ease_out_quint()),
                                    |el, d| el.opacity(d).mt(px((1.0 - d) * -8.0)),
                                ),
                        )
                    }),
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
                                        this.page = Page::Settings;
                                        this.page_anim_seq = this.page_anim_seq.wrapping_add(1);
                                        this.sync_window_size(window);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("btn-toggle-info")
                                    .cursor_pointer()
                                    .size(px(28.0))
                                    .rounded_md()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(if self.show_info_panel {
                                        t.subtle_selected
                                    } else {
                                        gpui::rgba(0x00000000)
                                    })
                                    .hover(|s| s.bg(t.subtle_hover))
                                    .child(fluent_icon(
                                        ICON_INFO,
                                        15.0,
                                        if self.show_info_panel {
                                            t.accent
                                        } else {
                                            t.text_primary
                                        },
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.show_info_panel = !this.show_info_panel;
                                        if this.show_info_panel {
                                            this.info_anim_seq = this.info_anim_seq.wrapping_add(1);
                                        }
                                        this.sync_window_size(window);
                                        cx.notify();
                                    })),
                            )
                            .child(div().w(px(1.0)).h(px(14.0)).mx_1().bg(t.divider))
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
                            ),
                    ),
            )
            .into_any_element()
    }
}
