//! Compact Main page view for ReplayCast.
//! Renders the Record and Instant Replay mode tiles (with top-left clockwise
//! blue progress ring), contextual Save Replay button, collapsible Recent Clips
//! gallery (direct `.mp4` playback and Explorer reveal), About/Info panel, and
//! status footer.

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
    fluent_icon, ICON_CHEVRON_DOWN, ICON_CHEVRON_UP, ICON_FOLDER, ICON_HISTORY, ICON_INFO,
    ICON_RECORD, ICON_RECORD_STOP, ICON_SAVE, ICON_SETTINGS, ICON_VIDEO_CLIP,
};
use super::theme::FluentTheme;
use super::{
    open_file_default_app, open_folder_in_explorer, paint_ring, reveal_in_explorer,
    rounded_rect_progress_points, sample_rounded_rect_perimeter, visible_recent_clip_slots, Page,
    ReplayApp, CREATE_NO_WINDOW,
};

impl ReplayApp {
    /// Page 1: Compact Main Page matching Mockup 1.
    pub(super) fn render_main_page(
        &self,
        snap: &EngineSnapshot,
        viewport_height: f32,
        t: FluentTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = Strings::for_language(snap.language);
        let is_rec = snap.is_recording;
        let armed = snap.is_replay_armed;
        let fill_ratio = self.display_replay_fill;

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
            .justify_between()
            .px_4()
            .pt_3()
            .pb_4()
            .gap_3()
            // Top main content area
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    // Two large square mode tiles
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
                                    .flex_1()
                                    .h(px(156.0))
                                    .p_4()
                                    .rounded_lg()
                                    .bg(if is_rec { t.critical_bg } else { t.card_bg })
                                    .border_1()
                                    .border_color(if is_rec {
                                        t.critical
                                    } else {
                                        t.control_border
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
                                    .gap_2p5()
                                    .child(fluent_icon(
                                        if is_rec {
                                            ICON_RECORD_STOP
                                        } else {
                                            ICON_RECORD
                                        },
                                        38.0,
                                        if is_rec {
                                            t.critical_text
                                        } else {
                                            t.text_primary
                                        },
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(t.text_primary)
                                                    .child(if is_rec { s.stop } else { s.record }),
                                            )
                                            .when(is_rec, |el| {
                                                el.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(t.critical_text)
                                                        .child(format_duration(
                                                            snap.recording_elapsed_secs,
                                                        )),
                                                )
                                            }),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.engine.toggle_recording();
                                        cx.notify();
                                    })),
                            )
                            // Right tile: Instant Replay (with blue inner progress ring)
                            .child(
                                div()
                                    .id("tile-replay")
                                    .cursor_pointer()
                                    .relative()
                                    .overflow_hidden()
                                    .flex_1()
                                    .h(px(156.0))
                                    .p_4()
                                    .rounded_lg()
                                    .bg(t.card_bg)
                                    .border_1()
                                    .border_color(t.control_border)
                                    .hover(|s| s.bg(t.card_bg_hover))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    // Inner rounded-rect buffer progress ring overlay
                                    .when(armed, |el| {
                                        let track_color = t.track_bg;
                                        let ring_color = t.accent;
                                        let progress = fill_ratio;
                                        el.child(
                                            div().absolute().inset_0().child(
                                                canvas(
                                                    |_, _, _| (),
                                                    move |bounds, _, window, _| {
                                                        let inset = 4.5_f32;
                                                        let x = f32::from(bounds.origin.x);
                                                        let y = f32::from(bounds.origin.y);
                                                        let w = f32::from(bounds.size.width);
                                                        let h = f32::from(bounds.size.height);
                                                        let left = x + inset;
                                                        let top = y + inset;
                                                        let right = x + w - inset;
                                                        let bottom = y + h - inset;
                                                        if right <= left + 4.0
                                                            || bottom <= top + 4.0
                                                        {
                                                            return;
                                                        }
                                                        let radius = 5.0_f32;
                                                        let track_pts =
                                                            sample_rounded_rect_perimeter(
                                                                left, top, right, bottom, radius,
                                                            );
                                                        paint_ring(
                                                            &track_pts,
                                                            2.5,
                                                            track_color,
                                                            window,
                                                        );
                                                        let prog_pts =
                                                            rounded_rect_progress_points(
                                                                left, top, right, bottom, radius,
                                                                progress,
                                                            );
                                                        paint_ring(
                                                            &prog_pts, 3.0, ring_color, window,
                                                        );
                                                    },
                                                )
                                                .size_full(),
                                            ),
                                        )
                                    })
                                    .child(fluent_icon(
                                        ICON_HISTORY,
                                        38.0,
                                        if armed { t.accent } else { t.text_primary },
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(t.text_primary)
                                                    .child(s.instant_replay_line1),
                                            )
                                            .when_some(s.instant_replay_line2, |el, line2| {
                                                el.child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(t.text_primary)
                                                        .child(line2),
                                                )
                                            })
                                            .when(armed, |el| {
                                                el.child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(t.accent)
                                                        .child(format!(
                                                            "{:.0}s / {}s",
                                                            snap.replay_buffered_secs,
                                                            snap.replay_duration_secs
                                                        )),
                                                )
                                            }),
                                    )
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
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.text_on_accent)
                                .child(fluent_icon(ICON_SAVE, 15.0, t.text_on_accent))
                                .child(s.save_replay_bar(
                                    snap.replay_buffered_secs,
                                    &snap.hotkeys.save_replay.display_label(),
                                ))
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
                    // Collapsible Recent Clips section
                    .child({
                        let header_open_dir = Arc::clone(&snap.output_dir);
                        div()
                            .flex()
                            .flex_col()
                            .gap_2p5()
                            .child(
                                div()
                                    .id("btn-toggle-recent")
                                    .cursor_pointer()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .py_1()
                                    .px_1()
                                    .rounded_sm()
                                    .hover(|s| s.bg(t.subtle_hover))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(t.text_primary)
                                            .child(s.recent_clips),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .id("recent-open-folder")
                                                    .cursor_pointer()
                                                    .size(px(24.0))
                                                    .rounded_sm()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .hover(|s| s.bg(t.control_bg_hover))
                                                    .child(fluent_icon(
                                                        ICON_FOLDER,
                                                        14.0,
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
                                            .child(fluent_icon(
                                                if self.recent_clips_expanded {
                                                    ICON_CHEVRON_DOWN
                                                } else {
                                                    ICON_CHEVRON_UP
                                                },
                                                16.0,
                                                t.text_secondary,
                                            )),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.recent_clips_expanded = !this.recent_clips_expanded;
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
                                            .flex()
                                            .flex_row()
                                            .gap_2p5()
                                            .child(
                                                div()
                                                    .id("empty-clip-slot-1")
                                                    .cursor_pointer()
                                                    .flex_1()
                                                    .h(px(118.0))
                                                    .rounded_md()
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
                                                        open_folder_in_explorer(&open_dir_1);
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .id("empty-clip-slot-2")
                                                    .cursor_pointer()
                                                    .w(px(120.0))
                                                    .h(px(118.0))
                                                    .rounded_md()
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
                                                        open_folder_in_explorer(&open_dir_2);
                                                    }),
                                            );
                                        if self.recent_anim_seq > 0 {
                                            empty_row
                                                .with_animation(
                                                    SharedString::from(format!(
                                                        "recent-empty-{}",
                                                        self.recent_anim_seq
                                                    )),
                                                    Animation::new(Duration::from_millis(280))
                                                        .with_easing(ease_out_quint()),
                                                    |el, d| el.opacity(d).mt(px((1.0 - d) * -8.0)),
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
                                    for (row_idx, chunk) in visible_clips.chunks(2).enumerate() {
                                        let mut row = div().flex().flex_row().gap_2p5();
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
                                            let short_name = clip
                                                .filename
                                                .strip_suffix(".mp4")
                                                .unwrap_or(&clip.filename)
                                                .to_string();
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
                                                    .h(px(118.0))
                                                    .rounded_md()
                                                    .bg(t.card_bg)
                                                    .border_1()
                                                    .border_color(t.card_border)
                                                    .hover(|s| s.bg(t.card_bg_hover))
                                                    .overflow_hidden()
                                                    .flex()
                                                    .flex_col()
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .w_full()
                                                            .overflow_hidden()
                                                            .bg(t.control_bg)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .relative()
                                                            .child(match thumb {
                                                                Some(thumb_path) => img(thumb_path)
                                                                    .size_full()
                                                                    .object_fit(ObjectFit::Cover)
                                                                    .into_any_element(),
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
                                                                    .font_weight(FontWeight::BOLD)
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
                                                                        format!("reveal-clip-{i}"),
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
                                                                    .on_click(move |_, _, cx| {
                                                                        cx.stop_propagation();
                                                                        reveal_in_explorer(
                                                                            &path_to_reveal,
                                                                        );
                                                                    }),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_2()
                                                            .py_1p5()
                                                            .flex()
                                                            .flex_col()
                                                            .gap_0p5()
                                                            .child(
                                                                div()
                                                                    .text_size(px(11.0))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(t.text_primary)
                                                                    .truncate()
                                                                    .child(short_name),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(10.0))
                                                                    .text_color(t.text_tertiary)
                                                                    .child(format!(
                                                                        "{} • {}",
                                                                        format_bytes(
                                                                            clip.size_bytes
                                                                        ),
                                                                        clip.saved_at
                                                                    )),
                                                            ),
                                                    )
                                                    .on_click(move |_, _, _| {
                                                        open_file_default_app(&path_to_open);
                                                    }),
                                            );
                                        }
                                        if chunk.len() == 1 {
                                            row = row.child(div().flex_1());
                                        }
                                        rows.push(row);
                                    }
                                    el.child({
                                        let grid = div().flex().flex_col().gap_2p5().children(rows);
                                        if self.recent_anim_seq > 0 {
                                            grid.with_animation(
                                                SharedString::from(format!(
                                                    "recent-clips-{}",
                                                    self.recent_anim_seq
                                                )),
                                                Animation::new(Duration::from_millis(280))
                                                    .with_easing(ease_out_quint()),
                                                |el, d| el.opacity(d).mt(px((1.0 - d) * -8.0)),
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
            // Bottom area: optional Info panel + footer bar
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2p5()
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
                    })
                    // Footer: Status text on left, Settings gear & Info buttons on right
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .pt_1()
                            .child(
                                div()
                                    .flex_1()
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
                                            .text_sm()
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
                                            .size(px(34.0))
                                            .rounded_md()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .hover(|s| s.bg(t.subtle_hover))
                                            .child(fluent_icon(
                                                ICON_SETTINGS,
                                                18.0,
                                                t.text_primary,
                                            ))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.page = Page::Settings;
                                                this.page_anim_seq =
                                                    this.page_anim_seq.wrapping_add(1);
                                                this.sync_window_size(window);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("btn-toggle-info")
                                            .cursor_pointer()
                                            .size(px(34.0))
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
                                                18.0,
                                                if self.show_info_panel {
                                                    t.accent
                                                } else {
                                                    t.text_primary
                                                },
                                            ))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.show_info_panel = !this.show_info_panel;
                                                if this.show_info_panel {
                                                    this.info_anim_seq =
                                                        this.info_anim_seq.wrapping_add(1);
                                                }
                                                this.sync_window_size(window);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}
