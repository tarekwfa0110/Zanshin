//! Discovery of app and website candidates for the activity editor.
//!
//! Everything here is local and read-only. Browser bookmarks are only read
//! when the user explicitly opts in, and only domains/titles are returned.

use crate::activity::{canonicalize_allowed_websites, normalize_website_domain};
use serde::Serialize;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

const SOURCE_RUNNING: &str = "running";
const SOURCE_INSTALLED: &str = "installed";
const SOURCE_SHORTCUT: &str = "shortcut";
const SOURCE_ACTIVITY: &str = "activity";
const SOURCE_BOOKMARK: &str = "bookmark";
const SOURCE_SUGGESTED: &str = "suggested";

const NAME_RANK_STEM: u8 = 5;
const NAME_RANK_RUNNING_DESCRIPTION: u8 = 12;
const NAME_RANK_APP_PATHS_DESCRIPTION: u8 = 15;
const NAME_RANK_SHORTCUT: u8 = 20;
const NAME_RANK_UNINSTALL: u8 = 30;

const SOURCE_SUGGESTED_WEBSITES: &[(&str, &str)] = &[
    ("github.com", "GitHub"),
    ("docs.rs", "docs.rs"),
    ("crates.io", "crates.io"),
    ("rust-lang.org", "Rust"),
    ("learn.microsoft.com", "Microsoft Learn"),
    ("developer.mozilla.org", "MDN Web Docs"),
    ("stackoverflow.com", "Stack Overflow"),
    ("wikipedia.org", "Wikipedia"),
    ("arxiv.org", "arXiv"),
    ("scholar.google.com", "Google Scholar"),
    ("khanacademy.org", "Khan Academy"),
    ("coursera.org", "Coursera"),
    ("edx.org", "edX"),
    ("leetcode.com", "LeetCode"),
    ("hackerrank.com", "HackerRank"),
    ("notion.so", "Notion"),
    ("figma.com", "Figma"),
    ("docs.google.com", "Google Docs"),
    ("drive.google.com", "Google Drive"),
    ("calendar.google.com", "Google Calendar"),
    ("mail.google.com", "Gmail"),
    ("claude.ai", "Claude"),
    ("chatgpt.com", "ChatGPT"),
    ("youtube.com", "YouTube"),
    ("news.ycombinator.com", "Hacker News"),
    ("medium.com", "Medium"),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppCandidate {
    pub exe: String,
    pub name: String,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WebsiteCandidate {
    pub domain: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub source: String,
}

struct AppSeed {
    exe: String,
    name: Option<String>,
    name_rank: u8,
    source: &'static str,
    path: Option<String>,
}

struct AppEntry {
    exe: String,
    name: String,
    name_rank: u8,
    source_rank: u8,
    source: &'static str,
    path: Option<String>,
}

fn source_rank(source: &str) -> u8 {
    match source {
        SOURCE_RUNNING => 0,
        SOURCE_INSTALLED => 1,
        SOURCE_SHORTCUT => 2,
        SOURCE_ACTIVITY => 0,
        SOURCE_BOOKMARK => 1,
        SOURCE_SUGGESTED => 2,
        _ => 3,
    }
}

fn default_app_name(exe: &str) -> String {
    let stem = exe.strip_suffix(".exe").unwrap_or(exe);
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => stem.to_string(),
    }
}

/// Normalizes a discovered executable name to the lowercase `name.exe` form
/// the enforcement layer matches, rejecting paths/invalid names and processes
/// that enforcement protects (so the picker never suggests useless entries).
fn canonical_exe(name: &str) -> Option<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let exe = if lower.ends_with(".exe") {
        lower
    } else {
        format!("{lower}.exe")
    };
    crate::activity::validate_allowed_app_entries(std::slice::from_ref(&exe)).ok()?;
    if crate::session::is_protected_process_name(&exe) {
        return None;
    }
    Some(exe)
}

fn merge_app_seeds(seeds: Vec<AppSeed>) -> Vec<AppCandidate> {
    let mut merged: HashMap<String, AppEntry> = HashMap::new();
    for seed in seeds {
        let Some(exe) = canonical_exe(&seed.exe) else {
            continue;
        };
        let fallback_name = default_app_name(&exe);
        let has_explicit_name = seed
            .name
            .as_ref()
            .is_some_and(|name| !name.trim().is_empty());
        let candidate_name = seed
            .name
            .as_ref()
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| fallback_name.clone());
        let name_rank = if has_explicit_name {
            seed.name_rank
        } else {
            NAME_RANK_STEM
        };
        let candidate_source_rank = source_rank(seed.source);

        match merged.get_mut(&exe) {
            Some(existing) => {
                if candidate_source_rank < existing.source_rank {
                    existing.source_rank = candidate_source_rank;
                    existing.source = seed.source;
                }
                if name_rank > existing.name_rank {
                    existing.name = candidate_name;
                    existing.name_rank = name_rank;
                }
                if existing.path.is_none() {
                    existing.path = seed.path;
                }
            }
            None => {
                merged.insert(
                    exe.clone(),
                    AppEntry {
                        exe,
                        name: candidate_name,
                        name_rank,
                        source_rank: candidate_source_rank,
                        source: seed.source,
                        path: seed.path,
                    },
                );
            }
        }
    }

    let mut candidates: Vec<AppCandidate> = merged
        .into_values()
        .map(|entry| AppCandidate {
            exe: entry.exe,
            name: entry.name,
            source: entry.source.to_string(),
            path: entry.path,
        })
        .collect();
    candidates.sort_by(|a, b| {
        source_rank(&a.source)
            .cmp(&source_rank(&b.source))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.exe.cmp(&b.exe))
    });
    candidates
}

/// Expands `%VAR%` references (used by registry paths) without Win32 calls.
fn expand_env_vars(input: &str) -> String {
    let mut result = String::new();
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        result.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) if end > 0 => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(value) => result.push_str(&value),
                    Err(_) => {
                        result.push('%');
                        result.push_str(name);
                        result.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                result.push('%');
                rest = after;
            }
        }
    }
    result.push_str(rest);
    result
}

/// Extracts an executable path from a registry `DisplayIcon` value such as
/// `"C:\Program Files\App\app.exe",0` or `%ProgramFiles%\App\app.exe`.
fn parse_executable_from_icon(value: &str) -> Option<String> {
    let expanded = expand_env_vars(value.trim());
    let trimmed = expanded.trim();
    let trimmed = trimmed.strip_prefix('@').unwrap_or(trimmed);
    let path_part = if let Some(quoted) = trimmed.strip_prefix('"') {
        quoted.split('"').next().unwrap_or(quoted)
    } else if let Some((before, suffix)) = trimmed.rsplit_once(',') {
        let suffix = suffix.trim();
        if !suffix.is_empty() && suffix.chars().all(|character| character.is_ascii_digit()) {
            before.trim()
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    let path = path_part.trim();
    if path.is_empty() || !path.to_ascii_lowercase().ends_with(".exe") {
        return None;
    }
    Some(path.to_string())
}

fn comparable_name(value: &str) -> String {
    value
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .flat_map(|character| character.to_lowercase())
        .collect()
}

fn find_exe_in_install_location(location: &str, display_name: &str) -> Option<String> {
    let location = expand_env_vars(location.trim().trim_matches('"'));
    let directory = Path::new(&location);
    let entries = fs::read_dir(directory).ok()?;
    let wanted = comparable_name(display_name);
    let mut fallback: Option<String> = None;
    let mut exe_count = 0usize;
    for entry in entries.flatten().take(500) {
        let path = entry.path();
        let is_file = entry
            .file_type()
            .map(|kind| kind.is_file())
            .unwrap_or(false);
        if !is_file || !path.is_file() {
            continue;
        }
        let is_exe = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
        if !is_exe {
            continue;
        }
        exe_count += 1;
        let Some(file_name) = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
        else {
            continue;
        };
        let stem = path
            .file_stem()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let comparable_stem = comparable_name(&stem);
        if !wanted.is_empty()
            && (comparable_stem == wanted
                || (comparable_stem.len() >= 3 && wanted.contains(&comparable_stem)))
        {
            return Some(path.to_string_lossy().to_string());
        }
        if fallback.is_none() {
            fallback = Some(file_name);
        }
    }
    if exe_count == 1 {
        return fallback.and_then(|file_name| {
            directory
                .join(file_name)
                .to_str()
                .map(|value| value.to_string())
        });
    }
    None
}

fn strip_www(domain: String) -> String {
    if let Some(rest) = domain.strip_prefix("www.") {
        if rest.contains('.') && !rest.is_empty() {
            return rest.to_string();
        }
    }
    domain
}

/// Extracts a canonical domain from a bookmark URL; non-HTTP(S) URLs and
/// invalid hosts are ignored.
fn bookmark_domain(url: &str) -> Option<String> {
    let domain = normalize_website_domain(url).ok()?;
    Some(strip_www(domain))
}

fn collect_chrome_bookmark_node(node: &serde_json::Value, out: &mut Vec<(String, String)>) {
    let Some(object) = node.as_object() else {
        return;
    };
    if object.get("type").and_then(serde_json::Value::as_str) == Some("url") {
        if let (Some(url), Some(name)) = (
            object.get("url").and_then(serde_json::Value::as_str),
            object.get("name").and_then(serde_json::Value::as_str),
        ) {
            out.push((url.to_string(), name.trim().to_string()));
        }
    }
    if let Some(children) = object.get("children").and_then(serde_json::Value::as_array) {
        for child in children {
            collect_chrome_bookmark_node(child, out);
        }
    }
}

fn parse_chrome_bookmarks(contents: &str, out: &mut Vec<(String, String)>) {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(contents) else {
        return;
    };
    let Some(roots) = parsed.get("roots").and_then(serde_json::Value::as_object) else {
        return;
    };
    for root in roots.values() {
        collect_chrome_bookmark_node(root, out);
    }
}

fn collect_chrome_bookmarks(out: &mut Vec<(String, String)>) {
    let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let base = PathBuf::from(local_app_data);
    for relative in [
        r"Google\Chrome\User Data",
        r"Microsoft\Edge\User Data",
        r"Chromium\User Data",
    ] {
        let user_data = base.join(relative);
        let Ok(entries) = fs::read_dir(&user_data) else {
            continue;
        };
        for entry in entries.flatten().take(64) {
            let bookmark_file = entry.path().join("Bookmarks");
            let Ok(metadata) = fs::metadata(&bookmark_file) else {
                continue;
            };
            if !metadata.is_file() || metadata.len() > 64 * 1024 * 1024 {
                continue;
            }
            if let Ok(contents) = fs::read_to_string(&bookmark_file) {
                parse_chrome_bookmarks(&contents, out);
            }
        }
    }
}

#[cfg(windows)]
fn collect_firefox_bookmarks(out: &mut Vec<(String, String)>) {
    use rusqlite::{Connection, OpenFlags};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COPY_COUNTER: AtomicU64 = AtomicU64::new(0);

    let Some(app_data) = std::env::var_os("APPDATA") else {
        return;
    };
    let profiles = PathBuf::from(app_data).join(r"Mozilla\Firefox\Profiles");
    let Ok(entries) = fs::read_dir(&profiles) else {
        return;
    };
    let mut counter = COPY_COUNTER.fetch_add(1, Ordering::Relaxed);
    for entry in entries.flatten().take(64) {
        let source = entry.path().join("places.sqlite");
        let Ok(metadata) = fs::metadata(&source) else {
            continue;
        };
        if !metadata.is_file() || metadata.len() > 512 * 1024 * 1024 {
            continue;
        }
        let copy_name = format!("zanshin-places-{}-{counter}.sqlite", std::process::id());
        counter += 1;
        let copy = std::env::temp_dir().join(&copy_name);
        if fs::copy(&source, &copy).is_err() {
            continue;
        }
        let source_wal = PathBuf::from(format!("{}-wal", source.to_string_lossy()));
        let wal_copy = PathBuf::from(format!("{}-wal", copy.to_string_lossy()));
        if source_wal.is_file() {
            let _ = fs::copy(&source_wal, &wal_copy);
        }
        let shm_copy = PathBuf::from(format!("{}-shm", copy.to_string_lossy()));

        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        if let Ok(connection) = Connection::open_with_flags(&copy, flags) {
            let query = "SELECT p.url, COALESCE(b.title, '') \
                         FROM moz_bookmarks b JOIN moz_places p ON b.fk = p.id \
                         WHERE b.type = 1";
            if let Ok(mut statement) = connection.prepare(query) {
                if let Ok(rows) = statement.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                }) {
                    for row in rows.flatten() {
                        out.push(row);
                    }
                }
            }
        }
        let _ = fs::remove_file(&copy);
        let _ = fs::remove_file(&wal_copy);
        let _ = fs::remove_file(&shm_copy);
    }
}

#[cfg(not(windows))]
fn collect_firefox_bookmarks(_out: &mut Vec<(String, String)>) {}

fn merge_website_entries(
    existing_domains: &[String],
    bookmarks: &[(String, String)],
) -> Vec<WebsiteCandidate> {
    // domain -> (source_rank, source, title, title_rank)
    let mut merged: HashMap<String, (u8, &'static str, Option<String>, u8)> = HashMap::new();
    let push =
        |domain: String,
         title: Option<String>,
         title_rank: u8,
         source: &'static str,
         merged: &mut HashMap<String, (u8, &'static str, Option<String>, u8)>| {
            let rank = source_rank(source);
            match merged.get_mut(&domain) {
                Some(existing) => {
                    if rank < existing.0 {
                        existing.0 = rank;
                        existing.1 = source;
                    }
                    let incoming_title = title
                        .map(|value| value.trim().to_string())
                        .filter(|value| !value.is_empty());
                    if let Some(title) = incoming_title {
                        if title_rank > existing.3 {
                            existing.2 = Some(title);
                            existing.3 = title_rank;
                        }
                    }
                }
                None => {
                    let title = title
                        .map(|value| value.trim().to_string())
                        .filter(|value| !value.is_empty());
                    let title_rank = if title.is_some() { title_rank } else { 0 };
                    merged.insert(domain, (rank, source, title, title_rank));
                }
            }
        };

    for domain in canonicalize_allowed_websites(existing_domains) {
        push(domain, None, 0, SOURCE_ACTIVITY, &mut merged);
    }

    for (url, title) in bookmarks {
        let Some(domain) = bookmark_domain(url) else {
            continue;
        };
        push(domain, Some(title.clone()), 2, SOURCE_BOOKMARK, &mut merged);
    }

    for &(domain, label) in SOURCE_SUGGESTED_WEBSITES {
        if let Ok(domain) = normalize_website_domain(domain) {
            push(
                domain,
                Some(label.to_string()),
                1,
                SOURCE_SUGGESTED,
                &mut merged,
            );
        }
    }

    let mut candidates: Vec<WebsiteCandidate> = merged
        .into_iter()
        .map(|(domain, (_, source, title, _))| WebsiteCandidate {
            domain,
            title,
            source: source.to_string(),
        })
        .collect();
    candidates.sort_by(|a, b| {
        source_rank(&a.source)
            .cmp(&source_rank(&b.source))
            .then_with(|| a.domain.cmp(&b.domain))
    });
    candidates.truncate(2_000);
    candidates
}

#[cfg(windows)]
mod platform {
    use super::{
        canonical_exe, default_app_name, expand_env_vars, find_exe_in_install_location,
        merge_app_seeds, merge_website_entries, parse_executable_from_icon, AppCandidate, AppSeed,
        WebsiteCandidate, NAME_RANK_APP_PATHS_DESCRIPTION, NAME_RANK_RUNNING_DESCRIPTION,
        NAME_RANK_SHORTCUT, NAME_RANK_STEM, NAME_RANK_UNINSTALL, SOURCE_INSTALLED, SOURCE_RUNNING,
        SOURCE_SHORTCUT,
    };
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use windows::core::{Interface, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, STGM_READ,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
        HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_CommonPrograms, FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, ShellLink,
        KF_FLAG_DEFAULT,
    };

    struct RegKey(HKEY);

    impl Drop for RegKey {
        fn drop(&mut self) {
            // SAFETY: the key was opened successfully and is closed exactly once.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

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

    fn reg_open(root: HKEY, path: &str) -> Option<RegKey> {
        let wide = to_wide(path);
        let mut key = HKEY::default();
        // SAFETY: wide is null-terminated and key is a live out pointer.
        let status =
            unsafe { RegOpenKeyExW(root, PCWSTR(wide.as_ptr()), None, KEY_READ, &mut key) };
        (status == ERROR_SUCCESS).then_some(RegKey(key))
    }

    fn reg_subkeys(key: &RegKey) -> Vec<String> {
        let mut names = Vec::new();
        let mut index = 0u32;
        loop {
            let mut buffer = [0u16; 512];
            let mut length = buffer.len() as u32;
            // SAFETY: buffer is writable for `length` UTF-16 units and all
            // optional out pointers are null.
            let status = unsafe {
                RegEnumKeyExW(
                    key.0,
                    index,
                    Some(PWSTR(buffer.as_mut_ptr())),
                    &mut length,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if status == ERROR_NO_MORE_ITEMS {
                break;
            }
            if status != ERROR_SUCCESS {
                break;
            }
            names.push(wide_slice_to_string(&buffer[..length as usize]));
            index += 1;
            if names.len() >= 10_000 {
                break;
            }
        }
        names
    }

    fn reg_string(key: &RegKey, name: Option<&str>) -> Option<String> {
        let name_wide = name.map(to_wide);
        let name_pcwstr = match name_wide.as_deref() {
            Some(wide) => PCWSTR(wide.as_ptr()),
            None => PCWSTR::null(),
        };
        let mut value_type = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        // SAFETY: name_pcwstr is null-terminated or null, and both out
        // pointers refer to live stack values.
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                name_pcwstr,
                None,
                Some(&mut value_type),
                None,
                Some(&mut size),
            )
        };
        if status != ERROR_SUCCESS
            || size == 0
            || size > 1024 * 1024
            || (value_type != REG_SZ && value_type != REG_EXPAND_SZ)
        {
            return None;
        }
        let mut buffer = vec![0u8; size as usize];
        // SAFETY: buffer is writable for `size` bytes and name_pcwstr is valid.
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                name_pcwstr,
                None,
                Some(&mut value_type),
                Some(buffer.as_mut_ptr()),
                Some(&mut size),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let units: Vec<u16> = buffer[..(size as usize).min(buffer.len())]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|chunk| u16::from_le_bytes(*chunk))
            .collect();
        let mut text = wide_slice_to_string(&units);
        if value_type == REG_EXPAND_SZ {
            text = expand_env_vars(&text);
        }
        let trimmed = text.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }

    fn reg_dword(key: &RegKey, name: &str) -> Option<u32> {
        let name_wide = to_wide(name);
        let mut value_type = REG_VALUE_TYPE::default();
        let mut value = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: name_wide is null-terminated and value/size are live.
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(name_wide.as_ptr()),
                None,
                Some(&mut value_type),
                Some(&mut value as *mut u32 as *mut u8),
                Some(&mut size),
            )
        };
        (status == ERROR_SUCCESS && value_type == REG_DWORD).then_some(value)
    }

    fn file_description(path: &str) -> Option<String> {
        crate::win32::file_version_string(Path::new(path), "FileDescription")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    }

    fn collect_running(seeds: &mut Vec<AppSeed>) -> Result<(), String> {
        for app in crate::win32::list_windowed_processes(false)? {
            let Some(exe) = canonical_exe(&app.name) else {
                continue;
            };
            let description = app.path.as_deref().and_then(file_description);
            let (name, name_rank) = match description {
                Some(name) => (Some(name), NAME_RANK_RUNNING_DESCRIPTION),
                None => (Some(default_app_name(&exe)), NAME_RANK_STEM),
            };
            seeds.push(AppSeed {
                exe,
                name,
                name_rank,
                source: SOURCE_RUNNING,
                path: app.path,
            });
        }
        Ok(())
    }

    fn collect_uninstall_entries(seeds: &mut Vec<AppSeed>) {
        const PATHS: &[(HKEY, &str)] = &[
            (
                HKEY_LOCAL_MACHINE,
                r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (
                HKEY_LOCAL_MACHINE,
                r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (
                HKEY_CURRENT_USER,
                r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
        ];
        for &(root, path) in PATHS {
            let Some(parent) = reg_open(root, path) else {
                continue;
            };
            for subkey in reg_subkeys(&parent) {
                let Some(entry) = reg_open(root, &format!("{path}\\{subkey}")) else {
                    continue;
                };
                if reg_dword(&entry, "SystemComponent") == Some(1) {
                    continue;
                }
                let Some(display_name) = reg_string(&entry, Some("DisplayName")) else {
                    continue;
                };
                let icon_path = reg_string(&entry, Some("DisplayIcon"))
                    .and_then(|value| parse_executable_from_icon(&value));
                let install_location = reg_string(&entry, Some("InstallLocation"));
                let full_path = icon_path.or_else(|| {
                    install_location
                        .as_deref()
                        .and_then(|location| find_exe_in_install_location(location, &display_name))
                });
                let Some(full_path) = full_path else {
                    continue;
                };
                let Some(exe) = Path::new(&full_path)
                    .file_name()
                    .and_then(|file_name| canonical_exe(&file_name.to_string_lossy()))
                else {
                    continue;
                };
                seeds.push(AppSeed {
                    exe,
                    name: Some(display_name),
                    name_rank: NAME_RANK_UNINSTALL,
                    source: SOURCE_INSTALLED,
                    path: Some(full_path),
                });
            }
        }
    }

    fn collect_app_paths(seeds: &mut Vec<AppSeed>) {
        const KEY_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths";
        for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
            let Some(parent) = reg_open(root, KEY_PATH) else {
                continue;
            };
            for subkey in reg_subkeys(&parent) {
                let Some(entry) = reg_open(root, &format!("{KEY_PATH}\\{subkey}")) else {
                    continue;
                };
                let Some(default_path) = reg_string(&entry, None) else {
                    continue;
                };
                let expanded = expand_env_vars(default_path.trim().trim_matches('"'));
                if !expanded.to_ascii_lowercase().ends_with(".exe") {
                    continue;
                }
                let exe = if subkey.to_ascii_lowercase().ends_with(".exe") {
                    canonical_exe(&subkey)
                } else {
                    Path::new(&expanded)
                        .file_name()
                        .and_then(|file_name| canonical_exe(&file_name.to_string_lossy()))
                };
                let Some(exe) = exe else {
                    continue;
                };
                let description = file_description(&expanded);
                let (name, name_rank) = match description {
                    Some(name) => (Some(name), NAME_RANK_APP_PATHS_DESCRIPTION),
                    None => (Some(default_app_name(&exe)), NAME_RANK_STEM),
                };
                seeds.push(AppSeed {
                    exe,
                    name,
                    name_rank,
                    source: SOURCE_INSTALLED,
                    path: Some(expanded),
                });
            }
        }
    }

    struct ComGuard {
        should_uninitialize: bool,
    }

    impl ComGuard {
        fn new() -> Self {
            // SAFETY: no reserved pointer and no out parameters.
            let result =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            Self {
                should_uninitialize: result.is_ok(),
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninitialize {
                // SAFETY: balances the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
        }
    }

    fn known_folder_path(folder_id: *const windows::core::GUID) -> Option<PathBuf> {
        // SAFETY: folder_id is a valid GUID reference and the returned PWSTR
        // is freed with CoTaskMemFree after copying.
        let path = unsafe { SHGetKnownFolderPath(folder_id, KF_FLAG_DEFAULT, None) }.ok()?;
        let mut length = 0usize;
        // SAFETY: SHGetKnownFolderPath returns a null-terminated PWSTR.
        unsafe {
            while *path.0.add(length) != 0 {
                length += 1;
            }
            let slice = std::slice::from_raw_parts(path.0, length);
            let result = PathBuf::from(String::from_utf16_lossy(slice));
            CoTaskMemFree(Some(path.0 as *const c_void));
            Some(result)
        }
    }

    fn collect_lnk_files(directory: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        if depth > 6 || out.len() >= 4_000 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            if out.len() >= 4_000 {
                return;
            }
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                collect_lnk_files(&path, depth + 1, out);
            } else if path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("lnk"))
            {
                out.push(path);
            }
        }
    }

    fn resolve_shortcut(link: &IShellLinkW, persist: &IPersistFile, path: &Path) -> Option<String> {
        let wide = to_wide(&path.to_string_lossy());
        // SAFETY: wide is null-terminated and persist is a live COM interface.
        unsafe { persist.Load(PCWSTR(wide.as_ptr()), STGM_READ) }.ok()?;
        let mut buffer = vec![0u16; 32_768];
        let mut find_data = WIN32_FIND_DATAW::default();
        // The generated safe wrapper unwraps the length conversion; call the
        // vtable directly with an explicit i32 size instead.
        // SAFETY: link is valid, buffer is writable for its length, and
        // find_data is live.
        let result = unsafe {
            (Interface::vtable(link).GetPath)(
                Interface::as_raw(link),
                PWSTR(buffer.as_mut_ptr()),
                buffer.len() as i32,
                &mut find_data,
                0,
            )
        };
        if result.is_err() {
            return None;
        }
        let target = wide_slice_to_string(&buffer);
        (!target.is_empty()).then_some(target)
    }

    fn collect_shortcuts(seeds: &mut Vec<AppSeed>) {
        let _com = ComGuard::new();
        let mut links = Vec::new();
        for folder_id in [&FOLDERID_Programs, &FOLDERID_CommonPrograms] {
            if let Some(directory) = known_folder_path(folder_id) {
                collect_lnk_files(&directory, 0, &mut links);
            }
        }
        links.sort();
        let link: Option<IShellLinkW> =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok();
        let Some(link) = link else {
            return;
        };
        let persist: Option<IPersistFile> = link.cast().ok();
        let Some(persist) = persist else {
            return;
        };
        for shortcut in links {
            let Some(target) = resolve_shortcut(&link, &persist, &shortcut) else {
                continue;
            };
            let Some(exe) = Path::new(&target)
                .file_name()
                .and_then(|file_name| canonical_exe(&file_name.to_string_lossy()))
            else {
                continue;
            };
            let name = shortcut
                .file_stem()
                .map(|stem| stem.to_string_lossy().trim().to_string())
                .filter(|stem| !stem.is_empty())
                .unwrap_or_else(|| default_app_name(&exe));
            seeds.push(AppSeed {
                exe,
                name: Some(name),
                name_rank: NAME_RANK_SHORTCUT,
                source: SOURCE_SHORTCUT,
                path: Some(target),
            });
        }
    }

    pub fn app_candidates() -> Result<Vec<AppCandidate>, String> {
        let mut seeds = Vec::new();
        collect_running(&mut seeds)?;
        collect_uninstall_entries(&mut seeds);
        collect_app_paths(&mut seeds);
        collect_shortcuts(&mut seeds);
        Ok(merge_app_seeds(seeds))
    }

    pub fn website_candidates(
        include_bookmarks: bool,
        existing_domains: &[String],
    ) -> Vec<WebsiteCandidate> {
        let mut bookmarks = Vec::new();
        if include_bookmarks {
            super::collect_chrome_bookmarks(&mut bookmarks);
            super::collect_firefox_bookmarks(&mut bookmarks);
        }
        merge_website_entries(existing_domains, &bookmarks)
    }
}

#[cfg(windows)]
pub use platform::{app_candidates, website_candidates};

#[cfg(not(windows))]
pub fn app_candidates() -> Result<Vec<AppCandidate>, String> {
    Ok(Vec::new())
}

#[cfg(not(windows))]
pub fn website_candidates(
    include_bookmarks: bool,
    existing_domains: &[String],
) -> Vec<WebsiteCandidate> {
    let mut bookmarks = Vec::new();
    if include_bookmarks {
        collect_chrome_bookmarks(&mut bookmarks);
        collect_firefox_bookmarks(&mut bookmarks);
    }
    merge_website_entries(existing_domains, &bookmarks)
}

#[cfg(test)]
mod tests {
    use super::{
        bookmark_domain, merge_app_seeds, merge_website_entries, parse_chrome_bookmarks,
        parse_executable_from_icon, AppSeed, NAME_RANK_SHORTCUT, NAME_RANK_UNINSTALL,
        SOURCE_ACTIVITY, SOURCE_BOOKMARK, SOURCE_INSTALLED, SOURCE_RUNNING, SOURCE_SHORTCUT,
        SOURCE_SUGGESTED,
    };

    #[test]
    fn parses_quoted_and_unquoted_display_icons() {
        assert_eq!(
            parse_executable_from_icon(r#""C:\Program Files\App\app.exe",0"#).as_deref(),
            Some(r"C:\Program Files\App\app.exe")
        );
        assert_eq!(
            parse_executable_from_icon(r"C:\Apps\Tool.exe, 12").as_deref(),
            Some(r"C:\Apps\Tool.exe")
        );
        assert_eq!(parse_executable_from_icon(r"C:\Apps\Icon.ico"), None);
        assert_eq!(parse_executable_from_icon(""), None);
    }

    #[test]
    fn merges_apps_by_exe_keeping_best_source_and_name() {
        let candidates = merge_app_seeds(vec![
            AppSeed {
                exe: "Code.EXE".into(),
                name: Some("code".into()),
                name_rank: 5,
                source: SOURCE_RUNNING,
                path: Some(r"C:\Apps\Code.exe".into()),
            },
            AppSeed {
                exe: "code.exe".into(),
                name: Some("Visual Studio Code".into()),
                name_rank: NAME_RANK_UNINSTALL,
                source: SOURCE_INSTALLED,
                path: Some(r"C:\Apps\Code.exe".into()),
            },
            AppSeed {
                exe: "zed.exe".into(),
                name: Some("Zed".into()),
                name_rank: NAME_RANK_SHORTCUT,
                source: SOURCE_SHORTCUT,
                path: None,
            },
            AppSeed {
                exe: "zanshin.exe".into(),
                name: Some("Zanshin".into()),
                name_rank: NAME_RANK_UNINSTALL,
                source: SOURCE_INSTALLED,
                path: None,
            },
            AppSeed {
                exe: r"C:\bad\path.exe".into(),
                name: None,
                name_rank: 0,
                source: SOURCE_RUNNING,
                path: None,
            },
        ]);

        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].exe, "code.exe");
        assert_eq!(candidates[0].name, "Visual Studio Code");
        assert_eq!(candidates[0].source, SOURCE_RUNNING);
        assert_eq!(candidates[1].exe, "zed.exe");
        assert_eq!(candidates[1].source, SOURCE_SHORTCUT);
    }

    #[test]
    fn merges_websites_with_priority_and_bookmark_titles() {
        // Bookmarks are injected fixtures so the test never reads browser profiles.
        let bookmarks = vec![
            (
                "https://github.com/org".to_string(),
                "GitHub (bookmark)".to_string(),
            ),
            (
                "https://example.net/page".to_string(),
                "Example Net".to_string(),
            ),
            ("not a url".to_string(), "Ignored".to_string()),
        ];
        let candidates = merge_website_entries(
            &["https://GitHub.com/docs".into(), "bad domain".into()],
            &bookmarks,
        );
        let github = candidates
            .iter()
            .find(|candidate| candidate.domain == "github.com")
            .unwrap();
        assert_eq!(github.source, SOURCE_ACTIVITY);
        assert_eq!(github.title.as_deref(), Some("GitHub (bookmark)"));
        let example = candidates
            .iter()
            .find(|candidate| candidate.domain == "example.net")
            .unwrap();
        assert_eq!(example.source, SOURCE_BOOKMARK);
        assert_eq!(example.title.as_deref(), Some("Example Net"));
        assert!(candidates
            .iter()
            .any(|candidate| candidate.source == SOURCE_SUGGESTED));
    }

    #[test]
    fn suggests_common_websites_without_opt_in() {
        let candidates = super::website_candidates(false, &[]);
        assert!(candidates.len() >= 20);
        assert!(candidates
            .iter()
            .all(|candidate| candidate.source == SOURCE_SUGGESTED));
    }

    #[cfg(windows)]
    #[test]
    fn discovers_well_formed_local_app_candidates() {
        let candidates = super::app_candidates().expect("discovery should succeed");
        eprintln!("discovered {} app candidates", candidates.len());
        assert!(candidates.iter().all(|candidate| {
            candidate.exe.ends_with(".exe")
                && !candidate.exe.contains(['\\', '/', ':'])
                && !candidate.name.trim().is_empty()
                && [SOURCE_RUNNING, SOURCE_INSTALLED, SOURCE_SHORTCUT]
                    .contains(&candidate.source.as_str())
        }));
    }

    #[test]
    fn extracts_bookmark_domains_and_walks_bookmark_json() {
        assert_eq!(
            bookmark_domain("https://www.Example.com/path?q=1").as_deref(),
            Some("example.com")
        );
        assert_eq!(bookmark_domain("chrome://settings"), None);
        assert_eq!(bookmark_domain("not a url"), None);

        let contents = r#"{
            "roots": {
                "bookmark_bar": {
                    "type": "folder",
                    "children": [
                        {"type": "url", "name": "Rust", "url": "https://www.rust-lang.org/"},
                        {"type": "folder", "children": [
                            {"type": "url", "name": "Docs", "url": "https://docs.rs/"}
                        ]}
                    ]
                }
            }
        }"#;
        let mut out = Vec::new();
        parse_chrome_bookmarks(contents, &mut out);
        assert_eq!(
            out,
            vec![
                ("https://www.rust-lang.org/".to_string(), "Rust".to_string()),
                ("https://docs.rs/".to_string(), "Docs".to_string()),
            ]
        );
    }
}
