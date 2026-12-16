mod activity;
use activity::{Activity, ActivityInput};
use fs2::FileExt;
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

fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), String> {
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
    storage_lock: State<'_, Mutex<()>>,
) -> Result<Vec<Activity>, String> {
    let _guard = storage_lock
        .lock()
        .map_err(|_| "Activity storage is unavailable.".to_string())?;
    let _store_lock = acquire_store_lock(&app)?;

    read_activities(&app)
}

#[tauri::command]
fn add_activity(
    activity: ActivityInput,
    app: AppHandle,
    storage_lock: State<'_, Mutex<()>>,
) -> Result<Activity, String> {
    let _guard = storage_lock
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
    storage_lock: State<'_, Mutex<()>>,
) -> Result<(), String> {
    let _guard = storage_lock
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
    storage_lock: State<'_, Mutex<()>>,
) -> Result<Activity, String> {
    let _guard = storage_lock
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(Mutex::new(()))
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            get_activities,
            add_activity,
            delete_activity,
            update_activity
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
