use crate::activity::Activity;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::Path,
    process::Output,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveSession {
    #[serde(default)]
    pub session_id: String,
    pub activity: Activity,
    pub started_at: u64,
    pub ends_at: u64,
}

pub fn new_session_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);

    format!(
        "{}-{}-{}",
        std::process::id(),
        nanos,
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

/// An app enforcement closed during a session, remembered so the user can
/// be offered to reopen it when the session ends. `path` may be unavailable
/// for protected processes; such entries can be listed but not relaunched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedApp {
    pub name: String,
    pub path: Option<String>,
    pub title: Option<String>,
}

/// Grace period between the graceful close request and the force kill,
/// and how many seconds before the kill the UI starts warning.
pub(crate) const CLOSE_GRACE_SECS: u64 = 5;
pub(crate) const CLOSE_WARNING_SECS: u64 = 5;

pub type PendingProcesses = HashMap<(u32, i64), PendingClose>;

#[derive(Debug, Clone)]
pub struct PendingClose {
    pub requested_at: Instant,
    pub name: String,
    pub path: Option<String>,
    pub title: Option<String>,
    pub kill_sent: bool,
}

/// One read-only script that checks every given process identity and
/// emits the ones confirmed gone (no such process, or the pid now belongs
/// to a different instance) as JSON. `with_guard` prepends the session
/// guard for in-session use; teardown after the session ended uses
/// identity checks only.
#[cfg(windows)]
fn exit_check_script(identities: &[(u32, i64)], with_guard: bool) -> String {
    #[derive(Serialize)]
    struct Check {
        id: u32,
        created_at: i64,
    }
    let checks: Vec<Check> = identities
        .iter()
        .map(|(id, created_at)| Check {
            id: *id,
            created_at: *created_at,
        })
        .collect();
    let checks_json = serde_json::to_string(&checks).unwrap_or_else(|_| "[]".to_string());
    let guard = if with_guard { SESSION_GUARD } else { "" };
    format!(
        "{guard}\n$ChecksJson = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}')); $checks = @((ConvertFrom-Json -InputObject $ChecksJson)); $gone = @(); foreach ($c in $checks) {{ try {{ $p = Get-Process -Id $c.id -ErrorAction Stop; if ($p.StartTime.ToFileTimeUtc() -ne $c.created_at) {{ $gone += $c }} }} catch {{ $gone += $c }} }}; ConvertTo-Json -InputObject @($gone) -Compress",
        base64_encode(checks_json.as_bytes())
    )
}

/// Confirm exits for the given pending identities in one runner pass:
/// gone instances are removed from `pending` and recorded in `closed`;
/// instances still alive stay pending and are not recorded. Returns how
/// many exits were confirmed.
#[cfg(windows)]
pub fn confirm_pending_exits(
    pending: &mut PendingProcesses,
    closed_apps: &mut Vec<ClosedApp>,
    identities: &[(u32, i64)],
    with_guard: bool,
    runner: &mut dyn PowerShellRunner,
) -> Result<usize, RunnerError> {
    if identities.is_empty() {
        return Ok(0);
    }
    #[derive(Deserialize)]
    struct Gone {
        id: u32,
        created_at: i64,
    }
    let script = exit_check_script(identities, with_guard);
    let output = runner.run(&script)?;
    if !output.status.success() {
        return Err(RunnerError::Failed(
            "PowerShell could not confirm process exits.".to_string(),
        ));
    }
    let gone: Vec<Gone> = serde_json::from_slice(&output.stdout).map_err(|_| {
        RunnerError::Failed("PowerShell returned an invalid exit check.".to_string())
    })?;
    let mut confirmed = 0;
    for entry in gone {
        if let Some(close) = pending.remove(&(entry.id, entry.created_at)) {
            record_closed_app(
                closed_apps,
                ClosedApp {
                    name: close.name,
                    path: close.path,
                    title: close.title,
                },
            );
            confirmed += 1;
        }
    }
    Ok(confirmed)
}

pub(crate) fn record_closed_app(closed: &mut Vec<ClosedApp>, app: ClosedApp) {
    let key = |app: &ClosedApp| {
        app.path
            .clone()
            .unwrap_or_else(|| app.name.clone())
            .to_lowercase()
    };
    let app_key = key(&app);
    if !closed.iter().any(|existing| key(existing) == app_key) {
        closed.push(app);
    }
}

#[derive(Debug)]
pub enum ReadActiveSessionError {
    Invalid(String),
    Io(String),
}

impl std::fmt::Display for ReadActiveSessionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(error) => write!(formatter, "Active session data is invalid: {error}"),
            Self::Io(error) => write!(formatter, "Failed to read active session: {error}"),
        }
    }
}

pub fn read_active_session(path: &Path) -> Result<Option<ActiveSession>, ReadActiveSessionError> {
    match fs::read_to_string(path) {
        Ok(contents) => serde_json::from_str(&contents)
            .map(Some)
            .map_err(|error| ReadActiveSessionError::Invalid(error.to_string())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(ReadActiveSessionError::Io(error.to_string())),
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

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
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

fn normalized_allowed_apps(allowed_apps: &[String]) -> Vec<String> {
    allowed_apps
        .iter()
        .map(|entry| {
            let trimmed = entry.trim().to_lowercase();
            if trimmed.ends_with(".exe") {
                trimmed
            } else {
                format!("{trimmed}.exe")
            }
        })
        .collect()
}

fn encoded_allowed_apps(allowed_apps: &[String]) -> String {
    let allowed_json = serde_json::to_string(&normalized_allowed_apps(allowed_apps))
        .unwrap_or_else(|_| "[]".to_string());
    base64_encode(allowed_json.as_bytes())
}

const MAX_ENFORCEMENT_SCRIPT_LENGTH: usize = 28_000;

// Only visible desktop applications are managed. Services and background
// processes are deliberately excluded because they cannot receive WM_CLOSE.
// StartTime identifies a specific process instance so a recycled PID is never
// mistaken for the process that was classified.
/// Browsers that carry the website session and have supported Focus
/// Guard website enforcement (Chrome and Edge only). When an activity
/// allows websites, exempting the browser from app enforcement lets the
/// user actually open it. This does not guarantee destinations are
/// restricted: that also requires the extension to be installed,
/// connected, and applied to the profile in use.
pub(crate) const BROWSER_CARRIER_EXEMPTIONS: &[&str] = &["chrome.exe", "msedge.exe"];

const LIST_SCRIPT: &str = r#"
      [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
      $allowed = @((ConvertFrom-Json -InputObject $AllowedJson) | ForEach-Object { ([string]$_).ToLowerInvariant() })
      $exempt = @((ConvertFrom-Json -InputObject $ExemptJson) | ForEach-Object { ([string]$_).ToLowerInvariant() })
      $protected = @('explorer.exe','prodblock.exe','zanshin.exe','taskmgr.exe','powershell.exe','pwsh.exe','conhost.exe','windowsterminal.exe','sihost.exe','startmenuexperiencehost.exe','shellexperiencehost.exe','searchhost.exe','textinputhost.exe','lockapp.exe','dwm.exe','winlogon.exe','csrss.exe','services.exe','lsass.exe','smss.exe','system','registry')
      $items = Get-Process | Where-Object { $_.MainWindowHandle -ne 0 -and $_.Id -ne $PID } | ForEach-Object {
        try {
          $created = [long]$_.StartTime.ToFileTimeUtc()
          try { $path = $_.Path } catch { $path = $null }
          try { $title = $_.MainWindowTitle } catch { $title = $null }
          $name = ($_.ProcessName + '.exe').ToLowerInvariant()
          $trustedBrowser = $false
          if ($name -in $exempt -and $path) {
            try {
              $signature = Get-AuthenticodeSignature -LiteralPath $path
              $publisher = $signature.SignerCertificate.Subject
              if ($signature.Status -eq 'Valid') {
                $trustedBrowser = (
                  ($name -eq 'chrome.exe' -and $publisher -like '*CN=Google LLC*') -or
                  ($name -eq 'msedge.exe' -and $publisher -like '*CN=Microsoft Corporation*')
                )
              }
            } catch { }
          }
          [pscustomobject]@{ id = [int]$_.Id; created_at = $created; name = $name; path = $path; title = $title; trusted_browser = $trustedBrowser }
        } catch { }
      } | Where-Object { $_ -and $_.name -notin $allowed -and $_.name -notin $protected -and -not $_.trusted_browser }
      ConvertTo-Json -InputObject @($items) -Compress
    "#;

pub fn scan_script_with_exemptions(allowed_apps: &[String], exempt_browsers: bool) -> String {
    let exempt_json = if exempt_browsers {
        serde_json::to_string(BROWSER_CARRIER_EXEMPTIONS).unwrap_or_else(|_| "[]".to_string())
    } else {
        "[]".to_string()
    };
    format!(
        "$AllowedJson = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}')); $ExemptJson = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}')); {}",
        encoded_allowed_apps(allowed_apps),
        base64_encode(exempt_json.as_bytes()),
        LIST_SCRIPT
    )
}

pub fn policy_fits_enforcement_transport_with_exemptions(
    allowed_apps: &[String],
    exempt_browsers: bool,
) -> bool {
    scan_script_with_exemptions(allowed_apps, exempt_browsers).len()
        <= MAX_ENFORCEMENT_SCRIPT_LENGTH
}

// Every close/kill helper re-validates the persisted session before acting so
// an ended, expired, or superseded session cannot still close or kill an app.
// Exit code 0 means an action may proceed; 10 means the session is no longer
// the one that authorized this pass.
#[cfg(windows)]
const SESSION_GUARD: &str = r#"
$ErrorActionPreference = 'Stop'
try {
  $activeSession = (Get-Content -Raw -LiteralPath $env:ZANSHIN_SESSION_FILE) | ConvertFrom-Json
  if ($activeSession.session_id -ne $env:ZANSHIN_SESSION_ID) { exit 10 }
  if ([DateTimeOffset]::UtcNow.ToUnixTimeSeconds() -ge [long]$activeSession.ends_at) { exit 10 }
} catch { exit 10 }
"#;

// CloseMainWindow() refuses to act when the main window is disabled by a
// modal dialog. In that case post WM_CLOSE to an enabled visible top-level
// window owned by the process (typically the active modal dialog), falling
// back to any visible top-level window for that process.
#[cfg(windows)]
const WINDOW_CLOSE_FALLBACK: &str = r#"
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class ZanshinWindow {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumWindowsProc callback, IntPtr lParam);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hWnd);
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr hWnd);
    [DllImport("user32.dll", SetLastError = true)] static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
    public static bool RequestClose(uint pid) {
        IntPtr enabled = IntPtr.Zero;
        IntPtr visible = IntPtr.Zero;
        EnumWindows(delegate(IntPtr hWnd, IntPtr lParam) {
            uint owner;
            GetWindowThreadProcessId(hWnd, out owner);
            if (owner != pid || !IsWindowVisible(hWnd)) return true;
            if (IsWindowEnabled(hWnd)) {
                enabled = hWnd;
                return false;
            }
            if (visible == IntPtr.Zero) visible = hWnd;
            return true;
        }, IntPtr.Zero);
        IntPtr target = enabled != IntPtr.Zero ? enabled : visible;
        if (target == IntPtr.Zero) return false;
        return PostMessage(target, 0x0010, IntPtr.Zero, IntPtr.Zero);
    }
}
'@
"#;

#[cfg(windows)]
pub(crate) const ENFORCEMENT_TIMEOUT: Duration = Duration::from_secs(15);

pub enum RunnerError {
    SessionInactive,
    Failed(String),
}

pub enum EnforcementOutcome {
    Completed,
    SessionInactive,
}

pub trait PowerShellRunner {
    fn run(&mut self, script: &str) -> Result<Output, RunnerError>;
}

#[cfg(windows)]
pub(crate) fn wait_with_output_timeout(
    mut child: std::process::Child,
    timeout: Duration,
) -> Option<Output> {
    let stdout = child.stdout.take()?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(stdout);
        let mut buffer = Vec::new();
        let _ = std::io::Read::read_to_end(&mut reader, &mut buffer);
        let _ = sender.send(buffer);
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let remaining = deadline.saturating_duration_since(Instant::now());
    let stdout = receiver.recv_timeout(remaining).ok()?;
    Some(Output {
        status,
        stdout,
        stderr: Vec::new(),
    })
}

#[cfg(windows)]
pub fn enforce_allowed_apps(
    allowed_apps: &[String],
    exempt_browsers: bool,
    pending: &mut PendingProcesses,
    closed_apps: &mut Vec<ClosedApp>,
    on_pending_change: &mut dyn FnMut(&PendingProcesses),
    runner: &mut dyn PowerShellRunner,
) -> Result<EnforcementOutcome, String> {
    use std::collections::HashSet;

    #[derive(Deserialize)]
    struct ProcessInfo {
        id: u32,
        created_at: i64,
        name: String,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        title: Option<String>,
    }

    let script = scan_script_with_exemptions(allowed_apps, exempt_browsers);
    let output = match runner.run(&script) {
        Ok(output) => output,
        Err(RunnerError::SessionInactive) => return Ok(EnforcementOutcome::SessionInactive),
        Err(RunnerError::Failed(message)) => return Err(message),
    };
    if !output.status.success() {
        return Err("PowerShell could not scan running apps.".to_string());
    }
    let processes: Vec<ProcessInfo> = serde_json::from_slice(&output.stdout)
        .map_err(|_| "PowerShell returned an invalid app scan.".to_string())?;

    let current: HashSet<(u32, i64)> = processes
        .iter()
        .map(|process| (process.id, process.created_at))
        .collect();

    // Processes that vanished from the visible scan may have exited, or
    // may merely have lost their main window. Confirm exits for all of
    // them in one script pass; only confirmed instances are recorded.
    let stale: Vec<(u32, i64)> = pending
        .keys()
        .filter(|identity| !current.contains(*identity))
        .copied()
        .collect();
    match confirm_pending_exits(pending, closed_apps, &stale, true, runner) {
        Ok(0) => {}
        Ok(_) => on_pending_change(pending),
        Err(RunnerError::SessionInactive) => {
            return Ok(EnforcementOutcome::SessionInactive);
        }
        Err(RunnerError::Failed(message)) => return Err(message),
    }

    for process in processes {
        let identity = (process.id, process.created_at);
        let mut changed = false;
        match pending.entry(identity) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                let close_script = format!(
                    "{guard}\ntry {{ $p = Get-Process -Id {pid} -ErrorAction Stop; if ($p.MainWindowHandle -eq 0) {{ exit 1 }}; if ($p.StartTime.ToFileTimeUtc() -ne {created}) {{ exit 1 }}; if ($p.CloseMainWindow()) {{ exit 0 }}; $p.Refresh(); if ($p.HasExited -or $p.MainWindowHandle -eq 0) {{ exit 1 }}; {fallback}\nif ([ZanshinWindow]::RequestClose({pid})) {{ exit 0 }}; exit 1 }} catch {{ exit 1 }}",
                    guard = SESSION_GUARD,
                    fallback = WINDOW_CLOSE_FALLBACK,
                    pid = process.id,
                    created = process.created_at
                );
                match runner.run(&close_script) {
                    Ok(output) if output.status.success() => {
                        // A successful close request only starts the grace
                        // period; the recovery record is written once the
                        // process exit is confirmed above.
                        entry.insert(PendingClose {
                            requested_at: Instant::now(),
                            name: process.name.clone(),
                            path: process.path.clone(),
                            title: process
                                .title
                                .clone()
                                .filter(|title| !title.trim().is_empty()),
                            kill_sent: false,
                        });
                        changed = true;
                    }
                    Err(RunnerError::SessionInactive) => {
                        return Ok(EnforcementOutcome::SessionInactive);
                    }
                    Err(RunnerError::Failed(message)) => return Err(message),
                    Ok(_) => {}
                }
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                let due = !entry.get().kill_sent
                    && entry.get().requested_at.elapsed() >= Duration::from_secs(CLOSE_GRACE_SECS);
                if due {
                    // The same process instance is still a visible, disallowed
                    // desktop app after its grace period. PID and creation time
                    // are numeric and never interpolated from user input. The
                    // entry stays pending until the exit check confirms closure.
                    // Exit codes: 0 = terminated, 2 = skipped (instance
                    // replaced or no main window right now), anything
                    // else = failed. Only a completed kill marks
                    // kill_sent; skipped/failed attempts stay eligible
                    // for later enforcement passes.
                    let kill_script = format!(
                        "{guard}\ntry {{ $p = Get-Process -Id {pid} -ErrorAction Stop; if ($p.StartTime.ToFileTimeUtc() -ne {created}) {{ exit 2 }}; if ($p.MainWindowHandle -eq 0) {{ exit 2 }}; Stop-Process -Id {pid} -Force -ErrorAction Stop; exit 0 }} catch {{ exit 1 }}",
                        guard = SESSION_GUARD,
                        pid = process.id,
                        created = process.created_at
                    );
                    match runner.run(&kill_script) {
                        Ok(output) if output.status.code() == Some(0) => {
                            entry.get_mut().kill_sent = true;
                            changed = true;
                        }
                        Ok(_) => {}
                        Err(RunnerError::SessionInactive) => {
                            return Ok(EnforcementOutcome::SessionInactive);
                        }
                        Err(RunnerError::Failed(message)) => return Err(message),
                    }
                }
            }
        }
        if changed {
            on_pending_change(pending);
        }
    }

    Ok(EnforcementOutcome::Completed)
}

#[cfg(not(windows))]
pub fn enforce_allowed_apps(
    _allowed_apps: &[String],
    _exempt_browsers: bool,
    _pending: &mut PendingProcesses,
    _closed_apps: &mut Vec<ClosedApp>,
    _on_pending_change: &mut dyn FnMut(&PendingProcesses),
    _runner: &mut dyn PowerShellRunner,
) -> Result<EnforcementOutcome, String> {
    Ok(EnforcementOutcome::Completed)
}

#[cfg(test)]
mod tests {
    use super::{
        policy_fits_enforcement_transport_with_exemptions, read_active_session, record_closed_app,
        scan_script_with_exemptions, write_active_session, ActiveSession, ClosedApp,
        ReadActiveSessionError,
    };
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
            session_id: "session-1".into(),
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
        assert_eq!(restored.session_id, "session-1");
        assert_eq!(restored.activity.id, 9);
        assert_eq!(restored.started_at, 100);
        assert_eq!(restored.ends_at, 3700);

        write_active_session(&path, None).unwrap();
        assert!(read_active_session(&path).unwrap().is_none());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn distinguishes_invalid_session_data_from_io_errors() {
        let path = temp_file();
        fs::write(&path, b"not json").unwrap();
        assert!(matches!(
            read_active_session(&path),
            Err(ReadActiveSessionError::Invalid(_))
        ));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn rejects_policies_too_large_for_the_command_line() {
        let small = vec!["zed.exe".to_string()];
        assert!(policy_fits_enforcement_transport_with_exemptions(
            &small, false
        ));
        assert!(policy_fits_enforcement_transport_with_exemptions(
            &small, true
        ));

        let oversized = vec!["a".repeat(40_000)];
        assert!(!policy_fits_enforcement_transport_with_exemptions(
            &oversized, false
        ));
    }

    #[test]
    fn browser_exemption_only_applies_when_requested() {
        let allowed = vec!["zed.exe".to_string()];

        let without = scan_script_with_exemptions(&allowed, false);
        let decoded_without = base64_decode_for_test(&without);
        assert!(!decoded_without.contains("chrome.exe"));

        let with = scan_script_with_exemptions(&allowed, true);
        let decoded_with = base64_decode_for_test(&with);
        assert!(decoded_with.contains("chrome.exe"));
        assert!(decoded_with.contains("msedge.exe"));
        assert!(!decoded_with.contains("firefox.exe"));
        assert!(!decoded_with.contains("brave.exe"));

        // The browser list is transported as base64 JSON, but the signature
        // verification logic is part of the PowerShell script itself.
        assert!(with.contains("Get-AuthenticodeSignature"));
        assert!(with.contains("CN=Google LLC"));
        assert!(with.contains("CN=Microsoft Corporation"));
        assert!(with.contains("-and -not $_.trusted_browser"));
    }

    #[test]
    fn records_each_closed_app_once() {
        let mut closed = Vec::new();
        record_closed_app(
            &mut closed,
            ClosedApp {
                name: "zed.exe".into(),
                path: Some(r"C:\Apps\Zed.exe".into()),
                title: Some("Zed".into()),
            },
        );
        record_closed_app(
            &mut closed,
            ClosedApp {
                name: "zed.exe".into(),
                path: Some(r"c:\apps\zed.exe".into()),
                title: Some("Zed — other window".into()),
            },
        );
        record_closed_app(
            &mut closed,
            ClosedApp {
                name: "spotify.exe".into(),
                path: None,
                title: None,
            },
        );
        assert_eq!(closed.len(), 2);
        assert_eq!(closed[0].title.as_deref(), Some("Zed"));
    }

    #[cfg(windows)]
    #[test]
    fn enforcement_records_apps_it_closes() {
        use super::{enforce_allowed_apps, PendingProcesses, PowerShellRunner, RunnerError};
        use std::collections::HashMap;
        use std::process::Output;

        struct FakeRunner {
            scans: u32,
        }
        impl PowerShellRunner for FakeRunner {
            fn run(&mut self, script: &str) -> Result<Output, RunnerError> {
                let stdout = if script.contains("CloseMainWindow") {
                    Vec::new()
                } else if script.contains("ChecksJson") {
                    br#"[{"id":123,"created_at":456}]"#.to_vec()
                } else if script.contains("Get-Process |") {
                    self.scans += 1;
                    if self.scans == 1 {
                        br#"[{"id":123,"created_at":456,"name":"zed.exe","path":"C:\\Apps\\Zed.exe","title":"Zed"}]"#
                            .to_vec()
                    } else {
                        b"[]".to_vec()
                    }
                } else {
                    // Exit-confirmation check succeeds (process gone).
                    Vec::new()
                };
                let base = std::process::Command::new("cmd")
                    .args(["/C", "exit", "0"])
                    .output()
                    .unwrap();
                Ok(Output {
                    status: base.status,
                    stdout,
                    stderr: Vec::new(),
                })
            }
        }

        let mut pending: PendingProcesses = HashMap::new();
        let mut closed = Vec::new();
        let mut runner = FakeRunner { scans: 0 };
        let mut on_change = |_pending: &PendingProcesses| {};
        // First pass only delivers the close request; nothing is recorded
        // as closed yet.
        enforce_allowed_apps(
            &[],
            false,
            &mut pending,
            &mut closed,
            &mut on_change,
            &mut runner,
        )
        .unwrap();
        assert!(closed.is_empty());
        assert_eq!(pending.len(), 1);
        // Second pass: the process is gone from the scan and the exit
        // check confirms it, so the recovery record is written now.
        enforce_allowed_apps(
            &[],
            false,
            &mut pending,
            &mut closed,
            &mut on_change,
            &mut runner,
        )
        .unwrap();
        assert_eq!(
            closed,
            vec![ClosedApp {
                name: "zed.exe".into(),
                path: Some(r"C:\Apps\Zed.exe".into()),
                title: Some("Zed".into()),
            }]
        );
    }

    fn base64_decode_for_test(script: &str) -> String {
        // The exempt list travels base64-encoded like the allowlist; decode
        // every base64-looking token and search the joined plaintext.
        fn decode(token: &str) -> Option<Vec<u8>> {
            let mut table = [255u8; 256];
            for (i, c) in b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
                .iter()
                .enumerate()
            {
                table[*c as usize] = i as u8;
            }
            let mut out = Vec::new();
            let bytes: Vec<u8> = token.bytes().collect();
            let padding = bytes.iter().rev().take_while(|b| **b == b'=').count();
            for chunk in bytes.chunks(4) {
                if chunk.len() < 4 {
                    return None;
                }
                let val = |b: u8| if b == b'=' { 0 } else { table[b as usize] } as u32;
                let n = (val(chunk[0]) << 18)
                    | (val(chunk[1]) << 12)
                    | (val(chunk[2]) << 6)
                    | val(chunk[3]);
                out.push((n >> 16) as u8);
                out.push((n >> 8) as u8);
                out.push(n as u8);
            }
            for _ in 0..padding {
                out.pop();
            }
            Some(out)
        }
        let mut plain = String::new();
        for token in
            script.split(|c: char| !c.is_ascii_alphanumeric() && c != '+' && c != '/' && c != '=')
        {
            if token.len() < 8 {
                continue;
            }
            if let Some(bytes) = decode(token) {
                plain.push_str(&String::from_utf8_lossy(&bytes));
            }
        }
        plain
    }
}
