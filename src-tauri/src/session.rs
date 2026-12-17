use crate::activity::Activity;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveSession {
    pub activity: Activity,
    pub started_at: u64,
    pub ends_at: u64,
}

pub fn read_active_session(path: &Path) -> Result<Option<ActiveSession>, String> {
    match fs::read_to_string(path) {
        Ok(contents) => serde_json::from_str(&contents)
            .map(Some)
            .map_err(|error| format!("Active session data is invalid: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Failed to read active session: {error}")),
    }
}

pub fn write_active_session(path: &Path, session: Option<&ActiveSession>) -> Result<(), String> {
    let Some(session) = session else {
        return match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("Failed to clear active session: {error}")),
        };
    };

    let bytes = serde_json::to_vec_pretty(session)
        .map_err(|error| format!("Failed to serialize active session: {error}"))?;
    crate::write_atomically(path, &bytes)
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let a = chunk[0] as usize;
        let b = chunk.get(1).copied().unwrap_or(0) as usize;
        let c = chunk.get(2).copied().unwrap_or(0) as usize;
        output.push(TABLE[a >> 2] as char);
        output.push(TABLE[((a & 0x03) << 4) | (b >> 4)] as char);
        output.push(if chunk.len() > 1 {
            TABLE[((b & 0x0f) << 2) | (c >> 6)] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[c & 0x3f] as char
        } else {
            '='
        });
    }
    output
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(windows)]
pub fn enforce_allowed_apps(allowed_apps: &[String], pending: &mut HashMap<u32, Instant>) {
    use std::{collections::hash_map::Entry, os::windows::process::CommandExt, process::Command};

    // Keep the spawned PowerShell helpers from flashing console windows in
    // release builds, where the app itself has no console.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    #[derive(Deserialize)]
    struct ProcessInfo {
        id: u32,
        name: String,
    }

    // Only visible desktop applications are managed. Services and background
    // processes are deliberately excluded because they cannot receive WM_CLOSE.
    const LIST_SCRIPT: &str = r#"
      $allowed = @((ConvertFrom-Json -InputObject $AllowedJson) | ForEach-Object { ([string]$_).ToLowerInvariant() })
      $protected = @('explorer.exe','prodblock.exe','zanshin.exe','taskmgr.exe','powershell.exe','pwsh.exe','conhost.exe','windowsterminal.exe','sihost.exe','startmenuexperiencehost.exe','shellexperiencehost.exe','searchhost.exe','textinputhost.exe','lockapp.exe','dwm.exe','winlogon.exe','csrss.exe','services.exe','lsass.exe','smss.exe','system','registry')
      $items = Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.Id -ne $PID } | ForEach-Object {
        [pscustomobject]@{ id = [int]$_.Id; name = ($_.ProcessName + '.exe').ToLowerInvariant() }
      } | Where-Object { $_.name -notin $allowed -and $_.name -notin $protected }
      ConvertTo-Json -InputObject @($items) -Compress
    "#;

    let allowed_json = serde_json::to_string(
        &allowed_apps
            .iter()
            .map(|entry| {
                let trimmed = entry.trim().to_lowercase();
                if trimmed.to_lowercase().ends_with(".exe") {
                    trimmed
                } else {
                    format!("{trimmed}.exe")
                }
            })
            .collect::<Vec<_>>(),
    )
    .unwrap_or_else(|_| "[]".to_string());

    let encoded_allowed = base64_encode(allowed_json.as_bytes());
    let script = format!(
        "$AllowedJson = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}')); {}",
        encoded_allowed, LIST_SCRIPT
    );
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let Ok(output) = output else { return };
    if !output.status.success() {
        return;
    }
    let processes: Vec<ProcessInfo> = match serde_json::from_slice(&output.stdout) {
        Ok(processes) => processes,
        Err(_) => return,
    };

    let current_ids: std::collections::HashSet<u32> =
        processes.iter().map(|process| process.id).collect();
    pending.retain(|pid, _| current_ids.contains(pid));

    for process in processes {
        match pending.entry(process.id) {
            Entry::Vacant(entry) => {
                let close_script = format!(
                    "try {{ $p = Get-Process -Id {}; if ($p.MainWindowHandle -ne 0) {{ [void]$p.CloseMainWindow() }} }} catch {{ }}",
                    process.id
                );
                let _ = Command::new("powershell.exe")
                    .args(["-NoProfile", "-NonInteractive", "-Command", &close_script])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output();
                entry.insert(Instant::now());
            }
            Entry::Occupied(entry) => {
                if entry.get().elapsed() >= Duration::from_secs(30) {
                    // The process is still a visible, disallowed desktop app
                    // after its 30-second grace period. PID is numeric and
                    // never shell-interpolated from user input.
                    let kill_script = format!(
                        "try {{ Stop-Process -Id {} -Force -ErrorAction Stop }} catch {{ }}",
                        process.id
                    );
                    let _ = Command::new("powershell.exe")
                        .args(["-NoProfile", "-NonInteractive", "-Command", &kill_script])
                        .creation_flags(CREATE_NO_WINDOW)
                        .output();
                    entry.remove();
                }
            }
        }
        let _ = &process.name;
    }
}

#[cfg(not(windows))]
pub fn enforce_allowed_apps(_allowed_apps: &[String], _pending: &mut HashMap<u32, Instant>) {}

#[cfg(test)]
mod tests {
    use super::{read_active_session, write_active_session, ActiveSession};
    use crate::activity::Activity;
    use std::{
        env, fs,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temp_file() -> std::path::PathBuf {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        env::temp_dir().join(format!("zanshin-session-{id}.json"))
    }

    #[test]
    fn persists_and_restores_session_snapshot() {
        let path = temp_file();
        let session = ActiveSession {
            activity: Activity {
                id: 9,
                name: "Study".into(),
                typical_time: "09:00".into(),
                duration_minutes: 60,
                allowed_apps: vec!["zed.exe".into()],
                allowed_websites: vec![],
            },
            started_at: 100,
            ends_at: 3700,
        };

        write_active_session(&path, Some(&session)).unwrap();
        let restored = read_active_session(&path).unwrap().unwrap();
        assert_eq!(restored.activity.id, 9);
        assert_eq!(restored.started_at, 100);
        assert_eq!(restored.ends_at, 3700);

        write_active_session(&path, None).unwrap();
        assert!(read_active_session(&path).unwrap().is_none());
        let _ = fs::remove_file(path);
    }
}
