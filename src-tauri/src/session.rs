use crate::activity::Activity;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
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
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, bytes)
        .map_err(|error| format!("Failed to write active session: {error}"))?;
    fs::rename(&temporary, path)
        .map_err(|error| format!("Failed to persist active session: {error}"))
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(windows)]
pub fn enforce_allowed_apps(allowed_apps: &[String], pending: &mut HashMap<u32, Instant>) {
    use std::process::Command;

    #[derive(Deserialize)]
    struct ProcessInfo {
        id: u32,
        name: String,
    }

    // Only visible desktop applications are managed. Services and background
    // processes are deliberately excluded because they cannot receive WM_CLOSE.
    const LIST_SCRIPT: &str = r#"
      param([string]$AllowedJson)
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

    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", LIST_SCRIPT, &allowed_json])
        .output();

    let Ok(output) = output else { return };
    if !output.status.success() { return; }
    let processes: Vec<ProcessInfo> = match serde_json::from_slice(&output.stdout) {
        Ok(processes) => processes,
        Err(_) => return,
    };

    let current_ids: std::collections::HashSet<u32> =
        processes.iter().map(|process| process.id).collect();
    pending.retain(|pid, _| current_ids.contains(pid));

    for process in processes {
        if let std::collections::hash_map::Entry::Vacant(entry) = pending.entry(process.id) {
            let close_script = format!(
                "try {{ $p = Get-Process -Id {}; if ($p.MainWindowHandle -ne 0) {{ [void]$p.CloseMainWindow() }} }} catch {{ }}",
                process.id
            );
            let _ = Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &close_script])
                .output();
            entry.insert(Instant::now());
        } else if pending
            .get(&process.id)
            .is_some_and(|requested_at| requested_at.elapsed() >= Duration::from_secs(30))
        {
            // The process is still a visible, disallowed desktop app after its
            // 30-second grace period. PID is numeric and never shell-interpolated
            // from user input.
            let kill_script = format!(
                "try {{ Stop-Process -Id {} -Force -ErrorAction Stop }} catch {{ }}",
                process.id
            );
            let _ = Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &kill_script])
                .output();
            pending.remove(&process.id);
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
    use std::{env, fs, time::{SystemTime, UNIX_EPOCH}};

    fn temp_file() -> std::path::PathBuf {
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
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
