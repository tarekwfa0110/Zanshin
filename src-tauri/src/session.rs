use crate::activity::Activity;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::Path,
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
    /// Unix timestamp when the user paused the session. While set, the
    /// remaining time is frozen at `ends_at - paused_at` and enforcement is
    /// suspended.
    #[serde(default)]
    pub paused_at: Option<u64>,
    /// Optional end of a timed break; the session resumes automatically
    /// once this timestamp passes.
    #[serde(default)]
    pub paused_until: Option<u64>,
}

impl ActiveSession {
    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    /// True when the running session has reached its end time. Paused
    /// sessions never expire until they are resumed.
    pub fn is_expired_at(&self, now: u64) -> bool {
        !self.is_paused() && self.ends_at <= now
    }

    pub fn remaining_secs(&self, now: u64) -> u64 {
        self.ends_at.saturating_sub(self.paused_at.unwrap_or(now))
    }

    /// Resume a paused session at `now`, shifting the end time by the time
    /// spent paused so the frozen remaining time is preserved. Timed breaks
    /// only extend the session through their scheduled end, so a delayed
    /// resume does not silently lengthen the break.
    pub fn resume_at(&mut self, now: u64) {
        if let Some(paused_at) = self.paused_at.take() {
            let resumed_at = self.paused_until.map_or(now, |until| now.min(until));
            let paused_for = resumed_at.saturating_sub(paused_at);
            self.ends_at = self.ends_at.saturating_add(paused_for);
        }
        self.paused_until = None;
    }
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

/// Best-effort snapshot of a closed app's window placement so it can be
/// restored when the user reopens the app after the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WindowPlacement {
    pub show_cmd: u32,
    pub flags: u32,
    pub min_x: i32,
    pub min_y: i32,
    pub max_x: i32,
    pub max_y: i32,
    pub normal_left: i32,
    pub normal_top: i32,
    pub normal_right: i32,
    pub normal_bottom: i32,
    pub work_left: i32,
    pub work_top: i32,
    pub work_right: i32,
    pub work_bottom: i32,
}

/// Identifies one specific process instance (pid + creation time), so a
/// recycled pid never aliases a later process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub created_at: i64,
}

/// An app enforcement closed during a session, remembered so the user can
/// be offered to reopen it when the session ends. `path` may be unavailable
/// for protected processes; such entries can be listed but not relaunched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedApp {
    pub name: String,
    pub path: Option<String>,
    pub title: Option<String>,
    #[serde(default)]
    pub placement: Option<WindowPlacement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_identity: Option<ProcessIdentity>,
}

/// Default grace period between the graceful close request and the force
/// kill, and how many seconds before the kill the UI starts warning.
#[cfg(test)]
pub(crate) const CLOSE_GRACE_SECS: u64 = 5;
pub(crate) const CLOSE_WARNING_SECS: u64 = 5;

pub type PendingProcesses = HashMap<(u32, i64), PendingClose>;

#[derive(Debug, Clone)]
pub struct PendingClose {
    pub requested_at: Instant,
    pub name: String,
    pub path: Option<String>,
    pub title: Option<String>,
    pub placement: Option<WindowPlacement>,
    pub kill_sent: bool,
    /// Grace period captured when the close request was sent. Settings may
    /// change while the grace period is counting down; the timer already
    /// promised to the app must not move mid-countdown.
    pub grace: Duration,
}

/// A visible, windowed process as seen by the enforcement scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedApp {
    pub id: u32,
    pub created_at: i64,
    pub name: String,
    pub path: Option<String>,
    pub title: Option<String>,
    pub trusted_browser: bool,
}

/// Result of asking an app's main window to close. `requested == false`
/// means the process disappeared, no visible window was found, or the close
/// request could not be delivered; such instances are not tracked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseRequest {
    pub requested: bool,
    pub placement: Option<WindowPlacement>,
}

impl CloseRequest {
    pub fn skipped() -> Self {
        Self {
            requested: false,
            placement: None,
        }
    }
}

#[derive(Debug)]
pub enum RunnerError {
    SessionInactive,
    Failed(String),
}

pub enum EnforcementOutcome {
    Completed,
    SessionInactive,
}

/// Operations the enforcement loop needs from the platform. The desktop
/// runner re-validates the persisted focus session before every operation;
/// the teardown runner only confirms process exits without closing anything.
pub trait EnforcementRunner {
    fn scan(&mut self, exempt_browsers: bool) -> Result<Vec<ScannedApp>, RunnerError>;
    fn request_close(&mut self, id: u32, created_at: i64) -> Result<CloseRequest, RunnerError>;
    fn terminate(&mut self, id: u32, created_at: i64) -> Result<bool, RunnerError>;
    fn confirm_exits(&mut self, identities: &[(u32, i64)]) -> Result<Vec<(u32, i64)>, RunnerError>;
}

/// Direct Win32 runner with no session guard; wrap it with the session check
/// in the desktop app or use it read-only for teardown reconciliation.
#[cfg(windows)]
pub struct Win32Runner;

#[cfg(windows)]
impl EnforcementRunner for Win32Runner {
    fn scan(&mut self, exempt_browsers: bool) -> Result<Vec<ScannedApp>, RunnerError> {
        crate::win32::list_windowed_processes(exempt_browsers).map_err(RunnerError::Failed)
    }

    fn request_close(&mut self, id: u32, created_at: i64) -> Result<CloseRequest, RunnerError> {
        Ok(crate::win32::request_close(id, created_at))
    }

    fn terminate(&mut self, id: u32, created_at: i64) -> Result<bool, RunnerError> {
        Ok(crate::win32::terminate(id, created_at))
    }

    fn confirm_exits(&mut self, identities: &[(u32, i64)]) -> Result<Vec<(u32, i64)>, RunnerError> {
        Ok(crate::win32::confirm_process_exits(identities))
    }
}

#[cfg(not(windows))]
pub struct Win32Runner;

#[cfg(not(windows))]
impl EnforcementRunner for Win32Runner {
    fn scan(&mut self, _exempt_browsers: bool) -> Result<Vec<ScannedApp>, RunnerError> {
        Ok(Vec::new())
    }

    fn request_close(&mut self, _id: u32, _created_at: i64) -> Result<CloseRequest, RunnerError> {
        Ok(CloseRequest::skipped())
    }

    fn terminate(&mut self, _id: u32, _created_at: i64) -> Result<bool, RunnerError> {
        Ok(false)
    }

    fn confirm_exits(
        &mut self,
        _identities: &[(u32, i64)],
    ) -> Result<Vec<(u32, i64)>, RunnerError> {
        Ok(Vec::new())
    }
}

/// Confirm exits for the given pending identities in one runner pass:
/// gone instances are removed from `pending` and returned as they are, before
/// any executable-level deduplication, so callers can record every process
/// violation while still deduplicating the reopen list. Instances still alive
/// stay pending and are not returned.
pub fn confirm_pending_exits(
    pending: &mut PendingProcesses,
    identities: &[(u32, i64)],
    runner: &mut dyn EnforcementRunner,
) -> Result<Vec<ClosedApp>, RunnerError> {
    if identities.is_empty() {
        return Ok(Vec::new());
    }
    let gone = runner.confirm_exits(identities)?;
    let mut confirmed = Vec::new();
    for identity in gone {
        if let Some(close) = pending.remove(&identity) {
            confirmed.push(ClosedApp {
                name: close.name,
                path: close.path,
                title: close.title,
                placement: close.placement,
                process_identity: Some(ProcessIdentity {
                    pid: identity.0,
                    created_at: identity.1,
                }),
            });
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

/// Only visible desktop applications are managed. Services and background
/// processes are deliberately excluded because they cannot receive WM_CLOSE.
/// Creation time identifies a specific process instance so a recycled PID is
/// never mistaken for the process that was classified.
const PROTECTED_PROCESS_NAMES: &[&str] = &[
    "explorer.exe",
    "applicationframehost.exe",
    "prodblock.exe",
    "zanshin.exe",
    "taskmgr.exe",
    "powershell.exe",
    "pwsh.exe",
    "conhost.exe",
    "windowsterminal.exe",
    "sihost.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "searchhost.exe",
    "textinputhost.exe",
    "lockapp.exe",
    "dwm.exe",
    "winlogon.exe",
    "csrss.exe",
    "services.exe",
    "lsass.exe",
    "smss.exe",
    "system",
    "registry",
];

/// True when enforcement protects this executable name (system shell/UI
/// processes and Zanshin itself). Used both by enforcement and by candidate
/// discovery so the picker never suggests a process that cannot be blocked.
pub(crate) fn is_protected_process_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    let exe = if lower.ends_with(".exe") {
        lower
    } else {
        format!("{lower}.exe")
    };
    PROTECTED_PROCESS_NAMES.contains(&exe.as_str())
}

/// Browsers that carry the website session and have supported Focus
/// Guard website enforcement (Chrome and Edge only). When an activity
/// allows websites, exempting the browser from app enforcement lets the
/// user actually open it. This does not guarantee destinations are
/// restricted: that also requires the extension to be installed,
/// connected, and applied to the profile in use.
pub(crate) const BROWSER_CARRIER_EXEMPTIONS: &[&str] = &["chrome.exe", "msedge.exe"];

/// Publisher and signed original filename expected for each exempt browser
/// executable. Matching requires both a valid Authenticode signature from
/// that publisher and a version resource naming the browser executable, so
/// another signed binary merely renamed to `chrome.exe`/`msedge.exe` or a
/// self-signed lookalike is never exempt.
pub(crate) fn expected_browser_identity(exe_name: &str) -> Option<(&'static str, &'static str)> {
    match exe_name.to_ascii_lowercase().as_str() {
        "chrome.exe" => Some(("Google LLC", "chrome.exe")),
        "msedge.exe" => Some(("Microsoft Corporation", "msedge.exe")),
        _ => None,
    }
}

pub(crate) fn browser_identity_matches(
    exe_name: &str,
    publisher: &str,
    original_filename: Option<&str>,
) -> bool {
    let Some((expected_publisher, expected_filename)) = expected_browser_identity(exe_name) else {
        return false;
    };
    publisher.eq_ignore_ascii_case(expected_publisher)
        && original_filename
            .is_some_and(|filename| filename.eq_ignore_ascii_case(expected_filename))
}

#[cfg(windows)]
pub(crate) fn is_trusted_browser(exe_name: &str, path: &str) -> bool {
    if expected_browser_identity(exe_name).is_none() {
        return false;
    }
    // Verify the current file contents on every scan: caching by path or by
    // size/modification time could reuse a stale verdict for a replaced or
    // touched file, and caching a transient read failure would wrongly keep a
    // genuine browser untrusted.
    let exe_name = exe_name.to_ascii_lowercase();
    crate::win32::verified_file_publisher(Path::new(path)).is_some_and(|publisher| {
        let original = crate::win32::file_version_string(Path::new(path), "OriginalFilename");
        browser_identity_matches(&exe_name, &publisher, original.as_deref())
    })
}

#[cfg(not(windows))]
pub(crate) fn is_trusted_browser(_exe_name: &str, _path: &str) -> bool {
    false
}

fn filter_enforceable_processes(
    processes: Vec<ScannedApp>,
    allowed_apps: &[String],
    exempt_browsers: bool,
    extra_protected: &[String],
) -> Vec<ScannedApp> {
    use std::collections::HashSet;
    let allowed: HashSet<String> = normalized_allowed_apps(allowed_apps)
        .into_iter()
        .map(|name| name.to_lowercase())
        .collect();
    let extra_protected: HashSet<String> = extra_protected
        .iter()
        .map(|name| {
            let lower = name.trim().to_lowercase();
            if lower.ends_with(".exe") {
                lower
            } else {
                format!("{lower}.exe")
            }
        })
        .collect();
    processes
        .into_iter()
        .filter(|app| {
            let name = app.name.to_lowercase();
            !allowed.contains(&name)
                && !PROTECTED_PROCESS_NAMES.contains(&name.as_str())
                && !extra_protected.contains(&name)
                && !(exempt_browsers
                    && BROWSER_CARRIER_EXEMPTIONS.contains(&name.as_str())
                    && app.trusted_browser)
        })
        .collect()
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
pub fn enforce_allowed_apps(
    allowed_apps: &[String],
    exempt_browsers: bool,
    grace: Duration,
    extra_protected: &[String],
    pending: &mut PendingProcesses,
    closed_apps: &mut Vec<ClosedApp>,
    confirmed_exits: &mut Vec<ClosedApp>,
    on_pending_change: &mut dyn FnMut(&PendingProcesses),
    runner: &mut dyn EnforcementRunner,
) -> Result<EnforcementOutcome, String> {
    use std::collections::HashSet;

    let scanned = match runner.scan(exempt_browsers) {
        Ok(processes) => processes,
        Err(RunnerError::SessionInactive) => return Ok(EnforcementOutcome::SessionInactive),
        Err(RunnerError::Failed(message)) => return Err(message),
    };
    let processes =
        filter_enforceable_processes(scanned, allowed_apps, exempt_browsers, extra_protected);

    let current: HashSet<(u32, i64)> = processes
        .iter()
        .map(|process| (process.id, process.created_at))
        .collect();

    // Processes that vanished from the visible scan may have exited, or
    // may merely have lost their main window. Confirm exits for all of
    // them; only confirmed instances are recorded.
    let stale: Vec<(u32, i64)> = pending
        .keys()
        .filter(|identity| !current.contains(*identity))
        .copied()
        .collect();
    match confirm_pending_exits(pending, &stale, runner) {
        Ok(confirmed) if confirmed.is_empty() => {
            // Hidden but alive pending processes are still subject to the
            // grace-period kill; check them here because the visible scan
            // below never revisits them.
            let mut hidden_due: Vec<(u32, i64)> = stale
                .iter()
                .copied()
                .filter(|identity| {
                    pending.get(identity).is_some_and(|close| {
                        !close.kill_sent && close.requested_at.elapsed() >= close.grace
                    })
                })
                .collect();
            hidden_due.sort_unstable();
            for identity in hidden_due {
                match runner.terminate(identity.0, identity.1) {
                    Ok(true) => {
                        if let Some(close) = pending.get_mut(&identity) {
                            close.kill_sent = true;
                        }
                    }
                    Ok(false) => {}
                    Err(RunnerError::SessionInactive) => {
                        return Ok(EnforcementOutcome::SessionInactive);
                    }
                    Err(RunnerError::Failed(message)) => return Err(message),
                }
            }
        }
        Ok(confirmed) => {
            for app in &confirmed {
                record_closed_app(closed_apps, app.clone());
            }
            confirmed_exits.extend(confirmed);
            on_pending_change(pending);
        }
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
                match runner.request_close(process.id, process.created_at) {
                    Ok(outcome) if outcome.requested => {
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
                            placement: outcome.placement,
                            kill_sent: false,
                            grace,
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
                    && entry.get().requested_at.elapsed() >= entry.get().grace;
                if due {
                    // The same process instance is still a visible, disallowed
                    // desktop app after its grace period. The entry stays
                    // pending until the exit check confirms closure. Only a
                    // completed kill marks kill_sent; skipped/failed attempts
                    // stay eligible for later enforcement passes.
                    match runner.terminate(process.id, process.created_at) {
                        Ok(true) => {
                            entry.get_mut().kill_sent = true;
                            changed = true;
                        }
                        Ok(false) => {}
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
#[allow(clippy::too_many_arguments)]
pub fn enforce_allowed_apps(
    _allowed_apps: &[String],
    _exempt_browsers: bool,
    _grace: Duration,
    _extra_protected: &[String],
    _pending: &mut PendingProcesses,
    _closed_apps: &mut Vec<ClosedApp>,
    _confirmed_exits: &mut Vec<ClosedApp>,
    _on_pending_change: &mut dyn FnMut(&PendingProcesses),
    _runner: &mut dyn EnforcementRunner,
) -> Result<EnforcementOutcome, String> {
    Ok(EnforcementOutcome::Completed)
}

#[cfg(test)]
mod tests {
    use super::{
        browser_identity_matches, confirm_pending_exits, enforce_allowed_apps,
        expected_browser_identity, filter_enforceable_processes, is_trusted_browser,
        read_active_session, record_closed_app, write_active_session, ActiveSession, CloseRequest,
        ClosedApp, EnforcementRunner, PendingProcesses, RunnerError, ScannedApp, WindowPlacement,
        CLOSE_GRACE_SECS,
    };
    use crate::activity::Activity;
    use std::{
        collections::HashMap,
        env, fs,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    fn temp_file() -> std::path::PathBuf {
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        env::temp_dir().join(format!("zanshin-session-{id}.json"))
    }

    fn scanned_app(id: u32, name: &str, trusted_browser: bool) -> ScannedApp {
        ScannedApp {
            id,
            created_at: 456,
            name: name.to_string(),
            path: Some(format!(r"C:\Apps\{name}")),
            title: Some("Window".into()),
            trusted_browser,
        }
    }

    struct FakeRunner {
        scans: Vec<Vec<ScannedApp>>,
        confirm_gone: bool,
        close_requested: bool,
        terminate_succeeds: bool,
        terminated: Vec<(u32, i64)>,
        exit_checks: Vec<Vec<(u32, i64)>>,
    }

    impl FakeRunner {
        fn new(scans: Vec<Vec<ScannedApp>>) -> Self {
            Self {
                scans,
                confirm_gone: true,
                close_requested: true,
                terminate_succeeds: true,
                terminated: Vec::new(),
                exit_checks: Vec::new(),
            }
        }
    }

    impl EnforcementRunner for FakeRunner {
        fn scan(&mut self, _exempt_browsers: bool) -> Result<Vec<ScannedApp>, RunnerError> {
            if self.scans.is_empty() {
                Ok(Vec::new())
            } else {
                Ok(self.scans.remove(0))
            }
        }

        fn request_close(
            &mut self,
            _id: u32,
            _created_at: i64,
        ) -> Result<CloseRequest, RunnerError> {
            Ok(CloseRequest {
                requested: self.close_requested,
                placement: None,
            })
        }

        fn terminate(&mut self, id: u32, created_at: i64) -> Result<bool, RunnerError> {
            self.terminated.push((id, created_at));
            Ok(self.terminate_succeeds)
        }

        fn confirm_exits(
            &mut self,
            identities: &[(u32, i64)],
        ) -> Result<Vec<(u32, i64)>, RunnerError> {
            let gone = if self.confirm_gone {
                identities.to_vec()
            } else {
                Vec::new()
            };
            self.exit_checks.push(gone.clone());
            Ok(gone)
        }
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
            paused_at: None,
            paused_until: None,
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
            Err(super::ReadActiveSessionError::Invalid(_))
        ));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn browser_publisher_mapping_is_exact() {
        assert_eq!(
            expected_browser_identity("chrome.exe"),
            Some(("Google LLC", "chrome.exe"))
        );
        assert_eq!(
            expected_browser_identity("msedge.exe"),
            Some(("Microsoft Corporation", "msedge.exe"))
        );
        assert_eq!(
            expected_browser_identity("CHROME.EXE"),
            Some(("Google LLC", "chrome.exe"))
        );
        assert_eq!(expected_browser_identity("firefox.exe"), None);
        assert_eq!(expected_browser_identity("brave.exe"), None);
        assert!(!is_trusted_browser("firefox.exe", r"C:\Apps\firefox.exe"));
        assert!(!is_trusted_browser("chrome.exe", ""));

        assert!(browser_identity_matches(
            "msedge.exe",
            "Microsoft Corporation",
            Some("msedge.exe")
        ));
        assert!(browser_identity_matches(
            "CHROME.EXE",
            "Google LLC",
            Some("chrome.exe")
        ));
        // A different Microsoft-signed binary renamed to msedge.exe must not
        // be exempt, and neither should a binary with no version metadata.
        assert!(!browser_identity_matches(
            "msedge.exe",
            "Microsoft Corporation",
            Some("notepad.exe")
        ));
        assert!(!browser_identity_matches(
            "msedge.exe",
            "Microsoft Corporation",
            None
        ));
        assert!(!browser_identity_matches(
            "msedge.exe",
            "Google LLC",
            Some("msedge.exe")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn accepts_genuine_installed_edge_when_present() {
        let candidates = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ];
        let Some(path) = candidates
            .iter()
            .find(|candidate| std::path::Path::new(candidate).is_file())
        else {
            return;
        };
        assert!(is_trusted_browser("msedge.exe", path));
        assert!(!is_trusted_browser("chrome.exe", path));
    }

    #[test]
    fn filters_enforcement_targets() {
        let processes = vec![
            scanned_app(1, "zed.exe", false),
            scanned_app(2, "chrome.exe", true),
            scanned_app(3, "msedge.exe", false),
            scanned_app(4, "firefox.exe", true),
            scanned_app(5, "explorer.exe", false),
        ];
        let allowed = vec!["zed".to_string()];

        let names = |exempt: bool| -> Vec<String> {
            filter_enforceable_processes(processes.clone(), &allowed, exempt, &[])
                .into_iter()
                .map(|app| app.name)
                .collect()
        };

        assert_eq!(names(true), vec!["msedge.exe", "firefox.exe"]);
        assert_eq!(
            names(false),
            vec!["chrome.exe", "msedge.exe", "firefox.exe"]
        );
        let with_extra = filter_enforceable_processes(
            vec![
                scanned_app(1, "zed.exe", false),
                scanned_app(2, "obs64.exe", false),
            ],
            &[],
            false,
            &["OBS64.EXE".to_string()],
        );
        assert_eq!(with_extra.len(), 1);
        assert_eq!(with_extra[0].name, "zed.exe");
    }

    #[test]
    fn pause_freezes_remaining_time_and_resume_shifts_end() {
        let mut session = ActiveSession {
            session_id: "paused".into(),
            activity: Activity {
                id: 1,
                name: "Study".into(),
                typical_time: "09:00".into(),
                duration_minutes: 60,
                allowed_apps: vec![],
                allowed_websites: vec![],
            },
            started_at: 1000,
            ends_at: 4600,
            paused_at: Some(1600),
            paused_until: Some(1900),
        };
        assert!(session.is_paused());
        assert!(!session.is_expired_at(10_000));
        assert_eq!(session.remaining_secs(1700), 3000);
        session.resume_at(1900);
        assert_eq!(session.paused_at, None);
        assert_eq!(session.paused_until, None);
        assert_eq!(session.ends_at, 4900);
        assert!(session.is_expired_at(4900));
    }

    #[test]
    fn delayed_timed_break_resume_only_extends_through_scheduled_end() {
        let mut session = ActiveSession {
            session_id: "session-break".into(),
            activity: Activity {
                id: 9,
                name: "Study".into(),
                typical_time: "09:00".into(),
                duration_minutes: 60,
                allowed_apps: vec![],
                allowed_websites: vec![],
            },
            started_at: 1000,
            ends_at: 4600,
            paused_at: Some(1600),
            paused_until: Some(1900),
        };
        session.resume_at(10_000);
        assert_eq!(session.paused_at, None);
        assert_eq!(session.paused_until, None);
        assert_eq!(session.ends_at, 4900);
        assert!(session.is_expired_at(10_000));
    }

    #[test]
    fn closed_app_json_without_placement_still_deserializes() {
        let legacy = r#"{"name":"zed.exe","path":"C:\\Apps\\Zed.exe","title":"Zed"}"#;
        let parsed: ClosedApp = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.placement, None);

        let placement = WindowPlacement {
            show_cmd: 1,
            normal_left: 10,
            normal_top: 20,
            normal_right: 800,
            normal_bottom: 600,
            ..Default::default()
        };
        let record = ClosedApp {
            name: "zed.exe".into(),
            path: Some(r"C:\Apps\Zed.exe".into()),
            title: Some("Zed".into()),
            placement: Some(placement.clone()),
            process_identity: None,
        };
        let json = serde_json::to_string(&record).unwrap();
        let round_trip: ClosedApp = serde_json::from_str(&json).unwrap();
        assert_eq!(round_trip.placement, Some(placement));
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
                placement: None,
                process_identity: None,
            },
        );
        record_closed_app(
            &mut closed,
            ClosedApp {
                name: "zed.exe".into(),
                path: Some(r"c:\apps\zed.exe".into()),
                title: Some("Zed - other window".into()),
                placement: None,
                process_identity: None,
            },
        );
        record_closed_app(
            &mut closed,
            ClosedApp {
                name: "spotify.exe".into(),
                path: None,
                title: None,
                placement: None,
                process_identity: None,
            },
        );
        assert_eq!(closed.len(), 2);
        assert_eq!(closed[0].title.as_deref(), Some("Zed"));
    }

    #[test]
    fn confirm_pending_exits_returns_every_confirmed_instance() {
        let mut pending: PendingProcesses = HashMap::new();
        for identity in [(123, 456), (124, 457)] {
            pending.insert(
                identity,
                super::PendingClose {
                    requested_at: Instant::now(),
                    name: "zed.exe".into(),
                    path: Some(r"C:\Apps\Zed.exe".into()),
                    title: Some("Zed".into()),
                    placement: None,
                    kill_sent: false,
                    grace: Duration::from_secs(CLOSE_GRACE_SECS),
                },
            );
        }
        let identities = [(123, 456), (124, 457)];
        let mut runner = FakeRunner::new(Vec::new());
        runner.confirm_gone = false;
        assert!(
            confirm_pending_exits(&mut pending, &identities, &mut runner)
                .unwrap()
                .is_empty()
        );
        assert_eq!(pending.len(), 2);

        runner.confirm_gone = true;
        let confirmed = confirm_pending_exits(&mut pending, &identities, &mut runner).unwrap();
        assert!(pending.is_empty());
        assert_eq!(confirmed.len(), 2);
        let mut pids: Vec<u32> = confirmed
            .iter()
            .filter_map(|app| app.process_identity.map(|identity| identity.pid))
            .collect();
        pids.sort_unstable();
        assert_eq!(pids, vec![123, 124]);
    }

    #[cfg(windows)]
    #[test]
    fn enforcement_records_apps_it_closes() {
        let app = scanned_app(123, "zed.exe", false);
        let mut runner = FakeRunner::new(vec![vec![app], Vec::new()]);
        let mut pending: PendingProcesses = HashMap::new();
        let mut closed = Vec::new();
        let mut confirmed = Vec::new();
        let mut on_change = |_pending: &PendingProcesses| {};

        // First pass only delivers the close request; nothing is recorded
        // as closed yet.
        enforce_allowed_apps(
            &[],
            false,
            Duration::from_secs(CLOSE_GRACE_SECS),
            &[],
            &mut pending,
            &mut closed,
            &mut confirmed,
            &mut on_change,
            &mut runner,
        )
        .unwrap();
        assert!(closed.is_empty());
        assert!(confirmed.is_empty());
        assert_eq!(pending.len(), 1);

        // Second pass: the process is gone from the scan and the exit
        // check confirms it, so the recovery record is written now.
        enforce_allowed_apps(
            &[],
            false,
            Duration::from_secs(CLOSE_GRACE_SECS),
            &[],
            &mut pending,
            &mut closed,
            &mut confirmed,
            &mut on_change,
            &mut runner,
        )
        .unwrap();
        assert_eq!(confirmed.len(), 1);
        assert_eq!(
            closed,
            vec![ClosedApp {
                name: "zed.exe".into(),
                path: Some(r"C:\Apps\zed.exe".into()),
                title: Some("Window".into()),
                placement: None,
                process_identity: Some(super::ProcessIdentity {
                    pid: 123,
                    created_at: 456,
                }),
            }]
        );
    }

    #[cfg(windows)]
    #[test]
    fn enforcement_terminates_after_grace_period() {
        let app = scanned_app(123, "zed.exe", false);
        let mut runner = FakeRunner::new(vec![vec![app.clone()], vec![app.clone()]]);
        let mut pending: PendingProcesses = HashMap::new();
        let mut closed = Vec::new();
        let mut confirmed = Vec::new();
        let mut on_change = |_pending: &PendingProcesses| {};

        enforce_allowed_apps(
            &[],
            false,
            Duration::from_secs(CLOSE_GRACE_SECS),
            &[],
            &mut pending,
            &mut closed,
            &mut confirmed,
            &mut on_change,
            &mut runner,
        )
        .unwrap();
        assert_eq!(pending.len(), 1);
        assert!(runner.terminated.is_empty());

        pending.get_mut(&(123, 456)).unwrap().requested_at =
            Instant::now() - Duration::from_secs(CLOSE_GRACE_SECS + 1);
        enforce_allowed_apps(
            &[],
            false,
            Duration::from_secs(CLOSE_GRACE_SECS),
            &[],
            &mut pending,
            &mut closed,
            &mut confirmed,
            &mut on_change,
            &mut runner,
        )
        .unwrap();
        assert_eq!(runner.terminated, vec![(123, 456)]);
        assert!(pending.get(&(123, 456)).unwrap().kill_sent);
    }
}
