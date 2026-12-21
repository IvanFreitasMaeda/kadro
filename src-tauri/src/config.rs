//! User settings, stored as JSON in the app config directory.

use std::{fs, path::PathBuf, sync::Mutex};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Folder where captures are saved. `None` means the default (Pictures/Kadro).
    pub save_dir: Option<PathBuf>,
    /// Global shortcut for an area capture. `None` means the default.
    pub shortcut_area: Option<String>,
    /// Global shortcut for a full-screen capture. `None` means the default.
    pub shortcut_full: Option<String>,
    /// Global shortcut for the history gallery. `None` means the default.
    pub shortcut_gallery: Option<String>,
    /// Global shortcut that starts and stops a recording. `None` means the default.
    pub shortcut_record: Option<String>,
    /// Global shortcut that copies the text in an area (OCR). `None` means the default.
    pub shortcut_text: Option<String>,
    /// Global shortcut that reads a QR code in an area. `None` means the default.
    pub shortcut_qr: Option<String>,
    /// Global shortcut for the clipboard history. `None` means the default.
    pub shortcut_clipboard: Option<String>,
    /// Global shortcut that turns drawing on the screen on and off while recording.
    /// `None` means the default.
    pub shortcut_draw: Option<String>,
    /// How many clipboard items are kept (pinned ones aside); 0 turns it off.
    /// `None` means the default.
    pub clip_limit: Option<usize>,
    /// Clipboard items older than this many days are dropped; 0 keeps them.
    /// `None` means the default.
    pub clip_days: Option<u32>,
    /// MP4 or GIF, as picked in the last recording.
    pub record_format: Option<crate::record::Format>,
    /// Records the microphone with MP4 videos, as picked in the last recording.
    pub record_mic: bool,
    /// Microphone picked in Preferences (its system id); `None` follows the system's
    /// default input.
    pub record_mic_device: Option<String>,
    /// How many recent captures the gallery keeps; 0 turns the history off.
    /// `None` means the default.
    pub history_limit: Option<usize>,
    /// Kadro version of the last launch, to spot the first launch after an update.
    pub last_version: Option<String>,
    /// Set once launch at login was turned on by default (or changed by hand), so it
    /// is never forced back on after the user turns it off.
    pub autostart_initialized: bool,
    /// Linux on Wayland: the screen cast portal's token for the screen shared last
    /// time, so recording doesn't ask which screen every time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screencast_token: Option<String>,
}

pub struct ConfigState(pub Mutex<Config>);

fn config_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("config.json"))
}

pub fn load(app: &AppHandle) -> Config {
    config_path(app)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn store(app: &AppHandle, config: &Config) -> Result<(), String> {
    let path = config_path(app).ok_or("pasta de configuração indisponível")?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| e.to_string())
}

pub fn default_save_dir() -> PathBuf {
    dirs::picture_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Kadro")
}

/// The folder captures are saved to, created if missing.
pub fn save_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .state::<ConfigState>()
        .0
        .lock()
        .unwrap()
        .save_dir
        .clone()
        .unwrap_or_else(default_save_dir);
    fs::create_dir_all(&dir)
        .map_err(|e| format!("não foi possível criar {}: {e}", dir.display()))?;
    Ok(dir)
}

pub fn set_save_dir(app: &AppHandle, dir: PathBuf) -> Result<(), String> {
    let state = app.state::<ConfigState>();
    let mut config = state.0.lock().unwrap();
    config.save_dir = Some(dir);
    store(app, &config)
}
