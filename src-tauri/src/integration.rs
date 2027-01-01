//! Browser guard integration status and native-host registration.
//!
//! The desktop app bundles `zanshin-native-host.exe` and the extension files.
//! This module reports whether each supported browser has the native host
//! registered and whether the extension recently connected, and it can write
//! the per-user native messaging registration without running PowerShell.

use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const HOST_NAME: &str = "com.tarek.zanshin";
pub const BROWSER_CHROME: &str = "Chrome";
pub const BROWSER_EDGE: &str = "Edge";
pub const BROWSER_BRAVE: &str = "Brave";
pub const BROWSER_OPERA: &str = "Opera";
pub const BROWSER_ARC: &str = "Arc";
pub const BROWSER_FIREFOX: &str = "Firefox";
pub const FIREFOX_ADDON_ID: &str = "zanshin-focus-guard@zanshin.local";
/// Stable Chromium extension ID derived from the `key` pinned in
/// `extension/manifest.json`, so unpacked loads get the same ID from any
/// folder/profile and Zanshin can register it without user input.
pub const PINNED_CHROMIUM_EXTENSION_ID: &str = "ieebkimalkobjnkhagllclndigjcohcj";

const CHROMIUM_BROWSER_KEYS: &[(&str, &str)] = &[
    (
        BROWSER_CHROME,
        r"Software\Google\Chrome\NativeMessagingHosts\com.tarek.zanshin",
    ),
    (
        BROWSER_EDGE,
        r"Software\Microsoft\Edge\NativeMessagingHosts\com.tarek.zanshin",
    ),
    (
        BROWSER_BRAVE,
        r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.tarek.zanshin",
    ),
    (
        BROWSER_OPERA,
        r"Software\Opera Software\Opera Stable\NativeMessagingHosts\com.tarek.zanshin",
    ),
    (
        BROWSER_ARC,
        r"Software\ArcBrowser\Arc\NativeMessagingHosts\com.tarek.zanshin",
    ),
];

const FIREFOX_KEY: &str = r"Software\Mozilla\NativeMessagingHosts\com.tarek.zanshin";
const FIREFOX_MANIFEST_FILE: &str = "com.tarek.zanshin.firefox.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BrowserRegistration {
    pub browser: String,
    pub registered: bool,
    pub manifest_path: Option<String>,
    pub manifest_valid: bool,
    pub host_executable: Option<String>,
    pub allowed_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IntegrationStatus {
    pub host_executable_present: bool,
    pub host_executable_path: Option<String>,
    pub native_host_dir: Option<String>,
    pub extension_dir: Option<String>,
    pub firefox_extension_dir: Option<String>,
    pub install_script_path: Option<String>,
    pub registered_extension_ids: Vec<String>,
    pub last_connection_at: Option<u64>,
    pub last_connection_extension_id: Option<String>,
    pub browsers: Vec<BrowserRegistration>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct LastConnection {
    extension_id: String,
    last_seen: u64,
}

pub fn validate_extension_id(extension_id: &str) -> Result<String, String> {
    let normalized = extension_id.trim().to_ascii_lowercase();
    if !is_chromium_extension_id(&normalized) {
        return Err("Invalid Chromium extension ID: expected 32 letters from a to p.".to_string());
    }
    Ok(normalized)
}

fn is_chromium_extension_id(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|byte| (b'a'..=b'p').contains(&byte))
}

fn local_app_data() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

pub fn native_host_dir() -> Option<PathBuf> {
    local_app_data().map(|base| base.join("Zanshin").join("NativeMessaging"))
}

fn candidate_roots(current_exe: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(exe) = current_exe {
        let mut directory = exe.parent().map(Path::to_path_buf);
        for _ in 0..4 {
            if let Some(current) = directory {
                roots.push(current.clone());
                directory = current.parent().map(Path::to_path_buf);
            }
        }
    }
    if let Some(local) = local_app_data() {
        roots.push(local.join("Zanshin"));
    }
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        roots.push(PathBuf::from(program_files).join("Zanshin"));
    }
    roots
}

pub fn locate_host_executable(current_exe: Option<&Path>) -> Option<PathBuf> {
    let roots = candidate_roots(current_exe);
    let mut candidates = Vec::new();
    for root in &roots {
        candidates.push(root.join("zanshin-native-host.exe"));
        candidates.push(
            root.join("target")
                .join("release")
                .join("zanshin-native-host.exe"),
        );
        candidates.push(
            root.join("target")
                .join("debug")
                .join("zanshin-native-host.exe"),
        );
    }
    if let Some(dir) = native_host_dir() {
        candidates.push(dir.join("zanshin-native-host.exe"));
    }
    candidates.into_iter().find(|path| path.is_file())
}

pub fn locate_extension_dir(current_exe: Option<&Path>) -> Option<PathBuf> {
    candidate_roots(current_exe)
        .into_iter()
        .map(|root| root.join("extension"))
        .find(|path| path.join("manifest.json").is_file())
}

pub fn locate_firefox_extension_dir(current_exe: Option<&Path>) -> Option<PathBuf> {
    candidate_roots(current_exe)
        .into_iter()
        .map(|root| root.join("extension-firefox"))
        .find(|path| path.join("manifest.json").is_file())
}

pub fn locate_install_script(current_exe: Option<&Path>) -> Option<PathBuf> {
    candidate_roots(current_exe)
        .into_iter()
        .map(|root| root.join("scripts").join("install-native-host.ps1"))
        .find(|path| path.is_file())
}

fn read_registry_string(root_key: &str, value_name: Option<&str>) -> Option<String> {
    registry_read_string(root_key, value_name)
}

fn read_allowed_ids() -> Vec<String> {
    let Some(dir) = native_host_dir() else {
        return Vec::new();
    };
    match fs::read_to_string(dir.join("allowed-extension-ids.txt")) {
        Ok(contents) => contents
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn read_last_connection() -> Option<LastConnection> {
    let dir = native_host_dir()?;
    let contents = fs::read_to_string(dir.join("last_connection.json")).ok()?;
    serde_json::from_str(&contents).ok()
}

fn extract_allowed_ids(manifest: &serde_json::Value) -> Vec<String> {
    let mut ids = Vec::new();
    if let Some(origins) = manifest.get("allowed_origins").and_then(|v| v.as_array()) {
        for origin in origins.iter().filter_map(|v| v.as_str()) {
            let trimmed = origin.trim();
            if let Some(rest) = trimmed.strip_prefix("chrome-extension://") {
                let id = rest.trim_end_matches('/');
                if !id.is_empty() {
                    ids.push(id.to_string());
                }
            }
        }
    }
    if let Some(extensions) = manifest
        .get("allowed_extensions")
        .and_then(|v| v.as_array())
    {
        for extension in extensions.iter().filter_map(|v| v.as_str()) {
            let trimmed = extension.trim();
            if !trimmed.is_empty() {
                ids.push(trimmed.to_string());
            }
        }
    }
    ids
}

fn describe_manifest(manifest_path: &Path) -> (bool, Option<String>, Vec<String>) {
    let Ok(contents) = fs::read_to_string(manifest_path) else {
        return (false, None, Vec::new());
    };
    let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&contents) else {
        return (false, None, Vec::new());
    };
    let name_ok = manifest.get("name").and_then(|v| v.as_str()) == Some(HOST_NAME);
    let type_ok = manifest.get("type").and_then(|v| v.as_str()) == Some("stdio");
    let host_path = manifest
        .get("path")
        .and_then(|v| v.as_str())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let host_exists = host_path
        .as_deref()
        .is_some_and(|path| Path::new(path).is_file());
    let allowed_ids = extract_allowed_ids(&manifest);
    let list_ok = !allowed_ids.is_empty();
    (
        name_ok && type_ok && host_exists && list_ok,
        host_path,
        allowed_ids,
    )
}

fn browser_status(browser: &str, key_path: &str) -> BrowserRegistration {
    let manifest_path = read_registry_string(key_path, None);
    let registered = manifest_path.is_some();
    let (manifest_valid, host_executable, allowed_ids) = match manifest_path.as_deref() {
        Some(path) => describe_manifest(Path::new(path)),
        None => (false, None, Vec::new()),
    };
    BrowserRegistration {
        browser: browser.to_string(),
        registered,
        manifest_path,
        manifest_valid,
        host_executable,
        allowed_ids,
    }
}

pub fn status(current_exe: Option<&Path>) -> IntegrationStatus {
    let host_executable = locate_host_executable(current_exe);
    let allowed_ids = read_allowed_ids();
    let last_connection = read_last_connection();
    let mut browsers: Vec<BrowserRegistration> = CHROMIUM_BROWSER_KEYS
        .iter()
        .map(|(browser, key)| browser_status(browser, key))
        .collect();
    browsers.push(browser_status(BROWSER_FIREFOX, FIREFOX_KEY));

    IntegrationStatus {
        host_executable_present: host_executable.is_some(),
        host_executable_path: host_executable.map(|path| path.display().to_string()),
        native_host_dir: native_host_dir().map(|path| path.display().to_string()),
        extension_dir: locate_extension_dir(current_exe).map(|path| path.display().to_string()),
        firefox_extension_dir: locate_firefox_extension_dir(current_exe)
            .map(|path| path.display().to_string()),
        install_script_path: locate_install_script(current_exe)
            .map(|path| path.display().to_string()),
        registered_extension_ids: allowed_ids,
        last_connection_at: last_connection.as_ref().map(|entry| entry.last_seen),
        last_connection_extension_id: last_connection.map(|entry| entry.extension_id),
        browsers,
    }
}

fn build_chromium_manifest(host_path: &str, ids: &[String]) -> serde_json::Value {
    serde_json::json!({
        "name": HOST_NAME,
        "description": "Zanshin focus-session website enforcement",
        "path": host_path,
        "type": "stdio",
        "allowed_origins": ids
            .iter()
            .map(|id| format!("chrome-extension://{id}/"))
            .collect::<Vec<_>>(),
    })
}

fn build_firefox_manifest(host_path: &str, addon_id: &str) -> serde_json::Value {
    serde_json::json!({
        "name": HOST_NAME,
        "description": "Zanshin focus-session website enforcement",
        "path": host_path,
        "type": "stdio",
        "allowed_extensions": [addon_id],
    })
}

fn write_allowed_ids(dir: &Path, ids: &[String]) -> Result<(), String> {
    let contents = ids.join("\n");
    fs::write(dir.join("allowed-extension-ids.txt"), contents)
        .map_err(|error| format!("Failed to write allowed extension IDs: {error}"))
}

fn write_manifest(path: &Path, manifest: &serde_json::Value) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(manifest)
        .map_err(|error| format!("Failed to serialize native host manifest: {error}"))?;
    crate::write_atomically(path, &bytes)
}

fn install_host_executable(current_exe: Option<&Path>) -> Result<(PathBuf, PathBuf), String> {
    let source = locate_host_executable(current_exe).ok_or_else(|| {
        "Native host executable not found. Build it with `npm run build:native-host` or install the app."
            .to_string()
    })?;
    let dir = native_host_dir().ok_or_else(|| "LOCALAPPDATA is not available.".to_string())?;
    fs::create_dir_all(&dir)
        .map_err(|error| format!("Failed to create native messaging directory: {error}"))?;

    let host_path = dir.join("zanshin-native-host.exe");
    // Skip the copy when the installed host is already identical: the file
    // cannot be overwritten while a connected extension is using it.
    if !same_file(&source, &host_path) && !files_equal(&source, &host_path) {
        if let Err(error) = fs::copy(&source, &host_path) {
            // An upgrade while a browser still runs the old host: keep the
            // existing host binary and still update the registration below;
            // the copy is retried on the next launch / Connect action.
            if !host_path.is_file() {
                return Err(format!("Failed to install native host executable: {error}"));
            }
            eprintln!(
                "Could not update native host executable ({error}); keeping the existing host."
            );
        }
    }
    Ok((dir, host_path))
}

/// Write the allowed list plus the Chromium and Firefox manifests, and point
/// every supported browser's native messaging key at the right manifest.
fn write_native_host_registration(
    dir: &Path,
    host_path: &Path,
    ids: &[String],
) -> Result<(), String> {
    write_allowed_ids(dir, ids)?;
    let host_path_text = host_path.display().to_string();

    let chromium_ids: Vec<String> = ids
        .iter()
        .filter(|id| is_chromium_extension_id(id))
        .cloned()
        .collect();
    if !chromium_ids.is_empty() {
        let manifest_path = dir.join(format!("{HOST_NAME}.json"));
        let manifest = build_chromium_manifest(&host_path_text, &chromium_ids);
        write_manifest(&manifest_path, &manifest)?;
        let manifest_path_text = manifest_path.display().to_string();
        for (_, key_path) in CHROMIUM_BROWSER_KEYS {
            registry_write_string(key_path, &manifest_path_text)?;
        }
    }

    let firefox_manifest_path = dir.join(FIREFOX_MANIFEST_FILE);
    let firefox_manifest = build_firefox_manifest(&host_path_text, FIREFOX_ADDON_ID);
    write_manifest(&firefox_manifest_path, &firefox_manifest)?;
    registry_write_string(FIREFOX_KEY, &firefox_manifest_path.display().to_string())
}

fn push_unique_id(ids: &mut Vec<String>, id: &str) {
    if !ids.iter().any(|existing| existing == id) {
        ids.push(id.to_string());
    }
}

pub fn register_native_host(
    extension_id: &str,
    current_exe: Option<&Path>,
) -> Result<IntegrationStatus, String> {
    let id = validate_extension_id(extension_id)?;
    let (dir, host_path) = install_host_executable(current_exe)?;
    let mut ids = read_allowed_ids();
    push_unique_id(&mut ids, &id);
    push_unique_id(&mut ids, FIREFOX_ADDON_ID);
    write_native_host_registration(&dir, &host_path, &ids)?;
    Ok(status(current_exe))
}

/// Registers the pinned Chromium extension ID (plus Firefox). Used at
/// startup so users never have to copy an extension ID or run a script;
/// previously registered IDs are preserved.
pub fn register_browser_guard(current_exe: Option<&Path>) -> Result<IntegrationStatus, String> {
    register_native_host(PINNED_CHROMIUM_EXTENSION_ID, current_exe)
}

pub fn register_firefox_host(current_exe: Option<&Path>) -> Result<IntegrationStatus, String> {
    let (dir, host_path) = install_host_executable(current_exe)?;
    let mut ids = read_allowed_ids();
    push_unique_id(&mut ids, FIREFOX_ADDON_ID);
    write_native_host_registration(&dir, &host_path, &ids)?;
    Ok(status(current_exe))
}

fn same_file(first: &Path, second: &Path) -> bool {
    match (fs::canonicalize(first), fs::canonicalize(second)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn files_equal(first: &Path, second: &Path) -> bool {
    let Ok(a) = fs::read(first) else {
        return false;
    };
    let Ok(b) = fs::read(second) else {
        return false;
    };
    a == b
}

#[cfg(windows)]
mod platform {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
    };

    fn to_wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }

    fn wide_slice_to_string(units: &[u16]) -> String {
        let end = units
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(units.len());
        String::from_utf16_lossy(&units[..end])
    }

    pub(super) fn read_string(path: &str, value_name: Option<&str>) -> Option<String> {
        let path_wide = to_wide(path);
        let mut key = HKEY::default();
        // SAFETY: path_wide is null-terminated and key is a live out pointer.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(path_wide.as_ptr()),
                None,
                KEY_READ,
                &mut key,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let name_wide = value_name.map(to_wide);
        let name_ptr = match name_wide.as_deref() {
            Some(wide) => PCWSTR(wide.as_ptr()),
            None => PCWSTR::null(),
        };
        let mut value_type = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        // SAFETY: name_ptr is null or valid for the duration of the call.
        let query_status = unsafe {
            RegQueryValueExW(
                key,
                name_ptr,
                None,
                Some(&mut value_type),
                None,
                Some(&mut size),
            )
        };
        let result = if query_status != ERROR_SUCCESS
            || size == 0
            || size > 1024 * 1024
            || value_type != REG_SZ
        {
            None
        } else {
            let mut buffer = vec![0u8; size as usize];
            // SAFETY: buffer is writable for size bytes.
            let read_status = unsafe {
                RegQueryValueExW(
                    key,
                    name_ptr,
                    None,
                    Some(&mut value_type),
                    Some(buffer.as_mut_ptr()),
                    Some(&mut size),
                )
            };
            if read_status != ERROR_SUCCESS {
                None
            } else {
                let units: Vec<u16> = buffer[..(size as usize).min(buffer.len())]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|chunk| u16::from_le_bytes(*chunk))
                    .collect();
                let text = wide_slice_to_string(&units).trim().to_string();
                (!text.is_empty()).then_some(text)
            }
        };
        // SAFETY: key was opened successfully and is closed once.
        unsafe {
            let _ = RegCloseKey(key);
        }
        result
    }

    pub(super) fn write_string(path: &str, value: &str) -> Result<(), String> {
        let path_wide = to_wide(path);
        let mut key = HKEY::default();
        // SAFETY: path_wide is null-terminated and key is a live out pointer.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(path_wide.as_ptr()),
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut key,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!(
                "Failed to create native messaging registry key {path} (error {})",
                status.0
            ));
        }
        let units: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
        let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        // SAFETY: bytes holds a null-terminated UTF-16 string.
        let write_status =
            unsafe { RegSetValueExW(key, PCWSTR::null(), None, REG_SZ, Some(bytes.as_slice())) };
        // SAFETY: key was opened successfully and is closed once.
        unsafe {
            let _ = RegCloseKey(key);
        }
        if write_status != ERROR_SUCCESS {
            return Err(format!(
                "Failed to write native messaging registry key {path} (error {})",
                write_status.0
            ));
        }
        Ok(())
    }
}

#[cfg(windows)]
fn registry_read_string(path: &str, value_name: Option<&str>) -> Option<String> {
    platform::read_string(path, value_name)
}

#[cfg(windows)]
fn registry_write_string(path: &str, value: &str) -> Result<(), String> {
    platform::write_string(path, value)
}

#[cfg(not(windows))]
fn registry_read_string(_path: &str, _value_name: Option<&str>) -> Option<String> {
    None
}

#[cfg(not(windows))]
fn registry_write_string(_path: &str, _value: &str) -> Result<(), String> {
    Err("Browser guard registration is only supported on Windows.".to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        build_chromium_manifest, build_firefox_manifest, extract_allowed_ids, files_equal,
        validate_extension_id, FIREFOX_ADDON_ID, HOST_NAME, PINNED_CHROMIUM_EXTENSION_ID,
    };

    #[test]
    fn validates_chromium_extension_ids() {
        assert_eq!(
            validate_extension_id("  lkbplcbpiehlnfogkiajohhngibfjieg ").unwrap(),
            "lkbplcbpiehlnfogkiajohhngibfjieg"
        );
        assert!(validate_extension_id("short").is_err());
        assert!(validate_extension_id("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz").is_err());
        assert!(validate_extension_id("lkbplcbpiehlnfogkiajohhngibfjie0").is_err());
    }

    #[test]
    fn pinned_chromium_id_is_valid() {
        // Must match the ID derived from the `key` in extension/manifest.json
        // (asserted by the extension tests).
        assert_eq!(
            validate_extension_id(PINNED_CHROMIUM_EXTENSION_ID).unwrap(),
            "ieebkimalkobjnkhagllclndigjcohcj"
        );
    }

    #[test]
    fn files_equal_compares_contents() {
        let dir = std::env::temp_dir().join(format!("zanshin-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.bin");
        let b = dir.join("b.bin");
        let c = dir.join("c.bin");
        std::fs::write(&a, b"same").unwrap();
        std::fs::write(&b, b"same").unwrap();
        std::fs::write(&c, b"diff").unwrap();
        assert!(files_equal(&a, &b));
        assert!(!files_equal(&a, &c));
        assert!(!files_equal(&a, &dir.join("missing.bin")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extracts_ids_from_origins_and_extensions() {
        let manifest = serde_json::json!({
            "allowed_origins": ["chrome-extension://abcdefghijklmnopabcdefghijklmnop/"],
            "allowed_extensions": ["zanshin-focus-guard@zanshin.local"]
        });
        assert_eq!(
            extract_allowed_ids(&manifest),
            vec![
                "abcdefghijklmnopabcdefghijklmnop".to_string(),
                "zanshin-focus-guard@zanshin.local".to_string()
            ]
        );
    }

    #[test]
    fn builds_chromium_manifest_with_origins() {
        let manifest = build_chromium_manifest(
            r"C:\Users\test\AppData\Local\Zanshin\NativeMessaging\zanshin-native-host.exe",
            &[
                "abcdefghijklmnopabcdefghijklmnop".to_string(),
                "lkbplcbpiehlnfogkiajohhngibfjieg".to_string(),
            ],
        );
        assert_eq!(manifest["name"], HOST_NAME);
        assert_eq!(manifest["type"], "stdio");
        assert_eq!(manifest["allowed_origins"].as_array().unwrap().len(), 2);
        assert_eq!(
            manifest["allowed_origins"][0],
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/"
        );
    }

    #[test]
    fn builds_firefox_manifest_with_addon_id() {
        let manifest = build_firefox_manifest(
            r"C:\Users\test\AppData\Local\Zanshin\NativeMessaging\zanshin-native-host.exe",
            FIREFOX_ADDON_ID,
        );
        assert_eq!(manifest["name"], HOST_NAME);
        assert_eq!(manifest["type"], "stdio");
        assert_eq!(
            manifest["allowed_extensions"][0],
            "zanshin-focus-guard@zanshin.local"
        );
        assert!(manifest.get("allowed_origins").is_none());
    }
}
