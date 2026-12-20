//! Root GPUI view (`ReplayApp`) and shared UI helpers for ReplayCast.
//! Coordinates view state, global hotkeys, async startup hardware probing,
//! crash-safe shutdown (`on_window_should_close` / `on_app_quit`), smart
//! idle-free telemetry polling, scoped `Cancel` action handling, smooth
//! animations, and rounded-rect progress ring geometry.

mod components;
mod i18n;
mod icons;
mod main_page;
mod settings_page;
mod theme;
mod titlebar;

pub use icons::EmbeddedAssets;

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use gpui::{
    actions, div, ease_out_quint, point, prelude::*, px, Animation, AnimationExt as _, App,
    Context, FocusHandle, Focusable, KeyDownEvent, PathBuilder, Render, Rgba, SharedString,
    Subscription, Window,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, IsIconic, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_NOTOPMOST,
    HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW,
};

use crate::engine::hotkeys::{GlobalHotkeys, HotkeyAction, HotkeyBinding, HotkeySlot};
use crate::engine::{EngineSnapshot, RecorderEngine};
use i18n::Strings;
use theme::FluentTheme;

actions!(replay_cast, [Cancel]);

pub(super) const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub(super) const REPLAY_STOPS: [u64; 5] = [15, 20, 30, 60, 120];

const WINDOW_WIDTH: f32 = 368.0;
const INITIAL_WINDOW_HEIGHT: f32 = 446.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Main,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OpenDropdown {
    Fps,
    Bitrate,
    Display,
    Theme,
    Language,
}

pub struct ReplayApp {
    pub(super) engine: RecorderEngine,
    pub(super) hotkeys: GlobalHotkeys,
    hwnd_raw: isize,
    focus_handle: FocusHandle,
    pub(super) listening_hotkey: Option<HotkeySlot>,
    pub(super) page: Page,
    pub(super) recent_clips_expanded: bool,
    pub(super) audio_test_expanded: bool,
    pub(super) show_info_panel: bool,
    pub(super) open_dropdown: Option<OpenDropdown>,
    pub(super) last_dismissed: Option<(OpenDropdown, Instant)>,
    last_window_height: f32,
    last_engine_revision: u64,
    // Animation state
    last_frame_at: Instant,
    pub(super) sys_toggle_anim: f32,
    pub(super) mic_toggle_anim: f32,
    pub(super) display_replay_fill: f32,
    pub(super) display_sys_level: f32,
    pub(super) display_mic_level: f32,
    was_replay_armed: bool,
    pub(super) page_anim_seq: u64,
    pub(super) dropdown_anim_seq: u64,
    pub(super) recent_anim_seq: u64,
    pub(super) audio_test_anim_seq: u64,
    pub(super) info_anim_seq: u64,
    pub(super) save_bar_anim_seq: u64,
    is_window_active: bool,
    pub(super) window_active_anim: f32,
    _activation_sub: Subscription,
    _appearance_sub: Subscription,
    _quit_sub: Subscription,
    _probe_task: gpui::Task<()>,
    _poll_task: gpui::Task<()>,
}

impl Focusable for ReplayApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ReplayApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let engine = RecorderEngine::new();
        let initial_snap = engine.snapshot();
        let last_engine_revision = engine.revision();
        let hotkeys = GlobalHotkeys::start(initial_snap.hotkeys.clone());
        let focus_handle = cx.focus_handle();
        let hwnd_raw = HasWindowHandle::window_handle(window)
            .ok()
            .and_then(|handle| match handle.as_raw() {
                RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
                _ => None,
            })
            .unwrap_or(0);

        let is_window_active = window.is_window_active();
        let window_active_anim = if is_window_active { 1.0 } else { 0.0 };

        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            this.sync_window_activation(active);
            cx.notify();
        });

        let appearance_sub = cx.observe_window_appearance(window, |_this, _window, cx| {
            cx.notify();
        });

        // Crash-safe shutdown: await pending MP4 remux threads before app exit.
        let quit_sub = cx.on_app_quit(|this, cx| {
            let handles = this.engine.shutdown();
            let bg = cx.background_executor().clone();
            async move {
                if !handles.is_empty() {
                    bg.spawn(async move {
                        for handle in handles {
                            let _ = handle.join();
                        }
                    })
                    .await;
                }
            }
        });

        let close_entity = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_window, cx| {
            let _ = close_entity.update(cx, |app, _cx| {
                app.engine.shutdown_and_wait();
            });
            true
        });

        // Probe FFmpeg encoders and monitors off the UI thread for instant first paint,
        // and warm missing preview thumbnails for recent clips in the background.
        let probe_task = cx.spawn(async move |this, cx| {
            let (encoder, monitors) = cx
                .background_executor()
                .spawn(async move { RecorderEngine::probe_hardware_blocking() })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.engine.apply_hardware_probe(encoder, monitors);
                app.engine.ensure_recent_thumbnails_async();
                app.last_engine_revision = app.engine.revision();
                cx.notify();
            });
        });

        // Smart idle-free poll loop: only calls `cx.notify()` when state actually
        // changed or live capture/audio telemetry is visible.
        let win_handle = Window::window_handle(window);
        let poll_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let mut replay_toggled = false;
                let keep_going = this.update(cx, |app, cx| {
                    let mut changed = false;
                    if let Some(warn) = app.hotkeys.take_warning() {
                        app.engine.set_status_message(warn);
                        changed = true;
                    }
                    while let Some(action) = app.hotkeys.try_recv() {
                        changed = true;
                        match action {
                            HotkeyAction::OpenApp => app.toggle_window_visibility(cx),
                            HotkeyAction::ToggleReplay => {
                                app.engine.toggle_replay();
                                replay_toggled = true;
                            }
                            HotkeyAction::ToggleRecording => app.engine.toggle_recording(),
                            HotkeyAction::SaveReplay => app.engine.save_replay(),
                        }
                    }
                    if app.engine.poll_audio_warning() {
                        changed = true;
                    }
                    let rev = app.engine.revision();
                    if rev != app.last_engine_revision {
                        app.last_engine_revision = rev;
                        changed = true;
                    }
                    let live_telemetry = app.engine.is_capturing()
                        || (app.page == Page::Settings
                            && app.audio_test_expanded
                            && app.is_window_active);
                    if changed || live_telemetry {
                        cx.notify();
                    }
                });
                if keep_going.is_err() {
                    break;
                }
                if replay_toggled {
                    let _ = win_handle.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |app, _| {
                            app.sync_window_size(window);
                        });
                    });
                }
            }
        });

        let sys_toggle_anim = if initial_snap.audio_source.includes_system() {
            1.0
        } else {
            0.0
        };
        let mic_toggle_anim = if initial_snap.audio_source.includes_mic() {
            1.0
        } else {
            0.0
        };

        Self {
            engine,
            hotkeys,
            hwnd_raw,
            focus_handle,
            listening_hotkey: None,
            page: Page::Main,
            recent_clips_expanded: true,
            audio_test_expanded: true,
            show_info_panel: false,
            open_dropdown: None,
            last_dismissed: None,
            last_window_height: INITIAL_WINDOW_HEIGHT,
            last_engine_revision,
            last_frame_at: Instant::now(),
            sys_toggle_anim,
            mic_toggle_anim,
            display_replay_fill: 0.0,
            display_sys_level: 0.0,
            display_mic_level: 0.0,
            was_replay_armed: false,
            page_anim_seq: 0,
            dropdown_anim_seq: 0,
            recent_anim_seq: 0,
            audio_test_anim_seq: 0,
            info_anim_seq: 0,
            save_bar_anim_seq: 0,
            is_window_active,
            window_active_anim,
            _activation_sub: activation_sub,
            _appearance_sub: appearance_sub,
            _quit_sub: quit_sub,
            _probe_task: probe_task,
            _poll_task: poll_task,
        }
    }

    fn sync_window_activation(&mut self, active: bool) {
        if active == self.is_window_active {
            return;
        }
        self.is_window_active = active;
        if !active {
            self.open_dropdown = None;
            self.cancel_listening_hotkey();
        }
    }

    pub(super) fn sync_window_size(&mut self, window: &mut Window) {
        let desired_height = self.desired_window_height();
        if (desired_height - self.last_window_height).abs() > 0.5 {
            self.last_window_height = desired_height;
            let current_w = f32::from(window.viewport_size().width).clamp(WINDOW_WIDTH, 430.0);
            window.resize(gpui::size(px(current_w), px(desired_height)));
        }
    }

    pub(super) fn navigate_to_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dropdown = None;
        self.cancel_listening_hotkey();
        self.page = Page::Main;
        self.page_anim_seq = self.page_anim_seq.wrapping_add(1);
        self.sync_window_size(window);
        cx.notify();
    }

    fn handle_cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.listening_hotkey.is_some() {
            self.cancel_listening_hotkey();
            let s = Strings::for_language(self.engine.language());
            self.engine.set_status_message(s.hotkey_cancelled);
            cx.notify();
        } else if self.open_dropdown.take().is_some() {
            cx.notify();
        } else if self.show_info_panel {
            self.show_info_panel = false;
            self.sync_window_size(window);
            cx.notify();
        } else if self.page == Page::Settings {
            self.navigate_to_main(window, cx);
        }
    }

    fn toggle_window_visibility(&self, cx: &mut Context<Self>) {
        if self.hwnd_raw == 0 {
            cx.activate(true);
            return;
        }
        let hwnd = self.hwnd_raw as HWND;
        unsafe {
            if GetForegroundWindow() == hwnd && IsIconic(hwnd) == 0 {
                ShowWindow(hwnd, SW_MINIMIZE);
            } else {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                } else {
                    ShowWindow(hwnd, SW_SHOW);
                }
                SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
                SetForegroundWindow(hwnd);
                cx.activate(true);
            }
        }
    }

    pub(super) fn start_listening_hotkey(
        &mut self,
        slot: HotkeySlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.listening_hotkey == Some(slot) {
            self.cancel_listening_hotkey();
            cx.notify();
            return;
        }
        self.open_dropdown = None;
        self.listening_hotkey = Some(slot);
        self.hotkeys.set_suspended(true);
        self.focus_handle.focus(window);
        let s = Strings::for_language(self.engine.language());
        self.engine
            .set_status_message(s.press_hotkey_status(slot));
        cx.notify();
    }

    pub(super) fn cancel_listening_hotkey(&mut self) {
        if self.listening_hotkey.take().is_some() {
            self.hotkeys.set_suspended(false);
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.listening_hotkey else {
            return;
        };
        cx.stop_propagation();
        if event.is_held {
            return;
        }
        let key = &event.keystroke.key;
        if key.eq_ignore_ascii_case("escape") {
            self.cancel_listening_hotkey();
            let s = Strings::for_language(self.engine.language());
            self.engine.set_status_message(s.hotkey_cancelled);
            cx.notify();
            return;
        }

        let mods = event.keystroke.modifiers;
        if let Some(binding) = HotkeyBinding::from_key_name(mods.alt, mods.control, mods.shift, key)
        {
            match self.engine.set_hotkey(slot, binding) {
                Ok(new_cfg) => {
                    self.listening_hotkey = None;
                    self.hotkeys.update_config(new_cfg);
                }
                Err(_) => {
                    self.cancel_listening_hotkey();
                }
            }
            cx.notify();
        } else {
            let lower = key.to_ascii_lowercase();
            let is_modifier_only = matches!(
                lower.as_str(),
                "" | "alt" | "control" | "ctrl" | "shift" | "meta" | "super" | "win" | "cmd"
                    | "capslock"
            );
            if !is_modifier_only {
                let s = Strings::for_language(self.engine.language());
                self.engine.set_status_message(s.hotkey_need_modifier);
                cx.notify();
            }
        }
    }

    pub(super) fn toggle_dropdown(&mut self, kind: OpenDropdown) {
        if let Some((dismissed, at)) = self.last_dismissed {
            if dismissed == kind && at.elapsed() < Duration::from_millis(200) {
                self.last_dismissed = None;
                return;
            }
        }
        if self.open_dropdown == Some(kind) {
            self.open_dropdown = None;
        } else {
            self.open_dropdown = Some(kind);
            self.dropdown_anim_seq = self.dropdown_anim_seq.wrapping_add(1);
        }
    }

    fn desired_window_height(&self) -> f32 {
        match self.page {
            Page::Settings => 560.0,
            Page::Main => {
                // Base: titlebar (36) + paddings (28) + mode tiles (156) + gaps (24) + header (28) + footer (44)
                let mut h = 316.0;
                if self.recent_clips_expanded {
                    h += 130.0;
                }
                if self.engine.is_replay_armed() {
                    h += 48.0;
                }
                if self.show_info_panel {
                    h += 106.0;
                }
                h
            }
        }
    }

    fn step_animations(&mut self, snap: &EngineSnapshot, window: &mut Window) {
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_frame_at)
            .as_secs_f32()
            .clamp(0.0, 0.05);
        self.last_frame_at = now;

        let mut animating = false;

        if snap.is_replay_armed && !self.was_replay_armed {
            self.save_bar_anim_seq = self.save_bar_anim_seq.wrapping_add(1);
            self.display_replay_fill = 0.0;
        }
        self.was_replay_armed = snap.is_replay_armed;

        let sys_target = if snap.audio_source.includes_system() {
            1.0
        } else {
            0.0
        };
        let mic_target = if snap.audio_source.includes_mic() {
            1.0
        } else {
            0.0
        };
        let active_target = if self.is_window_active { 1.0 } else { 0.0 };
        let active_step = if dt > 0.0 { dt / 0.20 } else { 0.0 };
        let (next_active, moved_active) =
            step_toward(self.window_active_anim, active_target, active_step);
        self.window_active_anim = next_active;
        animating |= moved_active;

        let toggle_step = if dt > 0.0 { dt / 0.24 } else { 0.0 };
        let (next_sys, moved_sys) = step_toward(self.sys_toggle_anim, sys_target, toggle_step);
        let (next_mic, moved_mic) = step_toward(self.mic_toggle_anim, mic_target, toggle_step);
        self.sys_toggle_anim = next_sys;
        self.mic_toggle_anim = next_mic;
        animating |= moved_sys || moved_mic;

        let target_fill = if snap.is_replay_armed && snap.replay_duration_secs > 0 {
            (snap.replay_buffered_secs / snap.replay_duration_secs as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fill_rate = 1.0 - (-10.0 * dt).exp();
        let (next_fill, moved_fill) =
            smooth_lerp(self.display_replay_fill, target_fill, fill_rate);
        self.display_replay_fill = next_fill;
        animating |= moved_fill;

        let sys_lvl_target = if snap.audio_source.includes_system() {
            (snap.system_level.clamp(0.0, 1.0) * 2.2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mic_lvl_target = if snap.audio_source.includes_mic() {
            (snap.mic_level.clamp(0.0, 1.0) * 2.2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let sys_rate = 1.0
            - (-if sys_lvl_target > self.display_sys_level {
                24.0
            } else {
                9.0
            } * dt)
                .exp();
        let mic_rate = 1.0
            - (-if mic_lvl_target > self.display_mic_level {
                24.0
            } else {
                9.0
            } * dt)
                .exp();
        let (next_sys_lvl, moved_sys_lvl) =
            smooth_lerp(self.display_sys_level, sys_lvl_target, sys_rate);
        let (next_mic_lvl, moved_mic_lvl) =
            smooth_lerp(self.display_mic_level, mic_lvl_target, mic_rate);
        self.display_sys_level = next_sys_lvl;
        self.display_mic_level = next_mic_lvl;
        animating |= moved_sys_lvl || moved_mic_lvl;

        if animating {
            window.request_animation_frame();
        }
    }
}

impl Render for ReplayApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_window_activation(window.is_window_active());
        let snap = self.engine.snapshot();
        self.last_engine_revision = self.engine.revision();
        self.step_animations(&snap, window);
        let t = FluentTheme::resolve(snap.theme_mode, window.appearance());
        let active_k = smoothstep(self.window_active_anim);
        let root_bg = lerp_rgba(t.mica_base_inactive, t.mica_base, active_k);

        let viewport_height = f32::from(window.viewport_size().height);
        let body = match self.page {
            Page::Main => self.render_main_page(&snap, viewport_height, t, cx),
            Page::Settings => self.render_settings_page(&snap, t, cx),
        };

        let body_container = div()
            .key_context("ReplayCast")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::handle_cancel))
            .on_key_down(cx.listener(Self::handle_key_down))
            .flex_1()
            .w_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(body);
        let animated_body = if self.page_anim_seq > 0 {
            body_container
                .with_animation(
                    SharedString::from(format!("page-enter-{}", self.page_anim_seq)),
                    Animation::new(Duration::from_millis(340)).with_easing(ease_out_quint()),
                    |el, d| el.opacity(d).mt(px((1.0 - d) * 14.0)),
                )
                .into_any_element()
        } else {
            body_container.into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(root_bg)
            .font_family("Segoe UI Variable")
            .text_color(t.text_primary)
            .child(self.render_titlebar(t, cx))
            // Keep focus tracking and keyboard handlers off the outer root so
            // Windows titlebar drag, Minimize, and Close hit-testing stay intact.
            .child(animated_body)
    }
}

impl Drop for ReplayApp {
    fn drop(&mut self) {
        self.engine.shutdown_and_wait();
    }
}

/// Generates a clockwise closed polyline around a rounded rectangle starting at top-left corner.
pub(super) fn sample_rounded_rect_perimeter(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    radius: f32,
) -> Vec<(f32, f32)> {
    let w = (right - left).max(0.0);
    let h = (bottom - top).max(0.0);
    let r = radius.clamp(0.0, (w * 0.5).min(h * 0.5));
    let arc_steps = 8usize;
    let mut pts = Vec::with_capacity(arc_steps * 4 + 10);

    // Start at top-left corner end -> top-right corner start
    pts.push((left + r, top));
    pts.push((right - r, top));

    let push_arc = |pts: &mut Vec<(f32, f32)>, cx: f32, cy: f32, start_ang: f32, end_ang: f32| {
        for i in 1..=arc_steps {
            let t = i as f32 / arc_steps as f32;
            let ang = start_ang + (end_ang - start_ang) * t;
            pts.push((cx + r * ang.cos(), cy + r * ang.sin()));
        }
    };

    let pi = std::f32::consts::PI;
    let half_pi = std::f32::consts::FRAC_PI_2;

    // Top-right corner: -PI/2 -> 0
    push_arc(&mut pts, right - r, top + r, -half_pi, 0.0);
    // Right edge -> bottom-right corner: 0 -> PI/2
    pts.push((right, bottom - r));
    push_arc(&mut pts, right - r, bottom - r, 0.0, half_pi);
    // Bottom edge -> bottom-left corner: PI/2 -> PI
    pts.push((left + r, bottom));
    push_arc(&mut pts, left + r, bottom - r, half_pi, pi);
    // Left edge -> top-left corner: PI -> 3*PI/2 (closes back to (left + r, top))
    pts.push((left, top + r));
    push_arc(&mut pts, left + r, top + r, pi, 3.0 * half_pi);

    pts
}

/// Returns the clockwise prefix of a rounded-rect perimeter polyline matching `progress` (`0.0..=1.0`).
pub(super) fn rounded_rect_progress_points(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    radius: f32,
    progress: f32,
) -> Vec<(f32, f32)> {
    let p = progress.clamp(0.0, 1.0);
    if p <= 0.001 {
        return Vec::new();
    }
    let full = sample_rounded_rect_perimeter(left, top, right, bottom, radius);
    if p >= 0.999 || full.len() < 2 {
        return full;
    }

    let mut total_len = 0.0_f32;
    for pair in full.windows(2) {
        let dx = pair[1].0 - pair[0].0;
        let dy = pair[1].1 - pair[0].1;
        total_len += (dx * dx + dy * dy).sqrt();
    }
    let target_len = total_len * p;

    let mut out = Vec::with_capacity(full.len());
    out.push(full[0]);
    let mut accum = 0.0_f32;
    for pair in full.windows(2) {
        let dx = pair[1].0 - pair[0].0;
        let dy = pair[1].1 - pair[0].1;
        let seg_len = (dx * dx + dy * dy).sqrt();
        if accum + seg_len >= target_len {
            let frac = if seg_len > 1e-6 {
                ((target_len - accum) / seg_len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            out.push((pair[0].0 + dx * frac, pair[0].1 + dy * frac));
            break;
        }
        out.push(pair[1]);
        accum += seg_len;
    }
    out
}

pub(super) fn paint_ring(points: &[(f32, f32)], stroke_px: f32, color: Rgba, window: &mut Window) {
    if points.len() < 2 {
        return;
    }
    let mut builder = PathBuilder::stroke(px(stroke_px));
    builder.move_to(point(px(points[0].0), px(points[0].1)));
    for &(x, y) in &points[1..] {
        builder.line_to(point(px(x), px(y)));
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

pub(super) fn visible_recent_clip_slots(
    viewport_height: f32,
    replay_armed: bool,
    show_info_panel: bool,
) -> usize {
    let mut overhead = 316.0;
    if replay_armed {
        overhead += 48.0;
    }
    if show_info_panel {
        overhead += 106.0;
    }
    let available = (viewport_height - overhead).max(0.0);
    let extra_rows = if available >= 118.0 {
        ((available - 118.0) / 128.0).floor() as usize
    } else {
        0
    };
    let rows = (1 + extra_rows).min(3);
    rows * 2
}

pub(super) fn open_file_default_app(path: &Path) {
    let _ = Command::new("cmd")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/C", "start", ""])
        .arg(path)
        .spawn();
}

pub(super) fn reveal_in_explorer(path: &Path) {
    let arg = format!("/select,{}", path.display());
    let _ = Command::new("explorer.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .arg(arg)
        .spawn();
}

pub(super) fn open_folder_in_explorer(dir: &Path) {
    let _ = Command::new("explorer.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .arg(dir)
        .spawn();
}

fn step_toward(current: f32, target: f32, max_delta: f32) -> (f32, bool) {
    let diff = target - current;
    if diff.abs() <= max_delta || diff.abs() < 0.001 {
        (target, (target - current).abs() >= 0.001)
    } else {
        ((current + diff.signum() * max_delta).clamp(0.0, 1.0), true)
    }
}

fn smooth_lerp(current: f32, target: f32, factor: f32) -> (f32, bool) {
    let diff = target - current;
    if diff.abs() < 0.001 {
        (target, false)
    } else {
        let next = (current + diff * factor.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        (next, true)
    }
}

pub(super) fn smoothstep(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(super) fn lerp_rgba(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let k = t.clamp(0.0, 1.0);
    Rgba {
        r: a.r + (b.r - a.r) * k,
        g: a.g + (b.g - a.g) * k,
        b: a.b + (b.b - a.b) * k,
        a: a.a + (b.a - a.a) * k,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_helpers_converge_and_clamp() {
        let (v1, moved) = step_toward(0.0, 1.0, 0.25);
        assert!(moved);
        assert!((v1 - 0.25).abs() < 1e-5);
        let (v2, moved2) = step_toward(0.9, 1.0, 0.25);
        assert!(moved2);
        assert_eq!(v2, 1.0);
        let (v3, moved3) = step_toward(1.0, 1.0, 0.25);
        assert!(!moved3);
        assert_eq!(v3, 1.0);

        let a = Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };
        let b = Rgba {
            r: 1.0,
            g: 0.5,
            b: 0.25,
            a: 1.0,
        };
        let mid = lerp_rgba(a, b, 0.5);
        assert!((mid.r - 0.5).abs() < 1e-5);
        assert!((mid.g - 0.25).abs() < 1e-5);
        assert!((mid.a - 0.5).abs() < 1e-5);
        assert!((smoothstep(0.5) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn rounded_rect_progress_ring_geometry() {
        let empty = rounded_rect_progress_points(0.0, 0.0, 100.0, 100.0, 6.0, 0.0);
        assert!(empty.is_empty());

        let half = rounded_rect_progress_points(0.0, 0.0, 100.0, 100.0, 6.0, 0.5);
        let start = *half.first().expect("half ring start");
        assert!((start.0 - 6.0).abs() < 1e-3);
        assert!((start.1 - 0.0).abs() < 1e-3);
        let end = *half.last().expect("half ring non-empty");
        assert!((end.0 - 94.0).abs() < 0.5, "expected x≈94, got {}", end.0);
        assert!((end.1 - 100.0).abs() < 0.5, "expected y≈100, got {}", end.1);

        let full = rounded_rect_progress_points(0.0, 0.0, 100.0, 100.0, 6.0, 1.0);
        let first = *full.first().expect("full ring start");
        let last = *full.last().expect("full ring end");
        assert!((first.0 - 6.0).abs() < 1e-3);
        assert!((first.1 - 0.0).abs() < 1e-3);
        assert!((first.0 - last.0).abs() < 1e-3);
        assert!((first.1 - last.1).abs() < 1e-3);
    }

    #[test]
    fn visible_recent_clip_slots_scales_with_height() {
        assert_eq!(visible_recent_clip_slots(360.0, false, false), 2);
        assert_eq!(visible_recent_clip_slots(446.0, false, false), 2);
        assert_eq!(visible_recent_clip_slots(574.0, false, false), 4);
        assert_eq!(visible_recent_clip_slots(702.0, false, false), 6);
        assert_eq!(visible_recent_clip_slots(720.0, false, false), 6);
        assert_eq!(visible_recent_clip_slots(900.0, false, false), 6);
        assert_eq!(visible_recent_clip_slots(720.0, true, false), 4);
        assert_eq!(visible_recent_clip_slots(720.0, false, true), 4);
        assert_eq!(visible_recent_clip_slots(600.0, false, true), 2);
    }
}
