mod activity;
mod discovery;
mod history;
mod integration;
mod notify;
mod session;
mod settings;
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

#[derive(Default)]
struct SessionViolationsState(Mutex<SessionViolations>);

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct RetainedViolations {
    session_id: String,
    violations: Vec<history::SessionViolation>,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct SessionViolations {
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    violations: Vec<history::SessionViolation>,
    /// Violation batches whose history merge failed (for example because a
    /// file write failed). Retried while holding the store lock and never
    /// overwritten by a successor session.
    #[serde(default)]
    retained: Vec<RetainedViolations>,
}

#[derive(Default)]
struct QuitRequested(AtomicBool);

struct TrayMenuState {
    pause: tauri::menu::MenuItem<tauri::Wry>,
    end: tauri::menu::MenuItem<tauri::Wry>,
}

use fs2::FileExt;
use session::{
    enforce_allowed_apps, new_session_id, read_active_session, unix_now, write_active_session,
    ActiveSession, ClosedApp, EnforcementOutcome, EnforcementRunner, ProcessIdentity,
    ReadActiveSessionError, RunnerError, ScannedApp, Win32Runner,
};
use std::collections::HashMap;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager, State, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_updater::UpdaterExt;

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

fn settings_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app_data_dir(app)?.join("settings.json"))
}

/// Load settings for enforcement paths.
///
/// A transient read failure must never silently drop `extra_protected_apps`:
/// enforcing with defaults (empty protected list) could close an app the
/// user explicitly protected. Callers pass a previously loaded buffer; on
/// failure it is returned unchanged so enforcement keeps the last known-good
/// settings until the file reads again. Only a first-ever read failure (no
/// buffer yet) falls back to defaults — there is nothing to protect then.
fn load_settings_with_fallback(
    app: &AppHandle,
    fallback: Option<settings::Settings>,
) -> settings::Settings {
    match settings_file(app).and_then(|path| settings::load_from_path(&path)) {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("Could not read settings.json, keeping previous settings: {error}");
            fallback.unwrap_or_default()
        }
    }
}

fn notify_expiry_if_enabled(app: &AppHandle, _activity_name: &str) {
    let settings = load_settings_with_fallback(app, None);
    if settings.notify_expiry {
        notify::notify(
            app,
            "Focus session complete",
            "All blocklisted apps are closed. You can reopen them now.",
        );
    }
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

fn history_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app_data_dir(app)?.join("session_history.json"))
}

fn read_history_entries(app: &AppHandle) -> Result<Vec<history::SessionHistoryEntry>, String> {
    let path = history_file(app)?;
    match fs::read_to_string(&path) {
        Ok(contents) => serde_json::from_str(&contents)
            .map_err(|error| format!("session_history.json contains invalid data: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(format!("Failed to read session_history.json: {error}")),
    }
}

fn write_history_entries(
    app: &AppHandle,
    entries: &[history::SessionHistoryEntry],
) -> Result<(), String> {
    let path = history_file(app)?;
    let bytes = serde_json::to_vec_pretty(entries)
        .map_err(|error| format!("Failed to serialize session history: {error}"))?;
    write_atomically(&path, &bytes)
}

fn session_violations_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app_data_dir(app)?.join("session_violations.json"))
}

/// Restore violations confirmed during an active session before tracking
/// resumes after an app restart. Missing files are normal; read/parse
/// failures are logged and leave the tracker empty so later writes can
/// recover.
fn restore_session_violations(app: &AppHandle) {
    let result = (|| -> Result<Option<SessionViolations>, String> {
        let path = session_violations_file(app)?;
        match fs::read_to_string(&path) {
            Ok(contents) => serde_json::from_str(&contents)
                .map(Some)
                .map_err(|error| format!("session_violations.json contains invalid data: {error}")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("Failed to read session_violations.json: {error}")),
        }
    })();
    match result {
        Ok(Some(restored)) => match app.state::<SessionViolationsState>().0.lock() {
            Ok(mut tracker) => *tracker = restored,
            Err(_) => eprintln!("Could not restore session violations: state is unavailable."),
        },
        Ok(None) => {}
        Err(error) => eprintln!("Could not restore session violations: {error}"),
    }
}

/// Persist the tracker's pending violation batches. Caller holds the store
/// lock. With nothing pending the file is removed so no stale violations are
/// restored after the session history is durable.
fn persist_session_violations_locked(
    app: &AppHandle,
    tracker: &SessionViolations,
) -> Result<(), String> {
    let path = session_violations_file(app)?;
    if tracker.violations.is_empty() && tracker.retained.is_empty() {
        return match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("Failed to clear session_violations.json: {error}")),
        };
    }
    let bytes = serde_json::to_vec_pretty(tracker)
        .map_err(|error| format!("Failed to serialize pending session violations: {error}"))?;
    write_atomically(&path, &bytes)
}

/// Start tracking violations for a newly observed active session. A restored
/// snapshot for the same session is kept in place; violations from a
/// previous session are merged into history or moved to the retained list
/// instead of being overwritten. Caller holds the store lock.
fn begin_session_violations_locked(app: &AppHandle, session_id: &str) -> Result<(), String> {
    let state = app.state::<SessionViolationsState>();
    let mut tracker = state
        .0
        .lock()
        .map_err(|_| "Session violations state is unavailable.".to_string())?;
    let mut changed = false;
    if tracker.session_id.as_deref() != Some(session_id) {
        changed = true;
        if let Some(previous_id) = tracker.session_id.take() {
            let violations = std::mem::take(&mut tracker.violations);
            if !violations.is_empty() {
                match merge_violations_into_history_locked(app, &previous_id, &violations) {
                    Ok(true) => {}
                    Ok(false) => tracker.retained.push(RetainedViolations {
                        session_id: previous_id,
                        violations,
                    }),
                    Err(error) => {
                        eprintln!("Could not update session history: {error}");
                        tracker.retained.push(RetainedViolations {
                            session_id: previous_id,
                            violations,
                        });
                    }
                }
            }
        } else {
            tracker.violations.clear();
        }
        tracker.session_id = Some(session_id.to_string());
    }
    if flush_retained_violations_while_locked(app, &mut tracker) {
        changed = true;
    }
    if changed {
        persist_session_violations_locked(app, &tracker)?;
    }
    Ok(())
}

/// Record newly confirmed closures against the session currently tracked.
/// Caller holds the store lock.
fn capture_closed_app_violations_locked(
    app: &AppHandle,
    closed: &[ClosedApp],
) -> Result<(), String> {
    if closed.is_empty() {
        return Ok(());
    }
    let now = unix_now();
    let incoming: Vec<history::SessionViolation> = closed
        .iter()
        .map(|app| history::SessionViolation {
            name: app.name.clone(),
            path: app.path.clone(),
            title: app.title.clone(),
            process_identity: app.process_identity,
            closed_at: now,
        })
        .collect();
    let state = app.state::<SessionViolationsState>();
    let mut tracker = state
        .0
        .lock()
        .map_err(|_| "Session violations state is unavailable.".to_string())?;
    if tracker.session_id.is_none() {
        return Ok(());
    }
    history::merge_violations(&mut tracker.violations, incoming);
    persist_session_violations_locked(app, &tracker)
}

/// Record newly confirmed closures, taking the store lock for callers that do
/// not already hold it.
fn capture_closed_app_violations(app: &AppHandle, closed: &[ClosedApp]) -> Result<(), String> {
    if closed.is_empty() {
        return Ok(());
    }
    let _store_lock = acquire_store_lock(app)?;
    capture_closed_app_violations_locked(app, closed)
}

/// Record (or update) a finished session. Caller holds the store lock.
/// Returns an error when the history cannot be persisted so callers keep the
/// active session file and can retry instead of silently losing the record.
/// The violation snapshot, history write, and tracker cleanup happen under
/// one tracker guard so closures captured concurrently are never discarded
/// without being written.
fn record_session_history_locked(
    app: &AppHandle,
    session: &ActiveSession,
    ended_at: u64,
    completed: bool,
) -> Result<(), String> {
    let violations_state = app.state::<SessionViolationsState>();
    let mut tracker = violations_state
        .0
        .lock()
        .map_err(|_| "Session violations state is unavailable.".to_string())?;
    let violations = if tracker.session_id.as_deref() == Some(session.session_id.as_str()) {
        tracker.violations.clone()
    } else {
        Vec::new()
    };
    let entry = history::SessionHistoryEntry {
        session_id: session.session_id.clone(),
        activity_id: session.activity.id,
        activity_name: session.activity.name.clone(),
        started_at: session.started_at,
        ended_at: ended_at.max(session.started_at),
        planned_end_at: session.ends_at,
        completed,
        violations,
    };
    let mut entries = read_history_entries(app)?;
    history::upsert_entry(&mut entries, entry);
    write_history_entries(app, &entries)?;
    if tracker.session_id.as_deref() == Some(session.session_id.as_str()) {
        tracker.violations.clear();
        persist_session_violations_locked(app, &tracker)?;
    }
    Ok(())
}

/// Merge violations into an existing history entry. Returns `Ok(false)` when
/// no entry for the session exists yet (so the caller retains the batch).
/// Caller holds the store lock.
fn merge_violations_into_history_locked(
    app: &AppHandle,
    session_id: &str,
    violations: &[history::SessionViolation],
) -> Result<bool, String> {
    if violations.is_empty() {
        return Ok(true);
    }
    let mut entries = read_history_entries(app)?;
    let Some(entry) = entries
        .iter_mut()
        .find(|entry| entry.session_id == session_id)
    else {
        return Ok(false);
    };
    history::merge_violations(&mut entry.violations, violations.to_vec());
    write_history_entries(app, &entries)?;
    Ok(true)
}

/// Flush remaining violations for the previously tracked session, retaining
/// any batch whose merge fails so a successor session cannot overwrite it.
/// Caller holds the store lock.
fn merge_and_clear_previous_session_violations_locked(app: &AppHandle) {
    let state = app.state::<SessionViolationsState>();
    let Ok(mut tracker) = state.0.lock() else {
        return;
    };
    let mut changed = false;
    if let Some(previous_id) = tracker.session_id.take() {
        changed = true;
        let violations = std::mem::take(&mut tracker.violations);
        if !violations.is_empty() {
            match merge_violations_into_history_locked(app, &previous_id, &violations) {
                Ok(true) => {}
                Ok(false) => {
                    tracker.retained.push(RetainedViolations {
                        session_id: previous_id,
                        violations,
                    });
                }
                Err(error) => {
                    eprintln!("Could not update session history: {error}");
                    tracker.retained.push(RetainedViolations {
                        session_id: previous_id,
                        violations,
                    });
                }
            }
        }
    }
    if flush_retained_violations_while_locked(app, &mut tracker) {
        changed = true;
    }
    if changed {
        if let Err(error) = persist_session_violations_locked(app, &tracker) {
            eprintln!("Could not save pending session violations: {error}");
        }
    }
}

/// Retry batches whose history merge failed earlier. Caller holds the store
/// lock and the tracker guard. Batches are only dropped after a successful
/// write. Returns whether the retained list changed.
fn flush_retained_violations_while_locked(
    app: &AppHandle,
    tracker: &mut SessionViolations,
) -> bool {
    if tracker.retained.is_empty() {
        return false;
    }
    let before = tracker.retained.len();
    let retained = std::mem::take(&mut tracker.retained);
    let mut failed = Vec::new();
    for batch in retained {
        match merge_violations_into_history_locked(app, &batch.session_id, &batch.violations) {
            Ok(true) => {}
            Ok(false) => failed.push(batch),
            Err(error) => {
                eprintln!("Could not update session history: {error}");
                failed.push(batch);
            }
        }
    }
    let changed = failed.len() != before;
    tracker.retained.extend(failed);
    changed
}

/// Retry retained violation batches on ordinary store operations. Caller
/// holds the store lock.
fn flush_retained_violations_locked(app: &AppHandle) {
    let state = app.state::<SessionViolationsState>();
    if let Ok(mut tracker) = state.0.lock() {
        if flush_retained_violations_while_locked(app, &mut tracker) {
            if let Err(error) = persist_session_violations_locked(app, &tracker) {
                eprintln!("Could not save pending session violations: {error}");
            }
        }
    };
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

    let mut activities = read_activities(&app)?;
    let Some(index) = activities.iter().position(|existing| existing.id == id) else {
        return Err("Activity not found.".to_string());
    };
    // An edit that leaves the website list untouched must not be gated on
    // legacy entries the stricter validator rejects. Validate the
    // canonical form, then preserve the stored entries verbatim.
    if activity.allowed_websites == activities[index].allowed_websites {
        let stored_websites = activities[index].allowed_websites.clone();
        activity.allowed_websites = activity::canonicalize_allowed_websites(&stored_websites);
        activity.validate()?;
        activity.allowed_websites = stored_websites;
    } else {
        activity.validate()?;
    }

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

/// Website suggestions: currently open browser tabs reported through the
/// native messaging host, domains already used by activities, and optional
/// read-only browser bookmarks (only when `include_bookmarks` is true).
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
fn get_session_history(
    app: AppHandle,
    session_lock: State<'_, FocusSessionLock>,
) -> Result<Vec<history::SessionHistoryEntry>, String> {
    let _guard = session_lock
        .0
        .lock()
        .map_err(|_| "Session state is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;
    flush_retained_violations_locked(&app);
    let mut entries = read_history_entries(&app)?;
    entries.sort_by(|first, second| {
        second
            .started_at
            .cmp(&first.started_at)
            .then_with(|| second.session_id.cmp(&first.session_id))
    });
    Ok(entries)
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
    flush_retained_violations_locked(&app);
    let path = active_session_file(&app)?;
    let mut session = read_active_session(&path).map_err(|error| error.to_string())?;
    if let Some(active) = session.as_mut() {
        let now = unix_now();
        if active.is_paused() && active.paused_until.is_some_and(|until| until <= now) {
            active.resume_at(now);
            write_active_session(&path, Some(active))?;
            update_tray(&app, Some(active));
        }
        if active.is_expired_at(unix_now()) {
            record_session_history_locked(&app, active, active.ends_at, true)?;
            write_active_session(&path, None)?;
            notify_expiry_if_enabled(&app, &active.activity.name);
            update_tray(&app, None);
            return Ok(None);
        }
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
    flush_retained_violations_locked(&app);

    let path = active_session_file(&app)?;
    let now = unix_now();
    match read_active_session(&path) {
        Ok(Some(active)) if active.is_paused() || !active.is_expired_at(now) => {
            return Err("A focus session is already active.".to_string());
        }
        Ok(Some(expired)) => {
            record_session_history_locked(&app, &expired, expired.ends_at, true)?;
        }
        Ok(None) => {}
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
        paused_at: None,
        paused_until: None,
    };
    write_active_session(&path, Some(&session))?;
    update_tray(&app, Some(&session));
    Ok(session)
}

/// Finish the active session under the session and store locks: record its
/// history (failing closed by keeping the active file when that fails),
/// clear the session file, and update the tray. `completed` is derived from
/// the session state, so ending a paused session is never marked completed.
fn finish_active_session_locked(app: &AppHandle, active: &ActiveSession) -> Result<(), String> {
    let now = unix_now();
    let completed = active.is_expired_at(now);
    let ended_at = if completed { active.ends_at } else { now };
    record_session_history_locked(app, active, ended_at, completed)?;
    let path = active_session_file(app)?;
    write_active_session(&path, None)?;
    if completed {
        notify_expiry_if_enabled(app, &active.activity.name);
    }
    update_tray(app, None);
    Ok(())
}

fn end_session_inner(app: &AppHandle, session_id: &str) -> Result<(), String> {
    let session_lock = app.state::<FocusSessionLock>();
    let _guard = session_lock
        .0
        .lock()
        .map_err(|_| "Session state is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(app)?;
    flush_retained_violations_locked(app);
    let path = active_session_file(app)?;

    match read_active_session(&path) {
        Ok(Some(active)) if active.session_id == session_id || active.is_expired_at(unix_now()) => {
            finish_active_session_locked(app, &active)
        }
        Ok(Some(_)) => Err("The active focus session has changed.".to_string()),
        Ok(None) => {
            update_tray(app, None);
            Ok(())
        }
        Err(ReadActiveSessionError::Invalid(error)) => {
            eprintln!("Clearing invalid active session file: {error}");
            write_active_session(&path, None)?;
            update_tray(app, None);
            Ok(())
        }
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
fn end_session(session_id: String, app: AppHandle) -> Result<(), String> {
    end_session_inner(&app, &session_id)?;
    spawn_auto_reopen(&app);
    Ok(())
}

/// Pause an active session, freezing its remaining time and suspending
/// enforcement. When `break_minutes` is set the session resumes automatically
/// when the break ends.
#[tauri::command]
fn pause_session(
    session_id: String,
    break_minutes: Option<u64>,
    app: AppHandle,
) -> Result<ActiveSession, String> {
    if let Some(minutes) = break_minutes {
        if !(1..=60).contains(&minutes) {
            return Err("Break length must be between 1 and 60 minutes.".to_string());
        }
    }
    let session_lock = app.state::<FocusSessionLock>();
    let _guard = session_lock
        .0
        .lock()
        .map_err(|_| "Session state is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;
    flush_retained_violations_locked(&app);
    let path = active_session_file(&app)?;
    let mut active = read_active_session(&path)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "No active focus session.".to_string())?;
    if active.session_id != session_id {
        return Err("The active focus session has changed.".to_string());
    }
    let now = unix_now();
    if active.is_expired_at(now) {
        finish_active_session_locked(&app, &active)?;
        return Err("The focus session has ended.".to_string());
    }
    if active.is_paused() {
        return Err("The focus session is already paused.".to_string());
    }
    active.paused_at = Some(now);
    active.paused_until =
        break_minutes.map(|minutes| now.saturating_add(minutes.saturating_mul(60)));
    write_active_session(&path, Some(&active))?;
    update_tray(&app, Some(&active));
    Ok(active)
}

#[tauri::command]
fn resume_session(session_id: String, app: AppHandle) -> Result<ActiveSession, String> {
    let session_lock = app.state::<FocusSessionLock>();
    let _guard = session_lock
        .0
        .lock()
        .map_err(|_| "Session state is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;
    flush_retained_violations_locked(&app);
    let path = active_session_file(&app)?;
    let mut active = read_active_session(&path)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "No active focus session.".to_string())?;
    if active.session_id != session_id {
        return Err("The active focus session has changed.".to_string());
    }
    if !active.is_paused() {
        return Ok(active);
    }
    active.resume_at(unix_now());
    write_active_session(&path, Some(&active))?;
    update_tray(&app, Some(&active));
    Ok(active)
}

#[tauri::command]
fn extend_session(
    session_id: String,
    minutes: u64,
    app: AppHandle,
) -> Result<ActiveSession, String> {
    if !(1..=240).contains(&minutes) {
        return Err("Extension must be between 1 and 240 minutes.".to_string());
    }
    let session_lock = app.state::<FocusSessionLock>();
    let _guard = session_lock
        .0
        .lock()
        .map_err(|_| "Session state is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;
    flush_retained_violations_locked(&app);
    let path = active_session_file(&app)?;
    let mut active = read_active_session(&path)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "No active focus session.".to_string())?;
    if active.session_id != session_id {
        return Err("The active focus session has changed.".to_string());
    }
    if active.is_expired_at(unix_now()) {
        finish_active_session_locked(&app, &active)?;
        return Err("The focus session has ended.".to_string());
    }
    let extra = minutes
        .checked_mul(60)
        .ok_or_else(|| "Extension is too long.".to_string())?;
    active.ends_at = active
        .ends_at
        .checked_add(extra)
        .ok_or_else(|| "Session end time is out of range.".to_string())?;
    write_active_session(&path, Some(&active))?;
    update_tray(&app, Some(&active));
    Ok(active)
}

#[tauri::command]
fn get_settings(app: AppHandle) -> Result<settings::Settings, String> {
    let _store_lock = acquire_store_lock(&app)?;
    let path = settings_file(&app)?;
    settings::load_from_path(&path)
}

#[tauri::command]
fn update_settings(
    settings: settings::Settings,
    app: AppHandle,
) -> Result<settings::Settings, String> {
    let _store_lock = acquire_store_lock(&app)?;
    let sanitized = settings.sanitized();
    let path = settings_file(&app)?;
    settings::save_to_path(&path, &sanitized)?;
    Ok(sanitized)
}

#[tauri::command]
fn get_autostart_enabled(app: AppHandle) -> Result<bool, String> {
    app.autolaunch()
        .is_enabled()
        .map_err(|error| format!("Could not read autostart state: {error}"))
}

#[tauri::command]
fn set_autostart_enabled(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let manager = app.autolaunch();
    if enabled {
        manager.enable()
    } else {
        manager.disable()
    }
    .map_err(|error| format!("Could not update autostart: {error}"))?;
    manager
        .is_enabled()
        .map_err(|error| format!("Could not read autostart state: {error}"))
}

#[tauri::command]
async fn get_integration_status() -> Result<integration::IntegrationStatus, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let current_exe = std::env::current_exe().ok();
        integration::status(current_exe.as_deref())
    })
    .await
    .map_err(|error| format!("Could not check browser guard status: {error}"))
}

#[tauri::command]
async fn register_native_host(
    extension_id: String,
) -> Result<integration::IntegrationStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let current_exe = std::env::current_exe().ok();
        integration::register_native_host(&extension_id, current_exe.as_deref())
    })
    .await
    .map_err(|error| format!("Could not register native host: {error}"))?
}

#[tauri::command]
async fn register_browser_guard() -> Result<integration::IntegrationStatus, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let current_exe = std::env::current_exe().ok();
        integration::register_browser_guard(current_exe.as_deref())
    })
    .await
    .map_err(|error| format!("Could not register browser guard: {error}"))?
}

#[tauri::command]
async fn register_firefox_host() -> Result<integration::IntegrationStatus, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let current_exe = std::env::current_exe().ok();
        integration::register_firefox_host(current_exe.as_deref())
    })
    .await
    .map_err(|error| format!("Could not register Firefox native host: {error}"))?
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

fn format_remaining(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let secs = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes}:{secs:02}")
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// Keep the tray tooltip and menu labels in sync with the active session.
/// Snapshot the state and dispatch the native tray updates to the main thread
/// without blocking, so monitor/command threads never wait on the main thread
/// while holding session or store locks.
fn update_tray(app: &AppHandle, active: Option<&ActiveSession>) {
    let now = unix_now();
    let tooltip = match active {
        None => "Zanshin - no active session".to_string(),
        Some(session) if session.is_paused() => format!(
            "Zanshin - paused ({} left)",
            format_remaining(session.remaining_secs(now))
        ),
        Some(session) => format!(
            "Zanshin - {} left",
            format_remaining(session.remaining_secs(now))
        ),
    };
    let paused = active.is_some_and(ActiveSession::is_paused);
    let has_session = active.is_some();
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        if let Some(tray) = app.tray_by_id("main-tray") {
            let _ = tray.set_tooltip(Some(&tooltip));
        }
        let tray_state = app.state::<TrayMenuState>();
        let _ = tray_state.pause.set_text(if paused {
            "Resume session"
        } else {
            "Pause session"
        });
        let _ = tray_state.pause.set_enabled(has_session);
        let _ = tray_state.end.set_enabled(has_session);
    });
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
        if active.session_id != self.session_id
            || active.is_paused()
            || active.is_expired_at(unix_now())
        {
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
    confirmed: &mut Vec<ClosedApp>,
) -> Result<(), String> {
    if pending.is_empty() {
        return Ok(());
    }
    let identities: Vec<(u32, i64)> = pending.keys().copied().collect();
    let mut runner = Win32Runner;
    let exits =
        session::confirm_pending_exits(pending, &identities, &mut runner).map_err(|error| {
            match error {
                RunnerError::SessionInactive => "Process exit checks are unavailable.".to_string(),
                RunnerError::Failed(message) => message,
            }
        })?;
    for app in exits {
        confirmed.push(app.clone());
        session::record_closed_app(closed, app);
    }
    Ok(())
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
    let mut confirmed = Vec::new();
    if let Err(error) = reconcile_pending_exits(app, pending, closed, &mut confirmed) {
        errors.push(format!("Could not confirm closed apps: {error}"));
    }
    let deadline = Instant::now() + RECOVERY_BACKLOG_WINDOW;
    for (identity, close) in pending.drain() {
        backlog.insert(identity, close);
        backlog_deadlines.insert(identity, deadline);
    }
    // Only capture closures confirmed in this teardown; entries retained in
    // the buffer from an earlier failed publish were already captured for
    // their own session.
    if let Err(error) = capture_closed_app_violations_locked(app, &confirmed) {
        errors.push(format!("Could not save session violations: {error}"));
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
    let mut confirmed = Vec::new();
    if let Err(error) = reconcile_pending_exits(app, backlog, closed, &mut confirmed) {
        errors.push(format!("Could not confirm closed apps: {error}"));
    }
    // Backlog confirmations belong to the session that originally requested
    // the close; record them if a tracker is still available.
    if let Err(error) = capture_closed_app_violations(app, &confirmed) {
        errors.push(format!("Could not save session violations: {error}"));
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
            let remaining = close
                .grace
                .as_secs()
                .saturating_sub(close.requested_at.elapsed().as_secs());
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

/// Retry failed relaunch entries buffered in memory. Caller holds the
/// recovery lock.
fn flush_failed_closed_apps(app: &AppHandle) -> Result<(), String> {
    let retry_state = app.state::<FailedClosedAppsRetry>();
    let mut pending = retry_state
        .0
        .lock()
        .map_err(|_| "Failed-relaunch list is unavailable.".to_string())?;
    flush_failed_closed_apps_locked(app, &mut pending)
}

/// Relaunch the current recovery batch. Caller holds the session, store,
/// and recovery locks and has flushed failed relaunch retries. When
/// `expected_batch_id` is set, the on-disk batch must match it so a stale UI
/// snapshot cannot act on a changed list.
fn reopen_closed_batch_locked(
    app: &AppHandle,
    expected_batch_id: Option<u64>,
) -> Result<ReopenOutcome, String> {
    let mut data = read_closed_apps(app)?;
    if let Some(batch_id) = expected_batch_id {
        if data.batch_id != batch_id {
            return Err("The closed-app list changed; review the updated list.".to_string());
        }
    }
    let closed = std::mem::take(&mut data.apps);
    if closed.is_empty() {
        return Ok(ReopenOutcome {
            batch_id: data.batch_id,
            apps: Vec::new(),
            launched: 0,
            failed: Vec::new(),
        });
    }
    mark_identities_consumed(&mut data, &closed);
    data.batch_id += 1;
    // Persist the removal before launching so a crash cannot offer the
    // same app again (and launch it twice) from a stale batch.
    persist_closed_apps(app, &data)?;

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
    // a slow-starting app never delays the caller or the other apps.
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
        if let Err(error) = persist_closed_apps(app, &data) {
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

#[tauri::command]
fn get_closed_apps(app: AppHandle) -> Result<ClosedAppsSnapshot, String> {
    let _recovery_lock = acquire_recovery_lock(&app)?;
    flush_failed_closed_apps(&app)?;
    read_closed_apps(&app)
}

#[tauri::command]
fn dismiss_closed_apps(app: AppHandle, batch_id: u64) -> Result<(), String> {
    let _recovery_lock = acquire_recovery_lock(&app)?;
    flush_failed_closed_apps(&app)?;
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
    flush_failed_closed_apps(&app)?;

    let path = active_session_file(&app)?;
    match read_active_session(&path) {
        Ok(Some(active)) if active.is_paused() || !active.is_expired_at(unix_now()) => {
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

    reopen_closed_batch_locked(&app, Some(batch_id))
}

/// Restore apps closed during the session when the user opted in. Runs on a
/// worker thread; re-validates that no session is active (including paused)
/// under the same locks as the UI command and fails closed on unreadable
/// session data.
fn auto_reopen_closed_apps(app: &AppHandle) {
    let result = (|| -> Result<(), String> {
        let session_lock = app.state::<FocusSessionLock>();
        let _session_guard = session_lock
            .0
            .lock()
            .map_err(|_| "Session state is unavailable.".to_string())?;
        let _store_lock = acquire_store_lock(app)?;
        let settings = load_settings_with_fallback(app, None);
        if !settings.auto_reopen_closed_apps {
            return Ok(());
        }
        let _recovery_lock = acquire_recovery_lock(app)?;
        flush_failed_closed_apps(app)?;
        let path = active_session_file(app)?;
        match read_active_session(&path) {
            Ok(Some(active)) if active.is_paused() || !active.is_expired_at(unix_now()) => {
                return Ok(());
            }
            Ok(_) => {}
            Err(ReadActiveSessionError::Invalid(error)) => {
                eprintln!("Ignoring invalid active session file: {error}");
            }
            Err(ReadActiveSessionError::Io(error)) => {
                return Err(format!(
                    "Could not verify the focus session before reopening apps: {error}"
                ));
            }
        }
        reopen_closed_batch_locked(app, None).map(|_| ())
    })();
    if let Err(error) = result {
        eprintln!("Could not auto-reopen closed apps: {error}");
    }
}

fn spawn_auto_reopen(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || auto_reopen_closed_apps(&app));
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
        let mut notified_five_minute_session: Option<String> = None;
        let mut notified_blocked_apps_session: Option<String> = None;
        // Last successfully loaded settings; a transient read failure keeps
        // enforcing with these instead of dropping protected apps.
        let mut last_settings: Option<settings::Settings> = None;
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

            let mut session_started_for_notification = false;
            let mut transition_error: Option<String> = None;

            // Only hold the session lock while reading or updating the persisted
            // session; enforcement scans processes and can take a moment.
            let (active, settings) = {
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
                flush_retained_violations_locked(&app);
                let settings = load_settings_with_fallback(&app, last_settings.clone());
                last_settings = Some(settings.clone());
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
                    Ok(Some(mut active)) => {
                        let now = unix_now();
                        if active.is_paused()
                            && active.paused_until.is_some_and(|until| until <= now)
                        {
                            active.resume_at(now);
                            if let Err(error) = write_active_session(&path, Some(&active)) {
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
                        }
                        if active.is_expired_at(unix_now()) {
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
                            notified_five_minute_session = None;
                            notified_blocked_apps_session = None;
                            let record_result =
                                record_session_history_locked(&app, &active, active.ends_at, true);
                            let write_result = if record_result.is_ok() {
                                merge_and_clear_previous_session_violations_locked(&app);
                                write_active_session(&path, None)
                            } else {
                                Ok(())
                            };
                            let cleared = record_result.is_ok() && write_result.is_ok();
                            if cleared && settings.notify_expiry {
                                notify::notify(
                                    &app,
                                    "Focus session complete",
                                    "All blocklisted apps are closed. You can reopen them now.",
                                );
                            }
                            let mut errors: Vec<String> = Vec::new();
                            if let Some(error) = teardown_error {
                                errors.push(error);
                            }
                            if let Err(error) = record_result {
                                errors.push(format!("Could not record session history: {error}"));
                            }
                            if let Err(error) = write_result {
                                errors.push(error);
                            }
                            if cleared {
                                update_tray(&app, None);
                                if settings.auto_reopen_closed_apps {
                                    spawn_auto_reopen(&app);
                                }
                            }
                            match if errors.is_empty() {
                                None
                            } else {
                                Some(errors.join("; "))
                            } {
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
                        // Session transitions are handled under the same
                        // session/store locks as the read, so a concurrent
                        // end_session history write cannot race the flush and
                        // an already-ended session is never started here.
                        if last_session_id.as_deref() != Some(active.session_id.as_str()) {
                            let teardown_error = teardown_pending(
                                &app,
                                &mut pending_processes,
                                &mut closed_this_session,
                                &mut recovery_backlog,
                                &mut backlog_deadlines,
                            );
                            publish_pending_closures(&app, &HashMap::new());
                            let begin_error =
                                begin_session_violations_locked(&app, &active.session_id).err();
                            last_session_id = Some(active.session_id.clone());
                            notified_five_minute_session = None;
                            notified_blocked_apps_session = None;
                            session_started_for_notification = settings.notify_session_start;
                            transition_error = match (teardown_error, begin_error) {
                                (Some(teardown), Some(begin)) => {
                                    Some(format!("{teardown}; {begin}"))
                                }
                                (Some(teardown), None) => Some(teardown),
                                (None, Some(begin)) => Some(begin),
                                (None, None) => None,
                            };
                        }
                        (active, settings)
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
                        let had_session = last_session_id.take().is_some();
                        notified_five_minute_session = None;
                        notified_blocked_apps_session = None;
                        merge_and_clear_previous_session_violations_locked(&app);
                        update_tray(&app, None);
                        if had_session && settings.auto_reopen_closed_apps {
                            spawn_auto_reopen(&app);
                        }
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

            if session_started_for_notification {
                notify::notify(
                    &app,
                    "Focus session started",
                    &format!(
                        "{} — {} minutes.",
                        active.activity.name, active.activity.duration_minutes
                    ),
                );
                // A start toast already covers this session; avoid a second
                // burst of "Distracting apps closed" toasts during enforcement.
                notified_blocked_apps_session = Some(active.session_id.clone());
            }

            if active.is_paused() {
                // Pausing suspends enforcement. Confirm any pending exits
                // read-only and publish confirmed closures, then move the
                // remaining pending entries into the read-only recovery
                // backlog so their recovery metadata survives the pause while
                // no enforcement timer or violation carries across it.
                let mut pause_error = transition_error;
                if !pending_processes.is_empty() {
                    let mut confirmed = Vec::new();
                    if let Err(error) = reconcile_pending_exits(
                        &app,
                        &mut pending_processes,
                        &mut closed_this_session,
                        &mut confirmed,
                    ) {
                        let message = format!("Could not confirm closed apps: {error}");
                        pause_error = Some(match pause_error {
                            Some(previous) => format!("{previous}; {message}"),
                            None => message,
                        });
                    }
                    if let Err(error) = capture_closed_app_violations(&app, &confirmed) {
                        let message = format!("Could not save session violations: {error}");
                        pause_error = Some(match pause_error {
                            Some(previous) => format!("{previous}; {message}"),
                            None => message,
                        });
                    }
                    let deadline = Instant::now() + RECOVERY_BACKLOG_WINDOW;
                    for (identity, close) in pending_processes.drain() {
                        recovery_backlog.insert(identity, close);
                        backlog_deadlines.insert(identity, deadline);
                    }
                    publish_pending_closures(&app, &HashMap::new());
                }
                if !closed_this_session.is_empty() {
                    match publish_closed_apps(&app, &closed_this_session) {
                        Ok(()) => closed_this_session.clear(),
                        Err(error) => {
                            let message = format!("Could not save closed apps: {error}");
                            pause_error = Some(match pause_error {
                                Some(previous) => format!("{previous}; {message}"),
                                None => message,
                            });
                        }
                    }
                }
                update_tray(&app, Some(&active));
                set_enforcement_health(
                    &app,
                    EnforcementHealth {
                        session_id: Some(active.session_id.clone()),
                        healthy: pause_error.is_none(),
                        error: pause_error,
                    },
                );
                continue;
            }

            update_tray(&app, Some(&active));

            let remaining = active.remaining_secs(unix_now());
            let planned_duration = active.ends_at.saturating_sub(active.started_at);
            if settings.notify_five_minute_warning
                && planned_duration > 300
                && remaining > 0
                && remaining <= 300
                && notified_five_minute_session.as_deref() != Some(active.session_id.as_str())
            {
                notify::notify(&app, "Five minutes left", "5 minutes left in your session.");
                notified_five_minute_session = Some(active.session_id.clone());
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

            let pending_before: std::collections::HashSet<(u32, i64)> =
                pending_processes.keys().copied().collect();
            let mut runner = SessionEnforcementRunner {
                app: &app,
                session_id: &active.session_id,
            };
            let mut on_pending_change = |pending: &session::PendingProcesses| {
                publish_pending_closures(&app, pending);
            };
            let mut confirmed_exits = Vec::new();
            let outcome = enforce_allowed_apps(
                &active.activity.allowed_apps,
                // Browsers carry the website session: keep them open when
                // the activity allows websites and let Focus Guard
                // restrict destinations inside them.
                settings.browser_exemption_enabled
                    && !activity::canonicalize_allowed_websites(&active.activity.allowed_websites)
                        .is_empty(),
                Duration::from_secs(settings.grace_period_secs),
                &settings.extra_protected_apps,
                &mut pending_processes,
                &mut closed_this_session,
                &mut confirmed_exits,
                &mut on_pending_change,
                &mut runner,
            );
            // Only closures confirmed during this pass belong to the current
            // session; entries retained from an earlier failed publish were
            // captured for their own session already. Capture every confirmed
            // process instance before executable-level deduplication.
            let violation_result = capture_closed_app_violations(&app, &confirmed_exits);
            // With auto-reopen on, closed apps come back on their own at
            // session end, so the "you can reopen them" toast is omitted.
            if settings.notify_blocked_apps
                && !settings.auto_reopen_closed_apps
                && notified_blocked_apps_session.as_deref() != Some(active.session_id.as_str())
                && pending_processes
                    .keys()
                    .any(|identity| !pending_before.contains(identity))
            {
                notify::notify(
                    &app,
                    "Distracting apps closed",
                    "All blocklisted apps are closed. You can reopen them when the session ends.",
                );
                notified_blocked_apps_session = Some(active.session_id.clone());
            }
            // Publish confirmed closures after every pass so a restart
            // cannot lose them while the session is still running. Keep
            // the buffer on write failure so the next pass retries it.
            let publish_result = publish_closed_apps(&app, &closed_this_session);
            if publish_result.is_ok() {
                closed_this_session.clear();
            }
            // Republish the warnings every pass so a long grace countdown
            // keeps ticking in the UI even when nothing else changed.
            publish_pending_closures(&app, &pending_processes);
            let session_id = active.session_id;
            let outcome_completed = matches!(outcome, Ok(EnforcementOutcome::Completed));
            let outcome_inactive = matches!(outcome, Ok(EnforcementOutcome::SessionInactive));
            let mut errors: Vec<String> = Vec::new();
            if let Some(error) = transition_error {
                errors.push(error);
            }
            match outcome {
                Ok(EnforcementOutcome::Completed) => {}
                Ok(EnforcementOutcome::SessionInactive) => {}
                Err(error) => errors.push(error),
            }
            if let Err(error) = publish_result {
                errors.push(format!("Could not save closed apps: {error}"));
            }
            if let Err(error) = violation_result {
                errors.push(format!("Could not save session violations: {error}"));
            }
            if !outcome_inactive || !errors.is_empty() {
                let error = if errors.is_empty() {
                    None
                } else {
                    Some(errors.join("; "))
                };
                set_enforcement_health(
                    &app,
                    EnforcementHealth {
                        session_id: Some(session_id),
                        healthy: error.is_none() && outcome_completed,
                        error,
                    },
                );
            }
        }
    });
}

fn toggle_pause_for_active_session(app: &AppHandle) -> Result<(), String> {
    let session_lock = app.state::<FocusSessionLock>();
    let _guard = session_lock
        .0
        .lock()
        .map_err(|_| "Session state is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(app)?;
    flush_retained_violations_locked(app);
    let path = active_session_file(app)?;
    let Some(mut active) = read_active_session(&path).map_err(|error| error.to_string())? else {
        update_tray(app, None);
        return Ok(());
    };
    let now = unix_now();
    if active.is_expired_at(now) {
        finish_active_session_locked(app, &active)?;
        return Ok(());
    }
    if active.is_paused() {
        active.resume_at(now);
    } else {
        active.paused_at = Some(now);
        active.paused_until = None;
    }
    write_active_session(&path, Some(&active))?;
    update_tray(app, Some(&active));
    Ok(())
}

fn end_active_session_from_tray(app: &AppHandle) -> Result<(), String> {
    let session_lock = app.state::<FocusSessionLock>();
    let _guard = session_lock
        .0
        .lock()
        .map_err(|_| "Session state is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(app)?;
    flush_retained_violations_locked(app);
    let path = active_session_file(app)?;
    match read_active_session(&path).map_err(|error| error.to_string())? {
        Some(active) => finish_active_session_locked(app, &active),
        None => {
            update_tray(app, None);
            Ok(())
        }
    }
}

fn handle_tray_menu_event(app: &AppHandle, id: &str) {
    match id {
        "show" => show_main_window(app),
        "pause" => {
            let app = app.clone();
            // Menu callbacks run on the main thread; do file I/O and menu
            // label updates from a worker thread to avoid blocking it.
            std::thread::spawn(move || {
                if let Err(error) = toggle_pause_for_active_session(&app) {
                    eprintln!("Could not toggle pause from tray: {error}");
                }
            });
        }
        "end" => {
            let app = app.clone();
            std::thread::spawn(move || {
                if let Err(error) = end_active_session_from_tray(&app) {
                    eprintln!("Could not end session from tray: {error}");
                } else {
                    spawn_auto_reopen(&app);
                }
            });
        }
        "quit" => {
            app.state::<QuitRequested>().0.store(true, Ordering::SeqCst);
            app.exit(0);
        }
        _ => {}
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if !argv.iter().any(|arg| arg == "--hidden") {
                show_main_window(app);
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .manage(ActivityStorageLock(Mutex::new(())))
        .manage(FocusSessionLock(Mutex::new(())))
        .manage(EnforcementHealthState(Mutex::new(
            EnforcementHealth::default(),
        )))
        .manage(PendingClosuresState(Mutex::new(Vec::new())))
        .manage(FailedClosedAppsRetry(Mutex::new(Vec::new())))
        .manage(SessionViolationsState::default())
        .manage(QuitRequested(AtomicBool::new(false)))
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let quitting = app.state::<QuitRequested>().0.load(Ordering::SeqCst);
                if !quitting {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(|app| {
            #[cfg(windows)]
            notify::set_app_user_model_id();
            // Keep the browser-guard registration current (pinned Chromium
            // extension ID + Firefox) without asking users to copy IDs or
            // run scripts. Best-effort: retries on the next launch.
            #[cfg(windows)]
            if let Err(error) =
                integration::register_browser_guard(std::env::current_exe().ok().as_deref())
            {
                eprintln!("Could not register browser guard: {error}");
            }
            let show_item =
                tauri::menu::MenuItem::with_id(app, "show", "Show Zanshin", true, None::<&str>)?;
            let pause_item =
                tauri::menu::MenuItem::with_id(app, "pause", "Pause session", false, None::<&str>)?;
            let end_item =
                tauri::menu::MenuItem::with_id(app, "end", "End session", false, None::<&str>)?;
            let quit_item =
                tauri::menu::MenuItem::with_id(app, "quit", "Quit Zanshin", true, None::<&str>)?;
            let menu = tauri::menu::Menu::with_items(
                app,
                &[&show_item, &pause_item, &end_item, &quit_item],
            )?;
            tauri::tray::TrayIconBuilder::with_id("main-tray")
                .icon(
                    app.default_window_icon()
                        .ok_or("missing default window icon")?
                        .clone(),
                )
                .tooltip("Zanshin - no active session")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    handle_tray_menu_event(app, event.id.as_ref());
                })
                .on_tray_icon_event(|tray, event| {
                    if let tauri::tray::TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Left,
                        button_state: tauri::tray::MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                })
                .build(app)?;
            app.manage(TrayMenuState {
                pause: pause_item,
                end: end_item,
            });
            if std::env::args().any(|arg| arg == "--hidden") {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }
            restore_session_violations(app.handle());
            start_session_monitor(app.handle().clone());
            // One silent update check per launch; failures (e.g. no release
            // feed published yet) are logged, never surfaced. Installing
            // stays a deliberate action in Settings.
            {
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    match handle.updater() {
                        Ok(updater) => match updater.check().await {
                            Ok(Some(update)) => {
                                let updates_enabled = settings_file(&handle)
                                    .and_then(|path| settings::load_from_path(&path))
                                    .map(|loaded| loaded.notify_updates)
                                    .unwrap_or(true);
                                if updates_enabled {
                                    notify::notify(
                                        &handle,
                                        "Zanshin update available",
                                        &format!(
                                            "Version {} is available. Open Settings to install it.",
                                            update.version
                                        ),
                                    );
                                }
                            }
                            Ok(None) => {}
                            Err(error) => eprintln!("Update check failed: {error}"),
                        },
                        Err(error) => eprintln!("Updater unavailable: {error}"),
                    }
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_activities,
            add_activity,
            delete_activity,
            update_activity,
            get_app_candidates,
            get_website_candidates,
            get_session_history,
            get_active_session,
            start_session,
            end_session,
            pause_session,
            resume_session,
            extend_session,
            get_settings,
            update_settings,
            get_autostart_enabled,
            set_autostart_enabled,
            get_integration_status,
            register_native_host,
            register_browser_guard,
            register_firefox_host,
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
