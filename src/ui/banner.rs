//! Non-activating top-left screen overlay banner shown when a Recording or
//! Instant Replay finishes saving while Fluent Cast is running in the
//! background. Uses an unowned `WindowKind::PopUp` with Win32 `WS_EX_TOPMOST`,
//! `WS_EX_NOACTIVATE`, `WS_EX_TOOLWINDOW`, and `WS_EX_TRANSPARENT` so it floats
//! above games and apps without stealing focus or intercepting clicks.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Duration;

use gpui::{
    div, ease_out_quint, point, prelude::*, px, rgba, size, Animation, AnimationExt as _, App,
    Bounds, Context, FontWeight, Pixels, SharedString, Window, WindowAppearance,
    WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWCP_ROUND, DWMWA_TRANSITIONS_FORCEDISABLED,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GetWindowLongPtrW, SetWindowDisplayAffinity,
    SetWindowLongPtrW, SetWindowPos, GWLP_WNDPROC, GWL_EXSTYLE, HWND_TOPMOST, MA_NOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, WDA_EXCLUDEFROMCAPTURE,
    WM_MOUSEACTIVATE, WNDPROC, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT,
};

use crate::engine::settings::Language;
use crate::engine::{format_bytes, ClipKind, ClipSavedEvent};

use super::i18n::Strings;
use super::icons::{fluent_icon, ICON_SAVE, ICON_VIDEO_CLIP};
use super::theme::FluentTheme;
use super::{ui_font, FluentCastApp};

const BANNER_MARGIN_PX: f32 = 20.0;
const BANNER_HEIGHT_PX: f32 = 80.0;
const BANNER_MIN_WIDTH_PX: f32 = 320.0;
const BANNER_MAX_WIDTH_PX: f32 = 460.0;
const BANNER_HOLD_DURATION: Duration = Duration::from_millis(3200);
const BANNER_EXIT_DURATION: Duration = Duration::from_millis(260);

static BANNER_PREV_WNDPROC: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn banner_noactivate_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE as LRESULT;
    }
    let prev_raw = BANNER_PREV_WNDPROC.load(Ordering::Acquire);
    if prev_raw != 0 {
        let prev: WNDPROC = std::mem::transmute(prev_raw);
        CallWindowProcW(prev, hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn compute_physical_banner_rect(
    work_left: i32,
    work_top: i32,
    work_right: i32,
    work_bottom: i32,
    logical_width: f32,
    logical_height: f32,
    scale: f32,
) -> (i32, i32, i32, i32) {
    let s = scale.max(0.5);
    let margin = (BANNER_MARGIN_PX * s).round() as i32;
    let w = (logical_width * s).round().max(1.0) as i32;
    let h = (logical_height * s).round().max(1.0) as i32;
    let max_x = (work_right - margin - w).max(work_left);
    let max_y = (work_bottom - margin - h).max(work_top);
    let x = (work_left + margin).min(max_x);
    let y = (work_top + margin).min(max_y);
    (x, y, w, h)
}

fn configure_banner_window(
    window: &Window,
    target_hmonitor: Option<isize>,
    logical_width: f32,
    logical_height: f32,
    is_dark: bool,
) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get() as HWND;
    let proc_ptr = banner_noactivate_wndproc as *const () as isize;
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(
            hwnd,
            GWL_EXSTYLE,
            ex_style
                | (WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT)
                    as isize,
        );

        let prev = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, proc_ptr);
        if prev != 0 && prev != proc_ptr {
            BANNER_PREV_WNDPROC.store(prev, Ordering::Release);
        }

        // Exclude the overlay banner from WGC/screen capture so back-to-back
        // replays or active recordings never record the notification itself.
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);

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

        // Snap directly to the captured monitor's physical work-area top-left using
        // its true DPI so mixed-DPI and negative-origin secondary monitors align accurately.
        let mut positioned = false;
        if let Some(hm_raw) = target_hmonitor.filter(|&h| h != 0) {
            let hmon = hm_raw as HMONITOR;
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(hmon, &mut mi) != 0 {
                let mut dpi_x: u32 = 0;
                let mut dpi_y: u32 = 0;
                let scale = if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y)
                    == 0
                    && dpi_x > 0
                {
                    dpi_x as f32 / 96.0
                } else {
                    window.scale_factor()
                };
                let (x, y, w, h) = compute_physical_banner_rect(
                    mi.rcWork.left,
                    mi.rcWork.top,
                    mi.rcWork.right,
                    mi.rcWork.bottom,
                    logical_width,
                    logical_height,
                    scale,
                );
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                positioned = true;
            }
        }

        if !positioned {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

struct SaveBannerView {
    seq: u64,
    kind: ClipKind,
    title: &'static str,
    subtitle: SharedString,
    theme: FluentTheme,
    language: Language,
    dismissing: bool,
}

impl SaveBannerView {
    fn start_dismiss(&mut self, cx: &mut Context<Self>) {
        if !self.dismissing {
            self.dismissing = true;
            cx.notify();
        }
    }
}

impl Render for SaveBannerView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let accent = match self.kind {
            ClipKind::Replay => t.accent,
            ClipKind::Recording => t.success,
        };
        let icon_path = match self.kind {
            ClipKind::Replay => ICON_SAVE,
            ClipKind::Recording => ICON_VIDEO_CLIP,
        };
        let icon_bg = if t.is_dark {
            rgba(0xFFFFFF12)
        } else {
            rgba(0x0000000A)
        };
        let title_weight = if self.language == Language::SimplifiedChinese {
            FontWeight::MEDIUM
        } else {
            FontWeight::SEMIBOLD
        };

        let card = div()
            .size_full()
            .px_4()
            .rounded(px(8.0))
            .bg(t.flyout_bg)
            .border_1()
            .border_color(t.flyout_border)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(14.0))
            .font(ui_font(self.language))
            // Left vertical accent pill
            .child(div().w(px(4.0)).h(px(44.0)).rounded_full().bg(accent))
            // Icon badge
            .child(
                div()
                    .flex_shrink_0()
                    .size(px(44.0))
                    .rounded_lg()
                    .bg(icon_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(fluent_icon(icon_path, 24.0, accent)),
            )
            // Title + clip filename & size
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(18.0))
                            .line_height(px(24.0))
                            .font_weight(title_weight)
                            .text_color(t.text_primary)
                            .whitespace_nowrap()
                            .child(self.title),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(t.text_secondary)
                            .truncate()
                            .child(self.subtitle.clone()),
                    ),
            );

        if self.dismissing {
            card.with_animation(
                SharedString::from(format!("save-banner-exit-{}", self.seq)),
                Animation::new(BANNER_EXIT_DURATION).with_easing(ease_out_quint()),
                |el, d| el.opacity(1.0 - d).ml(px(-14.0 * d)),
            )
            .into_any_element()
        } else {
            card.with_animation(
                SharedString::from(format!("save-banner-enter-{}", self.seq)),
                Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()),
                |el, d| el.opacity(d).ml(px((1.0 - d) * -18.0)),
            )
            .into_any_element()
        }
    }
}

fn estimate_banner_width(title: &str, subtitle: &str) -> f32 {
    let text_w = |s: &str, ascii: f32, cjk: f32| -> f32 {
        s.chars()
            .map(|c| if c.is_ascii() { ascii } else { cjk })
            .sum()
    };
    let title_w = text_w(title, 10.2, 18.5);
    let sub_w = text_w(subtitle, 7.8, 14.0);
    (title_w.max(sub_w) + 114.0).clamp(BANNER_MIN_WIDTH_PX, BANNER_MAX_WIDTH_PX)
}

fn compute_banner_bounds(
    display_bounds: Option<Bounds<Pixels>>,
    width: f32,
    height: f32,
) -> Bounds<Pixels> {
    let (x, y) = if let Some(disp) = display_bounds {
        let min_x = f32::from(disp.left()) + BANNER_MARGIN_PX;
        let max_x = (f32::from(disp.right()) - BANNER_MARGIN_PX - width).max(min_x);
        let min_y = f32::from(disp.top()) + BANNER_MARGIN_PX;
        let max_y = (f32::from(disp.bottom()) - BANNER_MARGIN_PX - height).max(min_y);
        (min_x.min(max_x), min_y.min(max_y))
    } else {
        (BANNER_MARGIN_PX, BANNER_MARGIN_PX)
    };
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

impl FluentCastApp {
    pub(super) fn close_banner(&mut self, cx: &mut App) {
        self.banner_seq = self.banner_seq.wrapping_add(1);
        self._banner_task = None;
        if let Some(handle) = self.banner_window.take() {
            let _ = handle.update(cx, |_, win, _| {
                win.remove_window();
            });
        }
    }

    pub(super) fn show_save_banner(
        &mut self,
        event: ClipSavedEvent,
        appearance: WindowAppearance,
        cx: &mut Context<Self>,
    ) {
        self.close_banner(cx);

        let snap = self.engine.snapshot();
        let language = snap.language;
        let theme = FluentTheme::resolve(snap.theme_mode, appearance);
        let s = Strings::for_language(language);
        let title = s.banner_saved_title(event.kind);
        let subtitle = SharedString::from(format!(
            "{} • {}",
            event.filename,
            format_bytes(event.size_bytes)
        ));

        let target_hmonitor = event.hmonitor.or_else(|| {
            snap.monitors
                .get(snap.monitor_index)
                .map(|m| m.hmonitor)
                .filter(|&h| h != 0)
        });
        let displays = cx.displays();
        let display = target_hmonitor
            .and_then(|hm| {
                let target_id = hm as usize as u64;
                displays
                    .iter()
                    .find(|d| u64::from(d.id()) == target_id)
                    .cloned()
            })
            .or_else(|| cx.primary_display())
            .or_else(|| displays.into_iter().next());
        let display_bounds = display.as_ref().map(|d| d.visible_bounds());
        let resolved_hmonitor = display
            .as_ref()
            .map(|d| u64::from(d.id()) as usize as isize)
            .or(target_hmonitor);
        let display_id = display.map(|d| d.id());

        let width = estimate_banner_width(title, &subtitle);
        let banner_bounds = compute_banner_bounds(display_bounds, width, BANNER_HEIGHT_PX);
        let seq = self.banner_seq;
        let kind = event.kind;

        let open_rx = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(banner_bounds)),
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
            move |banner_window, cx| {
                configure_banner_window(
                    banner_window,
                    resolved_hmonitor,
                    width,
                    BANNER_HEIGHT_PX,
                    theme.is_dark,
                );
                cx.new(|_| SaveBannerView {
                    seq,
                    kind,
                    title,
                    subtitle,
                    theme,
                    language,
                    dismissing: false,
                })
            },
        );

        self._banner_task = Some(cx.spawn(async move |this, cx| {
            let Ok(handle) = open_rx.await else {
                return;
            };
            let installed = this
                .update(cx, |app, cx| {
                    if app.banner_seq == seq {
                        app.banner_window = Some(handle.into());
                        true
                    } else {
                        let _ = handle.update(cx, |_, win, _| win.remove_window());
                        false
                    }
                })
                .unwrap_or(false);
            if !installed {
                return;
            }

            cx.background_executor().timer(BANNER_HOLD_DURATION).await;

            let still_current = this
                .update(cx, |app, _| app.banner_seq == seq)
                .unwrap_or(false);
            if !still_current {
                return;
            }

            let _ = handle.update(cx, |view, _, cx| {
                view.start_dismiss(cx);
            });

            cx.background_executor()
                .timer(BANNER_EXIT_DURATION + Duration::from_millis(20))
                .await;

            let _ = this.update(cx, |app, cx| {
                if app.banner_seq == seq {
                    app.banner_window = None;
                    app._banner_task = None;
                    let _ = handle.update(cx, |_, win, _| win.remove_window());
                }
            });
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banner_bounds_anchor_top_left_with_margin_and_clamp() {
        let disp = Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0)));
        let b = compute_banner_bounds(Some(disp), 360.0, BANNER_HEIGHT_PX);
        assert!((f32::from(b.origin.x) - 20.0).abs() < 0.01);
        assert!((f32::from(b.origin.y) - 20.0).abs() < 0.01);
        assert!((f32::from(b.size.width) - 360.0).abs() < 0.01);
        assert!((f32::from(b.size.height) - BANNER_HEIGHT_PX).abs() < 0.01);

        // Secondary display with negative/offset origin anchors to that display's top-left.
        let second = Bounds::new(point(px(-1920.0), px(40.0)), size(px(1920.0), px(1080.0)));
        let b2 = compute_banner_bounds(Some(second), 360.0, BANNER_HEIGHT_PX);
        assert!((f32::from(b2.origin.x) - (-1900.0)).abs() < 0.01);
        assert!((f32::from(b2.origin.y) - 60.0).abs() < 0.01);

        // Width estimator clamps cleanly between 320 and 460.
        assert!((estimate_banner_width("Saved", "a.mp4") - 320.0).abs() < 0.01);
        assert!(
            (estimate_banner_width("Recording saved", "rec_20261221_154917_extra_long_filename.mp4 • 128.4 MB")
                - 460.0)
                .abs()
                < 0.01
        );

        // Physical work-area placement handles mixed DPI and negative-origin secondary monitors.
        assert_eq!(
            compute_physical_banner_rect(-1920, 0, 0, 1080, 360.0, BANNER_HEIGHT_PX, 1.0),
            (-1900, 20, 360, 80)
        );
        assert_eq!(
            compute_physical_banner_rect(0, 0, 3840, 2100, 360.0, BANNER_HEIGHT_PX, 1.5),
            (30, 30, 540, 120)
        );
        // Top taskbar offset (work_top = 48) stays below the taskbar.
        assert_eq!(
            compute_physical_banner_rect(1920, 48, 3840, 1080, 360.0, BANNER_HEIGHT_PX, 1.25),
            (1945, 73, 450, 100)
        );
    }
}
