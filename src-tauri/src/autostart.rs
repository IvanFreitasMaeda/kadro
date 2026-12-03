//! Launch at login (macOS LaunchAgent, Windows "Run" registry key, Linux
//! ~/.config/autostart; for an AppImage it points at the AppImage file).
//!
//! Kadro starts with no window, only the tray icon, so launching at login is silent.
//! It is turned on once, on the first launch; after that the system's own state is
//! the truth, so turning it off in Preferences (or in the system settings) sticks.
//!
//! The Microsoft Store build can't use the "Run" key (MSIX keeps registry writes
//! private to the package), so it uses the startup task its manifest declares.

use tauri::{plugin::TauriPlugin, AppHandle, Manager, Wry};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

use crate::config::{self, ConfigState};

pub fn plugin() -> TauriPlugin<Wry> {
    // LaunchAgent needs no Automation permission, unlike the AppleScript launcher.
    tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None)
}

/// Turns launch at login on the first time Kadro runs.
pub fn init(app: &AppHandle) {
    let state = app.state::<ConfigState>();
    let mut config = state.0.lock().unwrap();
    if config.autostart_initialized {
        return;
    }
    if let Err(err) = set(app, true) {
        log::error!("could not enable launch at login: {err}");
        return;
    }
    config.autostart_initialized = true;
    let _ = config::store(app, &config);
}

pub fn enabled(app: &AppHandle) -> bool {
    #[cfg(all(target_os = "windows", feature = "store"))]
    {
        let _ = app;
        startup_task::enabled()
    }
    #[cfg(not(all(target_os = "windows", feature = "store")))]
    app.autolaunch().is_enabled().unwrap_or(false)
}

fn set(app: &AppHandle, enabled: bool) -> Result<(), String> {
    #[cfg(all(target_os = "windows", feature = "store"))]
    {
        let _ = app;
        startup_task::set(enabled)
    }
    #[cfg(not(all(target_os = "windows", feature = "store")))]
    {
        let launcher = app.autolaunch();
        let result = if enabled {
            launcher.enable()
        } else {
            launcher.disable()
        };
        result.map_err(|e| e.to_string())
    }
}

/// Turns launch at login on or off; returns the resulting state.
#[tauri::command]
pub fn set_autostart(app: AppHandle, enabled: bool) -> Result<bool, String> {
    set(&app, enabled).map_err(|e| format!("não foi possível alterar o início automático: {e}"))?;
    {
        let state = app.state::<ConfigState>();
        let mut config = state.0.lock().unwrap();
        if !config.autostart_initialized {
            config.autostart_initialized = true;
            let _ = config::store(&app, &config);
        }
    }
    Ok(self::enabled(&app))
}

/// The `windows.startupTask` of packaging/msstore/AppxManifest.xml.
#[cfg(all(target_os = "windows", feature = "store"))]
mod startup_task {
    use std::sync::Once;

    use windows::{
        core::HSTRING,
        ApplicationModel::{StartupTask, StartupTaskState},
        Win32::System::Com::CoIncrementMTAUsage,
    };

    /// Same id as `TaskId` in the manifest.
    const TASK_ID: &str = "KadroStartup";

    fn task() -> windows::core::Result<StartupTask> {
        static MTA: Once = Once::new();
        MTA.call_once(|| unsafe {
            let _ = CoIncrementMTAUsage();
        });
        StartupTask::GetAsync(&HSTRING::from(TASK_ID))?.join()
    }

    pub fn enabled() -> bool {
        task()
            .and_then(|t| t.State())
            .is_ok_and(|s| s == StartupTaskState::Enabled || s == StartupTaskState::EnabledByPolicy)
    }

    pub fn set(enabled: bool) -> Result<(), String> {
        let task = task().map_err(|e| e.to_string())?;
        if !enabled {
            return task.Disable().map_err(|e| e.to_string());
        }
        match task.RequestEnableAsync().and_then(|op| op.join()) {
            Ok(StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy) => Ok(()),
            // Turned off in Settings > Apps > Startup (or by policy): only the user
            // can turn it back on there.
            Ok(_) => Err("ative o Kadro em Configurações > Apps > Inicialização do Windows".into()),
            Err(e) => Err(e.to_string()),
        }
    }
}
