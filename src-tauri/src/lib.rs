mod activity;
use activity::{Activity, ActivityInput};
use std::{
    fs::{self, File},
    io::Write,
    path::PathBuf,
    sync::Mutex,
};
use tauri::{AppHandle, Manager, State};

fn activities_file(app: &AppHandle) -> Result<PathBuf, String> {
    let mut path = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data directory: {err}"))?;

    fs::create_dir_all(&path)
        .map_err(|err| format!("Failed to create app data directory: {err}"))?;
    path.push("activities.json");

    if !path.exists() {
        write_activities_file(&path, &[])?;
    }

    Ok(path)
}

fn read_activities(app: &AppHandle) -> Result<Vec<Activity>, String> {
    let path = activities_file(app)?;
    let contents = fs::read_to_string(&path)
        .map_err(|err| format!("Failed to read activities.json: {err}"))?;

    serde_json::from_str(&contents)
        .map_err(|err| format!("activities.json contains invalid data: {err}"))
}

fn write_activities_file(path: &PathBuf, activities: &[Activity]) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(activities)
        .map_err(|err| format!("Failed to serialize activities: {err}"))?;

    let mut temporary_path = path.clone();
    temporary_path.set_extension("json.tmp");

    let mut file = File::create(&temporary_path)
        .map_err(|err| format!("Failed to create temporary activity file: {err}"))?;
    file.write_all(&json)
        .map_err(|err| format!("Failed to write temporary activity file: {err}"))?;
    file.sync_all()
        .map_err(|err| format!("Failed to flush temporary activity file: {err}"))?;
    drop(file);

    fs::rename(&temporary_path, path)
        .map_err(|err| format!("Failed to replace activities.json: {err}"))
}

fn write_activities(app: &AppHandle, activities: &[Activity]) -> Result<(), String> {
    let path = activities_file(app)?;
    write_activities_file(&path, activities)
}

#[tauri::command]
fn get_activities(
    app: AppHandle,
    storage_lock: State<'_, Mutex<()>>,
) -> Result<Vec<Activity>, String> {
    let _guard = storage_lock
        .lock()
        .map_err(|_| "Activity storage is unavailable.".to_string())?;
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

    let mut activities = read_activities(&app)?;
    let next_id = activities
        .iter()
        .map(|existing| existing.id)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| "No more activity IDs are available.".to_string())?;

    let activity = activity.into_activity(next_id)?;
    activities.push(activity.clone());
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
