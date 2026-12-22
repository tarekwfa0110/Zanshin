mod activity;
mod session;
use activity::{Activity, ActivityInput};

pub fn canonicalize_allowed_websites(entries: &[String]) -> Vec<String> {
    activity::canonicalize_allowed_websites(entries)
}
struct ActivityStorageLock(Mutex<()>);
struct FocusSessionLock(Mutex<()>);
struct EnforcementHealthState(Mutex<EnforcementHealth>);
#[derive(Clone, Default)]
struct RecoveryData {
    batch_id: u64,
    apps: Vec<ClosedApp>,
}
struct ClosedAppsState(Mutex<RecoveryData>);

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct ClosedAppsSnapshot {
    batch_id: u64,
    apps: Vec<ClosedApp>,
}

#[derive(Clone, serde::Serialize)]
struct ReopenOutcome {
    batch_id: u64,
    launched: usize,
    failed: Vec<ClosedApp>,
}

#[derive(Clone, Default, serde::Serialize)]
struct PendingClosure {
    name: String,
    expires_at: u64,
}
struct PendingClosuresState(Mutex<Vec<PendingClosure>>);

#[derive(Clone, Default, serde::Serialize)]
struct EnforcementHealth {
    session_id: Option<String>,
    healthy: bool,
    error: Option<String>,
}

use fs2::FileExt;
use session::{
    enforce_allowed_apps, new_session_id, read_active_session, unix_now, write_active_session,
    ActiveSession, ClosedApp, EnforcementOutcome, PowerShellRunner, ReadActiveSessionError,
    RunnerError,
};
use std::{collections::HashMap, time::Duration};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager, State};

static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn app_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let path = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data directory: {err}"))?;

    fs::create_dir_all(&path)
        .map_err(|err| format!("Failed to create app data directory: {err}"))?;

    Ok(path)
}

fn activities_file(app: &AppHandle) -> Result<PathBuf, String> {
    let path = app_data_dir(app)?.join("activities.json");

    if !path.exists() {
        write_activities_file(&path, &[])?;
    }

    Ok(path)
}

fn last_id_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app_data_dir(app)?.join("activities.last_id"))
}

fn acquire_store_lock(app: &AppHandle) -> Result<File, String> {
    let path = app_data_dir(app)?.join("activities.lock");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .map_err(|err| format!("Failed to open activity storage lock: {err}"))?;

    file.lock_exclusive()
        .map_err(|err| format!("Failed to lock activity storage: {err}"))?;

    Ok(file)
}

fn read_activities(app: &AppHandle) -> Result<Vec<Activity>, String> {
    let path = activities_file(app)?;
    let contents = fs::read_to_string(&path)
        .map_err(|err| format!("Failed to read activities.json: {err}"))?;

    serde_json::from_str(&contents)
        .map_err(|err| format!("activities.json contains invalid data: {err}"))
}

fn temporary_path(path: &Path) -> PathBuf {
    let counter = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "activities.json".to_string());

    path.with_file_name(format!(
        ".{file_name}.{}.{counter}.{nanos}.tmp",
        std::process::id()
    ))
}

pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let temporary = temporary_path(path);

    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|err| format!("Failed to create temporary file: {err}"))?;
        file.write_all(bytes)
            .map_err(|err| format!("Failed to write temporary file: {err}"))?;
        file.sync_all()
            .map_err(|err| format!("Failed to flush temporary file: {err}"))?;
        drop(file);

        fs::rename(&temporary, path)
            .map_err(|err| format!("Failed to replace {}: {err}", path.display()))
    })();

    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }

    result
}

fn write_activities_file(path: &Path, activities: &[Activity]) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(activities)
        .map_err(|err| format!("Failed to serialize activities: {err}"))?;

    write_atomically(path, &json)
}

fn write_activities(app: &AppHandle, activities: &[Activity]) -> Result<(), String> {
    let path = activities_file(app)?;
    write_activities_file(&path, activities)
}

fn read_last_id(app: &AppHandle) -> Result<i32, String> {
    let path = last_id_file(app)?;

    match fs::read_to_string(&path) {
        Ok(contents) => contents
            .trim()
            .parse::<i32>()
            .map_err(|err| format!("Invalid activity ID counter: {err}")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(err) => Err(format!("Failed to read activity ID counter: {err}")),
    }
}

fn write_last_id(app: &AppHandle, id: i32) -> Result<(), String> {
    let path = last_id_file(app)?;
    write_atomically(&path, id.to_string().as_bytes())
}

#[tauri::command]
fn get_activities(
    app: AppHandle,
    storage_lock: State<'_, ActivityStorageLock>,
) -> Result<Vec<Activity>, String> {
    let _guard = storage_lock
        .0
        .lock()
        .map_err(|_| "Activity storage is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;

    read_activities(&app)
}

#[tauri::command]
fn add_activity(
    activity: ActivityInput,
    app: AppHandle,
    storage_lock: State<'_, ActivityStorageLock>,
) -> Result<Activity, String> {
    let _guard = storage_lock
        .0
        .lock()
        .map_err(|_| "Activity storage is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;

    let mut activities = read_activities(&app)?;
    let last_id = read_last_id(&app)?;
    let max_existing = activities
        .iter()
        .map(|existing| existing.id)
        .max()
        .unwrap_or(0);
    let next_id = last_id
        .max(max_existing)
        .checked_add(1)
        .ok_or_else(|| "No more activity IDs are available.".to_string())?;

    let activity = activity.into_activity(next_id)?;
    activities.push(activity.clone());
    // Persist the counter first so a crash leaves a gap instead of reusing an ID.
    write_last_id(&app, next_id)?;
    write_activities(&app, &activities)?;

    Ok(activity)
}

#[tauri::command]
fn delete_activity(
    id: i32,
    app: AppHandle,
    storage_lock: State<'_, ActivityStorageLock>,
) -> Result<(), String> {
    let _guard = storage_lock
        .0
        .lock()
        .map_err(|_| "Activity storage is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;

    let mut activities = read_activities(&app)?;
    let original_len = activities.len();
    activities.retain(|activity| activity.id != id);

    if activities.len() == original_len {
        return Err("Activity not found.".to_string());
    }

    write_activities(&app, &activities)
}

#[tauri::command]
fn update_activity(
    id: i32,
    mut activity: Activity,
    app: AppHandle,
    storage_lock: State<'_, ActivityStorageLock>,
) -> Result<Activity, String> {
    let _guard = storage_lock
        .0
        .lock()
        .map_err(|_| "Activity storage is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;

    if activity.id != id {
        return Err("Activity ID does not match the requested activity.".to_string());
    }
    activity.validate()?;

    let mut activities = read_activities(&app)?;
    let Some(index) = activities.iter().position(|existing| existing.id == id) else {
        return Err("Activity not found.".to_string());
    };

    activities[index] = activity.clone();
    write_activities(&app, &activities)?;

    Ok(activity)
}

fn active_session_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app_data_dir(app)?.join("active_session.json"))
}

#[tauri::command]
fn get_active_session(
    app: AppHandle,
    session_lock: State<'_, FocusSessionLock>,
) -> Result<Option<ActiveSession>, String> {
    let _guard = session_lock
        .0
        .lock()
        .map_err(|_| "Session state is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;
    let path = active_session_file(&app)?;
    let session = read_active_session(&path).map_err(|error| error.to_string())?;
    if session
        .as_ref()
        .is_some_and(|active| active.ends_at <= unix_now())
    {
        write_active_session(&path, None)?;
        return Ok(None);
    }
    Ok(session)
}

#[tauri::command]
fn start_session(
    activity: Activity,
    app: AppHandle,
    storage_lock: State<'_, ActivityStorageLock>,
    session_lock: State<'_, FocusSessionLock>,
) -> Result<ActiveSession, String> {
    let _session_guard = session_lock
        .0
        .lock()
        .map_err(|_| "Session state is unavailable.".to_string())?;
    let _storage_guard = storage_lock
        .0
        .lock()
        .map_err(|_| "Activity storage is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;

    let path = active_session_file(&app)?;
    match read_active_session(&path) {
        Ok(Some(active)) if active.ends_at > unix_now() => {
            return Err("A focus session is already active.".to_string());
        }
        Ok(_) => {}
        Err(ReadActiveSessionError::Invalid(error)) => {
            eprintln!("Ignoring invalid active session file: {error}");
        }
        Err(ReadActiveSessionError::Io(error)) => return Err(error.to_string()),
    }

    let activities = read_activities(&app)?;
    let mut stored_activity = activities
        .into_iter()
        .find(|existing| existing.id == activity.id)
        .ok_or_else(|| "Activity not found.".to_string())?;
    if stored_activity != activity {
        return Err(
            "This activity changed in another window. Review the refreshed details and try again."
                .to_string(),
        );
    }
    activity::validate_allowed_app_entries(&stored_activity.allowed_apps)?;
    stored_activity.allowed_websites =
        activity::canonicalize_allowed_websites(&stored_activity.allowed_websites);

    #[cfg(windows)]
    if !session::policy_fits_enforcement_transport_with_exemptions(
        &stored_activity.allowed_apps,
        !stored_activity.allowed_websites.is_empty(),
    ) {
        return Err("Allowed apps list is too large to enforce on Windows.".to_string());
    }

    let started_at = unix_now();
    let duration = u64::from(stored_activity.duration_minutes)
        .checked_mul(60)
        .ok_or_else(|| "Session duration is too long.".to_string())?;
    let session = ActiveSession {
        session_id: new_session_id(),
        activity: stored_activity,
        started_at,
        ends_at: started_at
            .checked_add(duration)
            .ok_or_else(|| "Session end time is out of range.".to_string())?,
    };
    write_active_session(&path, Some(&session))?;
    Ok(session)
}

#[tauri::command]
fn end_session(
    session_id: String,
    app: AppHandle,
    session_lock: State<'_, FocusSessionLock>,
) -> Result<(), String> {
    let _guard = session_lock
        .0
        .lock()
        .map_err(|_| "Session state is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;
    let path = active_session_file(&app)?;

    match read_active_session(&path) {
        Ok(Some(active)) if active.session_id == session_id || active.ends_at <= unix_now() => {
            write_active_session(&path, None)
        }
        Ok(Some(_)) => Err("The active focus session has changed.".to_string()),
        Ok(None) => Ok(()),
        Err(ReadActiveSessionError::Invalid(error)) => {
            eprintln!("Clearing invalid active session file: {error}");
            write_active_session(&path, None)
        }
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
fn enforcement_supported() -> bool {
    cfg!(windows)
}

#[tauri::command]
fn get_enforcement_health(
    health: State<'_, EnforcementHealthState>,
) -> Result<EnforcementHealth, String> {
    let status = health
        .0
        .lock()
        .map(|status| status.clone())
        .map_err(|_| "Enforcement status is unavailable.".to_string())?;
    Ok(status)
}

fn set_enforcement_health(app: &AppHandle, health: EnforcementHealth) {
    let state = app.state::<EnforcementHealthState>();
    if let Ok(mut status) = state.0.lock() {
        *status = health;
    };
}

struct SessionEnforcementRunner<'a> {
    app: &'a AppHandle,
    session_id: &'a str,
}

impl PowerShellRunner for SessionEnforcementRunner<'_> {
    fn run(&mut self, script: &str) -> Result<std::process::Output, RunnerError> {
        let store_lock = acquire_store_lock(self.app).map_err(|error| {
            RunnerError::Failed(format!("Could not lock session store: {error}"))
        })?;
        let path = active_session_file(self.app).map_err(|error| {
            RunnerError::Failed(format!("Could not locate session file: {error}"))
        })?;
        let active = read_active_session(&path)
            .map_err(|error| {
                RunnerError::Failed(format!("Could not read active session: {error}"))
            })?
            .ok_or(RunnerError::SessionInactive)?;
        if active.session_id != self.session_id || active.ends_at <= unix_now() {
            return Err(RunnerError::SessionInactive);
        }

        #[cfg(windows)]
        {
            use std::{
                os::windows::process::CommandExt,
                process::{Command, Stdio},
            };
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;

            let mut command = Command::new("powershell.exe");
            command
                .args(["-NoProfile", "-NonInteractive", "-Command", script])
                .env("ZANSHIN_SESSION_FILE", &path)
                .env("ZANSHIN_SESSION_ID", self.session_id)
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());

            // Spawn while holding the store lock so that once end_session
            // returns, no helper authorized by the ended session can start.
            // The lock is released before waiting for PowerShell to finish.
            let child = command.spawn().map_err(|error| {
                RunnerError::Failed(format!("PowerShell is unavailable: {error}"))
            })?;
            drop(store_lock);
            session::wait_with_output_timeout(child, session::ENFORCEMENT_TIMEOUT)
                .ok_or_else(|| RunnerError::Failed("PowerShell enforcement timed out.".to_string()))
        }

        #[cfg(not(windows))]
        {
            let _ = (script, store_lock);
            Err(RunnerError::SessionInactive)
        }
    }
}

/// Runs read-only identity checks with no session guard, for reconciling
/// pending closures after the session has already ended.
struct ReadOnlyIdentityRunner<'a> {
    app: &'a AppHandle,
}

impl PowerShellRunner for ReadOnlyIdentityRunner<'_> {
    fn run(&mut self, script: &str) -> Result<std::process::Output, RunnerError> {
        #[cfg(windows)]
        {
            use std::{
                os::windows::process::CommandExt,
                process::{Command, Stdio},
            };
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let mut command = Command::new("powershell.exe");
            command
                .args(["-NoProfile", "-NonInteractive", "-Command", script])
                .creation_flags(CREATE_NO_WINDOW)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            let child = command.spawn().map_err(|error| {
                RunnerError::Failed(format!("PowerShell is unavailable: {error}"))
            })?;
            let _ = self.app;
            session::wait_with_output_timeout(child, session::ENFORCEMENT_TIMEOUT)
                .ok_or_else(|| RunnerError::Failed("PowerShell check timed out.".to_string()))
        }
        #[cfg(not(windows))]
        {
            let _ = (script, self.app);
            Err(RunnerError::SessionInactive)
        }
    }
}

fn reconcile_pending_exits(
    app: &AppHandle,
    pending: &mut session::PendingProcesses,
    closed: &mut Vec<ClosedApp>,
) {
    #[cfg(windows)]
    {
        let identities: Vec<(u32, i64)> = pending.keys().copied().collect();
        let mut runner = ReadOnlyIdentityRunner { app };
        let _ = session::confirm_pending_exits(pending, closed, &identities, false, &mut runner);
    }
    #[cfg(not(windows))]
    {
        let _ = (app, pending, closed);
    }
}

fn closed_apps_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app_data_dir(app)?.join("closed_apps.json"))
}

fn persist_closed_apps(app: &AppHandle, data: &RecoveryData) -> Result<(), String> {
    let path = closed_apps_file(app)?;
    if data.apps.is_empty() {
        return match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("Failed to clear closed-app list: {error}")),
        };
    }
    let snapshot = ClosedAppsSnapshot {
        batch_id: data.batch_id,
        apps: data.apps.clone(),
    };
    let bytes = serde_json::to_vec(&snapshot)
        .map_err(|error| format!("Failed to serialize closed-app list: {error}"))?;
    write_atomically(&path, &bytes)
}

/// Merge newly confirmed closures into the retained recovery list and
/// persist it. Merging (rather than replacing) means a partial publish
/// can never discard history from an earlier pass, and the list survives
/// an app restart until the UI explicitly reopens or dismisses it.
fn publish_closed_apps(app: &AppHandle, closed: &[ClosedApp]) -> Result<(), String> {
    if closed.is_empty() {
        return Ok(());
    }
    let managed = app.state::<ClosedAppsState>();
    let mut state = managed
        .0
        .lock()
        .map_err(|_| "Closed-app list is unavailable.".to_string())?;
    let before = state.apps.len();
    for entry in closed {
        session::record_closed_app(&mut state.apps, entry.clone());
    }
    if state.apps.len() == before {
        return Ok(());
    }
    state.batch_id += 1;
    // In-memory state is already updated; if persisting fails the caller
    // surfaces the error and the next publish retries the same list.
    persist_closed_apps(app, &state)
}

fn load_closed_apps(app: &AppHandle) {
    let Ok(path) = closed_apps_file(app) else {
        return;
    };
    let Ok(contents) = fs::read_to_string(&path) else {
        return;
    };
    if let Ok(snapshot) = serde_json::from_str::<ClosedAppsSnapshot>(&contents) {
        if let Ok(mut state) = app.state::<ClosedAppsState>().0.lock() {
            *state = RecoveryData {
                batch_id: snapshot.batch_id,
                apps: snapshot.apps,
            };
        }
    }
}

fn publish_pending_closures(app: &AppHandle, pending: &session::PendingProcesses) {
    let now = unix_now();
    let mut closures: Vec<PendingClosure> = pending
        .values()
        .filter_map(|close| {
            let remaining =
                session::CLOSE_GRACE_SECS.saturating_sub(close.requested_at.elapsed().as_secs());
            if remaining > session::CLOSE_WARNING_SECS {
                None
            } else {
                Some(PendingClosure {
                    name: close.name.clone(),
                    expires_at: now + remaining,
                })
            }
        })
        .collect();
    closures.sort_by_key(|close| close.expires_at);
    if let Ok(mut state) = app.state::<PendingClosuresState>().0.lock() {
        *state = closures;
    }
}

#[tauri::command]
fn get_pending_closures(
    state: State<'_, PendingClosuresState>,
) -> Result<Vec<PendingClosure>, String> {
    state
        .0
        .lock()
        .map(|pending| pending.clone())
        .map_err(|_| "Pending-closure list is unavailable.".to_string())
}

#[tauri::command]
fn get_closed_apps(state: State<'_, ClosedAppsState>) -> Result<ClosedAppsSnapshot, String> {
    state
        .0
        .lock()
        .map(|data| ClosedAppsSnapshot {
            batch_id: data.batch_id,
            apps: data.apps.clone(),
        })
        .map_err(|_| "Closed-app list is unavailable.".to_string())
}

#[tauri::command]
fn dismiss_closed_apps(
    app: AppHandle,
    state: State<'_, ClosedAppsState>,
    batch_id: u64,
) -> Result<(), String> {
    let mut guard = state
        .0
        .lock()
        .map_err(|_| "Closed-app list is unavailable.".to_string())?;
    if guard.batch_id != batch_id {
        return Err("The closed-app list changed; review the updated list.".to_string());
    }
    let dismissed = std::mem::take(&mut guard.apps);
    guard.batch_id += 1;
    if let Err(error) = persist_closed_apps(&app, &guard) {
        // Roll back so the dismissal can be retried against the same list.
        guard.apps = dismissed;
        guard.batch_id += 1;
        return Err(error);
    }
    Ok(())
}

#[tauri::command]
fn reopen_closed_apps(
    app: AppHandle,
    state: State<'_, ClosedAppsState>,
    batch_id: u64,
) -> Result<ReopenOutcome, String> {
    // Never launch apps into a live session that disallows them.
    {
        let session_lock = app.state::<FocusSessionLock>();
        let _guard = session_lock
            .0
            .lock()
            .map_err(|_| "Session state is unavailable.".to_string())?;
        let _store_lock = acquire_store_lock(&app)?;
        let path = active_session_file(&app)?;
        if let Ok(Some(active)) = read_active_session(&path) {
            if active.ends_at > unix_now() {
                return Err(
                    "A focus session is active; end it before reopening closed apps.".to_string(),
                );
            }
        }
    }
    let closed: Vec<ClosedApp> = {
        let mut guard = state
            .0
            .lock()
            .map_err(|_| "Closed-app list is unavailable.".to_string())?;
        if guard.batch_id != batch_id {
            return Err("The closed-app list changed; review the updated list.".to_string());
        }
        guard.batch_id += 1;
        std::mem::take(&mut guard.apps)
    };
    let mut launched = 0;
    let mut failed: Vec<ClosedApp> = Vec::new();
    for entry in &closed {
        let launched_ok = entry.path.as_deref().is_some_and(|path| {
            let path_buf = PathBuf::from(path);
            path_buf.is_absolute()
                && path_buf
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                && path_buf.is_file()
                && std::process::Command::new(path_buf)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .is_ok()
        });
        if launched_ok {
            launched += 1;
        } else {
            failed.push(entry.clone());
        }
    }
    // Merge failures back into whatever list is current now (the monitor
    // may have published new entries while launches were running), and
    // report the resulting batch id so the UI acts on this exact list.
    // Successfully launched apps are gone from the list, so a retry after
    // a persistence failure never relaunches them again.
    let result_batch_id = {
        let mut guard = state
            .0
            .lock()
            .map_err(|_| "Closed-app list is unavailable.".to_string())?;
        for entry in &failed {
            session::record_closed_app(&mut guard.apps, entry.clone());
        }
        persist_closed_apps(&app, &guard)?;
        guard.batch_id
    };
    Ok(ReopenOutcome {
        batch_id: result_batch_id,
        launched,
        failed,
    })
}

fn start_session_monitor(app: AppHandle) {
    std::thread::spawn(move || {
        let mut pending_processes: session::PendingProcesses = HashMap::new();
        let mut closed_this_session: Vec<ClosedApp> = Vec::new();
        let mut last_session_id: Option<String> = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));

            // Only hold the session lock while reading or updating the persisted
            // session; enforcement shells out to PowerShell and can take seconds.
            let active = {
                let state = app.state::<FocusSessionLock>();
                let Ok(_guard) = state.0.lock() else {
                    set_enforcement_health(
                        &app,
                        EnforcementHealth {
                            session_id: last_session_id.clone(),
                            healthy: false,
                            error: Some("Session state is unavailable.".to_string()),
                        },
                    );
                    continue;
                };
                let _store_lock = match acquire_store_lock(&app) {
                    Ok(lock) => lock,
                    Err(error) => {
                        set_enforcement_health(
                            &app,
                            EnforcementHealth {
                                session_id: last_session_id.clone(),
                                healthy: false,
                                error: Some(error),
                            },
                        );
                        continue;
                    }
                };
                let path = match active_session_file(&app) {
                    Ok(path) => path,
                    Err(error) => {
                        set_enforcement_health(
                            &app,
                            EnforcementHealth {
                                session_id: last_session_id.clone(),
                                healthy: false,
                                error: Some(error),
                            },
                        );
                        continue;
                    }
                };
                match read_active_session(&path) {
                    Ok(Some(active)) => {
                        if active.ends_at <= unix_now() {
                            let expired_session_id = active.session_id.clone();
                            reconcile_pending_exits(
                                &app,
                                &mut pending_processes,
                                &mut closed_this_session,
                            );
                            publish_pending_closures(&app, &HashMap::new());
                            let publish_result = publish_closed_apps(&app, &closed_this_session);
                            closed_this_session.clear();
                            pending_processes.clear();
                            last_session_id = None;
                            if let Err(error) = write_active_session(&path, None) {
                                set_enforcement_health(
                                    &app,
                                    EnforcementHealth {
                                        session_id: Some(active.session_id),
                                        healthy: false,
                                        error: Some(error),
                                    },
                                );
                            } else {
                                set_enforcement_health(&app, EnforcementHealth::default());
                            }
                            if let Err(error) = publish_result {
                                set_enforcement_health(
                                    &app,
                                    EnforcementHealth {
                                        session_id: Some(expired_session_id),
                                        healthy: false,
                                        error: Some(error),
                                    },
                                );
                            }
                            continue;
                        }
                        active
                    }
                    Ok(None) => {
                        reconcile_pending_exits(
                            &app,
                            &mut pending_processes,
                            &mut closed_this_session,
                        );
                        publish_pending_closures(&app, &HashMap::new());
                        let publish_result = publish_closed_apps(&app, &closed_this_session);
                        closed_this_session.clear();
                        pending_processes.clear();
                        last_session_id = None;
                        set_enforcement_health(&app, EnforcementHealth::default());
                        if let Err(error) = publish_result {
                            set_enforcement_health(
                                &app,
                                EnforcementHealth {
                                    session_id: None,
                                    healthy: false,
                                    error: Some(error),
                                },
                            );
                        }
                        continue;
                    }
                    Err(error) => {
                        reconcile_pending_exits(
                            &app,
                            &mut pending_processes,
                            &mut closed_this_session,
                        );
                        publish_pending_closures(&app, &HashMap::new());
                        let publish_result = publish_closed_apps(&app, &closed_this_session);
                        closed_this_session.clear();
                        pending_processes.clear();
                        let message = match publish_result {
                            Ok(()) => error.to_string(),
                            Err(publish_error) => {
                                format!("{error}; failed to save closed-app list: {publish_error}")
                            }
                        };
                        set_enforcement_health(
                            &app,
                            EnforcementHealth {
                                session_id: last_session_id.clone(),
                                healthy: false,
                                error: Some(message),
                            },
                        );
                        continue;
                    }
                }
            };

            if last_session_id.as_deref() != Some(active.session_id.as_str()) {
                reconcile_pending_exits(&app, &mut pending_processes, &mut closed_this_session);
                publish_pending_closures(&app, &HashMap::new());
                let publish_result = publish_closed_apps(&app, &closed_this_session);
                closed_this_session.clear();
                pending_processes.clear();
                last_session_id = Some(active.session_id.clone());
                set_enforcement_health(
                    &app,
                    EnforcementHealth {
                        session_id: Some(active.session_id.clone()),
                        healthy: false,
                        error: publish_result.as_ref().err().cloned(),
                    },
                );
            }

            if let Err(error) =
                activity::validate_allowed_app_entries(&active.activity.allowed_apps)
            {
                set_enforcement_health(
                    &app,
                    EnforcementHealth {
                        session_id: Some(active.session_id.clone()),
                        healthy: false,
                        error: Some(error),
                    },
                );
                continue;
            }

            let mut runner = SessionEnforcementRunner {
                app: &app,
                session_id: &active.session_id,
            };
            let mut on_pending_change = |pending: &session::PendingProcesses| {
                publish_pending_closures(&app, pending);
            };
            let outcome = enforce_allowed_apps(
                &active.activity.allowed_apps,
                // Browsers carry the website session: keep them open when
                // the activity allows websites and let Focus Guard
                // restrict destinations inside them.
                !activity::canonicalize_allowed_websites(&active.activity.allowed_websites)
                    .is_empty(),
                &mut pending_processes,
                &mut closed_this_session,
                &mut on_pending_change,
                &mut runner,
            );
            match outcome {
                Ok(EnforcementOutcome::Completed) => set_enforcement_health(
                    &app,
                    EnforcementHealth {
                        session_id: Some(active.session_id),
                        healthy: true,
                        error: None,
                    },
                ),
                Ok(EnforcementOutcome::SessionInactive) => {}
                Err(error) => set_enforcement_health(
                    &app,
                    EnforcementHealth {
                        session_id: Some(active.session_id),
                        healthy: false,
                        error: Some(error),
                    },
                ),
            }
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(ActivityStorageLock(Mutex::new(())))
        .manage(FocusSessionLock(Mutex::new(())))
        .manage(EnforcementHealthState(Mutex::new(
            EnforcementHealth::default(),
        )))
        .manage(ClosedAppsState(Mutex::new(RecoveryData::default())))
        .manage(PendingClosuresState(Mutex::new(Vec::new())))
        .setup(|app| {
            load_closed_apps(app.handle());
            start_session_monitor(app.handle().clone());
            Ok(())
        })
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            get_activities,
            add_activity,
            delete_activity,
            update_activity,
            get_active_session,
            start_session,
            end_session,
            enforcement_supported,
            get_enforcement_health,
            get_pending_closures,
            get_closed_apps,
            dismiss_closed_apps,
            reopen_closed_apps
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
