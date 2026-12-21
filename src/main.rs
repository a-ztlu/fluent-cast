//! Application entry point for Fluent Cast.
//! Boots the GPUI desktop runtime with embedded Fluent SVG assets, opens the
//! native Windows 11 Mica portrait window (`372×470`), strips the native Win32
//! maximize box (`WS_MAXIMIZEBOX`) while preserving Windows 11 rounded corners,
//! and mounts the root `FluentCastApp` view.

#![cfg_attr(not(test), windows_subsystem = "windows")]

mod engine;
mod ui;

use std::sync::atomic::{AtomicI32, AtomicIsize, Ordering};

use gpui::{
    px, size, App, AppContext, Bounds, KeyBinding, TaskExt as _, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use ui::FluentCastApp;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GetWindowLongW, SetWindowLongPtrW, SetWindowLongW,
    GWLP_WNDPROC, GWL_STYLE, MINMAXINFO, WM_GETMINMAXINFO, WNDPROC, WS_MAXIMIZEBOX,
};

const MIN_WINDOW_WIDTH: i32 = 372;
const MAX_WINDOW_WIDTH: i32 = 440;
const MIN_WINDOW_HEIGHT: i32 = 324;
const MAX_WINDOW_HEIGHT: i32 = 768;

static PREV_WNDPROC: AtomicIsize = AtomicIsize::new(0);
static DYNAMIC_MIN_HEIGHT: AtomicI32 = AtomicI32::new(470);

pub(crate) fn set_min_window_height(height_logical_px: i32) {
    DYNAMIC_MIN_HEIGHT.store(
        height_logical_px.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT),
        Ordering::Release,
    );
}

fn compute_track_limits(base_min_x: i32, base_min_y: i32, dyn_min_h: i32) -> (i32, i32, i32) {
    let clamped_min_h = dyn_min_h.clamp(MIN_WINDOW_HEIGHT, MAX_WINDOW_HEIGHT);
    let max_x = if base_min_x > 0 {
        (base_min_x as i64 * MAX_WINDOW_WIDTH as i64 / MIN_WINDOW_WIDTH as i64) as i32
    } else {
        MAX_WINDOW_WIDTH
    };
    let min_y = if base_min_y > 0 {
        (base_min_y as i64 * clamped_min_h as i64 / MIN_WINDOW_HEIGHT as i64) as i32
    } else {
        clamped_min_h
    };
    let max_y = if base_min_y > 0 {
        (base_min_y as i64 * MAX_WINDOW_HEIGHT as i64 / MIN_WINDOW_HEIGHT as i64) as i32
    } else {
        MAX_WINDOW_HEIGHT
    };
    (min_y, max_x.max(base_min_x), max_y.max(min_y))
}

unsafe extern "system" fn clamp_size_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let prev_raw = PREV_WNDPROC.load(Ordering::Acquire);
    let res = if prev_raw != 0 {
        let prev: WNDPROC = std::mem::transmute(prev_raw);
        CallWindowProcW(prev, hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    };

    if msg == WM_GETMINMAXINFO && lparam != 0 {
        let minmax = &mut *(lparam as *mut MINMAXINFO);
        let (min_y, max_x, max_y) = compute_track_limits(
            minmax.ptMinTrackSize.x,
            minmax.ptMinTrackSize.y,
            DYNAMIC_MIN_HEIGHT.load(Ordering::Acquire),
        );
        minmax.ptMinTrackSize.y = min_y;
        minmax.ptMaxTrackSize.x = max_x;
        minmax.ptMaxTrackSize.y = max_y;
    }

    res
}

fn configure_window_constraints(window: &Window) {
    if let Ok(handle) = HasWindowHandle::window_handle(window) {
        if let RawWindowHandle::Win32(win32) = handle.as_raw() {
            let hwnd = win32.hwnd.get() as HWND;
            unsafe {
                let style = GetWindowLongW(hwnd, GWL_STYLE);
                SetWindowLongW(hwnd, GWL_STYLE, style & !(WS_MAXIMIZEBOX as i32));
                let prev =
                    SetWindowLongPtrW(hwnd, GWLP_WNDPROC, clamp_size_wndproc as *const () as isize);
                PREV_WNDPROC.store(prev, Ordering::Release);
                let disable_transitions: i32 = 1;
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                    (&disable_transitions as *const i32).cast(),
                    std::mem::size_of::<i32>() as u32,
                );
            }
        }
    }
}

fn main() {
    gpui_platform::application()
        .with_assets(ui::EmbeddedAssets)
        .run(|cx: &mut App| {
        cx.bind_keys([KeyBinding::new("escape", ui::Cancel, Some("FluentCast"))]);
        let bounds = Bounds::centered(None, size(px(372.0), px(470.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(372.0), px(324.0))),
                // Keep WS_THICKFRAME so GPUI 0.3.0's client area insets align flush with Windows 11 rounded edges.
                is_resizable: true,
                is_minimizable: true,
                window_background: WindowBackgroundAppearance::MicaBackdrop,
                titlebar: Some(TitlebarOptions {
                    title: Some("Fluent Cast".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                configure_window_constraints(window);
                cx.new(|cx| FluentCastApp::new(window, cx))
            },
        )
        .detach_and_log_err(cx);

        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_limits_scale_min_height_and_preserve_max_height() {
        // 100% DPI: collapsed (324) and expanded (470, 612).
        assert_eq!(compute_track_limits(372, 324, 324), (324, 440, 768));
        assert_eq!(compute_track_limits(372, 324, 470), (470, 440, 768));
        assert_eq!(compute_track_limits(372, 324, 612), (612, 440, 768));
        // Values outside bounds clamp safely.
        assert_eq!(compute_track_limits(372, 324, 100), (324, 440, 768));
        assert_eq!(compute_track_limits(372, 324, 999), (768, 440, 768));

        // 150% DPI: base min (558x486) scales both min_y and max_y proportionally without drift.
        assert_eq!(compute_track_limits(558, 486, 324), (486, 660, 1152));
        assert_eq!(compute_track_limits(558, 486, 470), (705, 660, 1152));
        assert_eq!(compute_track_limits(558, 486, 612), (918, 660, 1152));
    }
}
