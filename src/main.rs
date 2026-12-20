//! Application entry point for ReplayCast.
//! Boots the GPUI desktop runtime with embedded Fluent SVG assets, opens the
//! translucent Acrylic/Mica portrait window (`368×446`), strips the native Win32
//! maximize box (`WS_MAXIMIZEBOX`) while preserving Windows 11 rounded corners,
//! and mounts the root `ReplayApp` view.

#![cfg_attr(not(test), windows_subsystem = "windows")]

mod engine;
mod ui;

use std::sync::atomic::{AtomicIsize, Ordering};

use gpui::{
    px, size, App, AppContext, Application, Bounds, KeyBinding, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use ui::ReplayApp;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GetWindowLongW, SetWindowLongPtrW, SetWindowLongW,
    GWLP_WNDPROC, GWL_STYLE, MINMAXINFO, WM_GETMINMAXINFO, WNDPROC, WS_MAXIMIZEBOX,
};

const MIN_WINDOW_WIDTH: i32 = 368;
const MAX_WINDOW_WIDTH: i32 = 430;
const MIN_WINDOW_HEIGHT: i32 = 316;
const MAX_WINDOW_HEIGHT: i32 = 720;

static PREV_WNDPROC: AtomicIsize = AtomicIsize::new(0);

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
        let max_x = if minmax.ptMinTrackSize.x > 0 {
            (minmax.ptMinTrackSize.x as i64 * MAX_WINDOW_WIDTH as i64 / MIN_WINDOW_WIDTH as i64)
                as i32
        } else {
            MAX_WINDOW_WIDTH
        };
        let max_y = if minmax.ptMinTrackSize.y > 0 {
            (minmax.ptMinTrackSize.y as i64 * MAX_WINDOW_HEIGHT as i64 / MIN_WINDOW_HEIGHT as i64)
                as i32
        } else {
            MAX_WINDOW_HEIGHT
        };
        minmax.ptMaxTrackSize.x = max_x.max(minmax.ptMinTrackSize.x);
        minmax.ptMaxTrackSize.y = max_y.max(minmax.ptMinTrackSize.y);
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
    Application::new()
        .with_assets(ui::EmbeddedAssets)
        .run(|cx: &mut App| {
        cx.bind_keys([KeyBinding::new("escape", ui::Cancel, Some("ReplayCast"))]);
        let bounds = Bounds::centered(None, size(px(368.0), px(446.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(368.0), px(316.0))),
                // Keep WS_THICKFRAME so GPUI 0.2.2's client area insets align flush with Windows 11 rounded edges.
                is_resizable: true,
                is_minimizable: true,
                window_background: WindowBackgroundAppearance::Blurred,
                titlebar: Some(TitlebarOptions {
                    title: Some("ReplayCast".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                configure_window_constraints(window);
                cx.new(|cx| ReplayApp::new(window, cx))
            },
        )
        .expect("Failed to open ReplayCast window");

        cx.activate(true);
    });
}
