//! Persistent JSON settings model (`AppSettings`, `ThemeMode`, `Language`).
//! Atomically loads and saves capture parameters, audio source, target monitor,
//! theme mode, UI language (auto-detected from Windows display language on first
//! launch), output folder, and custom hotkeys at
//! `%APPDATA%\Fluent Cast\config\settings.json`, with sanitization and safe
//! fallback defaults for partial or invalid files.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use windows_sys::Win32::Globalization::{
    GetUserDefaultLocaleName, GetUserPreferredUILanguages, MUI_LANGUAGE_NAME,
};

use crate::engine::audio::AudioSource;
use crate::engine::encoder::HardwareEncoder;
use crate::engine::hotkeys::HotkeyConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeMode {
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    English,
    SimplifiedChinese,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::English, Self::SimplifiedChinese];

    pub fn native_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::SimplifiedChinese => "简体中文",
        }
    }

    pub fn from_locale_tag(tag: &str) -> Self {
        let norm = tag.trim().to_ascii_lowercase().replace('_', "-");
        if norm == "zh"
            || norm == "zh-cn"
            || norm == "zh-sg"
            || norm.starts_with("zh-hans")
            || norm.starts_with("zh-cn-")
            || norm.starts_with("zh-sg-")
        {
            Self::SimplifiedChinese
        } else {
            Self::English
        }
    }

    pub fn detect_system() -> Self {
        unsafe {
            let mut num_langs: u32 = 0;
            let mut buf_len: u32 = 0;
            if GetUserPreferredUILanguages(
                MUI_LANGUAGE_NAME,
                &mut num_langs,
                std::ptr::null_mut(),
                &mut buf_len,
            ) != 0
                && buf_len > 0
            {
                let mut buf = vec![0u16; buf_len as usize];
                if GetUserPreferredUILanguages(
                    MUI_LANGUAGE_NAME,
                    &mut num_langs,
                    buf.as_mut_ptr(),
                    &mut buf_len,
                ) != 0
                {
                    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                    if end > 0 {
                        let first = String::from_utf16_lossy(&buf[..end]);
                        return Self::from_locale_tag(&first);
                    }
                }
            }

            // Fallback to user default locale name (LOCALE_NAME_MAX_LENGTH = 85).
            let mut locale_buf = [0u16; 85];
            let len = GetUserDefaultLocaleName(locale_buf.as_mut_ptr(), locale_buf.len() as i32);
            if len > 1 {
                let end = locale_buf
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or((len - 1) as usize);
                let locale = String::from_utf16_lossy(&locale_buf[..end]);
                return Self::from_locale_tag(&locale);
            }
        }
        Self::English
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub replay_duration_secs: u64,
    pub audio_source: AudioSource,
    pub monitor_index: usize,
    pub monitor_name: Option<String>,
    pub theme_mode: ThemeMode,
    pub language: Language,
    pub show_save_banner: bool,
    pub suppress_hotkey_conflict_banner: bool,
    pub recent_clips_expanded: bool,
    pub output_dir: Option<PathBuf>,
    pub hotkeys: HotkeyConfig,
    pub cached_encoder: Option<HardwareEncoder>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            fps: 60,
            bitrate_mbps: 15,
            replay_duration_secs: 30,
            audio_source: AudioSource::Both,
            monitor_index: 0,
            monitor_name: None,
            theme_mode: ThemeMode::System,
            language: Language::English,
            show_save_banner: true,
            suppress_hotkey_conflict_banner: false,
            recent_clips_expanded: true,
            output_dir: None,
            hotkeys: HotkeyConfig::default(),
            cached_encoder: None,
        }
    }
}

impl AppSettings {
    /// Ensures loaded values match supported UI options.
    pub fn sanitize(&mut self) {
        if !matches!(self.fps, 30 | 60) {
            self.fps = 60;
        }
        if !matches!(self.bitrate_mbps, 8 | 15 | 25) {
            self.bitrate_mbps = 15;
        }
        if !matches!(self.replay_duration_secs, 15 | 20 | 30 | 60 | 120) {
            self.replay_duration_secs = 30;
        }
        self.hotkeys.sanitize();
    }

    pub fn settings_path() -> PathBuf {
        if let Some(proj) = ProjectDirs::from("", "", "Fluent Cast") {
            return proj.config_dir().join("settings.json");
        }
        PathBuf::from("fluent-cast-settings.json")
    }

    pub fn load() -> Self {
        Self::load_with_default_language(&Self::settings_path(), Language::detect_system())
    }

    #[cfg(test)]
    pub fn load_from_path(path: &Path) -> Self {
        Self::load_with_default_language(path, Language::detect_system())
    }

    pub fn load_with_default_language(path: &Path, default_language: Language) -> Self {
        let Ok(contents) = std::fs::read_to_string(path) else {
            return Self {
                language: default_language,
                ..Self::default()
            };
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&contents) else {
            return Self {
                language: default_language,
                ..Self::default()
            };
        };
        let has_language = value
            .as_object()
            .is_some_and(|obj| obj.contains_key("language"));
        let mut settings: Self = serde_json::from_value(value).unwrap_or_default();
        if !has_language {
            settings.language = default_language;
        }
        settings.sanitize();
        settings
    }

    pub fn save(&self) -> Result<()> {
        self.save_to_path(&Self::settings_path())
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).with_context(|| {
                    format!("Failed to create config directory {}", parent.display())
                })?;
            }
        }

        let json =
            serde_json::to_string_pretty(self).context("Failed to serialize settings JSON")?;
        let tmp_path = path.with_extension("json.tmp");
        std::fs::write(&tmp_path, &json)
            .with_context(|| format!("Failed to write temp settings {}", tmp_path.display()))?;

        if std::fs::rename(&tmp_path, path).is_err() {
            std::fs::write(path, &json)
                .with_context(|| format!("Failed to write settings {}", path.display()))?;
            let _ = std::fs::remove_file(&tmp_path);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_all_fields() {
        let dir = std::env::temp_dir().join(format!("fluent_cast_settings_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("config").join("settings.json");

        let original = AppSettings {
            fps: 30,
            bitrate_mbps: 25,
            replay_duration_secs: 120,
            audio_source: AudioSource::MicOnly,
            monitor_index: 1,
            monitor_name: Some("DELL U2723QE".into()),
            theme_mode: ThemeMode::Light,
            language: Language::SimplifiedChinese,
            show_save_banner: false,
            suppress_hotkey_conflict_banner: true,
            recent_clips_expanded: false,
            output_dir: Some(PathBuf::from(r"D:\Captures\Fluent Cast")),
            hotkeys: HotkeyConfig {
                open_app: crate::engine::hotkeys::HotkeyBinding::new(false, true, true, 0x4F),
                ..HotkeyConfig::default()
            },
            cached_encoder: Some(HardwareEncoder::Nvenc),
        };

        original.save_to_path(&path).expect("save settings");
        let loaded = AppSettings::load_from_path(&path);
        assert_eq!(loaded, original);

        // Saving again should cleanly overwrite existing file.
        let mut updated = original.clone();
        updated.audio_source = AudioSource::SystemOnly;
        updated.save_to_path(&path).expect("overwrite settings");
        assert_eq!(AppSettings::load_from_path(&path), updated);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_and_invalid_settings_fall_back_safely() {
        let dir =
            std::env::temp_dir().join(format!("fluent_cast_settings_bad_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("settings.json");

        std::fs::write(
            &path,
            r#"{ "fps": 144, "bitrate_mbps": 999, "audio_source": "SystemOnly" }"#,
        )
        .expect("write partial json");

        let loaded = AppSettings::load_with_default_language(&path, Language::English);
        assert_eq!(loaded.fps, 60); // sanitized
        assert_eq!(loaded.bitrate_mbps, 15); // sanitized
        assert_eq!(loaded.replay_duration_secs, 30); // default
        assert_eq!(loaded.audio_source, AudioSource::SystemOnly); // preserved
        assert_eq!(loaded.theme_mode, ThemeMode::System); // default
        assert_eq!(loaded.language, Language::English); // default
        assert!(loaded.show_save_banner); // default
        // Missing in older settings files -> `#[serde(default)]` keeps reminders on.
        assert!(!loaded.suppress_hotkey_conflict_banner);
        // Older files predate the toggle -> Recent Clips stays expanded as before.
        assert!(loaded.recent_clips_expanded);

        // Malformed JSON falls back to defaults.
        std::fs::write(&path, "{ not valid json").expect("write invalid json");
        assert_eq!(
            AppSettings::load_with_default_language(&path, Language::English),
            AppSettings::default()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn suppress_hotkey_conflict_banner_round_trips_and_defaults_off() {
        let dir = std::env::temp_dir().join(format!("fluent_cast_settings_hotkey_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("settings.json");

        // "Don't remind me" survives a restart.
        let mut settings = AppSettings::default();
        settings.suppress_hotkey_conflict_banner = true;
        settings.save_to_path(&path).expect("save settings");
        assert!(AppSettings::load_from_path(&path).suppress_hotkey_conflict_banner);

        // Clearing it again (Reset defaults) is persisted too.
        settings.suppress_hotkey_conflict_banner = false;
        settings.save_to_path(&path).expect("reset flag");
        assert!(!AppSettings::load_from_path(&path).suppress_hotkey_conflict_banner);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_clips_expanded_round_trips_and_defaults_expanded() {
        let dir = std::env::temp_dir().join(format!("fluent_cast_settings_clips_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("settings.json");

        // Collapsing Recent Clips survives a restart.
        let mut settings = AppSettings::default();
        settings.recent_clips_expanded = false;
        settings.save_to_path(&path).expect("save settings");
        assert!(!AppSettings::load_from_path(&path).recent_clips_expanded);

        // Expanding it again is persisted too.
        settings.recent_clips_expanded = true;
        settings.save_to_path(&path).expect("expand again");
        assert!(AppSettings::load_from_path(&path).recent_clips_expanded);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_launch_and_locale_tag_detection() {
        for tag in ["zh", "zh-CN", "zh-Hans-CN", "zh-Hans", "zh-SG", "zh_cn"] {
            assert_eq!(
                Language::from_locale_tag(tag),
                Language::SimplifiedChinese,
                "expected SimplifiedChinese for {tag}"
            );
        }
        for tag in ["zh-TW", "zh-Hant-TW", "zh-HK", "en-US", "ja-JP", ""] {
            assert_eq!(
                Language::from_locale_tag(tag),
                Language::English,
                "expected English for {tag}"
            );
        }

        let dir =
            std::env::temp_dir().join(format!("fluent_cast_first_launch_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let missing = dir.join("settings.json");

        assert_eq!(
            AppSettings::load_with_default_language(&missing, Language::SimplifiedChinese)
                .language,
            Language::SimplifiedChinese
        );
        assert_eq!(
            AppSettings::load_with_default_language(&missing, Language::English).language,
            Language::English
        );

        // Saved explicit choice always wins over system default.
        let saved = AppSettings {
            language: Language::English,
            ..AppSettings::default()
        };
        saved.save_to_path(&missing).expect("save explicit English");
        assert_eq!(
            AppSettings::load_with_default_language(&missing, Language::SimplifiedChinese)
                .language,
            Language::English
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
