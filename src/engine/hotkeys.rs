//! Global Windows hotkey manager (`GlobalHotkeys`) and binding configuration
//! (`HotkeyConfig`, `HotkeyBinding`, `HotkeySlot`). Runs a dedicated Win32
//! `RegisterHotKey` / `GetMessageW` thread supporting live re-registration,
//! temporary suspension during key capture, conflict detection, and four
//! actions (`OpenApp`, `ToggleReplay`, `ToggleRecording`, `SaveReplay`).

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PostThreadMessageW, MSG, WM_APP, WM_HOTKEY, WM_QUIT,
};

const HOTKEY_TOGGLE_REPLAY: i32 = 1;
const HOTKEY_TOGGLE_RECORDING: i32 = 2;
const HOTKEY_SAVE_REPLAY: i32 = 3;
const HOTKEY_OPEN_APP: i32 = 4;
const HOTKEY_PROBE_ID: i32 = 99;

const WM_RELOAD_HOTKEYS: u32 = WM_APP + 1;
const WM_SUSPEND_HOTKEYS: u32 = WM_APP + 2;

const VK_Z: u32 = 0x5A;
const VK_F8: u32 = 0x77;
const VK_F9: u32 = 0x78;
const VK_F10: u32 = 0x79;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    OpenApp,
    ToggleReplay,
    ToggleRecording,
    SaveReplay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeySlot {
    OpenApp,
    ToggleReplay,
    ToggleRecording,
    SaveReplay,
}

impl HotkeySlot {
    pub const ALL: [Self; 4] = [
        Self::OpenApp,
        Self::ToggleReplay,
        Self::ToggleRecording,
        Self::SaveReplay,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenApp => "Open / Hide App",
            Self::ToggleReplay => "Instant Replay",
            Self::ToggleRecording => "Record",
            Self::SaveReplay => "Save Replay",
        }
    }

    fn hotkey_id(self) -> i32 {
        match self {
            Self::ToggleReplay => HOTKEY_TOGGLE_REPLAY,
            Self::ToggleRecording => HOTKEY_TOGGLE_RECORDING,
            Self::SaveReplay => HOTKEY_SAVE_REPLAY,
            Self::OpenApp => HOTKEY_OPEN_APP,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyBinding {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub vk: u32,
}

impl HotkeyBinding {
    pub const fn new(alt: bool, ctrl: bool, shift: bool, vk: u32) -> Self {
        Self {
            alt,
            ctrl,
            shift,
            vk,
        }
    }

    pub fn win32_modifiers(self) -> u32 {
        let mut mods = MOD_NOREPEAT;
        if self.alt {
            mods |= MOD_ALT;
        }
        if self.ctrl {
            mods |= MOD_CONTROL;
        }
        if self.shift {
            mods |= MOD_SHIFT;
        }
        mods
    }

    pub fn is_valid(self) -> bool {
        vk_name(self.vk).is_some()
            && (self.alt || self.ctrl || self.shift || (0x70..=0x7B).contains(&self.vk))
    }

    pub fn display_label(self) -> String {
        let mut parts = Vec::with_capacity(4);
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        if let Some(name) = vk_name(self.vk) {
            parts.push(name);
        } else {
            return "Unbound".to_string();
        }
        parts.join("+")
    }

    pub fn from_key_name(alt: bool, ctrl: bool, shift: bool, key: &str) -> Option<Self> {
        let lower = key.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "" | "alt" | "control" | "ctrl" | "shift" | "meta" | "super" | "win" | "cmd"
                | "escape" | "capslock"
        ) {
            return None;
        }
        let vk = key_name_to_vk(&lower)?;
        let binding = Self::new(alt, ctrl, shift, vk);
        if binding.is_valid() {
            Some(binding)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyConfig {
    pub open_app: HotkeyBinding,
    pub toggle_replay: HotkeyBinding,
    pub toggle_recording: HotkeyBinding,
    pub save_replay: HotkeyBinding,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            open_app: HotkeyBinding::new(true, false, false, VK_Z),
            toggle_replay: HotkeyBinding::new(true, false, false, VK_F8),
            toggle_recording: HotkeyBinding::new(true, false, false, VK_F9),
            save_replay: HotkeyBinding::new(true, false, false, VK_F10),
        }
    }
}

impl HotkeyConfig {
    pub fn get(&self, slot: HotkeySlot) -> HotkeyBinding {
        match slot {
            HotkeySlot::OpenApp => self.open_app,
            HotkeySlot::ToggleReplay => self.toggle_replay,
            HotkeySlot::ToggleRecording => self.toggle_recording,
            HotkeySlot::SaveReplay => self.save_replay,
        }
    }

    pub fn set(&mut self, slot: HotkeySlot, binding: HotkeyBinding) {
        match slot {
            HotkeySlot::OpenApp => self.open_app = binding,
            HotkeySlot::ToggleReplay => self.toggle_replay = binding,
            HotkeySlot::ToggleRecording => self.toggle_recording = binding,
            HotkeySlot::SaveReplay => self.save_replay = binding,
        }
    }

    pub fn find_conflict(&self, slot: HotkeySlot, binding: HotkeyBinding) -> Option<HotkeySlot> {
        HotkeySlot::ALL
            .into_iter()
            .find(|&other| other != slot && self.get(other) == binding)
    }

    pub fn sanitize(&mut self) {
        let defaults = Self::default();
        for slot in HotkeySlot::ALL {
            if !self.get(slot).is_valid() {
                self.set(slot, defaults.get(slot));
            }
        }
        // Resolve any duplicate bindings (e.g. from hand-edited settings.json).
        for i in 0..HotkeySlot::ALL.len() {
            let slot = HotkeySlot::ALL[i];
            let current = self.get(slot);
            let dup_of_earlier = HotkeySlot::ALL[..i]
                .iter()
                .any(|&earlier| self.get(earlier) == current);
            if dup_of_earlier {
                let fallback = defaults.get(slot);
                if self.find_conflict(slot, fallback).is_none() {
                    self.set(slot, fallback);
                }
            }
        }
    }
}

/// Probes whether Windows allows registering `binding` globally right now.
/// Returns `false` if another application already owns the hotkey.
pub fn probe_os_hotkey_available(binding: HotkeyBinding) -> bool {
    if !binding.is_valid() {
        return false;
    }
    unsafe {
        let hwnd: HWND = std::ptr::null_mut();
        let ok = RegisterHotKey(
            hwnd,
            HOTKEY_PROBE_ID,
            binding.win32_modifiers(),
            binding.vk,
        );
        if ok != 0 {
            UnregisterHotKey(hwnd, HOTKEY_PROBE_ID);
            true
        } else {
            false
        }
    }
}

fn key_name_to_vk(lower: &str) -> Option<u32> {
    if lower.len() == 1 {
        let b = lower.as_bytes()[0];
        if b.is_ascii_lowercase() {
            return Some((b.to_ascii_uppercase()) as u32);
        }
        if b.is_ascii_digit() {
            return Some(b as u32);
        }
    }

    match lower {
        "f1" => Some(0x70),
        "f2" => Some(0x71),
        "f3" => Some(0x72),
        "f4" => Some(0x73),
        "f5" => Some(0x74),
        "f6" => Some(0x75),
        "f7" => Some(0x76),
        "f8" => Some(0x77),
        "f9" => Some(0x78),
        "f10" => Some(0x79),
        "f11" => Some(0x7A),
        "f12" => Some(0x7B),
        "space" | " " => Some(0x20),
        "tab" => Some(0x09),
        "enter" => Some(0x0D),
        "backspace" => Some(0x08),
        "insert" => Some(0x2D),
        "delete" => Some(0x2E),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pageup" => Some(0x21),
        "pagedown" => Some(0x22),
        "left" => Some(0x25),
        "up" => Some(0x26),
        "right" => Some(0x27),
        "down" => Some(0x28),
        "`" => Some(0xC0),
        "-" => Some(0xBD),
        "=" => Some(0xBB),
        "[" => Some(0xDB),
        "]" => Some(0xDD),
        "\\" => Some(0xDC),
        ";" => Some(0xBA),
        "'" => Some(0xDE),
        "," => Some(0xBC),
        "." => Some(0xBE),
        "/" => Some(0xBF),
        _ => None,
    }
}

fn vk_name(vk: u32) -> Option<&'static str> {
    Some(match vk {
        0x41 => "A",
        0x42 => "B",
        0x43 => "C",
        0x44 => "D",
        0x45 => "E",
        0x46 => "F",
        0x47 => "G",
        0x48 => "H",
        0x49 => "I",
        0x4A => "J",
        0x4B => "K",
        0x4C => "L",
        0x4D => "M",
        0x4E => "N",
        0x4F => "O",
        0x50 => "P",
        0x51 => "Q",
        0x52 => "R",
        0x53 => "S",
        0x54 => "T",
        0x55 => "U",
        0x56 => "V",
        0x57 => "W",
        0x58 => "X",
        0x59 => "Y",
        0x5A => "Z",
        0x30 => "0",
        0x31 => "1",
        0x32 => "2",
        0x33 => "3",
        0x34 => "4",
        0x35 => "5",
        0x36 => "6",
        0x37 => "7",
        0x38 => "8",
        0x39 => "9",
        0x70 => "F1",
        0x71 => "F2",
        0x72 => "F3",
        0x73 => "F4",
        0x74 => "F5",
        0x75 => "F6",
        0x76 => "F7",
        0x77 => "F8",
        0x78 => "F9",
        0x79 => "F10",
        0x7A => "F11",
        0x7B => "F12",
        0x20 => "Space",
        0x09 => "Tab",
        0x0D => "Enter",
        0x08 => "Backspace",
        0x2D => "Insert",
        0x2E => "Delete",
        0x24 => "Home",
        0x23 => "End",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0xC0 => "`",
        0xBD => "-",
        0xBB => "=",
        0xDB => "[",
        0xDD => "]",
        0xDC => "\\",
        0xBA => ";",
        0xDE => "'",
        0xBC => ",",
        0xBE => ".",
        0xBF => "/",
        _ => return None,
    })
}

unsafe fn unregister_all(hwnd: HWND) {
    for slot in HotkeySlot::ALL {
        UnregisterHotKey(hwnd, slot.hotkey_id());
    }
}

unsafe fn register_all(hwnd: HWND, cfg: &HotkeyConfig) -> Vec<HotkeySlot> {
    unregister_all(hwnd);
    let mut failed = Vec::new();
    for slot in HotkeySlot::ALL {
        let binding = cfg.get(slot);
        let ok = RegisterHotKey(
            hwnd,
            slot.hotkey_id(),
            binding.win32_modifiers(),
            binding.vk,
        );
        if ok == 0 {
            failed.push(slot);
        }
    }
    failed
}

pub struct GlobalHotkeys {
    thread_id: Arc<AtomicU32>,
    config: Arc<Mutex<HotkeyConfig>>,
    failed_slots: Arc<Mutex<Vec<HotkeySlot>>>,
    failed_rev: Arc<AtomicU64>,
    rx: mpsc::Receiver<HotkeyAction>,
    handle: Option<JoinHandle<()>>,
}

impl GlobalHotkeys {
    pub fn start(initial: HotkeyConfig) -> Self {
        let (tx, rx) = mpsc::channel();
        let thread_id = Arc::new(AtomicU32::new(0));
        let config = Arc::new(Mutex::new(initial));
        let failed_slots = Arc::new(Mutex::new(Vec::new()));
        let failed_rev = Arc::new(AtomicU64::new(0));

        let tid_clone = Arc::clone(&thread_id);
        let config_clone = Arc::clone(&config);
        let failed_clone = Arc::clone(&failed_slots);
        let rev_clone = Arc::clone(&failed_rev);

        let handle = thread::Builder::new()
            .name("replay-hotkeys".into())
            .spawn(move || unsafe {
                let tid = GetCurrentThreadId();
                tid_clone.store(tid, Ordering::SeqCst);

                let hwnd: HWND = std::ptr::null_mut();
                if let Ok(cfg) = config_clone.lock() {
                    let failed = register_all(hwnd, &cfg);
                    if let Ok(mut guard) = failed_clone.lock() {
                        *guard = failed;
                    }
                    rev_clone.fetch_add(1, Ordering::Release);
                }

                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    match msg.message {
                        WM_HOTKEY => {
                            let action = match msg.wParam as i32 {
                                HOTKEY_OPEN_APP => Some(HotkeyAction::OpenApp),
                                HOTKEY_TOGGLE_REPLAY => Some(HotkeyAction::ToggleReplay),
                                HOTKEY_TOGGLE_RECORDING => Some(HotkeyAction::ToggleRecording),
                                HOTKEY_SAVE_REPLAY => Some(HotkeyAction::SaveReplay),
                                _ => None,
                            };
                            if let Some(action) = action {
                                if tx.send(action).is_err() {
                                    break;
                                }
                            }
                        }
                        WM_RELOAD_HOTKEYS => {
                            if let Ok(cfg) = config_clone.lock() {
                                let failed = register_all(hwnd, &cfg);
                                if let Ok(mut guard) = failed_clone.lock() {
                                    *guard = failed;
                                }
                                rev_clone.fetch_add(1, Ordering::Release);
                            }
                        }
                        WM_SUSPEND_HOTKEYS => {
                            unregister_all(hwnd);
                        }
                        _ => {}
                    }
                }

                unregister_all(hwnd);
            })
            .ok();

        Self {
            thread_id,
            config,
            failed_slots,
            failed_rev,
            rx,
            handle,
        }
    }

    pub fn update_config(&self, cfg: HotkeyConfig) {
        if let Ok(mut guard) = self.config.lock() {
            *guard = cfg;
        }
        let tid = self.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_RELOAD_HOTKEYS, 0, 0);
            }
        }
    }

    pub fn set_suspended(&self, suspended: bool) {
        let tid = self.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            let msg = if suspended {
                WM_SUSPEND_HOTKEYS
            } else {
                WM_RELOAD_HOTKEYS
            };
            unsafe {
                PostThreadMessageW(tid, msg, 0, 0);
            }
        }
    }

    pub fn failed_revision(&self) -> u64 {
        self.failed_rev.load(Ordering::Acquire)
    }

    pub fn failed_slots(&self) -> Vec<HotkeySlot> {
        self.failed_slots
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn try_recv(&self) -> Option<HotkeyAction> {
        self.rx.try_recv().ok()
    }
}

impl Drop for GlobalHotkeys {
    fn drop(&mut self) {
        let tid = self.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_binding_display_and_parsing() {
        let b = HotkeyBinding::from_key_name(true, true, true, "r").expect("Ctrl+Alt+Shift+R");
        assert_eq!(b.display_label(), "Ctrl+Alt+Shift+R");
        assert_eq!(b.vk, 0x52);

        let f9 = HotkeyBinding::from_key_name(false, false, false, "f9").expect("standalone F9");
        assert_eq!(f9.display_label(), "F9");
        assert_eq!(f9.vk, 0x78);

        let alt_z = HotkeyBinding::from_key_name(true, false, false, "Z").expect("Alt+Z");
        assert_eq!(alt_z.display_label(), "Alt+Z");
        assert_eq!(alt_z.vk, VK_Z);

        let space = HotkeyBinding::from_key_name(false, true, false, "space").expect("Ctrl+Space");
        assert_eq!(space.display_label(), "Ctrl+Space");

        // Reject lone modifiers, escape, and unmodified non-function keys.
        assert!(HotkeyBinding::from_key_name(true, false, false, "alt").is_none());
        assert!(HotkeyBinding::from_key_name(false, true, false, "control").is_none());
        assert!(HotkeyBinding::from_key_name(false, false, true, "shift").is_none());
        assert!(HotkeyBinding::from_key_name(false, false, false, "escape").is_none());
        assert!(HotkeyBinding::from_key_name(false, false, false, "z").is_none());
    }

    #[test]
    fn hotkey_config_conflicts_and_serde_round_trip() {
        let mut cfg = HotkeyConfig::default();
        assert_eq!(cfg.open_app.display_label(), "Alt+Z");
        assert_eq!(cfg.toggle_replay.display_label(), "Alt+F8");
        assert_eq!(cfg.toggle_recording.display_label(), "Alt+F9");
        assert_eq!(cfg.save_replay.display_label(), "Alt+F10");

        assert_eq!(
            cfg.find_conflict(HotkeySlot::SaveReplay, cfg.open_app),
            Some(HotkeySlot::OpenApp)
        );
        assert_eq!(
            cfg.find_conflict(HotkeySlot::OpenApp, cfg.open_app),
            None
        );

        let custom = HotkeyBinding::new(false, true, true, 0x52); // Ctrl+Shift+R
        cfg.set(HotkeySlot::OpenApp, custom);
        let json = serde_json::to_string(&cfg).expect("serialize hotkeys");
        let parsed: HotkeyConfig = serde_json::from_str(&json).expect("deserialize hotkeys");
        assert_eq!(parsed, cfg);

        // Invalid binding falls back to default on sanitize.
        let mut bad = cfg.clone();
        bad.open_app = HotkeyBinding::new(false, false, false, 0x5A); // unmodified Z
        bad.sanitize();
        assert_eq!(bad.open_app, HotkeyConfig::default().open_app);

        // Duplicate bindings across slots are deduplicated on sanitize.
        let mut dup = HotkeyConfig::default();
        dup.toggle_recording = dup.open_app; // Alt+Z duplicated onto Record
        dup.sanitize();
        assert_ne!(dup.toggle_recording, dup.open_app);
        assert_eq!(dup.toggle_recording, HotkeyConfig::default().toggle_recording);
    }
}
