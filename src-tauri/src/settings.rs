//! Preferences window: launch at login, shortcuts and the captures folder.

use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::{autostart, clipboard, config, history, shortcuts};

const LABEL: &str = "settings";

/// Where people can support the project (Buy Me a Coffee).
const SUPPORT_URL: &str = "https://buymeacoffee.com/ivanmaeda";

/// Opens the support page in the default browser.
pub fn open_support(app: &AppHandle) {
    if let Err(err) = app.opener().open_url(SUPPORT_URL, None::<&str>) {
        log::error!("could not open the support page: {err}");
    }
}

/// Same as [`open_support`], for the "Apoiar o projeto" link in Preferences. The URL is
/// fixed here, so the window cannot open arbitrary links.
#[tauri::command]
pub fn open_support_page(app: AppHandle) {
    open_support(&app);
}

pub fn open(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return;
    }
    let result = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("settings.html".into()))
        .title("Preferências do Kadro")
        .inner_size(480.0, 740.0)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .center()
        .focused(true)
        .build();
    match result {
        Ok(window) => {
            let _ = window.set_focus();
        }
        Err(err) => log::error!("could not open preferences: {err}"),
    }
}

#[derive(Serialize)]
pub struct Settings {
    shortcut_area: String,
    shortcut_full: String,
    shortcut_gallery: String,
    shortcut_record: String,
    shortcut_text: String,
    shortcut_qr: String,
    shortcut_clipboard: String,
    shortcut_draw: String,
    history_limit: usize,
    clip_limit: usize,
    clip_days: u32,
    save_dir: String,
    autostart: bool,
    platform: &'static str,
    /// Linux on Wayland: how the shortcuts work there (portal or system commands).
    #[serde(skip_serializing_if = "Option::is_none")]
    wayland_shortcuts: Option<serde_json::Value>,
    /// The command that starts Kadro, for system shortcuts (`kadro --area`).
    command: String,
}

#[cfg(target_os = "linux")]
fn wayland_shortcuts() -> Option<serde_json::Value> {
    crate::linux::is_wayland()
        .then(|| serde_json::to_value(crate::linux::shortcuts::status()).ok())
        .flatten()
}

#[cfg(not(target_os = "linux"))]
fn wayland_shortcuts() -> Option<serde_json::Value> {
    None
}

/// `kadro` when installed as a package, otherwise the full path (an AppImage).
fn command() -> String {
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        return appimage.to_string_lossy().into_owned();
    }
    match std::env::current_exe() {
        Ok(exe) if exe.starts_with("/usr/bin") || exe.starts_with("/usr/local/bin") => exe
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "kadro".into()),
        Ok(exe) => exe.display().to_string(),
        Err(_) => "kadro".into(),
    }
}

#[tauri::command]
pub fn get_settings(app: AppHandle) -> Settings {
    let save_dir = config::save_dir(&app).unwrap_or_else(|_| config::default_save_dir());
    Settings {
        shortcut_area: shortcuts::current(&app, shortcuts::Kind::Area),
        shortcut_full: shortcuts::current(&app, shortcuts::Kind::Full),
        shortcut_gallery: shortcuts::current(&app, shortcuts::Kind::Gallery),
        shortcut_record: shortcuts::current(&app, shortcuts::Kind::Record),
        shortcut_text: shortcuts::current(&app, shortcuts::Kind::Text),
        shortcut_qr: shortcuts::current(&app, shortcuts::Kind::Qr),
        shortcut_clipboard: shortcuts::current(&app, shortcuts::Kind::Clipboard),
        shortcut_draw: shortcuts::current(&app, shortcuts::Kind::Draw),
        history_limit: history::limit(&app),
        clip_limit: clipboard::limit(&app),
        clip_days: clipboard::days(&app),
        save_dir: save_dir.display().to_string(),
        autostart: autostart::enabled(&app),
        platform: std::env::consts::OS,
        wayland_shortcuts: wayland_shortcuts(),
        command: command(),
    }
}

/// Saves a shortcut; `accelerator: null` restores the default. Returns the saved value.
#[tauri::command]
pub fn set_shortcut(
    app: AppHandle,
    kind: shortcuts::Kind,
    accelerator: Option<String>,
) -> Result<String, String> {
    shortcuts::set(&app, kind, accelerator)
}

/// Pauses (`true`) or resumes (`false`) the global shortcuts while one is being recorded.
#[tauri::command]
pub fn pause_shortcuts(app: AppHandle, paused: bool) {
    if paused {
        shortcuts::unregister_all(&app);
    } else {
        shortcuts::unregister_all(&app);
        shortcuts::register_all(&app);
    }
}

/// Opens a folder picker; returns the new folder, or `None` if cancelled.
#[tauri::command]
pub async fn choose_save_dir(app: AppHandle) -> Result<Option<String>, String> {
    let current = config::save_dir(&app).unwrap_or_else(|_| config::default_save_dir());
    let mut dialog = app
        .dialog()
        .file()
        .set_title("Escolha a pasta onde as capturas serão salvas")
        .set_directory(current);
    if let Some(window) = app.get_webview_window(LABEL) {
        dialog = dialog.set_parent(&window);
    }
    let Some(path) = dialog
        .blocking_pick_folder()
        .and_then(|p| p.as_path().map(|p| p.to_path_buf()))
    else {
        return Ok(None);
    };
    config::set_save_dir(&app, path.clone())?;
    Ok(Some(path.display().to_string()))
}
