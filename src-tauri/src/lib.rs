mod activity;
mod discovery;
mod session;
#[cfg(windows)]
mod win32;
use activity::{Activity, ActivityInput};

pub fn canonicalize_allowed_websites(entries: &[String]) -> Vec<String> {
    activity::canonicalize_allowed_websites(entries)
}
struct ActivityStorageLock(Mutex<()>);
struct FocusSessionLock(Mutex<()>);
struct EnforcementHealthState(Mutex<EnforcementHealth>);
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct ClosedAppsSnapshot {
    batch_id: u64,
    apps: Vec<ClosedApp>,
    #[serde(default)]
    consumed_identities: Vec<ProcessIdentity>,
}
/// Failed relaunches whose re-persist failed; retained until the recovery list
/// can be written again so they stay available for retry.
struct FailedClosedAppsRetry(Mutex<Vec<ClosedApp>>);

#[derive(Clone, serde::Serialize)]
struct ReopenOutcome {
    batch_id: u64,
    apps: Vec<ClosedApp>,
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
    ActiveSession, ClosedApp, EnforcementOutcome, EnforcementRunner, ProcessIdentity,
    ReadActiveSessionError, RunnerError, ScannedApp, Win32Runner,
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
    time::{Instant, SystemTime, UNIX_EPOCH},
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

/// Application suggestions for the activity editor: running apps, installed
/// apps from the Uninstall registry/App Paths, and Start Menu shortcuts.
/// Discovery can involve registry, COM and disk reads, so it runs off the
/// async runtime's worker threads.
#[tauri::command]
async fn get_app_candidates() -> Result<Vec<discovery::AppCandidate>, String> {
    tauri::async_runtime::spawn_blocking(discovery::app_candidates)
        .await
        .map_err(|error| format!("Could not load application suggestions: {error}"))?
}

/// Website suggestions: domains already used by activities, optional
/// read-only browser bookmarks (only when `include_bookmarks` is true), and
/// a small bundled common-domain list.
#[tauri::command]
async fn get_website_candidates(
    app: AppHandle,
    include_bookmarks: bool,
) -> Result<Vec<discovery::WebsiteCandidate>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let existing_domains = {
            let _store_lock = acquire_store_lock(&app)?;
            match read_activities(&app) {
                Ok(activities) => activities
                    .into_iter()
                    .flat_map(|activity| activity.allowed_websites)
                    .collect::<Vec<_>>(),
                Err(error) => {
                    eprintln!("Could not read activities for website suggestions: {error}");
                    Vec::new()
                }
            }
        };
        Ok(discovery::website_candidates(
            include_bookmarks,
            &existing_domains,
        ))
    })
    .await
    .map_err(|error| format!("Could not load website suggestions: {error}"))?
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

impl SessionEnforcementRunner<'_> {
    /// Re-read the persisted focus session while holding the cross-process
    /// store lock, returning the held lock so the caller keeps the guard for
    /// the whole platform operation. Once `end_session` can acquire that lock,
    /// no operation authorized by the ended session can start.
    fn lock_active_session(&self) -> Result<File, RunnerError> {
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
        Ok(store_lock)
    }
}

impl EnforcementRunner for SessionEnforcementRunner<'_> {
    fn scan(&mut self, exempt_browsers: bool) -> Result<Vec<ScannedApp>, RunnerError> {
        let _store_lock = self.lock_active_session()?;
        Win32Runner.scan(exempt_browsers)
    }

    fn request_close(
        &mut self,
        id: u32,
        created_at: i64,
    ) -> Result<session::CloseRequest, RunnerError> {
        let _store_lock = self.lock_active_session()?;
        Win32Runner.request_close(id, created_at)
    }

    fn terminate(&mut self, id: u32, created_at: i64) -> Result<bool, RunnerError> {
        let _store_lock = self.lock_active_session()?;
        Win32Runner.terminate(id, created_at)
    }

    fn confirm_exits(&mut self, identities: &[(u32, i64)]) -> Result<Vec<(u32, i64)>, RunnerError> {
        let _store_lock = self.lock_active_session()?;
        Win32Runner.confirm_exits(identities)
    }
}

fn reconcile_pending_exits(
    _app: &AppHandle,
    pending: &mut session::PendingProcesses,
    closed: &mut Vec<ClosedApp>,
) -> Result<(), String> {
    if pending.is_empty() {
        return Ok(());
    }
    let identities: Vec<(u32, i64)> = pending.keys().copied().collect();
    let mut runner = Win32Runner;
    session::confirm_pending_exits(pending, closed, &identities, &mut runner)
        .map(|_| ())
        .map_err(|error| match error {
            RunnerError::SessionInactive => "Process exit checks are unavailable.".to_string(),
            RunnerError::Failed(message) => message,
        })
}

/// Confirm exits for everything still pending at a session teardown, then
/// move the unresolved identities into the read-only retry backlog. The
/// backlog only performs identity checks (no close or kill), so an app
/// that exits after the session ended still reaches the recovery list.
fn teardown_pending(
    app: &AppHandle,
    pending: &mut session::PendingProcesses,
    closed: &mut Vec<ClosedApp>,
    backlog: &mut session::PendingProcesses,
    backlog_deadlines: &mut HashMap<(u32, i64), Instant>,
) -> Option<String> {
    let mut errors: Vec<String> = Vec::new();
    if let Err(error) = reconcile_pending_exits(app, pending, closed) {
        errors.push(format!("Could not confirm closed apps: {error}"));
    }
    let deadline = Instant::now() + RECOVERY_BACKLOG_WINDOW;
    for (identity, close) in pending.drain() {
        backlog.insert(identity, close);
        backlog_deadlines.insert(identity, deadline);
    }
    match publish_closed_apps(app, closed) {
        // Only clear the buffer once the records are durably written; on
        // failure the next pass retries the same entries.
        Ok(()) => closed.clear(),
        Err(error) => errors.push(format!("Could not save closed apps: {error}")),
    }
    if errors.is_empty() {
        None
    } else {
        Some(errors.join("; "))
    }
}

/// Retry the teardown backlog with read-only identity checks and publish
/// whatever is now confirmed gone.
fn retry_recovery_backlog(
    app: &AppHandle,
    backlog: &mut session::PendingProcesses,
    closed: &mut Vec<ClosedApp>,
) -> Option<String> {
    let mut errors: Vec<String> = Vec::new();
    if let Err(error) = reconcile_pending_exits(app, backlog, closed) {
        errors.push(format!("Could not confirm closed apps: {error}"));
    }
    match publish_closed_apps(app, closed) {
        Ok(()) => closed.clear(),
        Err(error) => errors.push(format!("Could not save closed apps: {error}")),
    }
    if errors.is_empty() {
        None
    } else {
        Some(errors.join("; "))
    }
}

fn closed_apps_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app_data_dir(app)?.join("closed_apps.json"))
}

/// Cross-process lock for the recovery list. Every read or mutation takes
/// it, so two desktop instances sharing the app-data directory cannot
/// overwrite or resurrect each other's batches.
fn acquire_recovery_lock(app: &AppHandle) -> Result<File, String> {
    let path = app_data_dir(app)?.join("closed_apps.lock");
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| format!("Failed to open closed-app lock: {error}"))?;
    file.lock_exclusive()
        .map_err(|error| format!("Failed to lock the closed-app list: {error}"))?;
    Ok(file)
}

fn read_closed_apps(app: &AppHandle) -> Result<ClosedAppsSnapshot, String> {
    let path = closed_apps_file(app)?;
    match fs::read_to_string(&path) {
        Ok(contents) => serde_json::from_str::<ClosedAppsSnapshot>(&contents)
            .map_err(|error| format!("closed_apps.json contains invalid data: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(ClosedAppsSnapshot::default())
        }
        Err(error) => Err(format!("Failed to read closed_apps.json: {error}")),
    }
}

fn persist_closed_apps(app: &AppHandle, data: &ClosedAppsSnapshot) -> Result<(), String> {
    let path = closed_apps_file(app)?;
    // Always write, even when empty: the file carries the monotonic batch
    // id, which must never reset to an earlier value after a dismissal.
    let bytes = serde_json::to_vec(data)
        .map_err(|error| format!("Failed to serialize closed-app list: {error}"))?;
    write_atomically(&path, &bytes)
}

const MAX_CONSUMED_IDENTITIES: usize = 500;

/// Remember which process instances the user already consumed (reopened or
/// dismissed) so a slower second desktop instance cannot publish a delayed
/// confirmation into a later, already-consumed batch.
fn mark_identities_consumed(data: &mut ClosedAppsSnapshot, apps: &[ClosedApp]) {
    for app in apps {
        let Some(identity) = app.process_identity else {
            continue;
        };
        if !data.consumed_identities.contains(&identity) {
            data.consumed_identities.push(identity);
        }
    }
    if data.consumed_identities.len() > MAX_CONSUMED_IDENTITIES {
        let excess = data.consumed_identities.len() - MAX_CONSUMED_IDENTITIES;
        data.consumed_identities.drain(..excess);
    }
}

fn is_identity_consumed(data: &ClosedAppsSnapshot, app: &ClosedApp) -> bool {
    app.process_identity
        .is_some_and(|identity| data.consumed_identities.contains(&identity))
}

/// Re-add failed relaunch entries retained in memory after a failed persist.
/// Caller holds the recovery lock. Failed entries are deliberately re-added
/// even though their identity is marked consumed: they never launched.
fn flush_failed_closed_apps_locked(
    app: &AppHandle,
    pending: &mut Vec<ClosedApp>,
) -> Result<(), String> {
    if pending.is_empty() {
        return Ok(());
    }
    let mut data = read_closed_apps(app)?;
    let before = data.apps.len();
    for entry in pending.iter() {
        session::record_closed_app(&mut data.apps, entry.clone());
    }
    if data.apps.len() != before {
        data.batch_id += 1;
        persist_closed_apps(app, &data)?;
    }
    pending.clear();
    Ok(())
}

/// Merge newly confirmed closures into the on-disk recovery list and
/// persist it. The disk copy is authoritative and re-read under the
/// cross-process lock, so a publish never discards entries another
/// instance wrote. The list survives an app restart until the UI
/// explicitly reopens or dismisses it.
fn publish_closed_apps(app: &AppHandle, closed: &[ClosedApp]) -> Result<(), String> {
    if closed.is_empty() {
        return Ok(());
    }
    let _recovery_lock = acquire_recovery_lock(app)?;
    let mut data = read_closed_apps(app)?;
    let before = data.apps.len();
    for entry in closed {
        if is_identity_consumed(&data, entry) {
            continue;
        }
        session::record_closed_app(&mut data.apps, entry.clone());
    }
    if data.apps.len() == before {
        return Ok(());
    }
    data.batch_id += 1;
    persist_closed_apps(app, &data)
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
fn get_closed_apps(app: AppHandle) -> Result<ClosedAppsSnapshot, String> {
    let _recovery_lock = acquire_recovery_lock(&app)?;
    let retry_state = app.state::<FailedClosedAppsRetry>();
    let mut pending = retry_state
        .0
        .lock()
        .map_err(|_| "Failed-relaunch list is unavailable.".to_string())?;
    flush_failed_closed_apps_locked(&app, &mut pending)?;
    drop(pending);
    read_closed_apps(&app)
}

#[tauri::command]
fn dismiss_closed_apps(app: AppHandle, batch_id: u64) -> Result<(), String> {
    let _recovery_lock = acquire_recovery_lock(&app)?;
    let retry_state = app.state::<FailedClosedAppsRetry>();
    let mut pending = retry_state
        .0
        .lock()
        .map_err(|_| "Failed-relaunch list is unavailable.".to_string())?;
    flush_failed_closed_apps_locked(&app, &mut pending)?;
    drop(pending);
    let mut data = read_closed_apps(&app)?;
    if data.batch_id != batch_id {
        return Err("The closed-app list changed; review the updated list.".to_string());
    }
    let apps = std::mem::take(&mut data.apps);
    mark_identities_consumed(&mut data, &apps);
    data.batch_id += 1;
    persist_closed_apps(&app, &data)?;
    Ok(())
}

#[tauri::command]
fn reopen_closed_apps(app: AppHandle, batch_id: u64) -> Result<ReopenOutcome, String> {
    // Hold the session, store, and recovery locks for the whole operation.
    // A concurrent Start (in this or another instance) cannot commit a
    // successor session between the check and the launches, and no other
    // process can mutate the recovery list meanwhile.
    let session_lock = app.state::<FocusSessionLock>();
    let _session_guard = session_lock
        .0
        .lock()
        .map_err(|_| "Session state is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;
    let _recovery_lock = acquire_recovery_lock(&app)?;
    let retry_state = app.state::<FailedClosedAppsRetry>();
    let mut pending = retry_state
        .0
        .lock()
        .map_err(|_| "Failed-relaunch list is unavailable.".to_string())?;
    flush_failed_closed_apps_locked(&app, &mut pending)?;
    drop(pending);

    let path = active_session_file(&app)?;
    match read_active_session(&path) {
        Ok(Some(active)) if active.ends_at > unix_now() => {
            return Err(
                "A focus session is active; end it before reopening closed apps.".to_string(),
            );
        }
        Ok(_) => {}
        Err(ReadActiveSessionError::Invalid(error)) => {
            eprintln!("Ignoring invalid active session file: {error}");
        }
        // Fail closed: an unreadable session file must never grant launch
        // authority to recovery.
        Err(ReadActiveSessionError::Io(error)) => {
            return Err(format!(
                "Could not verify the focus session before reopening apps: {error}"
            ));
        }
    }

    let mut data = read_closed_apps(&app)?;
    if data.batch_id != batch_id {
        return Err("The closed-app list changed; review the updated list.".to_string());
    }
    let closed = std::mem::take(&mut data.apps);
    mark_identities_consumed(&mut data, &closed);
    data.batch_id += 1;
    // Persist the removal before launching so a crash cannot offer the
    // same app again (and launch it twice) from a stale batch.
    persist_closed_apps(&app, &data)?;

    let mut launched = 0;
    let mut failed: Vec<ClosedApp> = Vec::new();
    let mut restore_placements: Vec<(u32, session::WindowPlacement)> = Vec::new();
    for entry in &closed {
        let spawned = entry.path.as_deref().and_then(|path| {
            let path_buf = PathBuf::from(path);
            if !(path_buf.is_absolute()
                && path_buf
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                && path_buf.is_file())
            {
                return None;
            }
            std::process::Command::new(path_buf)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()
        });
        if let Some(child) = spawned {
            launched += 1;
            if let Some(placement) = &entry.placement {
                restore_placements.push((child.id(), placement.clone()));
            }
        } else {
            failed.push(entry.clone());
        }
    }
    // Restore window geometry once the relaunched processes have created
    // their main windows. Each app is watched on its own background thread so
    // a slow-starting app never delays the command result or the other apps.
    #[cfg(windows)]
    for (pid, placement) in restore_placements {
        std::thread::spawn(move || win32::restore_window_placement_for_pid(pid, &placement));
    }

    // Failures stay eligible for retry or dismissal. Advance the version
    // again because the list changed after the removal above, so a
    // snapshot another reader already holds cannot authorize acting on
    // entries it never saw.
    if !failed.is_empty() {
        for entry in &failed {
            session::record_closed_app(&mut data.apps, entry.clone());
        }
        data.batch_id += 1;
        if let Err(error) = persist_closed_apps(&app, &data) {
            let state = app.state::<FailedClosedAppsRetry>();
            match state.0.lock() {
                Ok(mut pending) => {
                    for entry in failed {
                        session::record_closed_app(&mut pending, entry);
                    }
                }
                Err(_) => {
                    return Err(format!(
                        "{error}; failed relaunches could not be retained for retry"
                    ));
                }
            }
            return Err(error);
        }
    }

    Ok(ReopenOutcome {
        batch_id: data.batch_id,
        apps: data.apps,
        launched,
        failed,
    })
}

const RECOVERY_BACKLOG_RETRY: Duration = Duration::from_secs(10);
const RECOVERY_BACKLOG_WINDOW: Duration = Duration::from_secs(300);

fn start_session_monitor(app: AppHandle) {
    std::thread::spawn(move || {
        let mut pending_processes: session::PendingProcesses = HashMap::new();
        let mut closed_this_session: Vec<ClosedApp> = Vec::new();
        // Identities whose exit could not be confirmed before their session
        // ended. Retried with read-only identity checks only; the backlog
        // never closes or kills anything.
        let mut recovery_backlog: session::PendingProcesses = HashMap::new();
        let mut backlog_deadlines: HashMap<(u32, i64), Instant> = HashMap::new();
        let mut last_backlog_retry: Option<Instant> = None;
        let mut last_session_id: Option<String> = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));

            if recovery_backlog.is_empty() {
                backlog_deadlines.clear();
            } else {
                backlog_deadlines.retain(|identity, _| recovery_backlog.contains_key(identity));
                let now = Instant::now();
                let expired: Vec<(u32, i64)> = backlog_deadlines
                    .iter()
                    .filter_map(|(identity, until)| (*until <= now).then_some(*identity))
                    .collect();
                for identity in expired {
                    backlog_deadlines.remove(&identity);
                    recovery_backlog.remove(&identity);
                }
                if recovery_backlog.is_empty() {
                    backlog_deadlines.clear();
                }
            }

            let backlog_due = !recovery_backlog.is_empty()
                && match last_backlog_retry {
                    Some(last) => last.elapsed() >= RECOVERY_BACKLOG_RETRY,
                    None => true,
                };
            if backlog_due {
                last_backlog_retry = Some(Instant::now());
                if let Some(error) =
                    retry_recovery_backlog(&app, &mut recovery_backlog, &mut closed_this_session)
                {
                    eprintln!("Closed-app recovery backlog: {error}");
                }
            }

            // Only hold the session lock while reading or updating the persisted
            // session; enforcement scans processes and can take a moment.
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
                            let teardown_error = teardown_pending(
                                &app,
                                &mut pending_processes,
                                &mut closed_this_session,
                                &mut recovery_backlog,
                                &mut backlog_deadlines,
                            );
                            publish_pending_closures(&app, &HashMap::new());
                            last_session_id = None;
                            let write_error = write_active_session(&path, None).err();
                            let error = match (write_error, teardown_error) {
                                (Some(write), Some(teardown)) => {
                                    Some(format!("{write}; {teardown}"))
                                }
                                (Some(write), None) => Some(write),
                                (None, Some(teardown)) => Some(teardown),
                                (None, None) => None,
                            };
                            match error {
                                Some(error) => set_enforcement_health(
                                    &app,
                                    EnforcementHealth {
                                        session_id: Some(expired_session_id),
                                        healthy: false,
                                        error: Some(error),
                                    },
                                ),
                                None => set_enforcement_health(&app, EnforcementHealth::default()),
                            }
                            continue;
                        }
                        active
                    }
                    Ok(None) => {
                        let teardown_error = teardown_pending(
                            &app,
                            &mut pending_processes,
                            &mut closed_this_session,
                            &mut recovery_backlog,
                            &mut backlog_deadlines,
                        );
                        publish_pending_closures(&app, &HashMap::new());
                        last_session_id = None;
                        set_enforcement_health(
                            &app,
                            EnforcementHealth {
                                session_id: None,
                                healthy: false,
                                error: teardown_error,
                            },
                        );
                        continue;
                    }
                    Err(error) => {
                        let teardown_error = teardown_pending(
                            &app,
                            &mut pending_processes,
                            &mut closed_this_session,
                            &mut recovery_backlog,
                            &mut backlog_deadlines,
                        );
                        publish_pending_closures(&app, &HashMap::new());
                        let message = match teardown_error {
                            Some(teardown) => format!("{error}; {teardown}"),
                            None => error.to_string(),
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
                let teardown_error = teardown_pending(
                    &app,
                    &mut pending_processes,
                    &mut closed_this_session,
                    &mut recovery_backlog,
                    &mut backlog_deadlines,
                );
                publish_pending_closures(&app, &HashMap::new());
                last_session_id = Some(active.session_id.clone());
                set_enforcement_health(
                    &app,
                    EnforcementHealth {
                        session_id: Some(active.session_id.clone()),
                        healthy: false,
                        error: teardown_error,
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
            // Publish confirmed closures after every pass so a restart
            // cannot lose them while the session is still running. Keep
            // the buffer on write failure so the next pass retries it.
            let publish_result = publish_closed_apps(&app, &closed_this_session);
            if publish_result.is_ok() {
                closed_this_session.clear();
            }
            let session_id = active.session_id;
            match outcome {
                Ok(EnforcementOutcome::Completed) => set_enforcement_health(
                    &app,
                    EnforcementHealth {
                        session_id: Some(session_id.clone()),
                        healthy: true,
                        error: None,
                    },
                ),
                Ok(EnforcementOutcome::SessionInactive) => {}
                Err(error) => set_enforcement_health(
                    &app,
                    EnforcementHealth {
                        session_id: Some(session_id.clone()),
                        healthy: false,
                        error: Some(error),
                    },
                ),
            }
            if let Err(error) = publish_result {
                set_enforcement_health(
                    &app,
                    EnforcementHealth {
                        session_id: Some(session_id),
                        healthy: false,
                        error: Some(format!("Could not save closed apps: {error}")),
                    },
                );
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
        .manage(PendingClosuresState(Mutex::new(Vec::new())))
        .manage(FailedClosedAppsRetry(Mutex::new(Vec::new())))
        .setup(|app| {
            start_session_monitor(app.handle().clone());
            Ok(())
        })
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            get_activities,
            add_activity,
            delete_activity,
            update_activity,
            get_app_candidates,
            get_website_candidates,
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
