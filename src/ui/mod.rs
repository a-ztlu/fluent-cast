//! Root GPUI view (`FluentCastApp`) and shared UI helpers for Fluent Cast.
//! Coordinates view state, global hotkeys, async startup hardware probing,
//! crash-safe shutdown (`on_window_should_close` / `on_app_quit`), smart
//! idle-free telemetry polling, scoped `Cancel` action handling, smooth
//! animations, and rounded-rect progress ring geometry.

mod banner;
mod components;
mod i18n;
mod icons;
mod main_page;
mod scrollbar;
mod settings_page;
mod theme;
mod titlebar;

pub use icons::EmbeddedAssets;

use banner::should_show_recording_banner;
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    actions, div, ease_out_quint, font, point, prelude::*, px, Animation, AnimationExt as _,
    AnyWindowHandle, App, Bounds, Context, DevicePixels, FocusHandle, Focusable, Font,
    FontFallbacks, KeyDownEvent, LineCap, LineJoin, MouseButton, PathBuilder, PathStyle, Pixels,
    Render, RenderImage, Rgba, ScrollHandle, SharedString, StrokeOptions, Subscription, SvgSize,
    Window, WindowAppearance,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, IsIconic, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_NOTOPMOST,
    HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW,
};

use crate::engine::hotkeys::{
    probe_os_hotkey_available, GlobalHotkeys, HotkeyAction, HotkeyBinding, HotkeySlot,
};
use crate::engine::settings::Language;
use crate::engine::{EngineSnapshot, RecorderEngine, StatusEvent};
use scrollbar::{SmoothScroll, ThumbDrag};
use theme::FluentTheme;

actions!(fluent_cast, [Cancel]);

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub(super) const REPLAY_STOPS: [u64; 5] = [15, 20, 30, 60, 120];

const WINDOW_WIDTH: f32 = 372.0;
const INITIAL_WINDOW_HEIGHT: f32 = 470.0;
// Vertical space the hotkey conflict InfoBar takes on the Main page: its text
// block (title plus a three-line message, about 80px) or its two stacked action
// buttons (62px), padding/border (22px), and the 12px gap to the hero tiles.
// Sized for the longest default-hotkey message (English); a shorter message
// simply leaves a little slack.
const HOTKEY_INFOBAR_EXTRA: f32 = 114.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Main,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HotkeyConflictNotice {
    InApp {
        binding: HotkeyBinding,
        conflict_slot: HotkeySlot,
    },
    ExternalApp(HotkeyBinding),
    NeedModifier,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OpenDropdown {
    Fps,
    Bitrate,
    Display,
    Theme,
    Language,
    MainDisplay,
}

impl OpenDropdown {
    pub(super) fn index(self) -> usize {
        match self {
            OpenDropdown::Fps => 0,
            OpenDropdown::Bitrate => 1,
            OpenDropdown::Display => 2,
            OpenDropdown::Theme => 3,
            OpenDropdown::Language => 4,
            OpenDropdown::MainDisplay => 5,
        }
    }
}

pub struct FluentCastApp {
    pub(super) engine: RecorderEngine,
    pub(super) hotkeys: GlobalHotkeys,
    pub(super) hwnd_raw: isize,
    focus_handle: FocusHandle,
    pub(super) listening_hotkey: Option<HotkeySlot>,
    pub(super) hotkey_failed_slots: Vec<HotkeySlot>,
    last_hotkey_failed_rev: u64,
    pub(super) hotkey_conflict: Option<HotkeyConflictNotice>,
    pub(super) hotkey_banner_dismissed: bool,
    pub(super) hotkey_infobar_anim_seq: u64,
    pub(super) page: Page,
    pub(super) audio_test_expanded: bool,
    pub(super) open_dropdown: Option<OpenDropdown>,
    pub(super) dropdown_window: Option<AnyWindowHandle>,
    pub(super) dropdown_seq: u64,
    pub(super) dropdown_anchors: Rc<RefCell<[Option<Bounds<Pixels>>; 6]>>,
    pub(super) _dropdown_open_task: Option<gpui::Task<()>>,
    pub(super) banner_window: Option<AnyWindowHandle>,
    pub(super) banner_seq: u64,
    pub(super) _banner_task: Option<gpui::Task<()>>,
    pub(super) last_dismissed: Option<(OpenDropdown, Instant)>,
    last_window_height: f32,
    last_observed_height: f32,
    last_engine_revision: u64,
    // Animation state
    last_frame_at: Instant,
    pub(super) sys_toggle_anim: f32,
    pub(super) mic_toggle_anim: f32,
    pub(super) banner_toggle_anim: f32,
    pub(super) record_tile_hovered: bool,
    pub(super) replay_tile_hovered: bool,
    pub(super) record_hover_anim: f32,
    pub(super) replay_hover_anim: f32,
    /// 0 = flat artwork, 1 = glowing artwork, for each hero tile's icon.
    pub(super) record_glow_anim: f32,
    pub(super) replay_glow_anim: f32,
    /// Buffered-seconds reading shared by the strip, the tile counter, the
    /// status footer and the Save Replay bar.
    pub(super) replay_fill: ReplayFill,
    pub(super) display_sys_level: f32,
    pub(super) display_mic_level: f32,
    was_replay_armed: bool,
    pub(super) page_anim_seq: u64,
    pub(super) recent_anim_seq: u64,
    pub(super) audio_test_anim_seq: u64,
    pub(super) save_bar_anim_seq: u64,
    // Settings page scrolling
    pub(super) settings_scroll: ScrollHandle,
    settings_smooth_scroll: SmoothScroll,
    /// Scroll range from the last layout; negative until the page has one.
    pub(super) settings_scroll_range: f32,
    pub(super) scrollbar_hovered: bool,
    /// The thumb's drag, while the pointer holds it.
    pub(super) scrollbar_drag: ThumbDrag,
    pub(super) scrollbar_expand: f32,
    pub(super) scrollbar_opacity: f32,
    pub(super) scrollbar_active_until: Option<Instant>,
    /// Whether the scrollbar was already shown when the Settings page opened.
    pub(super) scrollbar_page_open: bool,
    pub(super) _scrollbar_hide_task: Option<gpui::Task<()>>,
    is_window_active: bool,
    pub(super) window_active_anim: f32,
    last_window_appearance: WindowAppearance,
    last_dwm_dark: Option<(bool, WindowAppearance)>,
    last_focus_clip_refresh: Option<Instant>,
    svg_image_cache: RefCell<HashMap<(&'static str, i32), Arc<RenderImage>>>,
    _activation_sub: Subscription,
    _appearance_sub: Subscription,
    _bounds_sub: Subscription,
    _quit_sub: Subscription,
    _probe_task: gpui::Task<()>,
    _poll_task: gpui::Task<()>,
}

impl Focusable for FluentCastApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl FluentCastApp {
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
        let last_window_appearance = window.appearance();

        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            let changed = this.sync_window_activation(active);
            if changed && active
                && this
                    .last_focus_clip_refresh
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(500))
            {
                this.last_focus_clip_refresh = Some(Instant::now());
                this.engine.refresh_recent_clips();
            }
            if !active && this.open_dropdown.is_some() {
                this.close_dropdown(cx);
            }
            if changed || !active {
                cx.notify();
            }
        });

        let appearance_sub = cx.observe_window_appearance(window, |this, window, cx| {
            this.last_window_appearance = window.appearance();
            cx.notify();
        });

        let bounds_sub = cx.observe_window_bounds(window, |this, window, cx| {
            let current_h = f32::from(window.viewport_size().height);
            let prev_h = this.last_observed_height;
            this.last_observed_height = current_h;
            let mut notify = false;
            if this.open_dropdown.is_some() {
                this.close_dropdown(cx);
                notify = true;
            }
            if this.page == Page::Main
                && !this.engine.recent_clips_expanded()
                && should_auto_expand_recent_clips(this.collapsed_main_height(), prev_h, current_h)
            {
                this.last_window_height = current_h;
                this.set_recent_clips_expanded(true);
                notify = true;
            }
            if notify {
                cx.notify();
            }
        });

        // Crash-safe shutdown: close any open popup and await pending MP4 remux threads before app exit.
        let quit_sub = cx.on_app_quit(|this, cx| {
            this.close_dropdown(cx);
            this.close_banner(cx);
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
            let _ = close_entity.update(cx, |app, cx| {
                app.close_dropdown(cx);
                app.close_banner(cx);
                app.engine.shutdown_and_wait();
            });
            true
        });

        // Probe monitors (and FFmpeg encoder if uncached) off the UI thread for instant first paint,
        // and warm missing preview thumbnails for recent clips in the background.
        let cached_encoder = engine.cached_encoder();
        let probe_task = cx.spawn(async move |this, cx| {
            let (encoder, monitors) = cx
                .background_executor()
                .spawn(async move { RecorderEngine::probe_hardware_blocking(cached_encoder) })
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
                let mut needs_resize = false;
                let keep_going = this.update(cx, |app, cx| {
                    let mut changed = false;
                    let hk_rev = app.hotkeys.failed_revision();
                    if hk_rev != app.last_hotkey_failed_rev {
                        app.last_hotkey_failed_rev = hk_rev;
                        let failed = app.hotkeys.failed_slots();
                        let was_showing = app.shows_main_hotkey_infobar();
                        if failed.is_empty() {
                            app.hotkey_banner_dismissed = false;
                        } else if failed != app.hotkey_failed_slots {
                            app.hotkey_banner_dismissed = false;
                            app.hotkey_infobar_anim_seq =
                                app.hotkey_infobar_anim_seq.wrapping_add(1);
                        }
                        app.hotkey_failed_slots = failed;
                        if app.page == Page::Main && was_showing != app.shows_main_hotkey_infobar()
                        {
                            needs_resize = true;
                        }
                        changed = true;
                    }
                    while let Some(action) = app.hotkeys.try_recv() {
                        changed = true;
                        match action {
                            HotkeyAction::OpenApp => app.toggle_window_visibility(cx),
                            HotkeyAction::ToggleReplay => {
                                app.engine.toggle_replay();
                                needs_resize = true;
                            }
                            HotkeyAction::ToggleRecording => {
                                let started = app.engine.toggle_recording();
                                if should_show_recording_banner(
                                    started,
                                    app.engine.show_save_banner(),
                                    app.is_running_in_background(),
                                ) {
                                    app.show_recording_banner(app.last_window_appearance, cx);
                                }
                            }
                            HotkeyAction::SaveReplay => app.engine.save_replay(),
                        }
                    }
                    if app.engine.poll_audio_warning() {
                        changed = true;
                    }
                    if app.engine.poll_session_failure() {
                        changed = true;
                        needs_resize = true;
                    }
                    let saved_events = app.engine.take_saved_events();
                    if let Some(event) = saved_events.into_iter().last() {
                        changed = true;
                        if app.engine.show_save_banner() && app.is_running_in_background() {
                            app.show_save_banner(event, app.last_window_appearance, cx);
                        }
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
                if needs_resize {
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
        let banner_toggle_anim = if initial_snap.show_save_banner {
            1.0
        } else {
            0.0
        };
        // An armed replay opens with its icon already lit instead of fading in.
        let replay_glow_anim = if initial_snap.is_replay_armed {
            1.0
        } else {
            0.0
        };

        let mut app = Self {
            engine,
            hotkeys,
            hwnd_raw,
            focus_handle,
            listening_hotkey: None,
            hotkey_failed_slots: Vec::new(),
            last_hotkey_failed_rev: 0,
            hotkey_conflict: None,
            hotkey_banner_dismissed: false,
            hotkey_infobar_anim_seq: 0,
            page: Page::Main,
            audio_test_expanded: true,
            open_dropdown: None,
            dropdown_window: None,
            dropdown_seq: 0,
            dropdown_anchors: Rc::new(RefCell::new([None; 6])),
            _dropdown_open_task: None,
            banner_window: None,
            banner_seq: 0,
            _banner_task: None,
            last_dismissed: None,
            last_window_height: INITIAL_WINDOW_HEIGHT,
            last_observed_height: INITIAL_WINDOW_HEIGHT,
            last_engine_revision,
            last_frame_at: Instant::now(),
            sys_toggle_anim,
            mic_toggle_anim,
            banner_toggle_anim,
            record_tile_hovered: false,
            replay_tile_hovered: false,
            record_hover_anim: 0.0,
            replay_hover_anim: 0.0,
            record_glow_anim: 0.0,
            replay_glow_anim,
            replay_fill: ReplayFill::default(),
            display_sys_level: 0.0,
            display_mic_level: 0.0,
            was_replay_armed: false,
            page_anim_seq: 0,
            recent_anim_seq: 0,
            audio_test_anim_seq: 0,
            save_bar_anim_seq: 0,
            settings_scroll: ScrollHandle::new(),
            settings_smooth_scroll: SmoothScroll::default(),
            settings_scroll_range: 0.0,
            scrollbar_hovered: false,
            scrollbar_drag: ThumbDrag::default(),
            scrollbar_expand: 0.0,
            scrollbar_opacity: 0.0,
            scrollbar_active_until: None,
            scrollbar_page_open: false,
            _scrollbar_hide_task: None,
            is_window_active,
            window_active_anim,
            last_window_appearance,
            last_dwm_dark: None,
            last_focus_clip_refresh: None,
            svg_image_cache: RefCell::new(HashMap::new()),
            _activation_sub: activation_sub,
            _appearance_sub: appearance_sub,
            _bounds_sub: bounds_sub,
            _quit_sub: quit_sub,
            _probe_task: probe_task,
            _poll_task: poll_task,
        };
        // The window opens at the expanded height; size it (and its min-height) to
        // the restored Recent Clips state before the first frame.
        app.sync_window_size(window);
        app
    }

    /// Rasterizes an embedded multi-color SVG at exact 1:1 device-pixel dimensions
    /// and caches the resulting `RenderImage` so D3D11 never downscales a 512x512 bitmap.
    pub(super) fn color_svg_image(
        &self,
        path: &'static str,
        size_px: f32,
        scale_factor: f32,
        cx: &App,
    ) -> Option<Arc<RenderImage>> {
        let device_px = (size_px * scale_factor).round().max(1.0) as i32;
        let key = (path, device_px);
        if let Some(cached) = self.svg_image_cache.borrow().get(&key) {
            return Some(Arc::clone(cached));
        }
        let bytes = icons::embedded_icon_bytes(path)?;
        let renderer = cx.svg_renderer();
        let parsed = renderer.parse_svg(bytes).ok()?;
        let image = renderer
            .render_parsed(
                &parsed,
                SvgSize::ExactSize(gpui::size(
                    DevicePixels(device_px),
                    DevicePixels(device_px),
                )),
            )
            .ok()?;
        self.svg_image_cache
            .borrow_mut()
            .insert(key, Arc::clone(&image));
        Some(image)
    }

    fn sync_window_activation(&mut self, active: bool) -> bool {
        if active == self.is_window_active {
            return false;
        }
        self.is_window_active = active;
        if !active {
            self.cancel_listening_hotkey();
            self.record_tile_hovered = false;
            self.replay_tile_hovered = false;
            // Switched away mid-drag: the release lands in another window, so
            // the drag ends here rather than at that release.
            self.scrollbar_drag.end();
        }
        true
    }

    pub(super) fn close_dropdown(&mut self, cx: &mut App) {
        self.open_dropdown = None;
        self._dropdown_open_task = None;
        self.dropdown_seq = self.dropdown_seq.wrapping_add(1);
        if let Some(handle) = self.dropdown_window.take() {
            let _ = handle.update(cx, |_, win, _| {
                win.remove_window();
            });
        }
    }

    pub(super) fn close_dropdown_with_guard(&mut self, cx: &mut App) {
        if let Some(kind) = self.open_dropdown {
            self.last_dismissed = Some((kind, Instant::now()));
        }
        self.close_dropdown(cx);
    }

    fn sync_dwm_dark_mode(&mut self, dark: bool, window: &Window) {
        if self.hwnd_raw == 0 {
            return;
        }
        let key = (dark, window.appearance());
        if self.last_dwm_dark == Some(key) {
            return;
        }
        self.last_dwm_dark = Some(key);
        let value: i32 = if dark { 1 } else { 0 };
        unsafe {
            DwmSetWindowAttribute(
                self.hwnd_raw as HWND,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&value as *const i32).cast(),
                std::mem::size_of::<i32>() as u32,
            );
        }
    }

    pub(super) fn sync_window_size(&mut self, window: &mut Window) {
        crate::set_min_window_height(self.min_window_height().ceil() as i32);
        let desired_height = self.desired_window_height();
        let actual_height = f32::from(window.viewport_size().height);
        if (desired_height - actual_height).abs() > 0.5
            || (desired_height - self.last_window_height).abs() > 0.5
        {
            self.last_window_height = desired_height;
            self.last_observed_height =
                observed_height_after_resize(self.last_observed_height, desired_height);
            let current_w = f32::from(window.viewport_size().width).clamp(WINDOW_WIDTH, 440.0);
            window.resize(gpui::size(px(current_w), px(desired_height)));
        }
    }

    /// Applies a Recent Clips expand/collapse and persists it for the next launch.
    pub(super) fn set_recent_clips_expanded(&mut self, expanded: bool) {
        if self.engine.recent_clips_expanded() == expanded {
            return;
        }
        if expanded {
            self.recent_anim_seq = self.recent_anim_seq.wrapping_add(1);
        }
        self.engine.set_recent_clips_expanded(expanded);
    }

    pub(super) fn navigate_to_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dropdown(cx);
        self.cancel_listening_hotkey();
        self.hotkey_conflict = None;
        self.page = Page::Main;
        self.page_anim_seq = self.page_anim_seq.wrapping_add(1);
        self.sync_window_size(window);
        cx.notify();
    }

    fn handle_cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.listening_hotkey.is_some() {
            self.cancel_listening_hotkey();
            self.engine.set_status(StatusEvent::HotkeyCancelled);
            cx.notify();
        } else if self.open_dropdown.is_some() {
            self.close_dropdown(cx);
            cx.notify();
        } else if self.page == Page::Settings {
            self.navigate_to_main(window, cx);
        }
    }

    fn is_running_in_background(&self) -> bool {
        if self.hwnd_raw != 0 {
            let hwnd = self.hwnd_raw as HWND;
            unsafe {
                return IsIconic(hwnd) != 0 || GetForegroundWindow() != hwnd;
            }
        }
        !self.is_window_active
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
        self.close_dropdown(cx);
        self.hotkey_conflict = None;
        self.listening_hotkey = Some(slot);
        self.hotkeys.set_suspended(true);
        self.focus_handle.focus(window, cx);
        self.engine.set_status(StatusEvent::HotkeyPressPrompt(slot));
        cx.notify();
    }

    pub(super) fn cancel_listening_hotkey(&mut self) {
        self.hotkey_conflict = None;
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
            self.engine.set_status(StatusEvent::HotkeyCancelled);
            cx.notify();
            return;
        }

        let mods = event.keystroke.modifiers;
        if let Some(binding) = HotkeyBinding::from_key_name(mods.alt, mods.control, mods.shift, key)
        {
            if let Some(conflict_slot) = self.engine.find_hotkey_conflict(slot, binding) {
                self.hotkey_conflict = Some(HotkeyConflictNotice::InApp {
                    binding,
                    conflict_slot,
                });
            } else if (self.engine.hotkey(slot) != binding
                || self.hotkey_failed_slots.contains(&slot))
                && !probe_os_hotkey_available(binding)
            {
                self.hotkey_conflict = Some(HotkeyConflictNotice::ExternalApp(binding));
            } else if let Ok(new_cfg) = self.engine.set_hotkey(slot, binding) {
                self.listening_hotkey = None;
                self.hotkey_conflict = None;
                self.hotkeys.update_config(new_cfg);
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
                self.hotkey_conflict = Some(HotkeyConflictNotice::NeedModifier);
                cx.notify();
            }
        }
    }

    pub(super) fn shows_main_hotkey_infobar(&self) -> bool {
        !self.hotkey_failed_slots.is_empty()
            && !self.hotkey_banner_dismissed
            && !self.engine.suppress_hotkey_conflict_banner()
    }

    fn collapsed_main_height(&self) -> f32 {
        // Base: titlebar (36) + paddings (24) + mode tiles (158) + gap (12) + collapsed recent card (52) + footer (42)
        let mut h = 324.0;
        if self.shows_main_hotkey_infobar() {
            h += HOTKEY_INFOBAR_EXTRA;
        }
        if self.engine.is_replay_armed() {
            h += 48.0;
        }
        h
    }

    fn min_window_height(&self) -> f32 {
        match self.page {
            Page::Settings => 420.0,
            Page::Main => self.desired_window_height().min(768.0),
        }
    }

    fn desired_window_height(&self) -> f32 {
        match self.page {
            Page::Settings => 560.0,
            Page::Main => {
                self.collapsed_main_height()
                    + if self.engine.recent_clips_expanded() {
                        146.0
                    } else {
                        0.0
                    }
            }
        }
    }

    fn step_animations(&mut self, snap: &EngineSnapshot, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_frame_at)
            .as_secs_f32()
            .clamp(0.0, 0.05);
        self.last_frame_at = now;

        let mut animating = false;

        if snap.is_replay_armed && !self.was_replay_armed {
            self.save_bar_anim_seq = self.save_bar_anim_seq.wrapping_add(1);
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
        let banner_target = if snap.show_save_banner { 1.0 } else { 0.0 };
        let (next_sys, moved_sys) = step_toward(self.sys_toggle_anim, sys_target, toggle_step);
        let (next_mic, moved_mic) = step_toward(self.mic_toggle_anim, mic_target, toggle_step);
        let (next_banner, moved_banner) =
            step_toward(self.banner_toggle_anim, banner_target, toggle_step);
        self.sys_toggle_anim = next_sys;
        self.mic_toggle_anim = next_mic;
        self.banner_toggle_anim = next_banner;
        animating |= moved_sys || moved_mic || moved_banner;

        let hover_step = if dt > 0.0 { dt / 0.16 } else { 0.0 };
        let rec_hover_target = if self.record_tile_hovered && !snap.is_recording {
            1.0
        } else {
            0.0
        };
        let rep_hover_target = if self.replay_tile_hovered && !snap.is_replay_armed {
            1.0
        } else {
            0.0
        };
        let (next_rec_hover, moved_rec_hover) =
            step_toward(self.record_hover_anim, rec_hover_target, hover_step);
        let (next_rep_hover, moved_rep_hover) =
            step_toward(self.replay_hover_anim, rep_hover_target, hover_step);
        self.record_hover_anim = next_rec_hover;
        self.replay_hover_anim = next_rep_hover;
        animating |= moved_rec_hover || moved_rep_hover;

        let glow_step = if dt > 0.0 { dt / 0.22 } else { 0.0 };
        let rec_glow_target = if tile_shows_glow(self.record_tile_hovered, snap.is_recording) {
            1.0
        } else {
            0.0
        };
        let rep_glow_target = if tile_shows_glow(self.replay_tile_hovered, snap.is_replay_armed) {
            1.0
        } else {
            0.0
        };
        let (next_rec_glow, moved_rec_glow) =
            step_toward(self.record_glow_anim, rec_glow_target, glow_step);
        let (next_rep_glow, moved_rep_glow) =
            step_toward(self.replay_glow_anim, rep_glow_target, glow_step);
        self.record_glow_anim = next_rec_glow;
        self.replay_glow_anim = next_rep_glow;
        animating |= moved_rec_glow || moved_rep_glow;

        // The strip and every buffered-seconds readout advance each frame until
        // the ring is full; off or full, they request none.
        animating |= self.replay_fill.step(
            snap.is_replay_armed,
            snap.replay_armed_elapsed_secs,
            snap.replay_buffered_secs,
            snap.replay_duration_secs,
        );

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

        animating |= self.step_settings_scroll(dt, window.is_window_hovered(), cx);

        if animating {
            window.request_animation_frame();
        }
    }
}

impl Render for FluentCastApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !window.is_window_active() && self.open_dropdown.is_some() {
            self.close_dropdown(cx);
        }
        self.sync_window_activation(window.is_window_active());
        self.last_window_appearance = window.appearance();
        let snap = self.engine.snapshot();
        self.last_engine_revision = self.engine.revision();
        crate::set_min_window_height(self.min_window_height().ceil() as i32);
        self.step_animations(&snap, window, cx);
        let t = FluentTheme::resolve(snap.theme_mode, window.appearance());
        self.sync_dwm_dark_mode(t.is_dark, window);

        let viewport_height = f32::from(window.viewport_size().height);
        let body = match self.page {
            Page::Main => {
                self.render_main_page(&snap, viewport_height, window.scale_factor(), t, cx)
            }
            Page::Settings => self.render_settings_page(&snap, t, window.scale_factor(), cx),
        };

        let body_container = div()
            .key_context("FluentCast")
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
            .bg(gpui::rgba(0x00000000))
            .font(ui_font(snap.language))
            .text_color(t.text_primary)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.open_dropdown.is_some() {
                        this.close_dropdown_with_guard(cx);
                        cx.notify();
                    }
                }),
            )
            .child(self.render_titlebar(t, window.scale_factor(), cx))
            // Keep focus tracking and keyboard handlers off the outer root so
            // Windows titlebar drag, Minimize, and Close hit-testing stay intact.
            .child(animated_body)
            // While the Settings scrollbar's thumb is dragged, the pointer goes
            // wherever the user carries it, over the titlebar too. This cover
            // keeps whatever is under it from reacting: no hover, tooltip or
            // click, and the caption buttons neither highlight nor answer.
            .when(self.scrollbar_drag.is_active(), |root| {
                root.child(div().absolute().inset_0().occlude())
            })
    }
}

impl Drop for FluentCastApp {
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
/// Any progress above zero paints, so the strip's round cap is visible from its first frame.
pub(super) fn rounded_rect_progress_points(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    radius: f32,
    progress: f32,
) -> Vec<(f32, f32)> {
    let p = progress.clamp(0.0, 1.0);
    if p <= 0.0 {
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

fn build_ring_path(points: &[(f32, f32)], stroke_px: f32) -> PathBuilder {
    let mut builder = PathBuilder::stroke(px(stroke_px)).with_style(PathStyle::Stroke(
        StrokeOptions {
            line_width: stroke_px,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        },
    ));
    builder.move_to(point(px(points[0].0), px(points[0].1)));
    for &(x, y) in &points[1..] {
        builder.line_to(point(px(x), px(y)));
    }
    builder
}

pub(super) fn paint_ring(points: &[(f32, f32)], stroke_px: f32, color: Rgba, window: &mut Window) {
    if points.len() < 2 {
        return;
    }
    if let Ok(path) = build_ring_path(points, stroke_px).build() {
        window.paint_path(path, color);
    }
}

pub(super) fn should_auto_expand_recent_clips(
    collapsed_height: f32,
    prev_height: f32,
    current_height: f32,
) -> bool {
    current_height > prev_height + 0.5 && current_height >= collapsed_height + 146.0
}

/// Height to record as observed after requesting a programmatic resize to `target`.
/// Resizes land asynchronously, so a shrink must not count as observed yet: the
/// not-yet-resized window would otherwise look like upward growth to
/// `should_auto_expand_recent_clips` and re-expand a section collapsed at launch.
pub(super) fn observed_height_after_resize(last_observed: f32, target: f32) -> f32 {
    if target > last_observed {
        target
    } else {
        last_observed
    }
}

pub(super) fn visible_recent_clip_slots(
    viewport_height: f32,
    replay_armed: bool,
    show_hotkey_infobar: bool,
) -> usize {
    let mut overhead = 324.0;
    if show_hotkey_infobar {
        overhead += HOTKEY_INFOBAR_EXTRA;
    }
    if replay_armed {
        overhead += 48.0;
    }
    let available = (viewport_height - overhead).max(0.0);
    let extra_rows = if available >= 144.0 {
        ((available - 144.0) / 144.0).floor() as usize
    } else {
        0
    };
    let rows = (1 + extra_rows).min(3);
    rows * 2
}

/// Project repository, linked from Settings → About.
pub(super) const GITHUB_REPO_URL: &str = "https://github.com/a-ztlu/fluent-cast";

/// Hands `target` to the shell, which opens it with its default app: a file
/// with the associated program, a URL in the default browser.
fn open_with_default_app(target: impl AsRef<std::ffi::OsStr>) {
    let _ = Command::new("cmd")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/C", "start", ""])
        .arg(target)
        .spawn();
}

pub(super) fn open_file_default_app(path: &Path) {
    open_with_default_app(path);
}

pub(super) fn open_url_in_browser(url: &str) {
    open_with_default_app(url);
}

fn explorer_select_raw_arg(path: &Path) -> String {
    let normalized = path
        .to_string_lossy()
        .replace('/', "\\")
        .replace('"', "");
    format!("/select,\"{normalized}\"")
}

pub(super) fn reveal_in_explorer(path: &Path) {
    let _ = Command::new("explorer.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .raw_arg(explorer_select_raw_arg(path))
        .spawn();
}

pub(super) fn open_folder_in_explorer(dir: &Path) {
    let _ = Command::new("explorer.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .arg(dir)
        .spawn();
}

/// What the Main page shows as buffered Instant Replay, in seconds.
///
/// The ring buffer reports nothing until its first GOP closes (capture start
/// plus one 1 s GOP), so until then the reading follows the time since arming.
/// When the first GOP lands, the ring is behind that clock by whatever capture
/// startup cost (the lead; negative when the ring kept a GOP that began before
/// arming). The lead is given up evenly over the rest of the fill instead of in
/// one visible catch-up: the pace changes by `lead / (ring − first reading)`,
/// about 2% for a half-second start on a 30 s ring, and the reading meets the
/// ring exactly when it is full.
#[derive(Default)]
pub(super) struct ReplayFill {
    /// Seconds shown.
    secs: f32,
    /// `(ring reading, lead)` on the frame the ring's first GOP landed.
    handoff: Option<(f32, f32)>,
}

impl ReplayFill {
    /// Seconds of replay shown as buffered.
    pub fn secs(&self) -> f32 {
        self.secs
    }

    /// Advances to this frame's readings and returns whether the ring is still
    /// filling, i.e. whether another frame is wanted.
    pub fn step(
        &mut self,
        armed: bool,
        armed_elapsed: f32,
        buffered: f32,
        duration_secs: u64,
    ) -> bool {
        let duration = duration_secs as f32;
        if !armed || buffered <= 0.0 {
            self.handoff = None;
        }
        let secs = if !armed {
            0.0
        } else if buffered <= 0.0 {
            armed_elapsed
        } else {
            let (first, lead) = *self
                .handoff
                .get_or_insert((buffered, armed_elapsed - buffered));
            if duration > first {
                buffered + lead * (duration - buffered) / (duration - first)
            } else {
                buffered
            }
        };
        // Taken from the clocks every frame, so a missed frame cannot drift it,
        // and never lowered: once the ring is full its span dips by up to one
        // GOP at every eviction, and the reading stays on full.
        self.secs = if armed {
            secs.max(self.secs).min(duration)
        } else {
            0.0
        };
        armed && self.secs < duration
    }
}

/// Painted fraction (`0.0..=1.0`) of a `duration_secs` Instant Replay ring for `secs` shown.
pub(super) fn replay_strip_fraction(secs: f32, duration_secs: u64) -> f32 {
    if duration_secs > 0 {
        (secs / duration_secs as f32).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub(super) fn step_toward(current: f32, target: f32, max_delta: f32) -> (f32, bool) {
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

/// Whether a hero tile shows its glowing artwork: while hovered, or the whole
/// time its own mode (recording / Instant Replay armed) is on.
pub(super) fn tile_shows_glow(hovered: bool, mode_on: bool) -> bool {
    hovered || mode_on
}

/// Selects hand-hinted native Windows UI fonts with explicit CJK fallback
/// so Latin and Simplified Chinese glyphs stay crisp under grayscale AA.
pub(super) fn ui_font(lang: Language) -> Font {
    let (primary, fallback) = match lang {
        Language::SimplifiedChinese => ("Microsoft YaHei UI", "Segoe UI"),
        Language::English => ("Segoe UI", "Microsoft YaHei UI"),
    };
    let mut f = font(primary);
    f.fallbacks = Some(FontFallbacks::from_fonts(vec![fallback.to_string()]));
    f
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
    fn tile_glow_needs_hover_or_its_mode_on() {
        // Flat only when the tile is neither hovered nor running.
        assert!(!tile_shows_glow(false, false));
        assert!(tile_shows_glow(true, false));
        assert!(tile_shows_glow(false, true));
        assert!(tile_shows_glow(true, true));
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

        let builder = build_ring_path(&half, 3.0);
        assert!(matches!(
            builder.style,
            PathStyle::Stroke(StrokeOptions {
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..
            })
        ));
        assert!(builder.build().is_ok());
    }

    #[test]
    fn replay_fill_starts_at_arm_time_before_the_first_gop_closes() {
        let dt = 1.0 / 60.0;
        let mut fill = ReplayFill::default();
        // At the instant of arming there is nothing to paint...
        assert!(fill.step(true, 0.0, 0.0, 30));
        assert_eq!(fill.secs(), 0.0);
        let empty = rounded_rect_progress_points(0.0, 0.0, 160.0, 158.0, 7.5, 0.0);
        assert!(empty.is_empty());

        // ...but the ring keeps reporting 0 s until its first GOP closes, and
        // the reading must not wait for it: it follows the arm clock from the
        // first frame on.
        let mut shown = 0.0;
        for frame in 1..=30 {
            assert!(fill.step(true, frame as f32 * dt, 0.0, 30));
            shown = fill.secs();
        }
        assert!((shown - 0.5).abs() < 1e-5);

        // The tile counter formats this same reading as {:.0}, so it ticks off
        // "0s" half a second after arming, long before any GOP has closed.
        assert!(fill.step(true, 0.52, 0.0, 30));
        assert_eq!(format!("{:.0}", fill.secs()), "1");

        // Even the first frame's sliver paints, as the round cap at the top-left
        // corner.
        let first = replay_strip_fraction(dt, 120);
        assert!(first < 0.001, "under the old cutoff: {first}");
        let pts = rounded_rect_progress_points(0.0, 0.0, 160.0, 158.0, 7.5, first);
        assert_eq!(pts.len(), 2);
        assert!((pts[0].0 - 7.5).abs() < 1e-3 && pts[0].1.abs() < 1e-3);
        assert!(pts[1].0 > pts[0].0 && pts[1].1.abs() < 1e-3);
    }

    /// Arms for `secs` at 60 fps with `buffered` giving the ring's reading at
    /// each moment, and returns the reading of every frame.
    fn simulate_replay_fill(
        duration_secs: u64,
        secs: f32,
        buffered: impl Fn(f32) -> f32,
    ) -> Vec<f32> {
        let dt = 1.0 / 60.0;
        let mut fill = ReplayFill::default();
        let mut readings = Vec::new();
        let mut t = 0.0;
        while t < secs {
            t += dt;
            fill.step(true, t, buffered(t), duration_secs);
            readings.push(fill.secs());
        }
        readings
    }

    #[test]
    fn replay_fill_keeps_its_pace_when_the_ring_takes_over() {
        let (duration, dt) = (30.0, 1.0 / 60.0);
        // `(label, when the ring's first GOP closes, lead at the handoff)`. A
        // cold start leaves the arm clock half a second ahead of the ring and a
        // slow one two seconds. Armed while already recording, the ring keeps
        // the GOP that began before arming and runs 0.6 s ahead of it instead.
        let cases: [(&str, f32, f32); 3] = [
            ("cold start", 1.5, 0.5),
            ("slow start", 3.0, 2.0),
            ("already recording", 0.4, -0.6),
        ];
        for (label, closes_at, lead) in cases {
            // Once its first GOP has closed the ring runs at 1 s/s from `-lead`.
            let buffered = |t: f32| {
                if t < closes_at {
                    0.0
                } else {
                    (t - lead).min(duration)
                }
            };
            let readings = simulate_replay_fill(30, duration + 4.0, buffered);
            let (mut slowest, mut fastest) = (f32::MAX, 0.0_f32);
            let mut full_at = None;
            for (frame, &shown) in readings.iter().enumerate() {
                let t = (frame + 1) as f32 * dt;
                let prev = if frame == 0 { 0.0 } else { readings[frame - 1] };
                assert!(shown >= prev, "{label}: went backwards at t={t}");
                if shown >= duration {
                    full_at.get_or_insert(t);
                    continue;
                }
                // The reported defect: a visible slowdown where the ring takes over.
                let pace = (shown - prev) / dt;
                assert!(pace > 0.0, "{label}: stalled at t={t}");
                assert!((0.9..=1.1).contains(&pace), "{label}: pace {pace} at t={t}");
                slowest = slowest.min(pace);
                fastest = fastest.max(pace);
            }

            // Full exactly when the ring is, not before and not after.
            let full_at = full_at.expect("ring fills");
            assert!(
                (full_at - (duration + lead)).abs() <= dt + 1e-3,
                "{label}: full at {full_at}"
            );
            // The lead is spread over the whole fill: the pace only moves by
            // lead / (ring - first reading), far too little to see.
            let slack = lead.abs() / (duration - 1.0 - dt) + 1e-3;
            assert!(slowest > 1.0 - slack, "{label}: slowest {slowest}");
            assert!(fastest < 1.0 + slack, "{label}: fastest {fastest}");
        }
    }

    #[test]
    fn replay_fill_stays_full_through_eviction_and_clears_on_disarm() {
        let dt = 1.0 / 60.0;
        let mut fill = ReplayFill::default();
        // The handoff (ring at 1 s, half a second behind the arm clock), then full.
        assert!(fill.step(true, 1.5, 1.0, 30));
        assert!(!fill.step(true, 30.5, 30.0, 30));
        assert_eq!(fill.secs(), 30.0);

        // Once full, the ring's span dips by up to one GOP whenever its oldest
        // GOP is evicted; the reading stays on full and asks for no frames.
        for buffered in [29.1, 29.9, 30.0, 29.05] {
            assert!(!fill.step(true, 31.0, buffered, 30));
            assert_eq!(fill.secs(), 30.0);
        }

        // Kept in seconds, so a longer replay length rescales it truthfully:
        // about half full, not suddenly full of the new length...
        assert!(fill.step(true, 31.0, 29.1, 60));
        let stretched = replay_strip_fraction(fill.secs(), 60);
        assert!((stretched - 0.5).abs() < 0.01, "stretched to {stretched}");

        // ...and a shorter one the ring already covers leaves it full.
        assert!(!fill.step(true, 32.0, 14.3, 15));
        assert_eq!(replay_strip_fraction(fill.secs(), 15), 1.0);

        // Disarming clears it; the next arm starts from the top-left corner and
        // anchors its own handoff afresh.
        assert!(!fill.step(false, 32.0, 0.0, 30));
        assert_eq!(fill.secs(), 0.0);
        assert!(fill.step(true, dt, 0.0, 30));
        assert_eq!(fill.secs(), dt);
        assert!(fill.step(true, 2.0, 1.0, 30));
        assert!((fill.secs() - 2.0).abs() < 1e-5);

        assert_eq!(replay_strip_fraction(0.0, 30), 0.0);
        assert_eq!(replay_strip_fraction(45.0, 30), 1.0);
        assert_eq!(replay_strip_fraction(15.0, 0), 0.0);
    }

    #[test]
    fn visible_recent_clip_slots_scales_with_height() {
        assert_eq!(visible_recent_clip_slots(420.0, false, false), 2);
        assert_eq!(visible_recent_clip_slots(470.0, false, false), 2);
        assert_eq!(visible_recent_clip_slots(612.0, false, false), 4);
        assert_eq!(visible_recent_clip_slots(756.0, false, false), 6);
        assert_eq!(visible_recent_clip_slots(768.0, false, false), 6);
        assert_eq!(visible_recent_clip_slots(900.0, false, false), 6);
        assert_eq!(visible_recent_clip_slots(768.0, true, false), 4);
        assert_eq!(visible_recent_clip_slots(768.0, false, true), 4);
        // The multi-row hotkey InfoBar must leave exactly one unclipped row when expanded.
        assert_eq!(visible_recent_clip_slots(599.0, false, true), 2);
        assert_eq!(visible_recent_clip_slots(647.0, true, true), 2);
        // A second row only appears once it fits entirely below the InfoBar.
        assert_eq!(visible_recent_clip_slots(725.0, false, true), 2);
        assert_eq!(visible_recent_clip_slots(726.0, false, true), 4);
    }

    #[test]
    fn auto_expand_recent_clips_only_triggers_on_upward_stretch() {
        // Stretching vertically to fit 1 full row + status bar expands Recent Clips.
        assert!(should_auto_expand_recent_clips(324.0, 324.0, 470.0));
        assert!(should_auto_expand_recent_clips(324.0, 420.0, 480.0));

        // Growth below the 146px threshold does not expand (avoids clipping).
        assert!(!should_auto_expand_recent_clips(324.0, 324.0, 450.0));
        assert!(!should_auto_expand_recent_clips(324.0, 469.0, 469.2));

        // Shrinking from a tall window (e.g., during programmatic collapse) does not expand.
        assert!(!should_auto_expand_recent_clips(324.0, 540.0, 480.0));

        // Programmatic growth when replay armed / info panel opens shifts collapsed_height in lockstep.
        assert!(!should_auto_expand_recent_clips(372.0, 324.0, 372.0));
        assert!(!should_auto_expand_recent_clips(430.0, 324.0, 430.0));
        assert!(should_auto_expand_recent_clips(372.0, 372.0, 518.0));

        // Same for the taller multi-row hotkey InfoBar (438 collapsed, 486 with replay armed).
        assert!(!should_auto_expand_recent_clips(438.0, 324.0, 438.0));
        assert!(!should_auto_expand_recent_clips(486.0, 438.0, 486.0));
        assert!(should_auto_expand_recent_clips(438.0, 438.0, 584.0));
    }

    #[test]
    fn startup_shrink_to_collapsed_is_not_mistaken_for_a_stretch() {
        // The window opens at the expanded height; restoring a collapsed
        // preference shrinks it without recording the smaller height as observed.
        let observed = observed_height_after_resize(INITIAL_WINDOW_HEIGHT, 324.0);
        assert_eq!(observed, INITIAL_WINDOW_HEIGHT);

        // Until the asynchronous shrink lands, the taller window is not growth...
        assert!(!should_auto_expand_recent_clips(324.0, observed, INITIAL_WINDOW_HEIGHT));
        // ...and once it lands it is a shrink.
        assert!(!should_auto_expand_recent_clips(324.0, observed, 324.0));
        // A real upward stretch afterwards still expands.
        assert!(should_auto_expand_recent_clips(324.0, 324.0, 470.0));

        // Growth (InfoBar / replay bar) keeps tracking the target in lockstep.
        assert_eq!(observed_height_after_resize(324.0, 438.0), 438.0);
    }

    #[test]
    fn ui_font_selects_hinted_family_and_cjk_fallback() {
        let en = ui_font(Language::English);
        assert_eq!(en.family.as_ref(), "Segoe UI");
        assert_eq!(
            en.fallbacks.as_ref().map(|f| f.fallback_list()),
            Some(&["Microsoft YaHei UI".to_string()][..])
        );

        let zh = ui_font(Language::SimplifiedChinese);
        assert_eq!(zh.family.as_ref(), "Microsoft YaHei UI");
        assert_eq!(
            zh.fallbacks.as_ref().map(|f| f.fallback_list()),
            Some(&["Segoe UI".to_string()][..])
        );
    }

    #[test]
    fn explorer_select_arg_quotes_only_path_for_spaces() {
        let p = Path::new(r"C:\Users\demo\Videos\Fluent Cast\Recordings\rec_20261221_155516.mp4");
        assert_eq!(
            explorer_select_raw_arg(p),
            r#"/select,"C:\Users\demo\Videos\Fluent Cast\Recordings\rec_20261221_155516.mp4""#
        );
        let slash = Path::new("C:/Users/demo/Videos/Fluent Cast/Replays/replay.mp4");
        assert_eq!(
            explorer_select_raw_arg(slash),
            r#"/select,"C:\Users\demo\Videos\Fluent Cast\Replays\replay.mp4""#
        );
    }
}
