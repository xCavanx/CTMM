//! App settings (per user). Same file and keys as the Python version.

use crate::util::IS_WINDOWS;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub game_dir: String,
    pub wine_command: String,
    pub wine_prefix: String,
    pub server_command: String,
    pub game_command: String,
    pub keep_configs: bool,
    pub confirm_uninstall: bool,
    pub play_delay_seconds: i64,
    pub play_wait_seconds: i64,
    pub server_in_terminal: bool,
    pub terminal: String,
    pub spt_version: String,
    pub ui_scale: i64,
    pub confirm_installs: bool,
    pub autosave_profile: bool,
    /// Look for a newer CTMM release on start (GitHub-built programs only).
    pub check_app_updates: bool,
    pub geometry: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            game_dir: String::new(),
            wine_command: "wine".into(),
            wine_prefix: String::new(),
            server_command: String::new(),
            game_command: String::new(),
            keep_configs: true,
            confirm_uninstall: true,
            play_delay_seconds: 5,
            play_wait_seconds: 90,
            server_in_terminal: true,
            terminal: String::new(),
            spt_version: String::new(),
            ui_scale: 100,
            confirm_installs: true,
            autosave_profile: true,
            check_app_updates: true,
            geometry: String::new(),
        }
    }
}

pub fn config_dir() -> PathBuf {
    if IS_WINDOWS {
        let base = std::env::var_os("APPDATA").map(PathBuf::from)
            .or_else(dirs::config_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("CTMM")
    } else {
        let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("ctmm")
    }
}

/// Where versions up to 2.0 kept their settings.
fn old_config_dir() -> PathBuf {
    let new = config_dir();
    let parent = new.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    parent.join(if IS_WINDOWS { "CavanSPTModManager" } else { "cavan-spt-mod-manager" })
}

/// The settings file's content: the current one, else the one from before the rename.
fn read_settings() -> Option<String> {
    std::fs::read_to_string(AppConfig::path()).ok()
        .or_else(|| std::fs::read_to_string(old_config_dir().join("settings.json")).ok())
}

impl AppConfig {
    pub fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    pub fn load() -> Self {
        read_settings()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        // keep keys we don't know about (e.g. written by an older/newer version)
        let mut v: serde_json::Value = read_settings()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(serde_json::json!({}));
        if let (Some(obj), Ok(serde_json::Value::Object(mine))) = (v.as_object_mut(), serde_json::to_value(self)) {
            for (k, val) in mine {
                obj.insert(k, val);
            }
        }
        let _ = crate::util::write_json_atomic(&Self::path(), &v);
    }
}
