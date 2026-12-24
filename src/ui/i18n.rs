//! UI localization string tables (`EN`, `ZH_CN`) for English and Simplified
//! Chinese. Provides static labels, enum display helpers, and formatted status
//! strings resolved from the active `Language` setting.

use crate::engine::audio::AudioSource;
use crate::engine::encoder::HardwareEncoder;
use crate::engine::hotkeys::{HotkeyBinding, HotkeySlot};
use crate::engine::settings::{Language, ThemeMode};
use crate::engine::{format_bytes, ClipKind, StatusEvent};

/// Brand wordmark split in two for the Settings → About header: `Fluent`
/// takes the primary text color and `Cast` the accent. A brand name, so it
/// is not localized.
pub const WORDMARK_FLUENT: &str = "Fluent";
pub const WORDMARK_CAST: &str = "Cast";

pub struct Strings {
    // Main page
    pub ready: &'static str,
    pub record: &'static str,
    pub record_tile_desc: &'static str,
    pub stop: &'static str,
    // Mode tile labels stay single-line across all localizations so icons stay horizontally aligned.
    pub instant_replay: &'static str,
    pub recent_clips: &'static str,
    pub no_clips_yet: &'static str,
    pub clip_missing_refreshed: &'static str,
    pub open_folder: &'static str,
    pub about_title: &'static str,
    pub about_github: &'static str,
    pub about_github_desc: &'static str,
    pub about_version: &'static str,
    pub open: &'static str,
    pub change: &'static str,
    // Settings header & sections
    pub settings: &'static str,
    pub section_audio: &'static str,
    pub section_replay_length: &'static str,
    pub section_video: &'static str,
    pub section_appearance: &'static str,
    pub section_hotkeys: &'static str,
    // Audio settings
    pub system_audio: &'static str,
    pub system_audio_desc: &'static str,
    pub microphone: &'static str,
    pub microphone_desc: &'static str,
    pub audio_test: &'static str,
    pub audio_test_desc: &'static str,
    // Video & appearance settings
    pub frame_rate: &'static str,
    pub frame_rate_desc: &'static str,
    pub video_bitrate: &'static str,
    pub video_bitrate_desc: &'static str,
    pub display: &'static str,
    pub primary_display: &'static str,
    pub primary_short: &'static str,
    pub theme: &'static str,
    pub theme_desc: &'static str,
    pub theme_system: &'static str,
    pub theme_dark: &'static str,
    pub theme_light: &'static str,
    pub language: &'static str,
    pub language_desc: &'static str,
    pub save_banner: &'static str,
    pub save_banner_desc: &'static str,
    pub banner_replay_saved: &'static str,
    pub banner_recording_saved: &'static str,
    pub banner_recording_started: &'static str,
    pub hardware_encoder: &'static str,
    pub hardware_encoder_desc: &'static str,
    pub output_folder: &'static str,
    pub select_output_folder_prompt: &'static str,
    // Hotkeys settings
    pub reset_defaults: &'static str,
    pub press_keys: &'static str,
    pub hotkey_open_app: &'static str,
    pub hotkey_open_app_desc: &'static str,
    pub hotkey_replay: &'static str,
    pub hotkey_replay_desc: &'static str,
    pub hotkey_record: &'static str,
    pub hotkey_record_desc: &'static str,
    pub hotkey_save: &'static str,
    pub hotkey_save_desc: &'static str,
    pub hotkey_cancelled: &'static str,
    pub hotkey_conflict_title: &'static str,
    pub hotkey_invalid_title: &'static str,
    pub hotkey_need_modifier: &'static str,
    pub hotkey_slot_in_use_desc: &'static str,
    pub hotkey_dont_remind_me: &'static str,
    // Generic controls / badges
    pub on: &'static str,
    pub off: &'static str,
    pub badge_rec: &'static str,
    pub badge_replay: &'static str,
    // Format mode flag
    pub is_zh: bool,
}

pub const EN: Strings = Strings {
    ready: "Ready",
    record: "Record",
    record_tile_desc: "Start recording screen",
    stop: "Stop",
    instant_replay: "Instant Replay",
    recent_clips: "Recent Clips",
    no_clips_yet: "No clips yet",
    clip_missing_refreshed: "Clip was moved or deleted — list refreshed",
    open_folder: "Open folder",
    about_title: "About Fluent Cast",
    about_github: "GitHub",
    about_github_desc: "github.com/a-ztlu/fluent-cast",
    about_version: "Version",
    open: "Open",
    change: "Change",
    settings: "Settings",
    section_audio: "Audio",
    section_replay_length: "Replay Length",
    section_video: "Video",
    section_appearance: "Appearance",
    section_hotkeys: "Hotkeys",
    system_audio: "System",
    system_audio_desc: "Capture desktop and game audio",
    microphone: "Microphone",
    microphone_desc: "Capture default microphone input",
    audio_test: "Audio Test",
    audio_test_desc: "Monitor live input levels",
    frame_rate: "Frame Rate",
    frame_rate_desc: "Applies on next capture session",
    video_bitrate: "Video Bitrate",
    video_bitrate_desc: "Sharpness vs. RAM buffer size",
    display: "Display",
    primary_display: "Primary Display",
    primary_short: "Primary",
    theme: "Theme",
    theme_desc: "Choose appearance mode",
    theme_system: "System",
    theme_dark: "Dark",
    theme_light: "Light",
    language: "Language",
    language_desc: "Select interface display language",
    save_banner: "Save Banner",
    save_banner_desc: "Show top-left banner when saved in background",
    banner_replay_saved: "Replay saved",
    banner_recording_saved: "Recording saved",
    banner_recording_started: "Recording started",
    hardware_encoder: "Hardware Encoder",
    hardware_encoder_desc: "Auto-detected low-latency H.264",
    output_folder: "Output Folder",
    select_output_folder_prompt: "Select Fluent Cast Output Folder",
    reset_defaults: "Reset defaults",
    press_keys: "Press keys...",
    hotkey_open_app: "Open / Hide App",
    hotkey_open_app_desc: "Bring Fluent Cast to front or minimize",
    hotkey_replay: "Instant Replay",
    hotkey_replay_desc: "Arm or disarm rolling replay buffer",
    hotkey_record: "Record",
    hotkey_record_desc: "Start or stop regular recording",
    hotkey_save: "Save Replay",
    hotkey_save_desc: "Save buffered gameplay clip",
    hotkey_cancelled: "Hotkey change cancelled",
    hotkey_conflict_title: "Hotkey conflict",
    hotkey_invalid_title: "Invalid hotkey",
    hotkey_need_modifier: "Include Ctrl, Alt, Shift, or use F1–F12.",
    hotkey_slot_in_use_desc: "In use by another app — click to rebind",
    hotkey_dont_remind_me: "Don't remind me",
    on: "On",
    off: "Off",
    badge_rec: "REC",
    badge_replay: "REPLAY",
    is_zh: false,
};

pub const ZH_CN: Strings = Strings {
    ready: "就绪",
    record: "录制",
    record_tile_desc: "开始录制屏幕",
    stop: "停止",
    instant_replay: "即时回放",
    recent_clips: "最近片段",
    no_clips_yet: "暂无片段",
    clip_missing_refreshed: "视频已被移动或删除，已刷新列表",
    open_folder: "打开目录",
    about_title: "关于 Fluent Cast",
    about_github: "GitHub",
    about_github_desc: "github.com/a-ztlu/fluent-cast",
    about_version: "版本",
    open: "打开",
    change: "更改",
    settings: "设置",
    section_audio: "音频",
    section_replay_length: "回放时长",
    section_video: "视频",
    section_appearance: "外观",
    section_hotkeys: "快捷键",
    system_audio: "系统声音",
    system_audio_desc: "捕获桌面与游戏音频",
    microphone: "麦克风",
    microphone_desc: "捕获默认麦克风输入",
    audio_test: "音频测试",
    audio_test_desc: "实时监控输入电平",
    frame_rate: "帧率",
    frame_rate_desc: "下次开始捕获时生效",
    video_bitrate: "视频码率",
    video_bitrate_desc: "画质与内存占用平衡",
    display: "显示器",
    primary_display: "主显示器",
    primary_short: "主屏",
    theme: "主题",
    theme_desc: "选择应用显示外观",
    theme_system: "跟随系统",
    theme_dark: "深色",
    theme_light: "浅色",
    language: "界面语言",
    language_desc: "选择应用界面显示语言",
    save_banner: "保存提示横幅",
    save_banner_desc: "后台保存完成时在屏幕左上角显示提示",
    banner_replay_saved: "回放已保存",
    banner_recording_saved: "录制已保存",
    banner_recording_started: "录制已开始",
    hardware_encoder: "硬件编码器",
    hardware_encoder_desc: "自动检测的低延迟 H.264",
    output_folder: "保存目录",
    select_output_folder_prompt: "选择 Fluent Cast 保存目录",
    reset_defaults: "恢复默认",
    press_keys: "请按键...",
    hotkey_open_app: "显示 / 隐藏窗口",
    hotkey_open_app_desc: "唤出 Fluent Cast 或最小化窗口",
    hotkey_replay: "即时回放",
    hotkey_replay_desc: "开启或关闭内存回放缓存",
    hotkey_record: "开始 / 停止录制",
    hotkey_record_desc: "启动或结束常规录屏",
    hotkey_save: "保存回放",
    hotkey_save_desc: "保存当前缓存的游戏片段",
    hotkey_cancelled: "已取消修改快捷键",
    hotkey_conflict_title: "快捷键冲突",
    hotkey_invalid_title: "快捷键无效",
    hotkey_need_modifier: "请搭配 Ctrl、Alt、Shift 或使用 F1–F12。",
    hotkey_slot_in_use_desc: "已被其他应用占用 — 点击重新绑定",
    hotkey_dont_remind_me: "不再提醒",
    on: "开",
    off: "关",
    badge_rec: "录制",
    badge_replay: "回放",
    is_zh: true,
};

impl Strings {
    pub const fn for_language(lang: Language) -> &'static Self {
        match lang {
            Language::English => &EN,
            Language::SimplifiedChinese => &ZH_CN,
        }
    }

    pub fn theme_label(&self, mode: ThemeMode) -> &'static str {
        match mode {
            ThemeMode::System => self.theme_system,
            ThemeMode::Dark => self.theme_dark,
            ThemeMode::Light => self.theme_light,
        }
    }

    pub fn clip_kind_label(&self, kind: ClipKind) -> &'static str {
        match kind {
            ClipKind::Recording => self.badge_rec,
            ClipKind::Replay => self.badge_replay,
        }
    }

    pub fn banner_saved_title(&self, kind: ClipKind) -> &'static str {
        match kind {
            ClipKind::Recording => self.banner_recording_saved,
            ClipKind::Replay => self.banner_replay_saved,
        }
    }

    /// Subtitle of the recording-start banner: the hotkey that stops recording again.
    pub fn banner_recording_started_subtitle(&self, hotkey: &str) -> String {
        if self.is_zh {
            format!("按 {hotkey} 停止录制")
        } else {
            format!("Press {hotkey} to stop")
        }
    }

    pub fn hotkey_slot_label(&self, slot: HotkeySlot) -> &'static str {
        match slot {
            HotkeySlot::OpenApp => self.hotkey_open_app,
            HotkeySlot::ToggleReplay => self.hotkey_replay,
            HotkeySlot::ToggleRecording => self.hotkey_record,
            HotkeySlot::SaveReplay => self.hotkey_save,
        }
    }

    pub fn replay_tile_desc(&self, secs: u64) -> String {
        if self.is_zh {
            format!("保存最近 {secs} 秒")
        } else {
            format!("Save last {secs} seconds")
        }
    }

    pub fn save_replay_bar(&self, buffered_secs: f32, hotkey: &str) -> String {
        if self.is_zh {
            format!("保存回放 ({buffered_secs:.0}秒) • {hotkey}")
        } else {
            format!("Save Replay ({buffered_secs:.0}s) • {hotkey}")
        }
    }

    pub fn status_rec_and_replay(
        &self,
        elapsed: &str,
        buffered_secs: f32,
        duration_secs: u64,
    ) -> String {
        if self.is_zh {
            format!("录制 {elapsed} • 回放 {buffered_secs:.0}s/{duration_secs}s")
        } else {
            format!("Rec {elapsed} • Replay {buffered_secs:.0}s/{duration_secs}s")
        }
    }

    pub fn status_recording(&self, elapsed: &str) -> String {
        if self.is_zh {
            format!("正在录制 • {elapsed}")
        } else {
            format!("Recording • {elapsed}")
        }
    }

    pub fn status_replay_armed(&self, buffered_secs: f32, duration_secs: u64) -> String {
        if self.is_zh {
            format!("回放就绪 • {buffered_secs:.0}s / {duration_secs}s")
        } else {
            format!("Replay Armed • {buffered_secs:.0}s / {duration_secs}s")
        }
    }

    pub fn press_hotkey_status(&self, slot: HotkeySlot) -> String {
        let label = self.hotkey_slot_label(slot);
        if self.is_zh {
            format!("请按下「{label}」的新快捷键（Esc 取消）")
        } else {
            format!("Press a new hotkey for {label} (Esc to cancel)")
        }
    }

    pub fn hotkey_in_app_conflict(
        &self,
        binding: HotkeyBinding,
        conflict_slot: HotkeySlot,
    ) -> String {
        let key = binding.display_label();
        if self.is_zh {
            format!("{key} 已被「{}」占用。", self.hotkey_slot_label(conflict_slot))
        } else {
            format!("{key} is already bound to {}.", conflict_slot.label())
        }
    }

    pub fn hotkey_in_use_by_other_app(&self, bindings: &[HotkeyBinding]) -> String {
        let keys = bindings
            .iter()
            .map(|b| b.display_label())
            .collect::<Vec<_>>()
            .join(", ");
        if self.is_zh {
            format!("{keys} 已被其他应用占用。")
        } else {
            format!("{keys} already in use by another app.")
        }
    }

    pub fn encoder_label(&self, encoder: Option<HardwareEncoder>) -> &'static str {
        match encoder {
            Some(enc) => enc.display_label(),
            None if self.is_zh => "检测中...",
            None => "Detecting...",
        }
    }

    pub fn audio_source_label(&self, source: AudioSource) -> &'static str {
        if self.is_zh {
            match source {
                AudioSource::SystemOnly => "仅系统声音",
                AudioSource::MicOnly => "仅麦克风",
                AudioSource::Both => "系统声音 + 麦克风",
                AudioSource::None => "无",
            }
        } else {
            source.label()
        }
    }

    pub fn format_status(&self, event: &StatusEvent) -> String {
        match event {
            StatusEvent::Ready => self.ready.to_string(),
            StatusEvent::ReadyWithEncoder(enc) => {
                if self.is_zh {
                    format!("就绪 • 编码器：{}", enc.display_label())
                } else {
                    format!("Ready • Detected encoder: {}", enc.display_label())
                }
            }
            StatusEvent::RecordingStarted => {
                if self.is_zh {
                    "正在录制（MPEG-TS 防崩溃，停止时自动封装为 MP4）".into()
                } else {
                    "Recording started (crash-safe MPEG-TS → MP4 on stop)".into()
                }
            }
            StatusEvent::RecordingStoppedNoData => {
                if self.is_zh {
                    "录制已停止（未捕获到数据）".into()
                } else {
                    "Recording stopped (no data captured)".into()
                }
            }
            StatusEvent::RecordingFinalizing => {
                if self.is_zh {
                    "正在封装录制文件为 MP4...".into()
                } else {
                    "Finalizing recording to MP4...".into()
                }
            }
            StatusEvent::RecordingStartFailed(err) => {
                if self.is_zh {
                    format!("无法开始录制：{err}")
                } else {
                    format!("Failed to start recording: {err}")
                }
            }
            StatusEvent::RecordingFinalizeFailed(err) => {
                if self.is_zh {
                    format!("封装录制文件失败：{err}")
                } else {
                    format!("Failed to finalize recording: {err}")
                }
            }
            StatusEvent::ReplayArmed { duration_secs } => {
                if self.is_zh {
                    format!("即时回放已开启 • 内存缓存最近 {duration_secs} 秒")
                } else {
                    format!("Instant Replay armed • Buffering last {duration_secs}s in RAM")
                }
            }
            StatusEvent::ReplayDisabled => {
                if self.is_zh {
                    "即时回放已关闭".into()
                } else {
                    "Instant Replay disabled".into()
                }
            }
            StatusEvent::ReplayEnableFailed(err) => {
                if self.is_zh {
                    format!("无法开启即时回放：{err}")
                } else {
                    format!("Failed to enable Instant Replay: {err}")
                }
            }
            StatusEvent::ReplayDisabledHint { toggle_hotkey } => {
                let key = toggle_hotkey.display_label();
                if self.is_zh {
                    format!("即时回放未开启 — 请先按 {key} 开启")
                } else {
                    format!("Instant Replay is disabled — enable it first ({key})")
                }
            }
            StatusEvent::ReplayBufferFilling => {
                if self.is_zh {
                    "回放缓存仍在建立中 — 请等待 1–2 秒".into()
                } else {
                    "Replay buffer is still filling — wait 1-2 seconds".into()
                }
            }
            StatusEvent::ReplaySaving => {
                if self.is_zh {
                    "正在保存即时回放...".into()
                } else {
                    "Saving replay snapshot...".into()
                }
            }
            StatusEvent::ReplaySaveFailed(err) => {
                if self.is_zh {
                    format!("保存回放失败：{err}")
                } else {
                    format!("Failed to save replay: {err}")
                }
            }
            StatusEvent::ClipSaved {
                filename,
                size_bytes,
                elapsed_ms,
            } => {
                let size = format_bytes(*size_bytes);
                if self.is_zh {
                    format!("已保存 {filename}（{size}，用时 {elapsed_ms} ms）")
                } else {
                    format!("Saved {filename} ({size}) in {elapsed_ms} ms")
                }
            }
            StatusEvent::LanguageChanged(lang) => match lang {
                Language::English => "Language set to: English".into(),
                Language::SimplifiedChinese => "界面语言已切换为：简体中文".into(),
            },
            StatusEvent::SaveBannerChanged(enabled) => {
                if self.is_zh {
                    if *enabled {
                        "后台保存提示横幅已开启".into()
                    } else {
                        "后台保存提示横幅已关闭".into()
                    }
                } else if *enabled {
                    "Save notification banner enabled".into()
                } else {
                    "Save notification banner disabled".into()
                }
            }
            StatusEvent::AudioSourceChanged(source) => {
                let label = self.audio_source_label(*source);
                if self.is_zh {
                    format!("音频源已设为：{label}")
                } else {
                    format!("Audio source set to: {label}")
                }
            }
            StatusEvent::ReplayDurationChanged(secs) => {
                if self.is_zh {
                    format!("即时回放缓存时长已设为 {secs} 秒")
                } else {
                    format!("Instant Replay buffer window set to {secs}s")
                }
            }
            StatusEvent::FpsChanged { fps, deferred } => {
                if self.is_zh {
                    if *deferred {
                        format!("帧率已设为 {fps} FPS（下次捕获时生效）")
                    } else {
                        format!("帧率已设为 {fps} FPS")
                    }
                } else if *deferred {
                    format!("FPS set to {fps} (applies on next capture session)")
                } else {
                    format!("FPS set to {fps}")
                }
            }
            StatusEvent::BitrateChanged { mbps, deferred } => {
                if self.is_zh {
                    if *deferred {
                        format!("码率已设为 {mbps} Mbps（下次捕获时生效）")
                    } else {
                        format!("码率已设为 {mbps} Mbps")
                    }
                } else if *deferred {
                    format!("Bitrate set to {mbps} Mbps (applies on next capture session)")
                } else {
                    format!("Bitrate set to {mbps} Mbps")
                }
            }
            StatusEvent::MonitorChanged {
                name,
                width,
                height,
                deferred,
            } => {
                if self.is_zh {
                    let note = if *deferred { "（下次捕获时生效）" } else { "" };
                    format!("目标显示器：{name} ({width}x{height}){note}")
                } else {
                    let note = if *deferred {
                        " (applies on next capture session)"
                    } else {
                        ""
                    };
                    format!("Target monitor: {name} ({width}x{height}){note}")
                }
            }
            StatusEvent::ThemeChanged(mode) => {
                let label = self.theme_label(*mode);
                if self.is_zh {
                    format!("主题已切换为：{label}")
                } else {
                    format!("Theme set to: {label}")
                }
            }
            StatusEvent::OutputDirChanged(dir) => {
                if self.is_zh {
                    format!("保存目录已设为：{}", dir.display())
                } else {
                    format!("Output folder set to: {}", dir.display())
                }
            }
            StatusEvent::OutputDirPrepareFailed(err) => {
                if self.is_zh {
                    format!("无法准备保存目录：{err}")
                } else {
                    format!("Failed to prepare output folder: {err}")
                }
            }
            StatusEvent::HotkeyChanged { slot, binding } => {
                let key = binding.display_label();
                if self.is_zh {
                    format!("{} 快捷键已设为 {key}", self.hotkey_slot_label(*slot))
                } else {
                    format!("{} hotkey set to {key}", slot.label())
                }
            }
            StatusEvent::HotkeysReset => {
                if self.is_zh {
                    "快捷键已恢复默认".into()
                } else {
                    "Hotkeys reset to defaults".into()
                }
            }
            StatusEvent::HotkeyPressPrompt(slot) => self.press_hotkey_status(*slot),
            StatusEvent::HotkeyCancelled => self.hotkey_cancelled.to_string(),
            StatusEvent::ClipMissingRefreshed => self.clip_missing_refreshed.to_string(),
            StatusEvent::CaptureSessionStartFailed(err) => {
                if self.is_zh {
                    format!("无法启动捕获会话：{err}")
                } else {
                    format!("Failed to start capture session: {err}")
                }
            }
            StatusEvent::EncoderError(err) => {
                if self.is_zh {
                    format!("编码器错误：{err}")
                } else {
                    format!("Encoder error: {err}")
                }
            }
            StatusEvent::SettingsSaveFailed(err) => {
                if self.is_zh {
                    format!("保存设置失败：{err}")
                } else {
                    format!("Failed to save settings: {err}")
                }
            }
            StatusEvent::RawWarning(msg) => msg.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn en_and_zh_strings_are_distinct_and_formatted() {
        let en = Strings::for_language(Language::English);
        let zh = Strings::for_language(Language::SimplifiedChinese);

        assert_eq!(en.settings, "Settings");
        assert_eq!(zh.settings, "设置");
        assert_eq!(en.section_video, "Video");
        assert_eq!(zh.section_video, "视频");
        assert_eq!(en.section_appearance, "Appearance");
        assert_eq!(zh.section_appearance, "外观");
        assert_eq!(en.theme, "Theme");
        assert_eq!(zh.theme, "主题");
        assert_eq!(en.language, "Language");
        assert_eq!(zh.language, "界面语言");
        assert_eq!(en.theme_label(ThemeMode::System), "System");
        assert_eq!(zh.theme_label(ThemeMode::System), "跟随系统");
        assert_eq!(en.clip_kind_label(ClipKind::Replay), "REPLAY");
        assert_eq!(zh.clip_kind_label(ClipKind::Replay), "回放");
        assert_eq!(en.banner_saved_title(ClipKind::Replay), "Replay saved");
        assert_eq!(en.banner_saved_title(ClipKind::Recording), "Recording saved");
        assert_eq!(zh.banner_saved_title(ClipKind::Replay), "回放已保存");
        assert_eq!(zh.banner_saved_title(ClipKind::Recording), "录制已保存");
        assert_eq!(en.banner_recording_started, "Recording started");
        assert_eq!(zh.banner_recording_started, "录制已开始");
        assert_eq!(
            en.banner_recording_started_subtitle("Alt+F9"),
            "Press Alt+F9 to stop"
        );
        assert_eq!(
            zh.banner_recording_started_subtitle("Alt+F9"),
            "按 Alt+F9 停止录制"
        );
        assert_eq!(en.instant_replay, "Instant Replay");
        assert_eq!(zh.instant_replay, "即时回放");
        assert_eq!(en.record_tile_desc, "Start recording screen");
        assert_eq!(zh.record_tile_desc, "开始录制屏幕");
        assert_eq!(en.replay_tile_desc(30), "Save last 30 seconds");
        assert_eq!(zh.replay_tile_desc(30), "保存最近 30 秒");
        assert!(zh.save_replay_bar(12.0, "Alt+F10").contains("保存回放"));
        assert_eq!(en.about_github_desc, zh.about_github_desc);
        assert_eq!(en.about_version, "Version");
        assert_eq!(zh.about_version, "版本");
        assert_eq!((WORDMARK_FLUENT, WORDMARK_CAST), ("Fluent", "Cast"));
        assert!(zh.press_hotkey_status(HotkeySlot::OpenApp).contains("显示 / 隐藏窗口"));
        assert_eq!(en.encoder_label(None), "Detecting...");
        assert_eq!(zh.encoder_label(None), "检测中...");
        assert_eq!(
            en.format_status(&StatusEvent::RecordingStarted),
            "Recording started (crash-safe MPEG-TS → MP4 on stop)"
        );
        assert_eq!(
            zh.format_status(&StatusEvent::RecordingStarted),
            "正在录制（MPEG-TS 防崩溃，停止时自动封装为 MP4）"
        );
        assert!(en
            .format_status(&StatusEvent::FpsChanged {
                fps: 60,
                deferred: true,
            })
            .contains("next capture session"));
        assert!(zh
            .format_status(&StatusEvent::FpsChanged {
                fps: 60,
                deferred: true,
            })
            .contains("下次捕获时生效"));
        assert!(zh
            .format_status(&StatusEvent::SaveBannerChanged(false))
            .contains("已关闭"));
        let alt_z = HotkeyBinding::new(true, false, false, 0x5A);
        assert!(en.hotkey_in_use_by_other_app(&[alt_z]).contains("Alt+Z"));
        assert!(zh
            .hotkey_in_use_by_other_app(&[alt_z])
            .contains("其他应用占用"));
        assert!(en
            .hotkey_in_app_conflict(alt_z, HotkeySlot::OpenApp)
            .contains("Open / Hide App"));
        assert!(zh
            .hotkey_in_app_conflict(alt_z, HotkeySlot::OpenApp)
            .contains("显示 / 隐藏窗口"));
        assert_eq!(en.hotkey_dont_remind_me, "Don't remind me");
        assert_eq!(zh.hotkey_dont_remind_me, "不再提醒");
    }
}
