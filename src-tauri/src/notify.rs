//! Desktop notifications sent from the Rust side so they also fire while the
//! main window is hidden in the tray.

use tauri::AppHandle;

const APP_USER_MODEL_ID: &str = "com.tarek.prodblock";

/// Uses Zanshin's own AppUserModelID even in dev builds. The Tauri plugin
/// omits the ID under `target/debug`/`target/release`, which makes Windows
/// attribute those toasts to "Windows PowerShell" instead of Zanshin.
#[cfg(windows)]
pub fn notify(_app: &AppHandle, title: &str, body: &str) {
    if let Err(error) = notify_rust::Notification::new()
        .app_id(APP_USER_MODEL_ID)
        .summary(title)
        .body(body)
        .show()
    {
        eprintln!("Could not show notification: {error}");
    }
}

#[cfg(windows)]
pub fn set_app_user_model_id() {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    let wide: Vec<u16> = APP_USER_MODEL_ID.encode_utf16().chain(Some(0)).collect();
    // SAFETY: wide is a null-terminated UTF-16 string.
    let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(PCWSTR(wide.as_ptr())) };
}

#[cfg(not(windows))]
pub fn notify(app: &AppHandle, title: &str, body: &str) {
    use tauri_plugin_notification::NotificationExt;

    if let Err(error) = app.notification().builder().title(title).body(body).show() {
        eprintln!("Could not show notification: {error}");
    }
}
